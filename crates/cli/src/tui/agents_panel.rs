//! The agents panel under the composer (Claude Code's background-agents
//! list): one row per sub-agent with its task, latest step, time and tokens.
//! `↓` on an empty composer (or Ctrl+G, or `/agents running`) focuses it:
//! `↑↓` select, Enter views its conversation (read-only), `r` switches to
//! its session (`/back` returns), `i` puts its report in the composer, `x`
//! stops it, Esc goes back.

use crate::tui::render_helpers::truncate_chars;
use crate::tui::state::{SubagentRow, TuiSessionState};
use crate::tui::theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Rows shown at once; the rest is `+ N more` (focused: the window follows
/// the selection).
pub const MAX_ROWS: usize = 6;

/// The key hint under a focused panel.
pub const HINT: &str = "  ↑↓ select · enter view · r switch · i insert · x stop · esc back";

/// Indices into `g.subagents` the panel lists. Focused: every agent (the
/// selection indexes `g.subagents`); otherwise running ones and those that
/// finished since the last turn began.
pub fn rows(g: &TuiSessionState) -> Vec<usize> {
    let focused = g.subagent_modal_open;
    g.subagents
        .iter()
        .enumerate()
        .filter(|(_, r)| focused || r.in_panel())
        .map(|(i, _)| i)
        .collect()
}

/// Whether the panel is on screen (and `↓` can focus it).
pub fn visible(g: &TuiSessionState) -> bool {
    !rows(g).is_empty()
}

/// Running sub-agents (for the footer and the waiting line).
pub fn running_count(g: &TuiSessionState) -> usize {
    g.subagents.iter().filter(|r| r.running).count()
}

/// The panel's lines for `width` columns.
pub fn lines(g: &TuiSessionState, width: usize) -> Vec<Line<'static>> {
    let selected = g.subagent_modal_open.then_some(g.subagent_modal_index);
    panel_lines(&g.subagents, &rows(g), selected, width)
}

fn panel_lines(
    agents: &[SubagentRow],
    rows: &[usize],
    selected: Option<usize>,
    width: usize,
) -> Vec<Line<'static>> {
    if rows.is_empty() {
        return Vec::new();
    }
    // Window of MAX_ROWS: from the top, or around the selection.
    let pos = selected
        .and_then(|s| rows.iter().position(|&i| i == s))
        .unwrap_or(0);
    let first = pos
        .saturating_sub(MAX_ROWS - 1)
        .min(rows.len().saturating_sub(MAX_ROWS));
    let shown = &rows[first..rows.len().min(first + MAX_ROWS)];

    let mut out: Vec<Line<'static>> = shown
        .iter()
        .map(|&i| row_line(&agents[i], selected == Some(i), width))
        .collect();
    let above = first;
    let below = rows.len() - first - shown.len();
    let more = above + below;
    let muted = Style::default().fg(theme::muted());
    if selected.is_some() {
        let mut hint = String::from(HINT);
        if above > 0 {
            hint.push_str(&format!(" · ↑ {above} above"));
        }
        if below > 0 {
            hint.push_str(&format!(" · ↓ {below} more"));
        }
        out.push(Line::from(Span::styled(hint, muted)));
    } else if more > 0 {
        out.push(Line::from(Span::styled(format!("  + {more} more"), muted)));
    }
    out
}

/// `  ◐ task   phase · detail        20s · ↓ 50.8k tokens`
fn row_line(a: &SubagentRow, selected: bool, width: usize) -> Line<'static> {
    let muted = Style::default().fg(theme::muted());
    let (dot, dot_color) = if a.running {
        ("◐", theme::warn())
    } else if a.failed() {
        ("✗", theme::error())
    } else if a.phase == "done" {
        ("●", theme::success())
    } else {
        ("○", theme::muted())
    };
    let lead = if selected { "❯ " } else { "  " };

    let mut stats = Vec::new();
    if let Some(secs) = a.elapsed_secs() {
        stats.push(clock(secs));
    }
    if a.tokens > 0 {
        stats.push(format!("↓ {} tokens", compact(a.tokens)));
    }
    let stats = stats.join(" · ");

    // lead + dot + space = 4 columns; two spaces before the stats.
    let room = width.saturating_sub(4 + stats.chars().count() + 2);
    let task_w = (room * 2 / 5).clamp(12.min(room), 40);
    let task = truncate_chars(a.task.lines().next().unwrap_or(""), task_w);
    let step = if a.failed() {
        format!("failed · {}", a.detail.replace('\n', " "))
    } else if a.phase.is_empty() {
        String::new()
    } else if a.phase == "provider_request" {
        // A model turn starting: "Starting model turn 3" says nothing more.
        "thinking".into()
    } else if a.detail.is_empty() {
        a.phase.clone()
    } else {
        format!("{} · {}", a.phase, a.detail.replace('\n', " "))
    };
    let step_w = room.saturating_sub(task_w + 2);
    let step = if step_w >= 8 {
        truncate_chars(&step, step_w)
    } else {
        String::new()
    };

    let task_style = if selected {
        Style::default()
            .fg(theme::accent())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::text())
    };
    let mut spans = vec![
        Span::styled(lead, Style::default().fg(theme::accent())),
        Span::styled(format!("{dot} "), Style::default().fg(dot_color)),
        Span::styled(task, task_style),
    ];
    if !step.is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(step, muted));
    }
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    let gap = width.saturating_sub(used + stats.chars().count()).max(1);
    spans.push(Span::raw(" ".repeat(gap)));
    spans.push(Span::styled(stats, muted));
    Line::from(spans)
}

