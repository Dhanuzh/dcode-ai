//! `/feedback`: bug reports and feature requests become a prefilled GitHub
//! issue (opened in the browser; you review and submit it), and good/bad
//! ratings of a reply stay on this machine in `~/.dcode-ai/feedback.jsonl`.
//! Nothing is uploaded by dcode-ai itself.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const REPO_URL: &str = "https://github.com/Dhanuzh/dcode-ai";

/// Longest body put into the issue URL (browsers and GitHub cut long URLs).
const MAX_BODY: usize = 6000;
const MAX_PROMPT: usize = 300;
const MAX_REPLY: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bug,
    Feature,
    Good,
    Bad,
    Security,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Bug,
        Kind::Feature,
        Kind::Good,
        Kind::Bad,
        Kind::Security,
    ];

    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s.to_ascii_lowercase().as_str() {
            "bug" | "1" => Kind::Bug,
            "feature" | "idea" | "request" | "2" => Kind::Feature,
            "good" | "+" | "up" | "3" => Kind::Good,
            "bad" | "-" | "down" | "4" => Kind::Bad,
            "security" | "5" => Kind::Security,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Bug => "bug",
            Kind::Feature => "feature",
            Kind::Good => "good",
            Kind::Bad => "bad",
            Kind::Security => "security",
        }
    }

    /// The picker's label for it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bug => "Bug report — opens a prefilled GitHub issue",
            Kind::Feature => "Feature request — opens a prefilled GitHub issue",
            Kind::Good => "Good result — rate the last reply (stays on this machine)",
            Kind::Bad => "Bad result — rate the last reply (stays on this machine)",
            Kind::Security => "Security issue — report it privately",
        }
    }
}

/// What goes into an issue besides the note (no paths, names or email).
#[derive(Debug, Clone, Default)]
pub struct EnvInfo {
    pub version: String,
    pub os: String,
    pub terminal: String,
    pub model: String,
}

impl EnvInfo {
    pub fn current(model: &str) -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let terminal = var("TERM_PROGRAM")
            .or_else(|| var("WT_SESSION").map(|_| "Windows Terminal".into()))
            .or_else(|| var("TERM"))
            .unwrap_or_else(|| "unknown".into());
        Self {
            version: env!("CARGO_PKG_VERSION").into(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            terminal,
            model: model.into(),
        }
    }
}

/// The issue's text.
pub fn issue_body(kind: Kind, note: &str, info: &EnvInfo) -> String {
    let note = dcode_ai_common::redact::redact_secrets(note.trim());
    let mut body = String::new();
    match kind {
        Kind::Feature => {
            body.push_str("### What would you like?\n\n");
            body.push_str(if note.is_empty() { "…" } else { &note });
            body.push_str("\n\n### Why / what would it help with?\n\n\n");
        }
        _ => {
            body.push_str("### What happened?\n\n");
            body.push_str(if note.is_empty() { "…" } else { &note });
            body.push_str(
                "\n\n### Steps to reproduce\n\n1. \n\n### What did you expect?\n\n\n\
                 ### Report file\n\n<!-- Attach the file `/feedback bug` wrote \
                 (secrets are masked, but read it first). -->\n\n",
            );
        }
    }
    body.push_str(&format!(
        "---\ndcode-ai {} · {} · {} · model `{}`\n",
        info.version, info.os, info.terminal, info.model
    ));
    if body.len() > MAX_BODY {
        let mut cut = MAX_BODY;
        while !body.is_char_boundary(cut) {
            cut -= 1;
        }
        body.truncate(cut);
        body.push_str("\n…");
    }
    body
}

/// Where a report goes: the prefilled issue (bug, feature) or the private
/// advisory form (security). `None` for ratings.
pub fn report_url(kind: Kind, note: &str, info: &EnvInfo) -> Option<String> {
    let (label, default_title) = match kind {
        Kind::Bug => ("bug", "Bug: "),
        Kind::Feature => ("enhancement", "Feature: "),
        Kind::Security => return Some(format!("{REPO_URL}/security/advisories/new")),
        Kind::Good | Kind::Bad => return None,
    };
    let first = note.trim().lines().next().unwrap_or("").trim();
    let title: String = if first.is_empty() {
        default_title.trim_end().trim_end_matches(':').to_string()
    } else {
        let t: String = dcode_ai_common::redact::redact_secrets(first)
            .chars()
            .take(80)
            .collect();
        format!("{default_title}{t}")
    };
    let body = issue_body(kind, note, info);
    Some(format!(
        "{REPO_URL}/issues/new?labels={label}&title={}&body={}",
        urlencoding::encode(&title),
        urlencoding::encode(&body)
    ))
}

/// A rating of one reply, kept locally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    /// Unix seconds.
    pub at: u64,
    /// "good" or "bad".
    pub rating: String,
    pub session: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reply: String,
}

