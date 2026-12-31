//! `/bestof`: the finished attempts side by side, above the question which
//! one to keep. An option whose id is a sub-agent's branch is an attempt;
//! what it changed is read from git, not from what the agent says.

use dcode_ai_common::event::InteractiveQuestionPayload;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

use crate::tui::render_helpers::{truncate_chars, wrap_text};
use crate::tui::state::TuiSessionState;
use crate::tui::theme;

/// One attempt of the question on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Attempt {
    /// Its place among the question's options.
    pub option: usize,
    pub branch: String,
    pub secs: Option<u64>,
    pub tokens: u64,
    /// `(path, added, removed)`; `None` until git answered, or when it
    /// couldn't.
    pub files: Option<Vec<(String, usize, usize)>>,
}

/// The attempts `q` asks about: none unless two or more options are branches.
pub fn of_question(g: &TuiSessionState, q: &InteractiveQuestionPayload) -> Vec<Attempt> {
    let found: Vec<Attempt> = q
        .options
        .iter()
        .enumerate()
        .filter_map(|(option, o)| {
            let row = g
                .subagents
                .iter()
                .find(|s| s.branch.as_deref() == Some(o.id.as_str()))?;
            Some(Attempt {
                option,
                branch: o.id.clone(),
                secs: row.elapsed_secs(),
                tokens: row.tokens,
                files: None,
            })
        })
        .collect();
    if found.len() < 2 || q.multi_select {
        return Vec::new();
    }
    found
}

/// What `branch` changed since it left the current one.
pub fn changed_files(root: &Path, branch: &str) -> Option<Vec<(String, usize, usize)>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--numstat", "--no-renames"])
        .arg(format!("HEAD...refs/heads/{branch}"))
        .arg("--")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(parse_numstat(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_numstat(text: &str) -> Vec<(String, usize, usize)> {
    let mut files: Vec<_> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            // `-` for a binary file.
            let add = p.next()?.parse().unwrap_or(0);
            let del = p.next()?.parse().unwrap_or(0);
            Some((p.next()?.to_string(), add, del))
        })
        .collect();
    files.sort_by_key(|(_, a, d)| std::cmp::Reverse(a + d));
    files
}

/// `3 files  +34 −6`.
fn size(a: &Attempt) -> String {
    match &a.files {
        None => "…".into(),
        Some(f) if f.is_empty() => "no changes committed".into(),
        Some(f) => format!(
            "{} {}  +{} −{}",
            f.len(),
            if f.len() == 1 { "file" } else { "files" },
            f.iter().map(|x| x.1).sum::<usize>(),
            f.iter().map(|x| x.2).sum::<usize>()
        ),
    }
}

/// `1m 20s · 41k tokens`.
fn effort(a: &Attempt) -> String {
    let mut parts = Vec::new();
    if let Some(s) = a.secs {
        parts.push(if s < 60 {
            format!("{s}s")
        } else {
            format!("{}m {}s", s / 60, s % 60)
        });
    }
    if a.tokens > 0 {
        parts.push(format!("{}k tokens", a.tokens.div_ceil(1000)));
    }
    parts.join(" · ")
}

