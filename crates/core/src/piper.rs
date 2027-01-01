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

/// Names of the installed voices.
fn installed() -> Vec<String> {
    let mut v: Vec<String> = home("voices")
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".onnx")?.to_string()))
        .collect();
    v.sort();
    v
}

/// The voice to read with: `wanted`, else the one chosen with `/talk voice`,
/// else an English one, else any.
pub fn pick_voice(wanted: Option<&str>) -> Result<String, String> {
    let voices = installed();
    if bin().is_none() || voices.is_empty() {
        return Err(
            "there is no voice yet: the user types /talk voice add en_US-lessac-medium (about 90 MB), or leave `narration` out".into(),
        );
    }
    let chosen = home("talk-voice").and_then(|f| std::fs::read_to_string(f).ok());
    choose(wanted, chosen.as_deref(), &voices)
}

fn choose(wanted: Option<&str>, chosen: Option<&str>, voices: &[String]) -> Result<String, String> {
    let have = |name: &str| voices.iter().find(|v| *v == name).cloned();
    if let Some(w) = wanted.map(str::trim).filter(|w| !w.is_empty()) {
        return have(w).ok_or_else(|| {
            format!(
                "no voice {w} here. Installed: {}. The user adds one with /talk voice add {w}",
                voices.join(", ")
            )
        });
    }
    chosen
        .and_then(|c| have(c.trim().strip_prefix("piper:")?))
        .or_else(|| voices.iter().find(|v| v.starts_with("en_")).cloned())
        .or_else(|| voices.first().cloned())
        .ok_or_else(|| "no Piper voice installed".into())
}

/// How long a WAV file plays.
pub fn wav_seconds(path: &Path) -> Result<f64, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    wav_length(&bytes).ok_or_else(|| format!("{} is not a WAV file", path.display()))
}

fn wav_length(bytes: &[u8]) -> Option<f64> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut rate) = (12, 0u32);
    loop {
        let size = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let body = at + 8;
        match bytes.get(at..at + 4)? {
            b"fmt " => rate = u32::from_le_bytes(bytes.get(body + 8..body + 12)?.try_into().ok()?),
            // The size written while streaming can be wrong: what is there.
            b"data" if rate > 0 => {
                return Some(size.min(bytes.len() - body) as f64 / f64::from(rate));
            }
            _ => {}
        }
        at = body.checked_add(size)?.checked_add(size % 2)?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_says_how_long_it_is() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        w.extend(22050u32.to_le_bytes());
        w.extend(44100u32.to_le_bytes());
        w.extend([2, 0, 16, 0]);
        w.extend(b"data");
        w.extend(66150u32.to_le_bytes());
        w.resize(w.len() + 66150, 0);
        assert_eq!(wav_length(&w), Some(1.5));
        assert_eq!(wav_length(b"RIFF"), None);
        assert_eq!(wav_length(&w[..30]), None);
    }

    #[test]
    fn the_users_voice_comes_first() {
        let voices = ["de_DE-thorsten-medium", "en_US-amy-medium"].map(String::from);
        let pick = |w, c| choose(w, c, &voices);
        assert_eq!(pick(None, None).unwrap(), "en_US-amy-medium");
        assert_eq!(
            pick(None, Some("piper:de_DE-thorsten-medium\n")).unwrap(),
            "de_DE-thorsten-medium"
        );
        assert_eq!(pick(None, Some("system")).unwrap(), "en_US-amy-medium");
        assert!(
            pick(Some("fr_FR-x"), None)
                .unwrap_err()
                .contains("Installed")
        );
    }
}