fn clock(secs: u64) -> String {
    if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

fn compact(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(task: &str, running: bool, tokens: u64) -> SubagentRow {
        SubagentRow {
            id: format!("child-{task}"),
            task: task.into(),
            phase: "web_search".into(),
            detail: "servo engine".into(),
            running,
            tokens,
            started: Some(std::time::Instant::now()),
            ..Default::default()
        }
    }

    fn text(lines: &[Line<'static>]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_row_shows_task_step_time_and_tokens() {
        let agents = vec![agent("Rust browsers and shells", true, 50_800)];
        let t = text(&panel_lines(&agents, &[0], None, 100));
        assert!(t.contains("◐ Rust browsers and shells"), "{t}");
        assert!(t.contains("web_search · servo engine"), "{t}");
        assert!(t.trim_end().ends_with("0s · ↓ 50.8k tokens"), "{t}");
        assert!(!t.contains("esc back"), "unfocused: no key hint");
    }

    #[test]
    fn rows_fit_the_width() {
        let agents = vec![agent(&"long task ".repeat(20), true, 1_234_567)];
        for w in [30, 60, 120] {
            let lines = panel_lines(&agents, &[0], None, w);
            let n: usize = lines[0]
                .spans
                .iter()
                .map(|s| s.content.chars().count())
                .sum();
            assert!(n <= w.max(30), "width {w}: {n}");
        }
    }

    #[test]
    fn extra_rows_collapse_into_a_count() {
        let agents: Vec<_> = (0..8).map(|i| agent(&format!("t{i}"), true, 0)).collect();
        let rows: Vec<usize> = (0..8).collect();
        let t = text(&panel_lines(&agents, &rows, None, 80));
        assert!(t.contains("+ 2 more"), "{t}");
        assert!(!t.contains("t7"), "{t}");
    }

    #[test]
    fn focus_marks_the_selection_and_follows_it() {
        let agents: Vec<_> = (0..8).map(|i| agent(&format!("t{i}"), true, 0)).collect();
        let rows: Vec<usize> = (0..8).collect();
        let t = text(&panel_lines(&agents, &rows, Some(7), 80));
        assert!(t.contains("❯ ◐ t7"), "{t}");
        assert!(!t.contains("t0  "), "window moved past the top: {t}");
        assert!(t.contains("esc back"), "{t}");
        assert!(t.contains("enter view · r switch · i insert"), "{t}");
        assert!(t.contains("↑ 2 above"), "{t}");
        assert!(!t.contains("more"), "nothing below the last row: {t}");
    }

    #[test]
    fn hidden_rows_below_are_counted_while_focused() {
        let agents: Vec<_> = (0..8).map(|i| agent(&format!("t{i}"), true, 0)).collect();
        let rows: Vec<usize> = (0..8).collect();
        let t = text(&panel_lines(&agents, &rows, Some(0), 80));
        assert!(t.contains("↓ 2 more"), "{t}");
        assert!(!t.contains("above"), "{t}");
    }

    #[test]
    fn a_failed_agent_says_so() {
        let mut a = agent("broken", false, 0);
        a.phase = "done".into();
        a.detail = "error: provider timed out".into();
        let t = text(&panel_lines(&[a], &[0], None, 100));
        assert!(t.contains("✗ broken"), "{t}");
        assert!(t.contains("failed · error"), "{t}");
    }

    #[test]
    fn finished_agents_leave_after_the_next_turn_starts() {
        let mut done = agent("old", false, 0);
        assert!(done.in_panel());
        done.dismissed = true;
        assert!(!done.in_panel());
        assert!(agent("new", true, 0).in_panel());
    }

    #[test]
    fn clock_and_counts_read_like_claude_code() {
        assert_eq!(clock(20), "20s");
        assert_eq!(clock(69), "1m 9s");
        assert_eq!(compact(999), "999");
        assert_eq!(compact(53_700), "53.7k");
        assert_eq!(compact(2_500_000), "2.5M");
    }
}
