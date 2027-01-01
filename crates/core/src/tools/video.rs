//! `render_video`: an MP4 (or stills) from an animated web page the agent
//! wrote — see [`crate::video`].

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use dcode_ai_common::config::canonicalize_simplified;
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use serde_json::Value;

use super::ToolExecutor;
use crate::video::{self, Line, MAX_SECONDS, MAX_STILLS, Scene};

pub struct RenderVideoTool {
    pub workspace_root: PathBuf,
}

impl RenderVideoTool {
    /// A file of the project, links followed.
    fn file(&self, rel: &str) -> Result<PathBuf, String> {
        let p = canonicalize_simplified(&self.workspace_root.join(rel))
            .map_err(|e| format!("{rel}: {e}"))?;
        if p.is_file() && p.starts_with(&self.workspace_root) {
            Ok(p)
        } else {
            Err(format!("{rel} is not a file in this project"))
        }
    }

    async fn run(&self, input: &Value) -> Result<String, String> {
        let html = self.file(input["html"].as_str().ok_or("`html` is missing")?)?;
        let size = |key: &str, default: u64| -> Result<u32, String> {
            match input[key].as_u64().unwrap_or(default) {
                n @ 64..=3840 if n % 2 == 0 => Ok(n as u32),
                n => Err(format!("{key} {n}: use an even number from 64 to 3840")),
            }
        };
        let mut scene = Scene {
            root: self.workspace_root.clone(),
            width: size("width", 1920)?,
            height: size("height", 1080)?,
            html,
            captions: Vec::new(),
        };
        let name = file_name(
            input["name"]
                .as_str()
                .or_else(|| scene.html.file_stem()?.to_str())
                .unwrap_or(""),
        );
        // The voice's files last until the video is made.
        let voices = tempfile::tempdir().map_err(|e| e.to_string())?;
        let lines = narrate(input, voices.path()).await?;
        if input["captions"].as_bool().unwrap_or(true) {
            scene.captions = video::captions(&lines);
        }
        if let Some(times) = input["stills"].as_array().filter(|t| !t.is_empty()) {
            let times: Vec<f64> = times.iter().filter_map(Value::as_f64).collect();
            if times.len() > MAX_STILLS || times.iter().any(|t| !(0.0..=MAX_SECONDS).contains(t)) {
                return Err(format!(
                    "stills: at most {MAX_STILLS} times, from 0 to {MAX_SECONDS} seconds"
                ));
            }
            let rel = format!(".dcode-ai/screenshots/video-{name}.jpg");
            let errors = video::stills(&scene, &times, &self.workspace_root.join(&rel)).await?;
            // The first line makes the picture part of the result.
            return Ok(format!(
                "Saved a screenshot to {rel}\nIn order of time, left to right, top to bottom.{}",
                said(&errors)
            ));
        }
        if !lines.is_empty() && input["seconds"].is_null() {
            return Ok(format!(
                "{}Nothing is rendered yet: fit the scenes to these times, then call again with `seconds`.",
                spoken(&lines, MAX_SECONDS)
            ));
        }
        let seconds = input["seconds"]
            .as_f64()
            .filter(|s| *s > 0.0 && *s <= MAX_SECONDS)
            .ok_or_else(|| format!("`seconds`: the video's length, up to {MAX_SECONDS}"))?;
        let fps = input["fps"].as_u64().unwrap_or(30);
        if !(1..=60).contains(&fps) {
            return Err("fps: from 1 to 60".into());
        }
        let audio = match input["audio"].as_str().filter(|a| !a.is_empty()) {
            Some(a) => Some(self.file(a)?),
            None => None,
        };
        let rel = format!(".dcode-ai/videos/{name}.mp4");
        let out = self.workspace_root.join(&rel);
        let errors =
            video::render(&scene, seconds, fps as u32, audio.as_deref(), &lines, &out).await?;
        let kb = std::fs::metadata(&out).map(|m| m.len() / 1024).unwrap_or(0);
        Ok(format!(
            "Rendered {rel}: {seconds} s, {}×{}, {fps} frames a second, {kb} KB.{}{}",
            scene.width,
            scene.height,
            if lines.is_empty() {
                String::new()
            } else {
                format!("\n{}", spoken(&lines, seconds).trim_end())
            },
            said(&errors)
        ))
    }
}

