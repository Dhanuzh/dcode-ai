//! A syntax check after the agent edits a file: Rust (`syn`), JSON, TOML and
//! YAML, all parsed in Rust. Only a file that parsed before the edit is
//! checked after it, so files that were already broken (or JSON with
//! comments) don't nag. The result note tells the model where it broke the
//! file, before a build would.

use std::path::{Path, PathBuf};

/// Largest file checked.
const MAX_BYTES: u64 = 3 * 1024 * 1024;

/// Tools that change a file named by `path`.
pub fn is_file_edit(tool: &str) -> bool {
    matches!(
        tool,
        "write_file" | "edit_file" | "apply_patch" | "replace_match" | "notebook_edit"
    )
}

/// The file a file-editing call changes, absolute.
pub fn target(tool: &str, input: &serde_json::Value, root: &Path) -> Option<PathBuf> {
    if !is_file_edit(tool) {
        return None;
    }
    let p = input.get("path")?.as_str()?;
    let p = Path::new(p);
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    })
}

/// `Some(Ok)` parses, `Some(Err(why))` doesn't, `None` not a checked kind
/// (or missing / too big).
pub fn check_file(path: &Path) -> Option<Result<(), String>> {
    let kind = Kind::of(path)?;
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some(kind.check(&text))
}

#[derive(Clone, Copy)]
enum Kind {
    Rust,
    Json,
    Toml,
    Yaml,
}

impl Kind {
    fn of(path: &Path) -> Option<Kind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "rs" => Kind::Rust,
            "json" => Kind::Json,
            "toml" => Kind::Toml,
            "yaml" | "yml" => Kind::Yaml,
            _ => return None,
        })
    }

    fn check(self, text: &str) -> Result<(), String> {
        match self {
            Kind::Rust => syn::parse_file(text).map(|_| ()).map_err(|e| {
                let at = e.span().start();
                format!("line {}:{}: {e}", at.line, at.column + 1)
            }),
            Kind::Json => serde_json::from_str::<serde::de::IgnoredAny>(text)
                .map(|_| ())
                .map_err(|e| format!("line {}:{}: {e}", e.line(), e.column())),
            Kind::Toml => toml::from_str::<toml::Table>(text)
                .map(|_| ())
                .map_err(|e| {
                    e.to_string().lines().next().unwrap_or("").to_string() + &toml_at(&e, text)
                }),
            Kind::Yaml => {
                use serde::Deserialize;
                for doc in serde_yaml::Deserializer::from_str(text) {
                    serde::de::IgnoredAny::deserialize(doc).map_err(|e| e.to_string())?;
                }
                Ok(())
            }
        }
    }
}

fn toml_at(e: &toml::de::Error, text: &str) -> String {
    match e.span() {
        Some(span) => {
            let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
            format!(" (line {line})")
        }
        None => String::new(),
    }
}

/// The note added to a tool result when the edit broke the file.
pub fn note(path: &Path, root: &Path, why: &str) -> String {
    let shown = path.strip_prefix(root).unwrap_or(path).display();
    format!("⚠ syntax check: {shown} no longer parses — {why}. It parsed before this edit; fix it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, text: &str) -> Option<Result<(), String>> {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(name);
        std::fs::write(&p, text).unwrap();
        check_file(&p)
    }

    #[test]
    fn rust_json_toml_yaml_are_checked() {
        assert_eq!(check("a.rs", "fn main() { let x = 1; }"), Some(Ok(())));
        let e = check("a.rs", "fn main() {\n    let x = ;\n}")
            .unwrap()
            .unwrap_err();
        assert!(e.starts_with("line 2:"), "{e}");
        assert_eq!(check("a.json", r#"{"a": [1, 2]}"#), Some(Ok(())));
        let e = check("a.json", "{\n \"a\": [1, 2,]\n}")
            .unwrap()
            .unwrap_err();
        assert!(e.starts_with("line 2:"), "{e}");
        assert_eq!(check("Cargo.toml", "[package]\nname = \"x\""), Some(Ok(())));
        let e = check("Cargo.toml", "[package]\nname = \"x")
            .unwrap()
            .unwrap_err();
        assert!(e.contains("line 2"), "{e}");
        assert_eq!(check("ci.yml", "a: 1\n---\nb: [1, 2]\n"), Some(Ok(())));
        assert!(check("ci.yaml", "a: [1, 2\nb: 3\n").unwrap().is_err());
    }

    #[test]
    fn other_files_are_not_checked() {
        assert_eq!(check("a.py", "def ("), None);
        assert_eq!(check("README", "x"), None);
        assert_eq!(check_file(Path::new("/no/such/file.rs")), None);
    }

    #[test]
    fn targets_come_from_the_path_argument() {
        let root = Path::new("/ws");
        let input = serde_json::json!({"path": "src/a.rs", "content": "x"});
        assert_eq!(
            target("write_file", &input, root),
            Some(PathBuf::from("/ws/src/a.rs"))
        );
        assert_eq!(target("read_file", &input, root), None);
    }
}
