//! Full-screen transcript overlay (`/transcript`): alt-screen, scrollable,
//! reflowing view of every block with a raw copy mode.

use crate::tui::state::TuiSessionState;
use crate::tui::theme;
use crossterm::{
    event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind, poll, read},
    execute,
};
use ratatui::{
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Padding, Paragraph},
};
use std::io::stdout;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Full-screen transcript overlay (Codex `/transcript`). Renders ALL blocks at
/// the current terminal width — so it expands/collapses and reflows freely,
/// unlike the frozen native scrollback. Scrollable; supports a raw copy mode.
/// Enters the alternate screen, runs its own input loop, then restores.
pub(crate) fn run_transcript_overlay(state: &Arc<Mutex<TuiSessionState>>) -> anyhow::Result<()> {
    use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut term = ratatui::Terminal::new(backend)?;
    // The alternate screen may still hold what was drawn before (the
    // dashboard); start from a blank one so nothing shows through.
    term.clear()?;

    // `/`: the search being typed (live), until Enter keeps it or Esc drops it.
    let mut typing: Option<String> = None;
    let res: anyhow::Result<()> = (|| {
        loop {
            let size = term.size()?;
            let width = size.width.saturating_sub(2).max(20);
            let view_h = size.height.saturating_sub(2).max(1) as usize;

            // Render all blocks at the current width (reflows on resize).
            let (mut lines, raw, msg_count, find) = {
                let g = state.lock().map_err(|e| anyhow::anyhow!("lock: {e}"))?;
                if !g.transcript_overlay_open {
                    return Ok(());
                }
                let n = g.blocks.len();
                let mut ls = crate::tui::transcript::render_blocks_range(&g, 0, n, width);
                if g.transcript_overlay_raw {
                    // Flatten to plain text for copy-friendly selection.
                    ls = ls
                        .into_iter()
                        .map(|l| {
                            let text: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                            Line::from(text)
                        })
                        .collect();
                }
                (ls, g.transcript_overlay_raw, n, g.transcript_find.clone())
            };

            let total = lines.len();
            let max_scroll = total.saturating_sub(view_h);
            // Where each prompt you typed starts (`> …`), for [ and ].
            let prompts = prompt_rows(&lines);
            // The query on screen: the one being typed, else the kept one
            // (`/` or a `Ctrl+F` jump), for the highlight and n / N.
            let find = match typing.as_deref().map(str::to_lowercase) {
                Some(q) if !q.trim().is_empty() => Some(q),
                Some(_) => None,
                None => find,
            };
            let hits = find
                .as_deref()
                .map(|f| match_rows(&lines, f))
                .unwrap_or_default();
            let scroll = {
                let mut g = state.lock().map_err(|e| anyhow::anyhow!("lock: {e}"))?;
                // A `?` search pick or a `Ctrl+F` jump: start at that message,
                // on the row of the chosen match when there is one.
                if let Some(b) = g.transcript_jump.take() {
                    let b = b.min(g.blocks.len());
                    let from = crate::tui::transcript::render_blocks_range(&g, 0, b, width).len();
                    let to = crate::tui::transcript::render_blocks_range(
                        &g,
                        0,
                        (b + 1).min(g.blocks.len()),
                        width,
                    )
                    .len();
                    let nth = std::mem::take(&mut g.transcript_jump_nth);
                    let in_block: Vec<usize> = hits
                        .iter()
                        .copied()
                        .filter(|r| (from..to).contains(r))
                        .collect();
                    g.transcript_overlay_scroll = match in_block.get(nth).or(in_block.first()) {
                        // Leave a little context above the match.
                        Some(&row) => row.saturating_sub(view_h / 3),
                        None => from,
                    };
                }
                g.transcript_overlay_scroll = g.transcript_overlay_scroll.min(max_scroll);
                g.transcript_overlay_scroll
            };
            let end = (scroll + view_h).min(total);
            let mut visible: Vec<Line> = if scroll < end {
                lines.drain(scroll..end).collect()
            } else {
                Vec::new()
            };
            if let Some(f) = find.as_deref() {
                for l in &mut visible {
                    highlight(l, f);
                }
            }

            term.draw(|frame| {
                let area = frame.area();
                if !raw {
                    frame.render_widget(
                        Block::default().style(Style::default().bg(theme::bg())),
                        area,
                    );
                }
                let rows = Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(1),
                ])
                .split(area);

                // Header
                let header = Line::from(vec![
                    Span::styled(
                        " transcript ",
                        Style::default()
                            .fg(theme::on_accent())
                            .bg(theme::accent())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  {msg_count} blocks"),
                        Style::default().fg(theme::muted()),
                    ),
                ]);
                frame.render_widget(
                    Paragraph::new(header).style(Style::default().bg(theme::surface())),
                    rows[0],
                );

                frame.render_widget(
                    Paragraph::new(Text::from(visible))
                        .block(Block::default().padding(Padding::horizontal(1))),
                    rows[1],
                );

                // Footer with keybinds + scroll position.
                let pct = (scroll * 100).checked_div(max_scroll).unwrap_or(100).min(100);
                let keys = if find.is_some() {
                    " ↑↓/PgUp/PgDn scroll · / search · n/N next/prev match · [ ] prev/next prompt · g/G top/bottom · q close "
                } else {
                    " ↑↓/PgUp/PgDn scroll · / search · [ ] prev/next prompt · g/G top/bottom · t thinking · o tools · r raw · q close "
                };
                let mut spans = vec![Span::styled(keys, Style::default().fg(theme::muted()))];
                if let Some(q) = typing.as_deref() {
                    let count = match (q.trim().is_empty(), hits.len()) {
                        (true, _) => String::new(),
                        (false, 0) => "   no match".into(),
                        (false, n) => format!("   {n} rows"),
                    };
                    spans = vec![
                        Span::styled(" /", Style::default().fg(theme::accent())),
                        Span::styled(
                            format!("{q}▏"),
                            Style::default()
                                .fg(theme::text())
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(count, Style::default().fg(theme::warn())),
                        Span::styled(
                            "   Enter search · Esc cancel",
                            Style::default().fg(theme::muted()),
                        ),
                    ];
                } else if let Some(f) = find.as_deref() {
                    let label = if hits.is_empty() {
                        format!("  “{f}”: no visible match · o expands tools")
                    } else {
                        format!("  “{f}”: {} rows", hits.len())
                    };
                    spans.push(Span::styled(label, Style::default().fg(theme::warn())));
                }
                spans.push(Span::styled(
                    format!("  {pct}%"),
                    Style::default().fg(theme::muted()),
                ));
                let footer = Line::from(spans);
                frame.render_widget(
                    Paragraph::new(footer).style(Style::default().bg(theme::surface())),
                    rows[2],
                );
            })?;

            if !poll(Duration::from_millis(200))? {
                continue;
            }
            let ev = read()?;
            if let Event::Mouse(m) = &ev {
                let mut g = state.lock().map_err(|e| anyhow::anyhow!("lock: {e}"))?;
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        g.transcript_overlay_scroll = g.transcript_overlay_scroll.saturating_sub(3);
                    }
                    MouseEventKind::ScrollDown => {
                        g.transcript_overlay_scroll =
                            (g.transcript_overlay_scroll + 3).min(max_scroll);
                    }
                    _ => {}
                }
                continue;
            }
            if let Event::Key(key) = ev
                && !matches!(key.kind, KeyEventKind::Release)
            {
                let mut g = state.lock().map_err(|e| anyhow::anyhow!("lock: {e}"))?;
                if let Some(q) = typing.as_mut() {
                    match search_key(q, key.code, key.modifiers) {
                        SearchKey::Typing => {}
                        SearchKey::Cancel => typing = None,
                        SearchKey::Search => {
                            let q = q.trim().to_lowercase();
                            typing = None;
                            if q.is_empty() {
                                g.transcript_find = None;
                            } else {
                                // The first match from the top of the view on,
                                // else the first one.
                                let top = g.transcript_overlay_scroll;
                                if let Some(&row) =
                                    hits.iter().find(|&&r| r >= top).or(hits.first())
                                {
                                    g.transcript_overlay_scroll =
                                        row.saturating_sub(view_h / 3).min(max_scroll);
                                }
                                g.transcript_find = Some(q);
                            }
                        }
                    }
                    continue;
                }
                match (key.code, key.modifiers) {
                    (KeyCode::Char('/'), _) => typing = Some(String::new()),
                    (KeyCode::Esc, _)
                    | (KeyCode::Char('q'), _)
                    | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                        g.transcript_overlay_open = false;
                        g.transcript_find = None;
                        return Ok(());
                    }
                    // Next / previous find match, kept a third down the view.
                    (KeyCode::Char('n'), KeyModifiers::NONE) => {
                        let anchor = g.transcript_overlay_scroll + view_h / 3;
                        if let Some(&row) = hits.iter().find(|&&r| r > anchor) {
                            g.transcript_overlay_scroll =
                                row.saturating_sub(view_h / 3).min(max_scroll);
                        }
                    }
                    (KeyCode::Char('N'), _) => {
                        let anchor = g.transcript_overlay_scroll + view_h / 3;
                        if let Some(&row) = hits.iter().rev().find(|&&r| r < anchor) {
                            g.transcript_overlay_scroll = row.saturating_sub(view_h / 3);
                        }
                    }
                    (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                        g.transcript_overlay_scroll = g.transcript_overlay_scroll.saturating_sub(1);
                    }
                    (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                        g.transcript_overlay_scroll =
                            (g.transcript_overlay_scroll + 1).min(max_scroll);
                    }
                    (KeyCode::PageUp, _) => {
                        g.transcript_overlay_scroll =
                            g.transcript_overlay_scroll.saturating_sub(view_h);
                    }
                    (KeyCode::PageDown, _) | (KeyCode::Char(' '), _) => {
                        g.transcript_overlay_scroll =
                            (g.transcript_overlay_scroll + view_h).min(max_scroll);
                    }
                    (KeyCode::Home, _) | (KeyCode::Char('g'), KeyModifiers::NONE) => {
                        g.transcript_overlay_scroll = 0;
                    }
                    (KeyCode::End, _) | (KeyCode::Char('G'), _) => {
                        g.transcript_overlay_scroll = max_scroll;
                    }
                    (KeyCode::Char('['), _) => {
                        if let Some(at) = prev_prompt(&prompts, g.transcript_overlay_scroll) {
                            g.transcript_overlay_scroll = at.min(max_scroll);
                        }
                    }
                    (KeyCode::Char(']'), _) => {
                        if let Some(at) = next_prompt(&prompts, g.transcript_overlay_scroll) {
                            g.transcript_overlay_scroll = at.min(max_scroll);
                        }
                    }
                    (KeyCode::Char('t'), KeyModifiers::NONE) => {
                        g.thinking_expanded = !g.thinking_expanded;
                    }
                    (KeyCode::Char('o'), KeyModifiers::NONE) => {
                        g.toggle_all_tool_blocks();
                    }
                    (KeyCode::Char('r'), KeyModifiers::NONE) => {
                        g.transcript_overlay_raw = !g.transcript_overlay_raw;
                    }
                    _ => {}
                }
            }
        }
    })();

    let _ = execute!(stdout(), LeaveAlternateScreen);
    res
}

