use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Clear as ClearWidget, Paragraph},
};

use crate::tui::connect_modal::{ConnectRow, build_connect_rows, selectable_row_indices};
use crate::tui::diff_hunk::extract_approval_hunks;
use crate::tui::palette::{PaletteRow, filter_palette_rows, palette_selectable_indices};
use crate::tui::popup;
use crate::tui::render_helpers::truncate_chars;
use crate::tui::slash_entries::SlashEntry;
use crate::tui::state::{ApprovalRequest, TuiSessionState};
use crate::tui::theme;

const PALETTE_W: u16 = 92;

/// The panel under the `/` you type. Returns the entry each row shows, for
/// clicks.
pub(crate) fn render_slash_panel(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    entries: &[&SlashEntry],
    selected: usize,
) -> Vec<usize> {
    let block = popup::card(
        "Commands",
        &popup::position(selected, entries.len()),
        "↑↓ move · tab complete · enter run · esc close",
        theme::accent(),
        area.width,
    );
    let inner = block.inner(area);
    frame.render_widget(ClearWidget, area);
    frame.render_widget(block, area);
    let width = inner.width as usize;
    let col = slash_label_col(entries);
    let recent = crate::tui::slash_entries::recent_commands();
    let mut lines: Vec<Line> = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    let (mut from, mut to) = (0, 0);
    for (i, e) in entries.iter().enumerate() {
        let sel = i == selected;
        let cmd = e.command_str();
        // The command's group, dim on the right (recent ones say so). A narrow
        // window needs the room for the descriptions.
        let group = if width < 70 {
            ""
        } else if recent.contains(&cmd) {
            "recent"
        } else {
            crate::tui::slash_entries::command_group(&cmd).1
        };
        let group_w = match group.chars().count() {
            0 => 0,
            n => n + 2,
        };
        let mut rows = popup::entry(
            sel,
            &cmd,
            &e.description_text(),
            col,
            width.saturating_sub(group_w),
        );
        for (k, l) in rows.iter_mut().enumerate() {
            let text = if k == 0 { group } else { "" };
            let pad = width.saturating_sub(l.width() + text.chars().count());
            let mut style = Style::default().fg(theme::border());
            if sel && theme::select_band() != Color::Reset {
                style = style.bg(theme::select_band());
            }
            l.spans
                .push(Span::styled(format!("{}{text}", " ".repeat(pad)), style));
        }
        if sel {
            from = lines.len();
            to = from + rows.len();
        }
        owner.extend(std::iter::repeat_n(i, rows.len()));
        lines.extend(rows);
    }
    let rows = inner.height as usize;
    let start = popup::scroll_to(from, to, lines.len(), rows);
    let shown: Vec<Line> = lines.into_iter().skip(start).take(rows).collect();
    frame.render_widget(Paragraph::new(Text::from(shown)), inner);
    owner.into_iter().skip(start).take(rows).collect()
}

/// Rows the selected entry's description takes beyond the first.
pub(crate) fn slash_extra_rows(entries: &[&SlashEntry], selected: usize, area_w: usize) -> usize {
    let Some(e) = entries.get(selected) else {
        return 0;
    };
    // The widest group name, so the height never depends on "recent".
    let width = area_w.saturating_sub(popup::FRAME_W as usize + 10);
    popup::entry(
        true,
        &e.command_str(),
        &e.description_text(),
        slash_label_col(entries),
        width,
    )
    .len()
        - 1
}

fn slash_label_col(entries: &[&SlashEntry]) -> usize {
    entries
        .iter()
        .map(|e| e.command_str().chars().count())
        .max()
        .unwrap_or(8)
        .clamp(8, 22)
}

