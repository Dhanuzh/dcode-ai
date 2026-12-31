//! `/sidekick`: helpers that stay for the whole session. Each is one
//! read-only sub-agent on the cheap model whose conversation goes on, so it
//! knows the project after its first look. After a turn that changed files
//! it looks at the change and speaks only when it found something. What it
//! says is shown, and the agent gets it with the user's next message.

use std::path::{Path, PathBuf};

/// At most this many at once.
pub const MAX: usize = 2;
/// What a sidekick answers when it has nothing to say.
const NOTHING: &str = "NOTHING";

#[derive(Debug, Clone, PartialEq)]
pub struct Sidekick {
    pub name: String,
    pub brief: String,
    /// Its sub-agent, once it has looked for the first time.
    pub agent: Option<String>,
    /// It is looking now.
    pub busy: bool,
    /// Files changed while it was busy.
    pub waiting: Vec<PathBuf>,
    pub looks: u32,
    pub findings: u32,
}

impl Sidekick {
    /// `reviewer`, `tests`, or the user's own words.
    pub fn new(words: &str) -> Self {
        let words = words.trim();
        let (name, brief) = match words.to_lowercase().as_str() {
            "reviewer" | "review" => (
                "reviewer".to_string(),
                "Look for bugs the change adds: wrong logic, missed cases, broken callers, \
unsafe input handling. Not style."
                    .to_string(),
            ),
            "tests" | "test" | "tester" => (
                "tests".to_string(),
                "Look for behaviour the change adds or alters that no test covers, and for tests \
that no longer check what they say."
                    .to_string(),
            ),
            _ => {
                let name: Vec<&str> = words.split_whitespace().take(3).collect();
                (name.join(" ").chars().take(30).collect(), words.to_string())
            }
        };
        Self {
            name,
            brief,
            agent: None,
            busy: false,
            waiting: Vec::new(),
            looks: 0,
            findings: 0,
        }
    }

    /// Its next message: the files of the turn that just ended.
    pub fn task(&self, files: &[PathBuf], root: &Path) -> String {
        let mut list: Vec<String> = files
            .iter()
            .take(30)
            .map(|f| format!("- {}", f.strip_prefix(root).unwrap_or(f).display()))
            .collect();
        if files.len() > 30 {
            list.push(format!("- and {} more", files.len() - 30));
        }
        let start = if self.agent.is_none() {
            format!(
                "You stay with this session and look over the main agent's shoulder. Your job: {}\n\
You only read; you change nothing. After each of its turns you get the files it changed. Read \
what changed (git_diff, then the code around it), and use what you learned before instead of \
reading it again.\n\n",
                self.brief
            )
        } else {
            String::new()
        };
        format!(
            "Sidekick: {}\n\n{start}The main agent's turn ended. It changed:\n{}\n\n\
Answer with `{NOTHING}` alone if you found nothing worth interrupting for; that is the usual \
answer. Otherwise at most three points, the worst first, each one or two sentences with \
`file:line`, and only what you checked in the code. Don't repeat a point you made before unless \
it got worse.",
            self.name,
            list.join("\n")
        )
    }

    /// A turn changed these: look at them when free.
    pub fn look_at(&mut self, files: &[PathBuf]) {
        for f in files {
            if !self.waiting.contains(f) {
                self.waiting.push(f.clone());
            }
        }
    }

    /// Its look was stopped: nothing more comes of it.
    pub fn stopped(&mut self) {
        self.busy = false;
    }

    /// Its report settled: what to show, if anything.
    pub fn heard(&mut self, output: &str) -> Option<String> {
        self.busy = false;
        self.looks += 1;
        let text = output.trim();
        let bare = text.trim_matches(|c: char| !c.is_alphanumeric());
        if text.is_empty() || bare.eq_ignore_ascii_case(NOTHING) {
            return None;
        }
        self.findings += 1;
        Some(text.chars().take(2_000).collect())
    }

    /// `reviewer · 4 looks, 1 with findings`.
    pub fn line(&self) -> String {
        format!(
            "{} · {} look{}, {} with findings{}",
            self.name,
            self.looks,
            if self.looks == 1 { "" } else { "s" },
            self.findings,
            if self.busy { " · looking now" } else { "" }
        )
    }
}

/// The start of a turn, to tell which files it changed.
pub struct Since {
    at: std::time::SystemTime,
    head: Option<String>,
    /// Changed or gone before the turn.
    gone: Vec<String>,
}

