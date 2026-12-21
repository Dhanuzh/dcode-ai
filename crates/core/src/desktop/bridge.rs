//! WSL: the desktop the user sees is Windows', which a Linux process can't
//! capture or drive. So calls go to the Windows build of dcode-ai, run as
//! `dcode-ai.exe desktop serve` (JSON lines on stdio, see
//! [`super::serve_stdio`]). Same app; when no Windows copy is around, the
//! release zip of this version is downloaded from GitHub, checked against
//! its `.sha256` and unpacked under `~/.dcode-ai/windows/<version>/`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

use super::{PROTOCOL, Reply};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "Dhanuzh/dcode-ai";
const ASSET: &str = "dcode-ai-x86_64-pc-windows-msvc.zip";

fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.to_lowercase().contains("microsoft"))
            .unwrap_or(false)
}

/// Whether calls go to Windows (in WSL, unless `DCODE_AI_DESKTOP=local`
/// asks for the Linux (WSLg) desktop instead).
pub fn wanted() -> bool {
    cfg!(target_os = "linux")
        && is_wsl()
        && std::env::var("DCODE_AI_DESKTOP").as_deref() != Ok("local")
}

struct Conn {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    next: u64,
    exe: PathBuf,
    backend: String,
}

fn conn() -> &'static tokio::sync::Mutex<Option<Conn>> {
    static C: std::sync::OnceLock<tokio::sync::Mutex<Option<Conn>>> = std::sync::OnceLock::new();
    C.get_or_init(|| tokio::sync::Mutex::new(None))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where a downloaded Windows copy lives.
fn managed_exe() -> Option<PathBuf> {
    Some(
        home()?
            .join(".dcode-ai")
            .join("windows")
            .join(VERSION)
            .join("dcode-ai.exe"),
    )
}

/// `dcode-ai.exe` on PATH (WSL adds the Windows PATH by default).
fn on_path() -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join("dcode-ai.exe"))
            .find(|f| f.is_file())
    })
}

/// A Windows path (`C:\…`) as WSL sees it.
fn wsl_path(p: &str) -> PathBuf {
    let b = p.as_bytes();
    if b.len() > 2 && b[1] == b':' {
        let drive = (b[0] as char).to_ascii_lowercase();
        let rest = p[2..].replace('\\', "/");
        return PathBuf::from(format!("/mnt/{drive}{rest}"));
    }
    PathBuf::from(p)
}

fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("DCODE_AI_WINDOWS_EXE")
        && !p.is_empty()
    {
        out.push(wsl_path(&p));
    }
    out.extend(managed_exe().filter(|p| p.is_file()));
    out.extend(on_path());
    out
}