enum SearchKey {
    Typing,
    Search,
    Cancel,
}

/// A key on the `/` search line.
fn search_key(q: &mut String, code: KeyCode, mods: KeyModifiers) -> SearchKey {
    match code {
        KeyCode::Enter => SearchKey::Search,
        KeyCode::Esc => SearchKey::Cancel,
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => SearchKey::Cancel,
        // Backspace on an empty line leaves search, like less.
        KeyCode::Backspace if q.is_empty() => SearchKey::Cancel,
        KeyCode::Backspace => {
            q.pop();
            SearchKey::Typing
        }
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => {
            q.clear();
            SearchKey::Typing
        }
        KeyCode::Char(c) if !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
            q.push(c);
            SearchKey::Typing
        }
        _ => SearchKey::Typing,
    }
}

/// Rows whose text holds `needle` (lowercase), case-insensitively.
pub(crate) fn match_rows(lines: &[Line<'_>], needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
                .to_lowercase()
                .contains(needle)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Paint every case-insensitive hit of `needle` (lowercase) in `line`. A hit
/// that straddles two spans is left unpainted.
pub(crate) fn highlight(line: &mut Line<'static>, needle: &str) {
    if needle.is_empty() {
        return;
    }
    let hit = Style::default()
        .fg(theme::bg())
        .bg(theme::warn())
        .add_modifier(Modifier::BOLD);
    let mut out: Vec<Span<'static>> = Vec::with_capacity(line.spans.len());
    for span in line.spans.drain(..) {
        let text = span.content.as_ref();
        let lower = text.to_lowercase();
        // Lowercasing changed byte offsets (rare scripts): leave it.
        if lower.len() != text.len() || !lower.contains(needle) {
            out.push(span);
            continue;
        }
        let mut pos = 0;
        while let Some(rel) = lower[pos..].find(needle) {
            let a = pos + rel;
            let b = a + needle.len();
            if !text.is_char_boundary(a) || !text.is_char_boundary(b) {
                break;
            }
            if a > pos {
                out.push(Span::styled(text[pos..a].to_string(), span.style));
            }
            out.push(Span::styled(text[a..b].to_string(), span.style.patch(hit)));
            pos = b;
        }
        if pos < text.len() {
            out.push(Span::styled(text[pos..].to_string(), span.style));
        }
    }
    line.spans = out;
}

/// Rows where a prompt you typed starts (its first row begins with `> `).
fn prompt_rows(lines: &[Line<'_>]) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.spans.first().is_some_and(|s| s.content.as_ref() == "> "))
        .map(|(i, _)| i)
        .collect()
}

/// The prompt above the view's top row.
fn prev_prompt(prompts: &[usize], top: usize) -> Option<usize> {
    prompts.iter().rev().find(|&&p| p < top).copied()
}

/// The prompt below the view's top row.
fn next_prompt(prompts: &[usize], top: usize) -> Option<usize> {
    prompts.iter().find(|&&p| p > top).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_jump_between_prompts() {
        let lines: Vec<Line> = vec![
            Line::from(vec![Span::raw("> "), Span::raw("first")]),
            Line::from("reply"),
            Line::from("reply"),
            Line::from(vec![Span::raw("> "), Span::raw("second")]),
            Line::from("reply"),
            Line::from(vec![Span::raw("  "), Span::raw("wrapped")]),
            Line::from(vec![Span::raw("> "), Span::raw("third")]),
        ];
        let p = prompt_rows(&lines);
        assert_eq!(p, vec![0, 3, 6]);
        assert_eq!(next_prompt(&p, 0), Some(3));
        assert_eq!(next_prompt(&p, 3), Some(6));
        assert_eq!(next_prompt(&p, 6), None);
        assert_eq!(prev_prompt(&p, 6), Some(3));
        assert_eq!(prev_prompt(&p, 4), Some(3));
        assert_eq!(prev_prompt(&p, 0), None);
    }

    #[test]
    fn the_search_line_types_searches_and_cancels() {
        let mut q = String::new();
        let none = KeyModifiers::NONE;
        for c in "Pars".chars() {
            assert!(matches!(
                search_key(&mut q, KeyCode::Char(c), none),
                SearchKey::Typing
            ));
        }
        assert_eq!(q, "Pars");
        search_key(&mut q, KeyCode::Backspace, none);
        assert_eq!(q, "Par");
        assert!(matches!(
            search_key(&mut q, KeyCode::Enter, none),
            SearchKey::Search
        ));
        q.clear();
        assert!(matches!(
            search_key(&mut q, KeyCode::Backspace, none),
            SearchKey::Cancel
        ));
        assert!(matches!(
            search_key(&mut q, KeyCode::Esc, none),
            SearchKey::Cancel
        ));
    }

    #[test]
    fn find_rows_and_highlight_are_case_insensitive() {
        let lines: Vec<Line> = vec![
            Line::from("nothing here"),
            Line::from(vec![Span::raw("> "), Span::raw("Fix the Parser")]),
            Line::from("parser again"),
        ];
        assert_eq!(match_rows(&lines, "parser"), vec![1, 2]);
        let mut l: Line<'static> = Line::from(vec![Span::raw("> "), Span::raw("Fix the Parser")]);
        highlight(&mut l, "parser");
        let parts: Vec<&str> = l.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(parts, vec!["> ", "Fix the ", "Parser"]);
    }
}