fn git(ws: &Path, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new("git")
        .args(args)
        .current_dir(ws)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Uncommitted files, deleted ones too.
fn uncommitted(ws: &Path) -> Vec<String> {
    git(
        ws,
        &[
            "-c",
            "core.quotepath=off",
            "status",
            "--porcelain",
            "--no-renames",
            "--untracked-files=all",
            ".",
        ],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|l| l.get(3..))
    .map(|l| l.trim_matches('"').to_string())
    .filter(|l| !l.starts_with(".dcode-ai/"))
    .collect()
}

/// The repository's root: git names files from there. Spelled as `ws` is
/// where possible (git on Windows writes `C:/…` for our `\\?\C:\…`).
fn top(ws: &Path) -> PathBuf {
    if let Some(prefix) = git(ws, &["rev-parse", "--show-prefix"]) {
        let inside = Path::new(prefix.trim());
        if ws.ends_with(inside) {
            let up = inside.components().count();
            if let Some(root) = ws.ancestors().nth(up) {
                return root.to_path_buf();
            }
        }
    }
    git(ws, &["rev-parse", "--show-toplevel"])
        .map(|t| PathBuf::from(t.trim()))
        .unwrap_or_else(|| ws.to_path_buf())
}

impl Since {
    pub fn now(ws: &Path) -> Self {
        let root = top(ws);
        Self {
            // File systems keep times less exactly than the clock.
            at: std::time::SystemTime::now() - std::time::Duration::from_secs(1),
            head: git(ws, &["rev-parse", "HEAD"]),
            gone: uncommitted(ws)
                .into_iter()
                .filter(|f| !root.join(f).exists())
                .collect(),
        }
    }

    /// Files changed since, committed or not.
    pub fn changed(&self, ws: &Path) -> Vec<PathBuf> {
        let root = top(ws);
        let mut out: Vec<PathBuf> = uncommitted(ws)
            .into_iter()
            .filter(|f| match std::fs::metadata(root.join(f)) {
                Ok(m) => m.modified().is_ok_and(|t| t >= self.at),
                Err(_) => !self.gone.contains(f),
            })
            .map(|f| root.join(f))
            .collect();
        let head = git(ws, &["rev-parse", "HEAD"]);
        if let (Some(a), Some(b)) = (&self.head, &head)
            && a != b
            && let Some(names) = git(
                ws,
                &["diff", "--name-only", "--no-renames", a.trim(), b.trim()],
            )
        {
            out.extend(names.lines().map(|f| root.join(f)));
        }
        out.sort();
        out.dedup();
        out
    }
}

/// The finding as the main agent reads it.
pub fn note(name: &str, text: &str) -> String {
    format!(
        "<sidekick name=\"{}\">\n{text}\n</sidekick>\nA read-only helper said this about your last \
changes; the user saw it too. It can be wrong: check it before you act on it.",
        name.replace(['"', '<', '>'], "")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_speaks_only_when_it_found_something() {
        let mut s = Sidekick::new("reviewer");
        let first = s.task(&["/w/src/a.rs".into()], Path::new("/w"));
        assert!(first.contains("- src/a.rs") && first.contains("bugs the change adds"));
        s.busy = true;
        assert_eq!(s.heard("`NOTHING`."), None);
        assert_eq!(s.heard(" "), None);
        s.agent = Some("x".into());
        assert!(
            !s.task(&["/w/a".into()], Path::new("/w"))
                .contains("Your job")
        );
        assert_eq!(
            s.heard("a.rs:3 divides by zero").as_deref(),
            Some("a.rs:3 divides by zero")
        );
        assert_eq!(s.line(), "reviewer · 3 looks, 1 with findings");
        assert!(!s.busy);
    }

    #[test]
    fn a_turns_changes_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().canonicalize().unwrap();
        let g = |args: &[&str]| {
            let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t"];
            all.extend(args);
            git(&ws, &all).expect("git")
        };
        g(&["init", "-q"]);
        for f in ["old", "gone", "kept"] {
            std::fs::write(ws.join(f), "1").unwrap();
        }
        g(&["add", "."]);
        g(&["commit", "-qm", "a"]);
        std::fs::write(ws.join("old"), "2").unwrap();
        let mut since = Since::now(&ws);
        since.at = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        // `old` was changed before the turn.
        assert_eq!(since.changed(&ws), Vec::<PathBuf>::new());
        std::fs::remove_file(ws.join("gone")).unwrap();
        assert_eq!(since.changed(&ws), vec![ws.join("gone")]);
        std::fs::write(ws.join("new"), "1").unwrap();
        since.at = std::time::UNIX_EPOCH;
        assert_eq!(
            since.changed(&ws),
            vec![ws.join("gone"), ws.join("new"), ws.join("old")]
        );
        g(&["add", "."]);
        g(&["commit", "-qm", "b"]);
        assert_eq!(since.changed(&ws).len(), 3);
        std::fs::create_dir_all(ws.join("a/b")).unwrap();
        assert_eq!(top(&ws.join("a").join("b")), ws);
    }

    #[test]
    fn own_words_make_a_sidekick() {
        let s = Sidekick::new("watch for SQL built from strings");
        assert_eq!(s.name, "watch for SQL");
        assert_eq!(s.brief, "watch for SQL built from strings");
    }
}
