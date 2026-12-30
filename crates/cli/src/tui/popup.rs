//! The one look every popup shares: a rounded card with the title and the
//! position on its top edge and the key hints on its bottom edge, and rows
//! whose selection is a `❯` on a soft band.
//!
//! ```text
//! ╭ Commands ─────────────────────── 1 of 4 ╮
//! │ ⌕ check▏                                 │
//! │ ❯ /checkpoint  named snapshots of the    │
//! │                whole working tree        │
//! │   /talk        talk to the agent (runs … │
//! ╰ ↑↓ move · enter run · esc close ─────────╯
//! ```

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Padding},
};
use unicode_width::UnicodeWidthStr;

use crate::tui::render_helpers::{truncate_chars, wrap_text};
use crate::tui::theme;

/// Columns a card takes besides its content (two borders, two of padding).
pub(crate) const FRAME_W: u16 = 4;
/// Rows a card takes besides its content.
pub(crate) const FRAME_H: u16 = 2;
/// Most rows the selected entry's description takes.
const DETAIL_ROWS: usize = 3;

/// The card: `title` top left, `note` (a position, a state) top right, `hint`
/// (the keys) on the bottom edge. Texts that don't fit `width` are shortened,
/// the note going first.
pub(crate) fn card(
    title: &str,
    note: &str,
    hint: &str,
    color: Color,
    width: u16,
) -> Block<'static> {
    let room = width.saturating_sub(4) as usize;
    let title = truncate_chars(title.trim(), room);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(theme::surface()));
    if !note.is_empty() && title.width() + note.width() + 4 <= room {
        block = block.title_top(
            Line::from(Span::styled(
                format!(" {note} "),
                Style::default().fg(theme::muted()),
            ))
            .right_aligned(),
        );
    }
    if !hint.is_empty() {
        block = block.title_bottom(Line::from(Span::styled(
            format!(" {} ", fit_hint(hint, room)),
            Style::default().fg(theme::muted()),
        )));
    }
    block
}

/// `hint` in `room` columns: whole keys (`a · b · c`) are dropped from the
/// middle, so the first and the last one (how to close) stay.
pub(crate) fn fit_hint(hint: &str, room: usize) -> String {
    let mut parts: Vec<&str> = hint.split(" · ").collect();
    while parts.join(" · ").width() > room && parts.len() > 2 {
        parts.remove(parts.len() - 2);
    }
    truncate_chars(&parts.join(" · "), room)
}

/// A card's rectangle, `w` × `h` including its frame, centred in `area`.
pub(crate) fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2).max(20)).min(area.width);
    let h = h.min(area.height.saturating_sub(2).max(6)).min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// `3 of 41`, or nothing for an empty list.
pub(crate) fn position(selected: usize, total: usize) -> String {
    if total == 0 {
        String::new()
    } else {
        format!("{} of {total}", selected.min(total - 1) + 1)
    }
}

/// The label of a row: accent and bold when selected.
pub(crate) fn label_style(selected: bool) -> Style {
    if selected {
        Style::default()
            .fg(theme::accent())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::text())
    }
}

/// One row: `❯ ` or two spaces, then `spans`; the selected one sits on a band
/// that fills `width`.
pub(crate) fn row(selected: bool, spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let mut out = vec![Span::styled(
        if selected { "❯ " } else { "  " },
        label_style(true),
    )];
    out.extend(spans);
    let line = Line::from(out);
    if selected {
        banded(line, theme::select_band(), width)
    } else {
        line
    }
}