fn clip(text: &str, max: usize) -> String {
    let text = dcode_ai_common::redact::redact_secrets(text.trim());
    if text.chars().count() <= max {
        return text;
    }
    let mut s: String = text.chars().take(max).collect();
    s.push('…');
    s
}

impl Rating {
    pub fn new(
        good: bool,
        session: &str,
        model: &str,
        note: &str,
        prompt: &str,
        reply: &str,
    ) -> Self {
        Self {
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            rating: if good { "good" } else { "bad" }.into(),
            session: session.into(),
            model: model.into(),
            note: clip(note, 1000),
            prompt: clip(prompt, MAX_PROMPT),
            reply: clip(reply, MAX_REPLY),
        }
    }
}

/// `~/.dcode-ai/feedback.jsonl`.
pub fn ratings_path() -> Option<PathBuf> {
    Some(
        dcode_ai_common::config::home_dir()?
            .join(".dcode-ai")
            .join("feedback.jsonl"),
    )
}

pub fn record(path: &Path, rating: &Rating) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let line = serde_json::to_string(rating).map_err(std::io::Error::other)?;
    writeln!(f, "{line}")
}

/// Every rating in the file, oldest first (bad lines skipped).
pub fn load(path: &Path) -> Vec<Rating> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// `/feedback list`: the totals and the newest `n`.
pub fn summary(ratings: &[Rating], n: usize) -> Vec<String> {
    if ratings.is_empty() {
        return vec!["no ratings yet — /feedback good or /feedback bad after a reply".into()];
    }
    let good = ratings.iter().filter(|r| r.rating == "good").count();
    let bad = ratings.len() - good;
    let mut out = vec![format!(
        "{good} good · {bad} bad ({}% good)",
        good * 100 / ratings.len()
    )];
    for r in ratings.iter().rev().take(n) {
        let mark = if r.rating == "good" { "+" } else { "-" };
        let what = if !r.note.is_empty() {
            r.note.clone()
        } else {
            r.prompt.lines().next().unwrap_or("").to_string()
        };
        let what: String = what.chars().take(70).collect();
        out.push(format!("  {mark} {} · {what}", r.model));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> EnvInfo {
        EnvInfo {
            version: "1.3.2".into(),
            os: "linux x86_64".into(),
            terminal: "WezTerm".into(),
            model: "claude-sonnet".into(),
        }
    }

    #[test]
    fn kinds_parse_by_word_and_number() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.word()), Some(k));
        }
        assert_eq!(Kind::parse("2"), Some(Kind::Feature));
        assert_eq!(Kind::parse("BAD"), Some(Kind::Bad));
        assert_eq!(Kind::parse("nope"), None);
    }

    #[test]
    fn a_bug_becomes_a_prefilled_issue() {
        let url = report_url(Kind::Bug, "TUI froze on resize\nmore detail", &info()).unwrap();
        assert!(url.starts_with(&format!("{REPO_URL}/issues/new?labels=bug&title=")));
        assert!(url.contains("Bug%3A%20TUI%20froze%20on%20resize"), "{url}");
        let body = issue_body(Kind::Bug, "TUI froze on resize", &info());
        assert!(body.contains("### Steps to reproduce"));
        assert!(body.contains("dcode-ai 1.3.2 · linux x86_64 · WezTerm · model `claude-sonnet`"));
        let feature = report_url(Kind::Feature, "", &info()).unwrap();
        assert!(
            feature.contains("labels=enhancement&title=Feature&"),
            "{feature}"
        );
        assert!(
            report_url(Kind::Security, "", &info())
                .unwrap()
                .ends_with("/security/advisories/new")
        );
        assert!(report_url(Kind::Good, "", &info()).is_none());
    }

    #[test]
    fn long_notes_are_cut_to_fit_a_url() {
        let note = "é".repeat(10_000);
        assert!(issue_body(Kind::Bug, &note, &info()).len() <= MAX_BODY + 4);
    }

    #[test]
    fn ratings_round_trip_and_sum_up() {
        let dir = std::env::temp_dir().join(format!("dcode-feedback-{}", std::process::id()));
        let path = dir.join("feedback.jsonl");
        let _ = std::fs::remove_file(&path);
        let long = "x".repeat(2000);
        record(
            &path,
            &Rating::new(true, "s1", "m", "", "fix the tests", &long),
        )
        .unwrap();
        record(&path, &Rating::new(false, "s1", "m", "wrong file", "", "")).unwrap();
        let all = load(&path);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].reply.chars().count(), MAX_REPLY + 1);
        let s = summary(&all, 10);
        assert_eq!(s[0], "1 good · 1 bad (50% good)");
        assert!(s[1].contains("- m · wrong file"), "{s:?}");
        assert!(s[2].contains("+ m · fix the tests"), "{s:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
