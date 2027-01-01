//! Videos from a web page: the agent writes an animated page, a hidden
//! browser is set to the time of each frame, and every frame's screenshot
//! goes to ffmpeg. Frames are exact however slow the machine is, because the
//! page never sees the real clock.
//!
//! The page has no network and can read only files of its project.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::browser::{self, Page};

pub const MAX_SECONDS: f64 = 180.0;
/// Pictures on one sheet of stills.
pub const MAX_STILLS: usize = 9;

/// What to draw.
pub struct Scene {
    /// The project: the page may read its files and nothing else.
    pub root: PathBuf,
    pub html: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Words shown at the bottom (from the narration).
    pub captions: Vec<Caption>,
}

/// One caption: on screen from `from` to `to`, in seconds.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Caption {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// A spoken line, ready to play.
pub struct Line {
    pub at: f64,
    pub seconds: f64,
    pub text: String,
    pub wav: PathBuf,
}

/// Lines of narration as captions, long ones in parts that follow the voice.
pub fn captions(lines: &[Line]) -> Vec<Caption> {
    const WIDE: usize = 80;
    let mut out = Vec::new();
    for l in lines {
        let mut parts: Vec<String> = Vec::new();
        for word in l.text.split_whitespace() {
            match parts.last_mut() {
                Some(p) if p.chars().count() + 1 + word.chars().count() <= WIDE => {
                    p.push(' ');
                    p.push_str(word);
                }
                _ => parts.push(word.to_string()),
            }
        }
        let all: usize = parts.iter().map(|p| p.chars().count()).sum();
        let mut from = l.at;
        for p in parts {
            let to = from + l.seconds * p.chars().count() as f64 / all.max(1) as f64;
            out.push(Caption { from, to, text: p });
            from = to;
        }
    }
    out
}

/// Replaces the page's clock. `__dcodeFrame(t)` shows second `t`: it runs
/// what waits for the next frame, calls the page's own `seek(t)` if it has
/// one, and sets each CSS or Web Animations animation to its time, counted
/// from the frame it first appeared in.
///
/// "Random" numbers are the same every time, so stills show what the video
/// will. `__CAPTIONS__` is filled in per render.
const CLOCK_JS: &str = r#"(() => {
  const RealDate = Date, start = RealDate.now(), since = new WeakMap();
  const captions = __CAPTIONS__;
  let seed = 1, bar;
  Math.random = () => {
    seed = (seed + 0x6D2B79F5) | 0;
    let x = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    x = (x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x;
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
  const caption = t => {
    const c = captions.find(c => t >= c.from && t < c.to);
    if (!bar) {
      if (!c) return;
      bar = document.createElement('div');
      const size = Math.round(Math.min(innerWidth, innerHeight) / 24);
      bar.style.cssText = `all:initial;position:fixed;left:50%;bottom:5%;transform:translateX(-50%);
max-width:84%;box-sizing:border-box;padding:.35em .7em;border-radius:.35em;background:rgba(0,0,0,.72);
color:#fff;font:600 ${size}px/1.3 system-ui,sans-serif;text-align:center;z-index:2147483647`;
      document.documentElement.append(bar);
    }
    bar.style.display = c ? 'block' : 'none';
    if (c) bar.textContent = c.text;
  };
  let now = 0, id = 0, waiting = new Map();
  performance.now = () => now;
  window.requestAnimationFrame = f => { waiting.set(++id, f); return id; };
  window.cancelAnimationFrame = i => { waiting.delete(i); };
  window.Date = new Proxy(RealDate, {
    construct: (D, a) => a.length ? new D(...a) : new D(start + now),
    apply: D => new D(start + now).toString(),
    get: (D, k) => k === 'now' ? () => start + now : Reflect.get(D, k),
  });
  window.__dcodeFrame = async t => {
    now = t * 1000;
    const due = waiting; waiting = new Map();
    for (const f of due.values()) { try { f(now); } catch (e) { console.error(e); } }
    if (typeof window.seek === 'function') await window.seek(t);
    for (const a of document.getAnimations()) {
      if (!since.has(a)) {
        // Paused by the page itself: the page moves it.
        since.set(a, a.playState === 'paused' ? null : now);
        if (since.get(a) !== null) a.pause();
      }
      if (since.get(a) !== null) a.currentTime = now - since.get(a);
    }
    caption(t);
  };
})()"#;

