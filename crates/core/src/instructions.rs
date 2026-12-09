//! Instruction files for the system prompt, found the way Claude Code finds
//! its memory: `~/.claude/CLAUDE.md`, then every folder from the repository
//! root down to the workspace (`AGENTS.md`, `CLAUDE.md`, `CLAUDE.local.md`,
//! `.claude/CLAUDE.md`), then `/add-dir` folders. `@path` lines in them pull
//! other files in. Subfolders below the workspace load lazily
//! (`nested_instructions`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Names read in each folder, in order.
const NAMES: [&str; 4] = [
    "AGENTS.md",
    "CLAUDE.md",
    ".claude/CLAUDE.md",
    "CLAUDE.local.md",
];
/// How deep `@path` imports may nest (Claude Code's limit).
const MAX_IMPORT_DEPTH: usize = 5;
/// Most text taken from all files together.
const MAX_TOTAL_BYTES: usize = 256 * 1024;
/// Largest single imported file read.
const MAX_FILE_BYTES: u64 = 128 * 1024;

/// One loaded file: where it came from (for `source=`) and its text with
/// imports expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionFile {
    pub source: String,
    pub text: String,
}

/// Every instruction file for `workspace`, general first.
pub fn discover(
    workspace: &Path,
    home: Option<&Path>,
    extra_dirs: &[PathBuf],
) -> Vec<InstructionFile> {
    let mut loader = Loader::default();
    if let Some(home) = home {
        loader.load(
            &home.join(".claude/CLAUDE.md"),
            "~/.claude/CLAUDE.md".into(),
        );
    }
    let root = repo_root(workspace, home);
    for dir in dirs_between(&root, workspace) {
        for name in NAMES {
            let path = dir.join(name);
            let label = label_for(&path, workspace);
            loader.load(&path, label);
        }
    }
    for dir in extra_dirs {
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let path = dir.join(name);
            loader.load(&path, path.display().to_string().replace('\\', "/"));
        }
    }
    loader.out
}

/// The system prompt section, or `None` when there is nothing.
pub fn section(workspace: &Path, home: Option<&Path>, extra_dirs: &[PathBuf]) -> Option<String> {
    let files = discover(workspace, home, extra_dirs);
    if files.is_empty() {
        return None;
    }
    let mut out = String::from(
        "Project memory (AGENTS.md / CLAUDE.md — follow these; later files are more specific):",
    );
    for f in files {
        out.push_str(&format!(
            "\n<instructions source=\"{}\">\n{}\n</instructions>",
            f.source,
            f.text.trim()
        ));
    }
    Some(out)
}

#[derive(Default)]
struct Loader {
    out: Vec<InstructionFile>,
    /// Canonical paths already read (a file imported twice is read once).
    seen: HashSet<PathBuf>,
    /// Texts already taken (a `CLAUDE.md` that is a copy of `AGENTS.md`).
    texts: HashSet<String>,
    bytes: usize,
}