/// One line under an option, where there is no room for columns.
pub fn stat_line(a: &Attempt) -> String {
    [size(a), effort(a)]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Fewest columns an attempt needs.
const MIN_W: usize = 26;
const GAP: usize = 2;
/// Files listed per attempt.
const FILES: usize = 5;

/// The attempts next to each other; `None` when they don't fit.
pub fn columns(
    attempts: &[Attempt],
    q: &InteractiveQuestionPayload,
    selected: usize,
    inner_w: usize,
) -> Option<Vec<Line<'static>>> {
    let n = attempts.len();
    let w = (inner_w.saturating_sub(1) + GAP)
        .checked_div(n)?
        .checked_sub(GAP)?;
    if n < 2 || w < MIN_W {
        return None;
    }
    let text = Style::default().fg(theme::text());
    let quiet = Style::default().fg(theme::muted());
    let cols: Vec<Vec<(String, Style)>> = attempts
        .iter()
        .filter_map(|a| {
            let o = q.options.get(a.option)?;
            let on = a.option == selected;
            let best = o.id == q.suggested_answer || o.label == q.suggested_answer;
            let mut rows = Vec::new();
            let head = if on {
                Style::default()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                text.add_modifier(Modifier::BOLD)
            };
            let mark = if on { "❯" } else { " " };
            let star = if best { "★ " } else { "" };
            let title = format!("{mark} {}. {star}{}", a.option + 1, o.label);
            let mut lines = wrap_text(&title, w.saturating_sub(1));
            if lines.len() > 2 {
                lines.truncate(2);
                lines[1] = format!("{}…", truncate_chars(&lines[1], w.saturating_sub(2)));
            }
            rows.extend(lines.into_iter().map(|l| (l, head)));
            rows.push((size(a), text));
            let e = effort(a);
            if !e.is_empty() {
                rows.push((e, quiet));
            }
            if let Some(d) = o.description.as_deref() {
                rows.extend(wrap_text(d, w).into_iter().take(4).map(|l| (l, text)));
            }
            if let Some(files) = &a.files {
                for (path, add, del) in files.iter().take(FILES) {
                    let stat = format!(" +{add} −{del}");
                    let name = path.rsplit('/').next().unwrap_or(path);
                    let name = truncate_chars(name, w.saturating_sub(stat.width()));
                    rows.push((format!("{name}{stat}"), quiet));
                }
                if files.len() > FILES {
                    rows.push((format!("+{} more", files.len() - FILES), quiet));
                }
            }
            Some(rows)
        })
        .collect();
    let height = cols.iter().map(Vec::len).max()?;
    Some(
        (0..height)
            .map(|r| {
                let mut spans = Vec::new();
                for (i, col) in cols.iter().enumerate() {
                    let (s, style) = col.get(r).cloned().unwrap_or_default();
                    let s = truncate_chars(&s, w);
                    let pad = if i + 1 < cols.len() {
                        (w + GAP).saturating_sub(s.width())
                    } else {
                        0
                    };
                    spans.push(Span::styled(s, style));
                    spans.push(Span::raw(" ".repeat(pad)));
                }
                Line::from(spans)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> InteractiveQuestionPayload {
        serde_json::from_value(serde_json::json!({
            "question_id": "q", "call_id": "c", "prompt": "Which one?",
            "options": [
                {"id": "b1", "label": "Attempt 1: retry loop", "description": "12 tests passed"},
                {"id": "b2", "label": "Attempt 2: wrapper", "description": "1 test failed"},
                {"id": "none", "label": "None"}],
            "allow_custom": true, "suggested_answer": "b1"
        }))
        .unwrap()
    }

    fn attempt(option: usize, text: &str) -> Attempt {
        Attempt {
            option,
            branch: format!("b{}", option + 1),
            secs: Some(80),
            tokens: 40_500,
            files: Some(parse_numstat(text)),
        }
    }

    #[test]
    fn attempts_stand_side_by_side() {
        let a = [
            attempt(0, "30\t6\tsrc/net/client.rs\n4\t0\ttests/client.rs"),
            attempt(1, "88\t12\tsrc/wrap.rs"),
        ];
        let lines = columns(&a, &question(), 1, 80).unwrap();
        let text: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(text[0].contains("1. ★ Attempt 1") && text[0].contains("❯ 2. Attempt 2"));
        let all = text.join("\n");
        assert!(all.contains("2 files  +34 −6"), "{all}");
        assert!(all.contains("1m 20s · 41k tokens"), "{all}");
        assert!(all.contains("client.rs +30 −6"), "{all}");
        assert!(all.contains("1 test failed"), "{all}");
        for l in &text {
            assert!(l.width() <= 80, "{l}");
        }
        // Too narrow: the plain list, with a line of numbers.
        assert!(columns(&a, &question(), 0, 50).is_none());
        assert_eq!(stat_line(&a[1]), "1 file  +88 −12 · 1m 20s · 41k tokens");
    }

    #[test]
    fn the_question_replaces_the_merge_prompts() {
        use dcode_ai_common::event::AgentEvent;
        let ws = tempfile::tempdir().unwrap();
        let mut g = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            ws.path().to_path_buf(),
            false,
        );
        for id in ["b1", "b2", "other"] {
            g.apply_event(&AgentEvent::ChildSessionSpawned {
                parent_session_id: "s".into(),
                child_session_id: id.into(),
                task: "t".into(),
                workspace: ws.path().to_path_buf(),
                branch: Some(id.into()),
            });
            g.apply_event(&AgentEvent::SubagentChanges {
                child_session_id: id.into(),
                task: "t".into(),
                branch: id.into(),
                base_branch: "main".into(),
                worktree_path: ws.path().to_path_buf(),
                files: vec!["M a".into()],
                insertions: 1,
                deletions: 0,
            });
        }
        assert_eq!(g.choice_prompts.len(), 3);
        g.apply_event(&AgentEvent::QuestionRequested {
            question: question(),
        });
        assert_eq!(g.attempts.len(), 2);
        // The unrelated agent's prompt stays.
        assert_eq!(g.choice_prompts.len(), 1);
    }
}