/// Fonts and pictures in place before the first frame.
const READY_JS: &str = "(async () => { await document.fonts.ready; \
await Promise.all([...document.images].map(i => i.decode().catch(() => {}))); })()";

/// `ffmpeg`: the one `/video setup` downloaded, or the one on PATH.
pub fn ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    dcode_ai_common::config::home_dir()
        .map(|h| h.join(".dcode-ai").join("bin").join(name))
        .filter(|p| p.is_file())
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        })
}

/// A path as the browser will see it, as a `file:` URL.
fn file_url(path: &str) -> String {
    let path = path.replace('\\', "/");
    let encoded: Vec<String> = path
        .split('/')
        .map(|part| {
            // A drive (`D:`) stays as it is.
            if part.len() == 2 && part.ends_with(':') {
                part.to_string()
            } else {
                urlencoding::encode(part).into_owned()
            }
        })
        .collect();
    let encoded = encoded.join("/");
    match encoded.strip_prefix("//") {
        // `//server/share`: the server is the URL's host.
        Some(share) => format!("file://{share}"),
        None => format!("file:///{}", encoded.trim_start_matches('/')),
    }
}

/// Whether the page may load `url`: a file of the project (after links are
/// followed), or data it carries itself.
fn may_load(url: &str, root_url: &str, root: &Path) -> bool {
    if url.starts_with("data:") || url.starts_with("blob:") {
        return true;
    }
    let plain = |u: &str| {
        let u = u.split(['?', '#']).next().unwrap_or("");
        urlencoding::decode(u).map(|d| d.into_owned()).ok()
    };
    let (Some(url), Some(base)) = (plain(url), plain(root_url)) else {
        return false;
    };
    // Windows folders and server names differ only in case.
    let Some(head) = url.get(..base.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(&base) {
        return false;
    }
    let Some(rest) = url[base.len()..].strip_prefix('/') else {
        return false;
    };
    let inside = |p: PathBuf| dcode_ai_common::config::canonicalize_simplified(&p).ok();
    matches!((inside(root.join(rest)), inside(root.to_path_buf())), (Some(f), Some(r)) if f.starts_with(&r))
}

/// The hidden browser, closed (and its profile removed) when dropped.
struct Studio {
    page: Arc<Page>,
    child: Option<std::process::Child>,
    profile: PathBuf,
}

impl Drop for Studio {
    fn drop(&mut self) {
        // Asked first: killing a Windows browser started from WSL ends only
        // its stand-in here.
        self.page.tell("Browser.close", json!({}));
        let (child, profile) = (self.child.take(), self.profile.clone());
        std::thread::spawn(move || close(child, &profile));
    }
}

/// Waits for the browser to end and removes its profile folder. While the
/// browser runs the folder can't be removed: then the browser is ended by
/// force.
fn close(child: Option<std::process::Child>, profile: &Path) {
    let gone = |tries: u32| {
        (0..tries).any(|_| {
            std::thread::sleep(Duration::from_millis(250));
            std::fs::remove_dir_all(profile).is_ok() || !profile.exists()
        })
    };
    if let Some(mut c) = child {
        for _ in 0..30 {
            if matches!(c.try_wait(), Ok(Some(_)) | Err(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = c.kill();
        let _ = c.wait();
    }
    if !gone(8) {
        end_windows_browser(profile);
        gone(8);
    }
}

/// Removes the folders (and ends the browsers) of dcode-ai runs that ended
/// in the middle of a render.
fn sweep(all: &Path) {
    for e in std::fs::read_dir(all).into_iter().flatten().flatten() {
        let name = e.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.strip_prefix("video-"))
            .and_then(|n| n.split('-').next())
            .and_then(|n| n.parse::<u32>().ok());
        if pid.is_some_and(|p| !dcode_ai_common::session::process_alive(p)) {
            close(None, &e.path());
        }
    }
}

/// Ends the Windows browser using `profile`: killing its stand-in in WSL
/// doesn't. Only this folder's browser has its name on the command line.
fn end_windows_browser(profile: &Path) {
    let Some(name) = profile.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if !cfg!(windows) && !browser::is_wsl() {
        return;
    }
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*--user-data-dir=*\\{name}*' -and $_.ProcessId -ne $PID }} | ForEach-Object {{ Stop-Process -Force -Id $_.ProcessId }}"
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

impl Studio {
    async fn open(scene: &Scene) -> Result<Self, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let exe = browser::find_browser().ok_or(
            "no Chrome, Edge, Chromium or Brave found — install one, or set DCODE_AI_BROWSER to its path",
        )?;
        let windows_exe = browser::is_wsl()
            && exe
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        let seen_as = |p: &Path| -> Result<String, String> {
            let p = p.to_string_lossy();
            if windows_exe {
                browser::output_of("wslpath", &["-w", &p])
                    .ok_or_else(|| format!("no Windows path for {p}"))
            } else {
                Ok(p.into_owned())
            }
        };
        let root_url = file_url(&seen_as(&scene.root)?);
        let page_url = file_url(&seen_as(&scene.html)?);
        let profile_arg = browser::profile_dir(
            &exe,
            &format!(
                "video-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
        )
        .ok_or("could not create the browser's folder")?;
        let profile = if windows_exe {
            browser::output_of("wslpath", &["-u", &profile_arg]).map(PathBuf::from)
        } else {
            Some(PathBuf::from(&profile_arg))
        }
        .ok_or("could not find the browser's folder")?;
        if let Some(all) = profile.parent().map(Path::to_path_buf) {
            std::thread::spawn(move || sweep(&all));
        }
        let port = if windows_exe {
            // WSL keeps the ports it hands out itself from Windows programs:
            // one below them.
            rand::random::<u16>() % 15_000 + 20_000
        } else {
            std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|l| l.local_addr())
                .map_err(|e| e.to_string())?
                .port()
        };
        let mut child = std::process::Command::new(&exe)
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={profile_arg}"))
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--hide-scrollbars",
                "--mute-audio",
                "--disable-extensions",
                "--disable-background-networking",
                "--force-color-profile=srgb",
                // A screenshot waits for the next refresh of a screen
                // nobody sees: without that, videos take less than half the
                // time. (Sharing the frames among several browsers doesn't
                // help: they fight for the GPU.)
                "--disable-frame-rate-limit",
                "--disable-gpu-vsync",
                // No name resolves and no address is reached.
                "--host-resolver-rules=MAP * ~NOTFOUND",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", exe.display()))?;
        let page = match Self::connect(port).await {
            Ok(p) => Arc::new(p),
            Err(e) => {
                let _ = child.kill();
                std::thread::spawn(move || close(Some(child), &profile));
                return Err(e);
            }
        };
        let studio = Self {
            page,
            child: Some(child),
            profile,
        };
        studio.guard(root_url, scene.root.clone()).await?;
        studio.load(scene, &page_url).await?;
        Ok(studio)
    }

    async fn connect(port: u16) -> Result<Page, String> {
        for _ in 0..80 {
            if let Ok(tabs) = browser::list_tabs(port).await
                && let Some(tab) = tabs.first()
            {
                return Page::connect(&tab.ws, port).await;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Err(format!(
            "the hidden browser started but did not answer{}",
            if browser::is_wsl() {
                " — on WSL this needs mirrored networking (networkingMode=mirrored in .wslconfig)"
            } else {
                ""
            }
        ))
    }

    /// Every request the page makes is looked at; what it may not load fails.
    async fn guard(&self, root_url: String, root: PathBuf) -> Result<(), String> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        *self.page.gate.lock().map_err(|_| "lock")? = Some(tx);
        let page = Arc::downgrade(&self.page);
        tokio::spawn(async move {
            while let Some(v) = rx.recv().await {
                let Some(page) = page.upgrade() else { break };
                let p = &v["params"];
                let url = p["request"]["url"].as_str().unwrap_or("");
                if may_load(url, &root_url, &root) {
                    page.tell(
                        "Fetch.continueRequest",
                        json!({"requestId": p["requestId"]}),
                    );
                } else {
                    page.tell(
                        "Fetch.failRequest",
                        json!({"requestId": p["requestId"], "errorReason": "BlockedByClient"}),
                    );
                }
            }
        });
        self.page
            .call(
                "Fetch.enable",
                json!({"patterns": [{"urlPattern": "*", "requestStage": "Request"}]}),
            )
            .await
            .map(|_| ())
    }

    async fn load(&self, scene: &Scene, url: &str) -> Result<(), String> {
        let clock = CLOCK_JS.replace("__CAPTIONS__", &json!(scene.captions).to_string());
        let page = &self.page;
        page.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width": scene.width, "height": scene.height, "deviceScaleFactor": 1, "mobile": false}),
        )
        .await?;
        // Nothing moves while the page loads.
        page.call("Animation.enable", json!({})).await?;
        page.call("Animation.setPlaybackRate", json!({"playbackRate": 0}))
            .await?;
        page.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": clock}),
        )
        .await?;
        let r = page.call("Page.navigate", json!({"url": url})).await?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(format!("the page did not load: {e}"));
        }
        page.wait_loaded().await;
        page.eval(READY_JS).await.map(|_| ())
    }

    /// The page goes to second `t`.
    async fn show(&self, t: f64) -> Result<(), String> {
        self.page
            .eval(&format!("window.__dcodeFrame({t})"))
            .await
            .map(|_| ())
            .map_err(|e| format!("the page failed at {t:.2} s: {e}"))
    }

    /// The page at second `t`, as JPEG.
    async fn frame(&self, t: f64) -> Result<Vec<u8>, String> {
        self.show(t).await?;
        self.page
            .screenshot(json!({"format": "jpeg", "quality": 95, "optimizeForSpeed": true}))
            .await
    }

    /// Errors the page reported, for the agent to fix.
    fn errors(&self) -> Vec<String> {
        let mut lines = self.page.console_lines();
        lines.dedup();
        lines.truncate(8);
        lines
    }
}

/// The frame times of a video.
fn frame_times(seconds: f64, fps: u32) -> impl Iterator<Item = f64> {
    let n = ((seconds * f64::from(fps)).round() as u64).max(1);
    (0..n).map(move |i| i as f64 / f64::from(fps))
}

/// ffmpeg's arguments for the sound: `audio` (quieter under a voice) and the
/// lines of narration, each at its time. The video is input 0.
fn sound_args(audio: Option<&Path>, lines: &[Line]) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    for file in audio
        .into_iter()
        .chain(lines.iter().map(|l| l.wav.as_path()))
    {
        args.extend(["-i".into(), file.into()]);
    }
    if !lines.is_empty() {
        let mut graph = String::new();
        let mut inputs = String::new();
        let first = usize::from(audio.is_some()) + 1;
        if audio.is_some() {
            graph.push_str("[1:a]volume=0.2[m];");
            inputs.push_str("[m]");
        }
        for (i, l) in lines.iter().enumerate() {
            let ms = (l.at * 1000.0).round() as u64;
            graph.push_str(&format!("[{}:a]adelay={ms}:all=1[v{i}];", first + i));
            inputs.push_str(&format!("[v{i}]"));
        }
        let n = lines.len() + usize::from(audio.is_some());
        graph.push_str(&format!("{inputs}amix=inputs={n}:normalize=0[a]"));
        args.extend(["-filter_complex", &graph, "-map", "0:v", "-map", "[a]"].map(Into::into));
    }
    if !args.is_empty() {
        args.extend(["-c:a", "aac", "-b:a", "192k"].map(Into::into));
    }
    args
}