/// The `@` file list: the folder part dim, the letters that matched bold.
/// Returns the entry each row shows, for clicks.
pub(crate) fn render_at_panel(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    matches: &[String],
    selected: usize,
    query: &str,
) -> Vec<usize> {
    let block = popup::card(
        "Files",
        &popup::position(selected, matches.len()),
        "↑↓ move · tab or enter add · esc close",
        theme::accent(),
        area.width,
    );
    let inner = block.inner(area);
    frame.render_widget(ClearWidget, area);
    frame.render_widget(block, area);
    let rows = inner.height as usize;
    let start = selected
        .saturating_sub(rows.saturating_sub(1))
        .min(matches.len().saturating_sub(rows));
    let width = inner.width as usize;
    // Highlight against what was typed after the last `/`.
    let typed = query.rsplit('/').next().unwrap_or(query);
    let mut lines: Vec<Line> = Vec::new();
    for (i, m) in matches.iter().enumerate().skip(start).take(rows) {
        let sel = i == selected;
        let shown = truncate_chars(m, width.saturating_sub(2));
        let hits = crate::file_mentions::fuzzy_score(typed, &shown)
            .map(|(_, p)| p)
            .unwrap_or_default();
        let trimmed = shown.trim_end_matches('/');
        let name_start = trimmed
            .rfind('/')
            .map_or(0, |i| trimmed[..=i].chars().count());
        let mut spans = Vec::new();
        for (ci, ch) in shown.chars().enumerate() {
            let mut style = if sel {
                Style::default().fg(theme::accent())
            } else if ci < name_start {
                Style::default().fg(theme::muted())
            } else {
                Style::default().fg(theme::text())
            };
            if hits.contains(&ci) {
                style = style.add_modifier(Modifier::BOLD);
                if !sel {
                    style = style.fg(theme::text());
                }
            }
            spans.push(Span::styled(ch.to_string(), style));
        }
        lines.push(popup::row(sel, spans, width));
    }
    let n = lines.len();
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
    (start..start + n).collect()
}

/// A centred card with a query line and `body` under it, scrolled so that
/// lines `sel` are in view.
#[allow(clippy::too_many_arguments)]
fn render_search_card(
    frame: &mut ratatui::Frame<'_>,
    popup_r: Rect,
    title: &str,
    note: &str,
    hint: &str,
    search: Line<'static>,
    body: Vec<Line<'static>>,
    sel: std::ops::Range<usize>,
) {
    frame.render_widget(ClearWidget, popup_r);
    let block = popup::card(title, note, hint, theme::accent(), popup_r.width);
    let inner = block.inner(popup_r);
    frame.render_widget(block, popup_r);
    let rows = inner.height.saturating_sub(2) as usize;
    let start = popup::scroll_to(sel.start, sel.end, body.len(), rows);
    let mut lines = vec![search, Line::default()];
    lines.extend(body.into_iter().skip(start).take(rows));
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
}

/// Height of a search card for `body` lines.
fn search_card_height(body: usize) -> u16 {
    (body as u16)
        .saturating_add(2 + popup::FRAME_H)
        .clamp(10, 28)
}

pub(crate) fn render_command_palette(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    g: &TuiSessionState,
) {
    let filtered = filter_palette_rows(&g.command_palette_query, &g.palette_sources);
    let selectable = palette_selectable_indices(&filtered);
    let index = g.palette_index.min(selectable.len().saturating_sub(1));
    let pick_abs = selectable.get(index).copied().unwrap_or(0);
    let popup_w = popup::centered(area, PALETTE_W, 10).width;
    let width = popup_w.saturating_sub(popup::FRAME_W) as usize;

    let mut body: Vec<Line> = Vec::new();
    let mut sel = 0..0;
    for (abs_idx, row) in filtered.iter().enumerate() {
        let (label, detail) = match row {
            PaletteRow::Section(name) => {
                if !body.is_empty() {
                    body.push(Line::default());
                }
                body.push(popup::section(name));
                continue;
            }
            PaletteRow::Entry { label, shortcut } => (label.to_string(), shortcut.to_string()),
            PaletteRow::Found { label, detail, .. } => (label.clone(), detail.clone()),
        };
        let picked = abs_idx == pick_abs;
        let rows = popup::entry(picked, &label, &detail, 16, width);
        if picked {
            sel = body.len()..body.len() + rows.len();
        }
        body.extend(rows);
    }
    if body.is_empty() {
        body.push(Line::from(Span::styled(
            "  Nothing matches",
            Style::default().fg(theme::muted()),
        )));
    }
    let r = popup::centered(area, PALETTE_W, search_card_height(body.len()));
    render_search_card(
        frame,
        r,
        "Commands",
        &popup::position(index, selectable.len()),
        "↑↓ move · enter run · esc close",
        popup::search(&g.command_palette_query, "type to search…"),
        body,
        sel,
    );
}