impl Loader {
    fn load(&mut self, path: &Path, source: String) {
        let Some(text) = self.read(path, 0) else {
            return;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() || !self.texts.insert(trimmed.to_string()) {
            return;
        }
        self.out.push(InstructionFile {
            source,
            text: trimmed.to_string(),
        });
    }

    /// `path`'s text with its `@imports` expanded, or `None` when it is
    /// missing, already read, or over the budget.
    fn read(&mut self, path: &Path, depth: usize) -> Option<String> {
        let canon = std::fs::canonicalize(path).ok()?;
        if !canon.is_file() || !self.seen.insert(canon.clone()) {
            return None;
        }
        if std::fs::metadata(&canon).ok()?.len() > MAX_FILE_BYTES {
            return None;
        }
        let raw = std::fs::read_to_string(&canon).ok()?;
        if self.bytes + raw.len() > MAX_TOTAL_BYTES {
            return None;
        }
        self.bytes += raw.len();
        let base = canon.parent().map(Path::to_path_buf).unwrap_or_default();
        Some(self.expand(&raw, &base, depth))
    }

    fn expand(&mut self, text: &str, base: &Path, depth: usize) -> String {
        let mut out = String::with_capacity(text.len());
        let mut in_fence = false;
        for line in text.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
            }
            if !in_fence && depth < MAX_IMPORT_DEPTH {
                let mut replaced = String::new();
                let mut any = false;
                for path in imports_in(line) {
                    let target = resolve(&path, base);
                    if let Some(body) = target.and_then(|t| self.read(&t, depth + 1)) {
                        any = true;
                        replaced.push_str(&format!(
                            "<imported path=\"{path}\">\n{}\n</imported>\n",
                            body.trim()
                        ));
                    }
                }
                if any {
                    out.push_str(line);
                    out.push('\n');
                    out.push_str(&replaced);
                    continue;
                }
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

/// `@path` references in a line, outside inline code.
/// A reference starts at a word boundary with `@` followed by `./`, `../`,
/// `~/`, `/` or a name with a `/` or `.` in it (so `@user` mentions and
/// email addresses don't count).
fn imports_in(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut in_code = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'`' {
            in_code = !in_code;
        } else if c == b'@'
            && !in_code
            && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(')
        {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len()
                && !bytes[end].is_ascii_whitespace()
                && !matches!(bytes[end], b')' | b',' | b';' | b'`' | b'"' | b'\'')
            {
                end += 1;
            }
            let mut path = &line[start..end];
            path = path.trim_end_matches(['.', ':']);
            let looks_like_path = path.starts_with("./")
                || path.starts_with("../")
                || path.starts_with("~/")
                || path.starts_with('/')
                || ((path.contains('/') || path.contains('.'))
                    && path
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.'));
            if !path.is_empty() && looks_like_path && !path.contains('@') {
                out.push(path.to_string());
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

fn resolve(path: &str, base: &Path) -> Option<PathBuf> {
    if let Some(rest) = path.strip_prefix("~/") {
        return dcode_ai_common::config::home_dir().map(|h| h.join(rest));
    }
    let p = Path::new(path);
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    })
}

/// The repository root above `workspace` (the nearest folder with `.git`),
/// never above `home`; the workspace itself when not in a repository.
fn repo_root(workspace: &Path, home: Option<&Path>) -> PathBuf {
    let mut dir = Some(workspace);
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return d.to_path_buf();
        }
        if home.is_some_and(|h| h == d) {
            break;
        }
        dir = d.parent();
    }
    workspace.to_path_buf()
}

/// `root`, its subfolders on the way, and `workspace`, outermost first.
fn dirs_between(root: &Path, workspace: &Path) -> Vec<PathBuf> {
    let Ok(rel) = workspace.strip_prefix(root) else {
        return vec![workspace.to_path_buf()];
    };
    let mut dirs = vec![root.to_path_buf()];
    let mut acc = root.to_path_buf();
    for c in rel.components() {
        acc.push(c);
        dirs.push(acc.clone());
    }
    dirs
}

/// `AGENTS.md` for workspace files, `../CLAUDE.md` for ones above it.
fn label_for(path: &Path, workspace: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(workspace) {
        return rel.display().to_string().replace('\\', "/");
    }
    let mut up = PathBuf::new();
    let mut dir = workspace;
    while let Some(parent) = dir.parent() {
        up.push("..");
        if let Ok(rel) = path.strip_prefix(parent) {
            return up.join(rel).display().to_string().replace('\\', "/");
        }
        dir = parent;
    }
    path.display().to_string().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sources(files: &[InstructionFile]) -> Vec<&str> {
        files.iter().map(|f| f.source.as_str()).collect()
    }

    #[test]
    fn root_claude_md_and_friends_load_general_first() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("repo");
        let ws = repo.join("app");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(ws.join(".claude")).unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "global").unwrap();
        fs::write(repo.join("CLAUDE.md"), "repo rule").unwrap();
        fs::write(ws.join("AGENTS.md"), "agents rule").unwrap();
        fs::write(ws.join("CLAUDE.md"), "claude rule").unwrap();
        fs::write(ws.join(".claude/CLAUDE.md"), "dot claude").unwrap();
        fs::write(ws.join("CLAUDE.local.md"), "mine").unwrap();
        let files = discover(&ws, Some(&home), &[]);
        assert_eq!(
            sources(&files),
            [
                "~/.claude/CLAUDE.md",
                "../CLAUDE.md",
                "AGENTS.md",
                "CLAUDE.md",
                ".claude/CLAUDE.md",
                "CLAUDE.local.md"
            ]
        );
    }

    #[test]
    fn no_repo_means_only_the_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("a/b");
        fs::create_dir_all(&ws).unwrap();
        fs::write(tmp.path().join("a/CLAUDE.md"), "outside").unwrap();
        fs::write(ws.join("CLAUDE.md"), "inside").unwrap();
        let files = discover(&ws, None, &[]);
        assert_eq!(sources(&files), ["CLAUDE.md"]);
    }

    #[test]
    fn a_copy_or_symlink_is_not_repeated() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("AGENTS.md"), "same rules\n").unwrap();
        fs::write(tmp.path().join("CLAUDE.md"), "same rules").unwrap();
        assert_eq!(discover(tmp.path(), None, &[]).len(), 1);
    }

    #[test]
    fn imports_expand_relative_nested_and_once() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        fs::create_dir_all(ws.join("docs")).unwrap();
        fs::write(
            ws.join("CLAUDE.md"),
            "Rules. See @docs/style.md and @./docs/style.md.\nMail me@example.com, ping @alice.\n```\n@docs/ignored.md\n```\nCode `@docs/inline.md` stays.",
        )
        .unwrap();
        fs::write(ws.join("docs/style.md"), "style: tabs\n@deeper.md").unwrap();
        fs::write(ws.join("docs/deeper.md"), "deep rule").unwrap();
        fs::write(ws.join("docs/ignored.md"), "IGNORED").unwrap();
        fs::write(ws.join("docs/inline.md"), "INLINE").unwrap();
        let files = discover(ws, None, &[]);
        let t = &files[0].text;
        assert!(
            t.contains("<imported path=\"docs/style.md\">\nstyle: tabs"),
            "{t}"
        );
        assert!(
            t.contains("deep rule"),
            "relative to the importing file: {t}"
        );
        assert_eq!(t.matches("style: tabs").count(), 1, "read once: {t}");
        assert!(!t.contains("IGNORED"), "{t}");
        assert!(!t.contains("INLINE"), "{t}");
    }

    #[test]
    fn import_cycles_and_depth_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        fs::write(ws.join("CLAUDE.md"), "top @a.md").unwrap();
        fs::write(ws.join("a.md"), "A @b.md").unwrap();
        fs::write(ws.join("b.md"), "B @a.md @CLAUDE.md").unwrap();
        let t = &discover(ws, None, &[])[0].text;
        assert_eq!(t.matches("A @b.md").count(), 1, "{t}");

        for i in 0..8 {
            fs::write(
                ws.join(format!("d{i}.md")),
                format!("level{i} @d{}.md", i + 1),
            )
            .unwrap();
        }
        fs::write(ws.join("AGENTS.md"), "chain @d0.md").unwrap();
        let files = discover(ws, None, &[]);
        let chain = files.iter().find(|f| f.source == "AGENTS.md").unwrap();
        assert!(chain.text.contains("level4"), "{}", chain.text);
        assert!(!chain.text.contains("level5"), "depth 5: {}", chain.text);
    }

    #[test]
    fn added_dirs_contribute() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let other = tmp.path().join("lib");
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("CLAUDE.md"), "lib rule").unwrap();
        let s = section(&ws, None, &[other]).unwrap();
        assert!(s.contains("lib rule"), "{s}");
        assert!(s.contains("lib/CLAUDE.md\">"), "{s}");
    }

    #[test]
    fn mentions_and_emails_are_not_imports() {
        assert!(imports_in("ping @alice and bob@x.com").is_empty());
        assert_eq!(imports_in("see @README.md."), ["README.md"]);
        assert_eq!(imports_in("(@~/notes.md)"), ["~/notes.md"]);
    }
}