/// Renders `seconds` of the page into `out` (MP4, with `audio` and the
/// narration). Returns what the page logged.
pub async fn render(
    scene: &Scene,
    seconds: f64,
    fps: u32,
    audio: Option<&Path>,
    lines: &[Line],
    out: &Path,
) -> Result<Vec<String>, String> {
    let ffmpeg = ffmpeg().ok_or("ffmpeg isn't installed — /video setup downloads it")?;
    let studio = Studio::open(scene).await?;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Written aside, so a stopped render never leaves half a video. ffmpeg
    // makes the file, with the usual permissions.
    let part = tempfile::TempPath::try_from_path(out.with_file_name(format!(
        ".render-{}-{}.mp4",
        std::process::id(),
        out.file_stem().unwrap_or_default().to_string_lossy()
    )))
    .map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-loglevel", "error", "-y", "-f", "image2pipe"])
        .args(["-c:v", "mjpeg", "-framerate", &fps.to_string(), "-i", "-"]);
    cmd.args(sound_args(audio, lines));
    cmd.args(["-c:v", "libx264", "-preset", "medium", "-crf", "18"])
        .args([
            "-vf",
            "scale=out_range=tv:out_color_matrix=bt709,format=yuv420p",
        ])
        .args(["-colorspace", "bt709", "-color_primaries", "bt709"])
        .args(["-color_trc", "bt709", "-movflags", "+faststart"])
        .args(["-t", &format!("{seconds:.3}")])
        .arg(&*part)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut encoder = cmd.spawn().map_err(|e| format!("ffmpeg: {e}"))?;
    let mut pipe = encoder.stdin.take().ok_or("no pipe to ffmpeg")?;
    for t in frame_times(seconds, fps) {
        let jpeg = studio.frame(t).await?;
        // ffmpeg stopped: its own message says why.
        if pipe.write_all(&jpeg).await.is_err() {
            break;
        }
    }
    drop(pipe);
    let done = encoder
        .wait_with_output()
        .await
        .map_err(|e| e.to_string())?;
    if !done.status.success() {
        let err = String::from_utf8_lossy(&done.stderr);
        return Err(format!("ffmpeg: {}", err.trim()));
    }
    part.persist(out).map_err(|e| e.to_string())?;
    Ok(studio.errors())
}

