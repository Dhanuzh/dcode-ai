//! What the list pickers show (model, agent, project), and the `/resume` panel.

use crate::tui::popup;
use crate::tui::render_helpers::truncate_chars;
use crate::tui::state::TuiSessionState;
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span, Text},
    widgets::{Clear as ClearWidget, Paragraph},
};

pub(crate) fn model_picker_labels_and_index(g: &TuiSessionState) -> (Vec<String>, usize) {
    let filter = g.model_picker_search.to_ascii_lowercase();
    let mut labels = Vec::new();
    let mut visual_index = 0; // falls back to 0 if nothing selected

    // Count how many non-header items are visible before the selected one.
    let mut non_header_before_selected = 0;
    let mut found_selected = false;

    for e in &g.model_picker_entries {
        let visible = if e.is_header {
            filter.is_empty() || e.label.to_ascii_lowercase().contains(&filter)
        } else {
            filter.is_empty()
                || e.label.to_ascii_lowercase().contains(&filter)
                || e.detail.to_ascii_lowercase().contains(&filter)
        };
        if !visible {
            continue;
        }
        if e.is_header {
            labels.push(format!("── {} ──", e.label));
        } else {
            if non_header_before_selected == g.model_picker_index {
                visual_index = labels.len();
                found_selected = true;
            }
            let item = if e.detail.is_empty() {
                e.label.clone()
            } else {
                format!("{}  ·  {}", e.label, e.detail)
            };
            labels.push(item);
            non_header_before_selected += 1;
        }
    }
    // Clamp in case the index is out of range (shouldn't happen, but defensive).
    if !found_selected && !labels.is_empty() {
        visual_index = labels.len().saturating_sub(1);
    }
    (labels, visual_index)
}

pub(crate) fn agent_picker_labels() -> Vec<String> {
    vec![
        "@build  ·  full-access development".into(),
        "@plan  ·  read-only analysis".into(),
        "@review  ·  focused code review".into(),
        "@fix  ·  bug diagnosis & fixes".into(),
        "@test  ·  testing & validation".into(),
    ]
}

pub(crate) fn project_picker_labels(g: &TuiSessionState) -> Vec<String> {
    g.connected_projects
        .iter()
        .map(|p| {
            let dot = if p.active { "● " } else { "○ " };
            format!("{dot}{}  ·  {}", p.name, p.path.display())
        })
        .collect()
}

/// Session picker entries that match the search, in order.
fn session_picker_matches(
    g: &TuiSessionState,
) -> Vec<(&crate::tui::state::SessionPickerEntry, Option<String>)> {
    g.session_picker_entries
        .iter()
        .filter_map(|e| e.search(&g.session_picker_search).map(|snip| (e, snip)))
        .collect()
}

/// Rows the `/resume` panel needs: the card, search, a blank row and two rows
/// per session (at most `max_rows` in all).
pub(crate) fn session_picker_height(g: &TuiSessionState, max_rows: u16) -> u16 {
    let shown = session_picker_matches(g).len().clamp(1, 60) as u16;
    (popup::FRAME_H + 2 + shown * 2).min(max_rows).max(7)
}

/// The `/resume` panel, drawn in the composer's place:
///
/// ```text
/// ╭ Resume a session ──────────────────── 2 of 9 ╮
/// │ ⌕ type to search titles and what was said     │
/// │                                               │
/// │   fix the login bug                           │
/// │   3h ago · opus · main · 12.4k tokens         │
/// │ ❯ add sharepoint sync                         │
/// │   2d ago · sonnet · 3.1k tokens               │
/// ╰ ↑↓ choose · enter resume · esc cancel ────────╯
/// ```
pub(crate) fn render_session_picker(
    frame: &mut ratatui::Frame<'_>,
    rect: Rect,
    g: &TuiSessionState,
) {
    let matches = session_picker_matches(g);
    let selected = g.session_picker_index.min(matches.len().saturating_sub(1));
    let block = popup::card(
        "Resume a session",
        &popup::position(selected, matches.len()),
        "↑↓ choose · enter resume · esc cancel",
        theme::accent(),
        rect.width,
    );
    let inner = block.inner(rect);
    frame.render_widget(ClearWidget, rect);
    frame.render_widget(block, rect);

    let muted = Style::default().fg(theme::muted());
    let width = inner.width as usize;
    let mut lines: Vec<Line> = vec![
        popup::search(
            &g.session_picker_search,
            "type to search titles and what was said",
        ),
        Line::default(),
    ];
    let slots = (inner.height.saturating_sub(2) / 2).max(1) as usize;
    let start = selected.saturating_sub(slots - 1);
    if matches.is_empty() {
        lines.push(Line::from(Span::styled("  No sessions match", muted)));
    }
    for (i, (entry, snippet)) in matches.iter().enumerate().skip(start).take(slots) {
        let sel = i == selected;
        let room = width.saturating_sub(2);
        lines.push(popup::row(
            sel,
            vec![Span::styled(
                truncate_chars(&entry.label, room),
                popup::label_style(sel),
            )],
            width,
        ));
        // A match inside the conversation shows where it matched.
        let second = Span::styled(
            format!(
                "  {}",
                truncate_chars(snippet.as_deref().unwrap_or(&entry.meta), room)
            ),
            if snippet.is_some() {
                Style::default().fg(theme::accent())
            } else {
                muted
            },
        );
        lines.push(if sel {
            popup::banded(Line::from(second), theme::select_band(), width)
        } else {
            Line::from(second)
        });
    }
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
}