async fn spawn(exe: &Path) -> Result<Conn, String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["desktop", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // A Windows process started in a Linux folder gets a \\wsl$ working
    // directory, which cmd-based helpers dislike.
    if Path::new("/mnt/c").is_dir() {
        cmd.current_dir("/mnt/c");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", exe.display()))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let mut out = BufReader::new(child.stdout.take().ok_or("no stdout")?);
    let mut line = String::new();
    match tokio::time::timeout(Duration::from_secs(15), out.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 => {}
        _ => {
            let _ = child.start_kill();
            return Err(format!(
                "{} didn't answer (is it a dcode-ai build with `desktop serve`?)",
                exe.display()
            ));
        }
    }
    let hello: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
    if hello["hello"] != "dcode-ai-desktop"
        || hello["protocol"].as_u64() != Some(u64::from(PROTOCOL))
    {
        let _ = child.start_kill();
        return Err(format!(
            "{} speaks another desktop protocol (version {})",
            exe.display(),
            hello["version"].as_str().unwrap_or("?")
        ));
    }
    Ok(Conn {
        child,
        stdin,
        out,
        next: 1,
        exe: exe.to_path_buf(),
        backend: hello["backend"].as_str().unwrap_or("").to_string(),
    })
}

/// The Windows `dcode-ai.exe` to run (the Dive panel uses it too):
/// the first one found, else this version downloaded.
pub async fn windows_exe() -> Result<PathBuf, String> {
    if let Some(p) = candidates().into_iter().next() {
        return Ok(p);
    }
    ensure_windows_exe(&|_| {}).await
}

async fn connect() -> Result<Conn, String> {
    let mut why = Vec::new();
    for exe in candidates() {
        match spawn(&exe).await {
            Ok(c) => return Ok(c),
            Err(e) => why.push(e),
        }
    }
    match ensure_windows_exe(&|_| {}).await {
        Ok(exe) => spawn(&exe).await,
        Err(e) => {
            why.push(e);
            Err(format!(
                "dcode-ai runs in WSL, so the Windows desktop is reached through the Windows build of dcode-ai, and none could be started:\n- {}\nBuild it on Windows (`cargo build --release`) and set DCODE_AI_WINDOWS_EXE to its path, or run `dcode-ai desktop setup` once you're online.",
                why.join("\n- ")
            ))
        }
    }
}

/// Send one call to the Windows side (starting it when needed).
pub async fn call(input: &Value, turn: u64) -> Reply {
    let mut g = conn().lock().await;
    for attempt in 0..2 {
        if g.as_mut()
            .is_none_or(|c| c.child.try_wait().ok().flatten().is_some())
        {
            match connect().await {
                Ok(c) => *g = Some(c),
                Err(e) => return Reply::err(e),
            }
        }
        let Some(c) = g.as_mut() else {
            continue;
        };
        let id = c.next;
        c.next += 1;
        let line = format!("{}\n", json!({"id": id, "turn": turn, "input": input}));
        let sent = async {
            c.stdin.write_all(line.as_bytes()).await?;
            c.stdin.flush().await?;
            let mut buf = String::new();
            loop {
                buf.clear();
                if c.out.read_line(&mut buf).await? == 0 {
                    return Err(std::io::Error::other("the Windows side closed"));
                }
                let v: Value = serde_json::from_str(buf.trim()).unwrap_or(Value::Null);
                if v["id"].as_u64() == Some(id) {
                    return Ok(v);
                }
            }
        };
        match tokio::time::timeout(Duration::from_secs(90), sent).await {
            Ok(Ok(v)) => {
                return serde_json::from_value(v)
                    .unwrap_or_else(|e| Reply::err(format!("unreadable reply from Windows: {e}")));
            }
            Ok(Err(e)) if attempt == 0 => {
                tracing::debug!("desktop bridge: {e}; restarting it");
                *g = None;
            }
            Ok(Err(e)) => return Reply::err(format!("desktop bridge: {e}")),
            Err(_) => {
                *g = None;
                return Reply::err("the Windows side took over 90 s to answer; it was restarted");
            }
        }
    }
    Reply::err("desktop bridge: couldn't reach the Windows side")
}

/// For `dcode-ai desktop status` in WSL.
pub async fn describe() -> String {
    let mut g = conn().lock().await;
    if g.is_none() {
        match connect().await {
            Ok(c) => *g = Some(c),
            Err(e) => return e,
        }
    }
    match g.as_ref() {
        Some(c) => format!(
            "WSL: using the Windows build at {} (desktop: {})",
            c.exe.display(),
            c.backend
        ),
        None => "WSL: not connected".into(),
    }
}

/// Download this version's Windows build, unless it's already here.
pub async fn ensure_windows_exe(
    progress: &(dyn Fn(&str) + Send + Sync),
) -> Result<PathBuf, String> {
    let exe = managed_exe().ok_or("no home folder")?;
    if exe.is_file() {
        return Ok(exe);
    }
    let base = format!("https://github.com/{REPO}/releases/download/v{VERSION}");
    let client = crate::http::builder()
        .user_agent(concat!("dcode-ai/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let get = |url: String| {
        let client = client.clone();
        async move {
            let r = client
                .get(&url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("download of {url} failed: {e}"))?;
            r.bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| format!("download of {url} failed: {e}"))
        }
    };
    progress(&format!(
        "Downloading the Windows build of dcode-ai {VERSION}…"
    ));
    let zip = get(format!("{base}/{ASSET}")).await?;
    let sums = String::from_utf8_lossy(&get(format!("{base}/{ASSET}.sha256")).await?).into_owned();
    let want = sums
        .trim_start_matches('\u{feff}')
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    use sha2::Digest;
    let got: String = sha2::Sha256::digest(&zip)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if want.len() != 64 || got != want {
        return Err(format!(
            "checksum mismatch for {ASSET} (expected {want}, got {got}); not using it"
        ));
    }
    let bytes = unzip_exe(&zip)?;
    let dir = exe.parent().ok_or("bad path")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("dcode-ai.exe.part");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, &exe).map_err(|e| e.to_string())?;
    progress(&format!("Saved it to {}", exe.display()));
    Ok(exe)
}

fn unzip_exe(zip: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| format!("bad zip: {e}"))?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map(|n| n.to_string()).unwrap_or_default();
        if name.rsplit(['/', '\\']).next() == Some("dcode-ai.exe") {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut out).map_err(|e| e.to_string())?;
            return Ok(out);
        }
    }
    Err(format!("{ASSET} has no dcode-ai.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_map_to_mnt() {
        assert_eq!(
            wsl_path(r"C:\Users\me\dcode-ai.exe"),
            PathBuf::from("/mnt/c/Users/me/dcode-ai.exe")
        );
        assert_eq!(wsl_path("/opt/x.exe"), PathBuf::from("/opt/x.exe"));
    }

    #[test]
    fn finds_the_exe_in_a_zip() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            w.start_file::<_, ()>(
                "dcode-ai-x86_64-pc-windows-msvc/dcode-ai.exe",
                zip::write::FileOptions::default(),
            )
            .unwrap();
            std::io::Write::write_all(&mut w, b"MZ").unwrap();
            w.finish().unwrap();
        }
        assert_eq!(unzip_exe(buf.get_ref()).unwrap(), b"MZ");
    }
}
