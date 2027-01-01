//! Reading text aloud with [Piper](https://github.com/rhasspy/piper): the
//! program in `~/.dcode-ai/bin`, its voices in `~/.dcode-ai/voices`
//! (`/talk voice add <name>` downloads both).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn home(sub: &str) -> Option<PathBuf> {
    dcode_ai_common::config::home_dir().map(|h| h.join(".dcode-ai").join(sub))
}

fn bin() -> Option<PathBuf> {
    let name = if cfg!(windows) { "piper.exe" } else { "piper" };
    ["bin", "bin/piper"]
        .iter()
        .filter_map(|d| Some(home(d)?.join(name)))
        .find(|p| p.is_file())
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        })
}

/// A voice's model: a path to it, or its name in `~/.dcode-ai/voices`.
fn model(voice: &str) -> Option<PathBuf> {
    let path = PathBuf::from(voice);
    if path.is_file() {
        return Some(path);
    }
    let file = format!("{}.onnx", voice.trim_end_matches(".onnx"));
    Some(home("voices")?.join(file)).filter(|p| p.is_file())
}

/// Speaks `text` into the WAV file `out`.
pub fn speak(voice: &str, text: &str, out: &Path) -> Result<(), String> {
    use std::io::Write;
    let bin = bin().ok_or("piper isn't installed")?;
    let model = model(voice)
        .ok_or_else(|| format!("no Piper voice {voice} — /talk voice add {voice} downloads it"))?;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut child = Command::new(bin)
        .arg("--model")
        .arg(&model)
        .arg("--output_file")
        .arg(out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("piper: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.replace('\n', " ").as_bytes());
    }
    let done = child.wait_with_output().map_err(|e| e.to_string())?;
    if !done.status.success() {
        let err = String::from_utf8_lossy(&done.stderr);
        return Err(format!("piper: {}", err.lines().last().unwrap_or("failed")));
    }
    if out.is_file() {
        Ok(())
    } else {
        Err("piper made no audio".into())
    }
}