pub(crate) fn render_connect_modal(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    g: &TuiSessionState,
) {
    let rows = build_connect_rows(&g.connect_search);
    let selectable = selectable_row_indices(&rows);
    let index = g.connect_menu_index.min(selectable.len().saturating_sub(1));
    let pick_abs = selectable.get(index).copied().unwrap_or(usize::MAX);
    let popup_w = popup::centered(area, 80, 10).width;
    let width = popup_w.saturating_sub(popup::FRAME_W) as usize;

    let mut body: Vec<Line> = Vec::new();
    let mut sel = 0..0;
    for (abs_idx, row) in rows.iter().enumerate() {
        match row {
            ConnectRow::Section { title } => {
                if !body.is_empty() {
                    body.push(Line::default());
                }
                body.push(popup::section(title));
            }
            ConnectRow::Provider {
                title, subtitle, ..
            } => {
                let picked = abs_idx == pick_abs;
                let lines = popup::entry(picked, title, subtitle, 18, width);
                if picked {
                    sel = body.len()..body.len() + lines.len();
                }
                body.extend(lines);
            }
        }
    }
    let r = popup::centered(area, 80, search_card_height(body.len()));
    render_search_card(
        frame,
        r,
        "Connect a provider",
        &popup::position(index, selectable.len()),
        "↑↓ move · enter connect · esc close",
        popup::search(&g.connect_search, "search providers…"),
        body,
        sel,
    );
}

/// A centred list to pick from (model, agent, project). `── name ──` items
/// are headings; `label  ·  detail` splits into the two columns.
pub(crate) fn render_list_picker(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    title: &str,
    items: &[String],
    selected: usize,
    search: Option<&str>,
) {
    let w = 84;
    let popup_w = popup::centered(area, w, 10).width;
    let width = popup_w.saturating_sub(popup::FRAME_W) as usize;
    let heading = |s: &str| {
        s.strip_prefix("── ")
            .and_then(|r| r.strip_suffix(" ──"))
            .map(str::to_string)
    };
    let split = |s: &str| match s.split_once("  ·  ") {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s.to_string(), String::new()),
    };
    let col = items
        .iter()
        .filter(|i| heading(i).is_none())
        .map(|i| split(i).0.chars().count())
        .max()
        .unwrap_or(0)
        .min(34);
    let mut body: Vec<Line> = Vec::new();
    let mut sel = 0..0;
    let (mut at, mut total) = (0, 0);
    for (i, item) in items.iter().enumerate() {
        if let Some(h) = heading(item) {
            if !body.is_empty() {
                body.push(Line::default());
            }
            body.push(popup::section(&h));
            continue;
        }
        let picked = i == selected;
        let (label, detail) = split(item);
        let lines = popup::entry(picked, &label, &detail, col, width);
        if picked {
            sel = body.len()..body.len() + lines.len();
            at = total;
        }
        total += 1;
        body.extend(lines);
    }
    if items.is_empty() {
        body.push(Line::from(Span::styled(
            "  Nothing matches",
            Style::default().fg(theme::muted()),
        )));
    }
    let note = popup::position(at, total);
    let hint = "↑↓ move · enter choose · esc close";
    match search {
        Some(q) => {
            let r = popup::centered(area, w, search_card_height(body.len()));
            let query = popup::search(q, "type to filter…");
            render_search_card(frame, r, title, &note, hint, query, body, sel);
        }
        None => {
            let h = (body.len() as u16 + popup::FRAME_H).clamp(5, 28);
            let r = popup::centered(area, w, h);
            frame.render_widget(ClearWidget, r);
            let block = popup::card(title, &note, hint, theme::accent(), r.width);
            let inner = block.inner(r);
            frame.render_widget(block, r);
            let rows = inner.height as usize;
            let start = popup::scroll_to(sel.start, sel.end, body.len(), rows);
            let shown: Vec<Line> = body.into_iter().skip(start).take(rows).collect();
            frame.render_widget(Paragraph::new(Text::from(shown)), inner);
        }
    }
}

pub(crate) fn render_info_modal(frame: &mut ratatui::Frame<'_>, area: Rect, g: &TuiSessionState) {
    // Size to the content (wrapping aside), within the screen.
    let want_h = (g.info_modal_lines.len() as u16)
        .saturating_add(popup::FRAME_H)
        .max(8);
    let r = popup::centered(area, 98, want_h);
    frame.render_widget(ClearWidget, r);
    let inner_h = r.height.saturating_sub(popup::FRAME_H) as usize;
    let inner_w = r.width.saturating_sub(popup::FRAME_W).max(10) as usize;
    let start = g
        .info_modal_scroll
        .min(g.info_modal_lines.len().saturating_sub(1));
    // Long lines wrap under their own text (past `> `, `● `, `⎿ ` and the
    // indent), so a wrapped message or tool call stays readable.
    let conversation = g.subagent_view.is_some();
    let lines: Vec<Line> = g
        .info_modal_lines
        .iter()
        .skip(start)
        .flat_map(|l| {
            let style = Style::default().fg(if conversation {
                info_line_color(l)
            } else {
                theme::text()
            });
            wrap_hanging(l, inner_w)
                .into_iter()
                .map(move |row| Line::from(Span::styled(row, style)))
        })
        .take(inner_h)
        .collect();
    let fits = start == 0 && start + inner_h >= g.info_modal_lines.len();
    let (note, hint) = if fits {
        (String::new(), "esc close")
    } else {
        let last = (start + inner_h).min(g.info_modal_lines.len());
        let pct = last * 100 / g.info_modal_lines.len().max(1);
        (format!("{pct}%"), "↑↓ scroll · esc close")
    };
    let title = g.info_modal_title.as_str();
    frame.render_widget(
        Paragraph::new(Text::from(lines)).block(popup::card(
            title,
            &note,
            hint,
            theme::accent(),
            r.width,
        )),
        r,
    );
}

