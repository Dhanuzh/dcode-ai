//! `render_video`: an MP4 (or stills) from an animated web page the agent
//! wrote — see [`crate::video`].

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use dcode_ai_common::config::canonicalize_simplified;
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use serde_json::Value;

use super::ToolExecutor;
use crate::video::{self, MAX_SECONDS, MAX_STILLS, Scene};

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
        let scene = Scene {
            root: self.workspace_root.clone(),
            width: size("width", 1920)?,
            height: size("height", 1080)?,
            html,
        };
        let name = file_name(
            input["name"]
                .as_str()
                .or_else(|| scene.html.file_stem()?.to_str())
                .unwrap_or(""),
        );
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
        let errors = video::render(&scene, seconds, fps as u32, audio.as_deref(), &out).await?;
        let kb = std::fs::metadata(&out).map(|m| m.len() / 1024).unwrap_or(0);
        Ok(format!(
            "Rendered {rel}: {seconds} s, {}×{}, {fps} frames a second, {kb} KB.{}",
            scene.width,
            scene.height,
            said(&errors)
        ))
    }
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
render. The MP4 goes to .dcode-ai/videos/."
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
                    "audio": {"type": "string", "description": "A sound file in the project to play under it"}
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
        ] {
            let e = tool.run(&input).await.unwrap_err();
            assert!(e.contains(why), "{input}: {e}");
        }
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