/// Speaks the `narration` lines into `dir`.
async fn narrate(input: &Value, dir: &Path) -> Result<Vec<Line>, String> {
    let Some(asked) = input["narration"].as_array().filter(|l| !l.is_empty()) else {
        return Ok(Vec::new());
    };
    const MAX_LINES: usize = 60;
    if asked.len() > MAX_LINES {
        return Err(format!("narration: at most {MAX_LINES} lines"));
    }
    let mut lines = Vec::new();
    for (i, l) in asked.iter().enumerate() {
        let at = l["at"].as_f64().filter(|a| (0.0..MAX_SECONDS).contains(a));
        let text = l["text"].as_str().map(str::trim).filter(|t| !t.is_empty());
        let (Some(at), Some(text)) = (at, text) else {
            return Err(format!(
                "narration line {}: needs `at` (seconds) and `text`",
                i + 1
            ));
        };
        lines.push(Line {
            at,
            seconds: 0.0,
            text: text.to_string(),
            wav: dir.join(format!("{i}.wav")),
        });
    }
    lines.sort_by(|a, b| a.at.total_cmp(&b.at));
    let voice = crate::piper::pick_voice(input["voice"].as_str())?;
    tokio::task::spawn_blocking(move || {
        for l in &mut lines {
            crate::piper::speak(&voice, &l.text, &l.wav)?;
            l.seconds = crate::piper::wav_seconds(&l.wav)?;
        }
        Ok(lines)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// When each line is heard, and which ones don't fit.
fn spoken(lines: &[Line], seconds: f64) -> String {
    let mut out = String::from("Narration:\n");
    for (i, l) in lines.iter().enumerate() {
        let end = l.at + l.seconds;
        let text: String = l.text.chars().take(50).collect();
        out.push_str(&format!("{:.1}–{end:.1} s: {text}", l.at));
        if lines.get(i + 1).is_some_and(|n| n.at < end) {
            out.push_str(
                " — STILL SPEAKING when the next line starts: move that one or shorten this",
            );
        } else if end > seconds {
            out.push_str(" — CUT OFF by the end of the video: make it longer or shorten this");
        }
        out.push('\n');
    }
    out
}

/// A plain file name from what the agent called the video.
fn file_name(s: &str) -> String {
    let clean: String = Path::new(s)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .trim_end_matches(".mp4")
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(60)
        .collect();
    let clean = clean.trim_matches('-');
    if clean.is_empty() {
        "video".into()
    } else {
        clean.into()
    }
}

fn said(errors: &[String]) -> String {
    if errors.is_empty() {
        String::new()
    } else {
        format!("\nThe page logged:\n{}", errors.join("\n"))
    }
}

#[async_trait]
impl ToolExecutor for RenderVideoTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "render_video".into(),
            description: "Make an MP4 from an animated web page you wrote in this project. A hidden \
browser shows the page at the exact time of each frame, so the motion is smooth however heavy the page \
is. Animate with CSS animations (`animation-delay` places a scene on the timeline), the Web Animations \
API, `requestAnimationFrame` with the time it is given, or a global `seek(t)` function called with \
seconds before each frame; SVG and canvas work. Timers (`setTimeout`, `setInterval`) and <video> do not \
follow the video's time: don't use them. The page has no network: put styles and scripts in it, and keep \
pictures and fonts as files in the project. Design for the full width × height. First call it with \
`stills` to look at key moments in one picture, fix what is cut off, overlapping or too small, then \
render. The MP4 goes to .dcode-ai/videos/. For a spoken video give `narration`, with any call: a voice \
reads the lines and they show as captions at the bottom (keep the lowest 15% of the page free). First \
call it with `narration` alone to learn how long each line takes, and time the scenes to that."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "html": {"type": "string", "description": "The page, relative to the project"},
                    "seconds": {"type": "number", "description": "Length of the video (needed to render; at most 180)"},
                    "stills": {"type": "array", "items": {"type": "number"}, "description": "Only show these moments (seconds, at most 9) as one picture, without rendering"},
                    "name": {"type": "string", "description": "Name of the video (default: the page's)"},
                    "fps": {"type": "integer", "description": "Frames a second (default 30)"},
                    "width": {"type": "integer", "description": "Default 1920; 1080 for a vertical video"},
                    "height": {"type": "integer", "description": "Default 1080; 1920 for a vertical video"},
                    "audio": {"type": "string", "description": "A sound file in the project to play under it (quieter when there is a voice)"},
                    "narration": {"type": "array", "description": "Lines a voice reads, each at its time", "items": {"type": "object", "properties": {"at": {"type": "number", "description": "Second the line starts"}, "text": {"type": "string"}}, "required": ["at", "text"]}},
                    "voice": {"type": "string", "description": "Piper voice, like en_US-lessac-medium (default: the user's)"},
                    "captions": {"type": "boolean", "description": "Show the narration as captions (default true)"}
                },
                "required": ["html"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let r = self.run(&call.input).await;
        ToolResult {
            call_id: call.id.clone(),
            success: r.is_ok(),
            error: r.as_ref().err().cloned(),
            output: r.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_video_gets_a_plain_name() {
        assert_eq!(file_name("How it works!.mp4"), "How-it-works");
        assert_eq!(file_name("../../etc/passwd"), "passwd");
        assert_eq!(file_name("…"), "video");
    }

    #[tokio::test]
    async fn bad_requests_are_refused_before_a_browser_starts() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize_simplified(dir.path()).unwrap();
        std::fs::create_dir(root.join("p")).unwrap();
        std::fs::write(root.join("outside.html"), "x").unwrap();
        std::fs::write(root.join("p/a.html"), "x").unwrap();
        let tool = RenderVideoTool {
            workspace_root: root.join("p"),
        };
        for (input, why) in [
            (json!({}), "`html` is missing"),
            (json!({"html": "../outside.html"}), "not a file in this"),
            (json!({"html": "a.html"}), "`seconds`"),
            (json!({"html": "a.html", "seconds": 999}), "`seconds`"),
            (
                json!({"html": "a.html", "seconds": 1, "width": 101}),
                "even",
            ),
            (json!({"html": "a.html", "seconds": 1, "fps": 0}), "fps"),
            (json!({"html": "a.html", "stills": [-1]}), "stills"),
            (
                json!({"html": "a.html", "narration": [{"text": "no time"}]}),
                "narration line 1",
            ),
        ] {
            let e = tool.run(&input).await.unwrap_err();
            assert!(e.contains(why), "{input}: {e}");
        }
    }

    #[test]
    fn lines_that_do_not_fit_are_named() {
        let line = |at, seconds| Line {
            at,
            seconds,
            text: "x".into(),
            wav: PathBuf::new(),
        };
        let s = spoken(&[line(0.0, 3.0), line(2.0, 1.0), line(5.0, 4.0)], 8.0);
        let rows: Vec<&str> = s.lines().collect();
        assert!(rows[1].contains("STILL SPEAKING"), "{s}");
        assert_eq!(rows[2], "2.0–3.0 s: x");
        assert!(rows[3].contains("CUT OFF"), "{s}");
    }

    /// Needs Piper with a voice, a browser and ffmpeg.
    #[tokio::test]
    #[ignore]
    async fn a_narrated_video_speaks_and_shows_captions() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize_simplified(dir.path()).unwrap();
        std::fs::write(root.join("a.html"), "<body style='background:#fff'>").unwrap();
        let tool = RenderVideoTool {
            workspace_root: root.clone(),
        };
        let mut input = json!({"html": "a.html", "width": 640, "height": 360, "narration": [
            {"at": 0.5, "text": "Three agents race."}, {"at": 3, "text": "You keep the best."}]});
        let measured = tool.run(&input).await.unwrap();
        assert!(measured.contains("Nothing is rendered yet"), "{measured}");
        input["seconds"] = json!(5);
        let said = tool.run(&input).await.unwrap();
        assert!(said.contains("Narration:"), "{said}");
        let mp4 = root.join(".dcode-ai/videos/a.mp4");
        let probe = std::process::Command::new(video::ffmpeg().unwrap())
            .arg("-i")
            .arg(&mp4)
            .args(["-af", "volumedetect", "-f", "null", "-"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&probe.stderr);
        assert!(log.contains("Audio: aac"), "{log}");
        let max = log.split("max_volume: ").nth(1).unwrap();
        let max: f64 = max.split(' ').next().unwrap().parse().unwrap();
        assert!(max > -30.0, "silent: {max} dB");
        input["stills"] = json!([0.1, 1.0]);
        tool.run(&input).await.unwrap();
        let sheet = image::open(root.join(".dcode-ai/screenshots/video-a.jpg"))
            .unwrap()
            .to_luma8();
        let dark = |from: u32, to: u32| {
            (from..to)
                .flat_map(|x| (0..sheet.height()).map(move |y| (x, y)))
                .any(|(x, y)| sheet.get_pixel(x, y).0[0] < 90)
        };
        let half = sheet.width() / 2;
        assert!(!dark(0, half - 8), "a caption before its time");
        assert!(dark(half + 8, sheet.width()), "no caption");
    }

    /// Needs a browser and ffmpeg: `cargo test -- --ignored a_page_becomes`.
    /// The box moves 100 px a second by CSS, by a frame callback and by
    /// `seek`; a file outside the project and the network stay out of reach.
    #[tokio::test]
    #[ignore]
    async fn a_page_becomes_a_video_with_exact_times() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize_simplified(dir.path()).unwrap();
        std::fs::create_dir(root.join("p")).unwrap();
        std::fs::write(root.join("secret.js"), "document.title='leak'").unwrap();
        std::fs::write(root.join("p/own.js"), "window.own = true").unwrap();
        std::fs::write(
            root.join("p/a.html"),
            r#"<body style="margin:0;background:#fff"><style>
div{position:absolute;left:0;width:20px;height:20px;background:#000}
@keyframes go{to{transform:translateX(300px)}}
#a{top:0;animation:go 3s linear}
#d{top:160px;animation:go 3s linear 1s}</style>
<div id=a></div><div id=b style="top:40px"></div><div id=c style="top:80px"></div>
<div id=e style="top:120px"></div><div id=d></div>
<script src="own.js"></script><script src="../secret.js"></script>
<script>
const q = s => document.getElementById(s).style;
requestAnimationFrame(function f(t){ q('b').left = t/10+'px'; requestAnimationFrame(f); });
window.seek = t => { q('c').left = t*100+'px'; };
if (!window.own || document.title === 'leak') q('e').left = '200px';
fetch('http://127.0.0.1:1/').catch(() => {});
</script>"#,
        )
        .unwrap();
        let tool = RenderVideoTool {
            workspace_root: root.join("p"),
        };
        let said = tool
            .run(&json!({"html": "a.html", "stills": [2.0], "width": 320, "height": 200}))
            .await
            .unwrap();
        eprintln!("{said}");
        let sheet = image::open(root.join("p/.dcode-ai/screenshots/video-a.jpg"))
            .unwrap()
            .to_luma8();
        // One still of 320 pixels drawn 1600 wide at most: not enlarged.
        let scale = f64::from(sheet.width()) / 320.0;
        let left = |y: u32| {
            let y = (f64::from(y) * scale) as u32;
            (0..sheet.width())
                .find(|x| sheet.get_pixel(*x, y).0[0] < 100)
                .map(|x| f64::from(x) / scale)
                .unwrap()
        };
        for (y, want) in [
            (10, 200.0),
            (50, 200.0),
            (90, 200.0),
            (130, 0.0),
            (170, 100.0),
        ] {
            assert!((left(y) - want).abs() < 2.0, "row {y}: {}", left(y));
        }
        let t0 = std::time::Instant::now();
        let said = tool
            .run(&json!({"html": "a.html", "seconds": 2, "width": 1280, "height": 720}))
            .await
            .unwrap();
        eprintln!("{said} in {:?}", t0.elapsed());
        assert!(root.join("p/.dcode-ai/videos/a.mp4").is_file());
    }
}