/// The page at each of `times`, on one sheet (left to right, top to
/// bottom), saved as JPEG in `out`. Returns what the page logged.
pub async fn stills(scene: &Scene, times: &[f64], out: &Path) -> Result<Vec<String>, String> {
    let studio = Studio::open(scene).await?;
    let mut shots = Vec::new();
    // Every frame in between is stepped through: a page may build on the
    // one before.
    let mut wanted: Vec<f64> = times.to_vec();
    wanted.sort_by(f64::total_cmp);
    let mut at = 0.0;
    for t in wanted {
        while at < t {
            studio.show(at).await?;
            at += 0.1;
        }
        at = t;
        shots.push(studio.frame(t).await?);
    }
    let errors = studio.errors();
    drop(studio);
    let sheet = sheet(&shots)?;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    sheet.save(out).map_err(|e| e.to_string())?;
    Ok(errors)
}

/// Pictures side by side, at most three in a row.
fn sheet(shots: &[Vec<u8>]) -> Result<image::RgbImage, String> {
    let cols = (shots.len() as f64).sqrt().ceil().clamp(1.0, 3.0) as u32;
    let cell = 1600 / cols;
    let mut pics = Vec::new();
    for s in shots {
        let img = image::load_from_memory(s).map_err(|e| e.to_string())?;
        pics.push(img.thumbnail(cell, cell).to_rgb8());
    }
    let (w, h) = pics.first().ok_or("no stills asked for")?.dimensions();
    let rows = (pics.len() as u32).div_ceil(cols);
    const GAP: u32 = 8;
    let mut all = image::RgbImage::from_pixel(
        cols * (w + GAP) - GAP,
        rows * (h + GAP) - GAP,
        image::Rgb([128, 128, 128]),
    );
    for (i, p) in pics.iter().enumerate() {
        let (x, y) = (i as u32 % cols * (w + GAP), i as u32 / cols * (h + GAP));
        image::imageops::replace(&mut all, p, i64::from(x), i64::from(y));
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: f64, seconds: f64, text: &str) -> Line {
        Line {
            at,
            seconds,
            text: text.into(),
            wav: format!("{at}.wav").into(),
        }
    }

    #[test]
    fn captions_follow_the_voice() {
        let long = "word ".repeat(24);
        let c = captions(&[line(1.0, 2.0, "Hello there."), line(4.0, 6.0, &long)]);
        assert_eq!(c[0].text, "Hello there.");
        assert_eq!((c[0].from, c[0].to), (1.0, 3.0));
        assert_eq!(c.len(), 3, "{c:?}");
        assert!(c[1].text.len() <= 80 && c[1].to == c[2].from);
        assert!((c[2].to - 10.0).abs() < 1e-9);
    }

    #[test]
    fn music_goes_under_the_voice() {
        let text = |a: Vec<std::ffi::OsString>| {
            a.iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(text(sound_args(None, &[])), "");
        let music = Some(Path::new("m.mp3"));
        assert_eq!(text(sound_args(music, &[])), "-i m.mp3 -c:a aac -b:a 192k");
        let both = text(sound_args(music, &[line(1.5, 1.0, "a")]));
        assert!(
            both.starts_with("-i m.mp3 -i 1.5.wav -filter_complex"),
            "{both}"
        );
        assert!(both.contains("[2:a]adelay=1500:all=1[v0]"), "{both}");
        assert!(
            both.contains("[m][v0]amix=inputs=2:normalize=0[a]"),
            "{both}"
        );
    }

    #[test]
    fn paths_become_file_urls() {
        assert_eq!(file_url("/home/a b/x.html"), "file:///home/a%20b/x.html");
        assert_eq!(file_url(r"D:\demo\x#1.html"), "file:///D:/demo/x%231.html");
        assert_eq!(
            file_url(r"\\wsl.localhost\Ubuntu\home\x.html"),
            "file://wsl.localhost/Ubuntu/home/x.html"
        );
    }

    #[test]
    fn a_page_loads_only_its_projects_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("my demo");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("logo.png"), "x").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "x").unwrap();
        let base = file_url(&root.to_string_lossy());
        let ok = |u: &str| may_load(u, &base, &root);
        assert!(ok(&format!("{base}/logo.png")));
        assert!(ok(&format!("{base}/logo.png?v=2#top")));
        assert!(ok("data:image/png;base64,AAAA"));
        assert!(!ok(&format!("{base}/../secret.txt")));
        assert!(!ok(&format!("{base}/%2e%2e/secret.txt")));
        assert!(!ok(&format!("{base}-other/logo.png")));
        assert!(!ok("https://example.com/logo.png"));
        assert!(!ok("http://127.0.0.1:8080/"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("link")).unwrap();
            assert!(!ok(&format!("{base}/link")));
        }
    }

    #[test]
    fn a_video_has_every_frame_once() {
        let t: Vec<f64> = frame_times(2.0, 30).collect();
        assert_eq!(t.len(), 60);
        assert_eq!((t[0], t[30]), (0.0, 1.0));
        assert_eq!(frame_times(0.001, 30).count(), 1);
    }

    #[test]
    fn stills_share_one_sheet() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(160, 90)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let s = sheet(&vec![jpeg.into_inner(); 4]).unwrap();
        assert_eq!(s.width(), 2 * 800 + 8);
        assert!(sheet(&[]).is_err());
    }
}