/// Colour of a line in a sub-agent's conversation view.
fn info_line_color(line: &str) -> Color {
    let t = line.trim_start();
    if line.starts_with("> ") {
        theme::user()
    } else if line.starts_with("● ") {
        theme::assistant()
    } else if t.starts_with("⎿ ") || t.starts_with('(') {
        theme::muted()
    } else {
        theme::text()
    }
}

/// Wrap `line` to `width` columns; rows after the first start under the
/// text, past the leading indent and a `> ` / `● ` / `⎿ ` marker.
pub(crate) fn wrap_hanging(line: &str, width: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;
    if line.width() <= width {
        return vec![line.to_string()];
    }
    let spaces = line.len() - line.trim_start_matches(' ').len();
    let after = &line[spaces..];
    let marker = ["> ", "● ", "⎿ ", "- ", "* "]
        .iter()
        .find(|m| after.starts_with(**m))
        .map_or(0, |m| m.width());
    // `Ctrl+O      what it does`: a wide gap starts a second column.
    let column = after
        .find("   ")
        .map(|gap| {
            let right = after[gap..].trim_start_matches(' ');
            spaces + after[..after.len() - right.len()].width()
        })
        .filter(|c| *c <= width / 2);
    let hang = column.unwrap_or(spaces + marker).min(width / 2);
    let pad = " ".repeat(hang);
    let opts = textwrap::Options::new(width)
        .subsequent_indent(&pad)
        .break_words(true);
    textwrap::wrap(line, opts)
        .into_iter()
        .map(|c| c.into_owned())
        .collect()
}

/// Per-hunk staging view for a file-edit approval (`h`).
pub(crate) fn approval_hunk_lines(
    req: &ApprovalRequest,
    root: &std::path::Path,
    hunk_selection: &[bool],
    hunk_cursor: usize,
    inner_w: usize,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let hunks = extract_approval_hunks(&req.tool, &req.input, root);
    for (i, hunk) in hunks.iter().enumerate() {
        let accepted = hunk_selection.get(i).copied().unwrap_or(true);
        let is_focused = i == hunk_cursor;
        let marker = if accepted { "[✓]" } else { "[✗]" };
        let hdr_style = if is_focused {
            Style::default()
                .fg(Color::Black)
                .bg(theme::user())
                .add_modifier(Modifier::BOLD)
        } else if accepted {
            Style::default().fg(theme::success())
        } else {
            Style::default().fg(theme::error())
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{marker} "), hdr_style),
            Span::styled(
                truncate_chars(&hunk.header, inner_w.saturating_sub(6)),
                hdr_style,
            ),
        ]));
        let max_hunk_lines = if is_focused { 6 } else { 2 };
        for (sigil, text) in hunk.lines.iter().take(max_hunk_lines) {
            let (color, bg) = match sigil {
                '+' => (
                    theme::success(),
                    Some(crate::tui::transcript::diff_add_bg()),
                ),
                '-' => (theme::error(), Some(crate::tui::transcript::diff_del_bg())),
                _ => (theme::muted(), None),
            };
            let mut style = Style::default().fg(color);
            if let Some(bg) = bg {
                style = style.bg(bg);
            }
            if !accepted && *sigil != ' ' {
                style = style.add_modifier(Modifier::DIM);
            }
            lines.push(Line::from(Span::styled(
                format!(
                    "  {sigil}{}",
                    truncate_chars(text, inner_w.saturating_sub(4))
                ),
                style,
            )));
        }
        if hunk.lines.len() > max_hunk_lines {
            lines.push(Line::from(Span::styled(
                format!("  … {} more lines", hunk.lines.len() - max_hunk_lines),
                Style::default().fg(theme::muted()),
            )));
        }
    }
    lines
}