/// `line` on `band`, filled up to `width` columns.
pub(crate) fn banded(mut line: Line<'static>, band: Color, width: usize) -> Line<'static> {
    if band == Color::Reset {
        return line;
    }
    let used = line.width();
    if used < width {
        line.spans.push(Span::raw(" ".repeat(width - used)));
    }
    for s in &mut line.spans {
        s.style = s.style.bg(band);
    }
    line
}

/// An entry: `label` in a column of `col`, then `detail`. A detail that is too
/// long ends in `…`, and is shown in full (wrapped) while selected.
pub(crate) fn entry(
    selected: bool,
    label: &str,
    detail: &str,
    col: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let room = width.saturating_sub(2);
    let label = truncate_chars(label, room);
    if detail.is_empty() {
        return vec![row(
            selected,
            vec![Span::styled(label, label_style(selected))],
            width,
        )];
    }
    // A label wider than the column pushes only its own detail.
    let at = label.width().max(col.min(room)) + 2;
    let left = room.saturating_sub(at);
    let muted = Style::default().fg(theme::muted());
    let pad = " ".repeat(at.saturating_sub(label.width()));
    let head = |text: String| {
        row(
            selected,
            vec![
                Span::styled(label.clone(), label_style(selected)),
                Span::raw(pad.clone()),
                Span::styled(text, muted),
            ],
            width,
        )
    };
    if left < 8 {
        return vec![row(
            selected,
            vec![Span::styled(label.clone(), label_style(selected))],
            width,
        )];
    }
    if !selected || detail.width() <= left {
        return vec![head(truncate_chars(detail, left))];
    }
    let mut parts = wrap_text(detail, left);
    if parts.len() > DETAIL_ROWS {
        let rest = parts.split_off(DETAIL_ROWS - 1).join(" ");
        parts.push(truncate_chars(&rest, left));
    }
    let mut parts = parts.into_iter();
    let mut out = vec![head(parts.next().unwrap_or_default())];
    for p in parts {
        out.push(banded(
            Line::from(vec![Span::raw(" ".repeat(at + 2)), Span::styled(p, muted)]),
            theme::select_band(),
            width,
        ));
    }
    out
}

/// The query line of a list you can type in.
pub(crate) fn search(query: &str, placeholder: &str) -> Line<'static> {
    let mark = Span::styled("⌕ ", Style::default().fg(theme::accent()));
    if query.is_empty() {
        Line::from(vec![
            mark,
            Span::styled(placeholder.to_string(), Style::default().fg(theme::muted())),
        ])
    } else {
        Line::from(vec![
            mark,
            Span::styled(
                query.to_string(),
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("▏", Style::default().fg(theme::accent())),
        ])
    }
}

/// A group heading inside a list.
pub(crate) fn section(name: &str) -> Line<'static> {
    Line::from(Span::styled(
        name.to_string(),
        Style::default()
            .fg(theme::muted())
            .add_modifier(Modifier::BOLD),
    ))
}

/// First line to show so that lines `from..to` (the selected entry) are in
/// view, near the middle, out of `total` lines in `rows` rows.
pub(crate) fn scroll_to(from: usize, to: usize, total: usize, rows: usize) -> usize {
    let start = from
        .saturating_sub(rows / 2)
        .max(to.saturating_sub(rows))
        .min(total.saturating_sub(rows));
    start.min(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(l: &Line<'_>) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn a_long_description_is_whole_only_on_the_selected_row() {
        let d = "named snapshots of the whole working tree, taken by hand";
        let off = entry(false, "/checkpoint", d, 12, 40);
        assert_eq!(off.len(), 1);
        assert!(text(&off[0]).ends_with('…'), "{}", text(&off[0]));
        let on = entry(true, "/checkpoint", d, 12, 40);
        assert!(on.len() > 1);
        let joined = on.iter().map(text).collect::<Vec<_>>().join(" ");
        let words = joined.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(words, format!("❯ /checkpoint {d}"));
        for l in &on {
            assert_eq!(l.width(), 40, "the band fills the row");
        }
    }

    #[test]
    fn hints_drop_middle_keys_and_keep_how_to_close() {
        let h = "↑↓ move · tab complete · enter run · esc close";
        assert_eq!(fit_hint(h, 80), h);
        assert_eq!(fit_hint(h, 24), "↑↓ move · esc close");
    }

    #[test]
    fn the_selected_entry_is_always_in_view() {
        for from in 0..30usize {
            let to = (from + 2).min(30);
            let s = scroll_to(from, to, 30, 7);
            assert!(s <= from && to <= s + 7, "{from}: {s}");
        }
        assert_eq!(scroll_to(3, 4, 5, 10), 0);
    }

    #[test]
    fn rows_fit_narrow_popups() {
        for w in 4..30 {
            for l in entry(true, "a-rather-long-label", "and what it does", 10, w) {
                assert!(l.width() <= w.max(3), "{w}: {:?}", text(&l));
            }
        }
    }
}
