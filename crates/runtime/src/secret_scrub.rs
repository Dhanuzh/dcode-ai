//! Secrets left in saved sessions: older versions (or a token pasted into a
//! prompt) may have written them to `<id>.json`, `<id>.events.jsonl` or the
//! compaction archives. `dcode-ai sessions --scrub-secrets` rewrites those
//! files with every string value redacted (the same patterns as live
//! output); `/doctor` reports how many files still hold one.

use std::path::Path;

/// What a scan or scrub found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScrubReport {
    pub files: usize,
    /// Files that held at least one secret.
    pub dirty: usize,
}

/// Scan (`write = false`) or scrub (`write = true`) the session files in
/// `dir`. Files of open sessions are skipped when scrubbing.
pub fn scrub_dir(dir: &Path, write: bool) -> ScrubReport {
    let mut report = ScrubReport::default();
    let mut files = Vec::new();
    collect(dir, 0, &mut files);
    for path in files {
        report.files += 1;
        if write
            && let Some(id) = session_id_of(&path)
            && crate::log_tidy::session_is_open(&id)
        {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(clean) = scrub_text(&raw, path.extension().is_some_and(|e| e == "jsonl")) else {
            continue;
        };
        report.dirty += 1;
        if write {
            let _ = dcode_ai_common::config::write_atomically(&path, clean.as_bytes());
        }
    }
    report
}

/// `<id>.json`, `<id>.events*.jsonl`, `<id>.checkpoints/epoch-N.json`.
fn collect(dir: &Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if depth == 0 && name.ends_with(".checkpoints") {
                collect(&p, depth + 1, out);
            }
        } else if name.ends_with(".json") || name.ends_with(".jsonl") {
            out.push(p);
        }
    }
}

fn session_id_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let id = name.split('.').next()?;
    // A checkpoint file: the folder names the session.
    if id.starts_with("epoch-") {
        let folder = path.parent()?.file_name()?.to_str()?;
        return folder.strip_suffix(".checkpoints").map(str::to_string);
    }
    Some(id.to_string())
}

/// `raw` with every JSON string redacted, or `None` when nothing changed.
pub fn scrub_text(raw: &str, lines: bool) -> Option<String> {
    let mut changed = false;
    let mut fix = |text: &str| -> Option<String> {
        let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
        if redact_value(&mut v) {
            changed = true;
            serde_json::to_string(&v).ok()
        } else {
            None
        }
    };
    let out = if lines {
        let mut out = String::with_capacity(raw.len());
        for line in raw.lines() {
            match (!line.trim().is_empty()).then(|| fix(line)).flatten() {
                Some(clean) => out.push_str(&clean),
                None => out.push_str(line),
            }
            out.push('\n');
        }
        out
    } else {
        fix(raw)?
    };
    changed.then_some(out)
}

fn redact_value(v: &mut serde_json::Value) -> bool {
    match v {
        serde_json::Value::String(s) => {
            let r = dcode_ai_common::redact::redact_secrets(s);
            if r != *s {
                *s = r;
                true
            } else {
                false
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().fold(false, |c, x| redact_value(x) | c),
        serde_json::Value::Object(o) => o.values_mut().fold(false, |c, x| redact_value(x) | c),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

    #[test]
    fn scan_then_scrub_session_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(
            dir.join("s1.json"),
            serde_json::json!({"messages": [{"role": "user", "content": format!("use {TOKEN}")}]})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("s1.events.jsonl"),
            format!("{}\n{{\"x\":\"clean\"}}\n", serde_json::json!({"t": TOKEN})),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("s1.checkpoints")).unwrap();
        std::fs::write(
            dir.join("s1.checkpoints/epoch-0.json"),
            serde_json::json!({"messages": [TOKEN], "kept": 0}).to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("s2.json"), r#"{"messages":[]}"#).unwrap();

        let scan = scrub_dir(dir, false);
        assert_eq!(scan, ScrubReport { files: 4, dirty: 3 });
        assert!(
            std::fs::read_to_string(dir.join("s1.json"))
                .unwrap()
                .contains(TOKEN)
        );

        scrub_dir(dir, true);
        for f in ["s1.json", "s1.events.jsonl", "s1.checkpoints/epoch-0.json"] {
            let t = std::fs::read_to_string(dir.join(f)).unwrap();
            assert!(!t.contains(TOKEN), "{f}: {t}");
        }
        let lines = std::fs::read_to_string(dir.join("s1.events.jsonl")).unwrap();
        assert!(lines.ends_with("{\"x\":\"clean\"}\n"), "{lines}");
        assert_eq!(scrub_dir(dir, false).dirty, 0);
    }
}
