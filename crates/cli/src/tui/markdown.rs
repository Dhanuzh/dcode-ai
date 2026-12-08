//! Markdown → ratatui rendering for the transcript: the pulldown-cmark event
//! renderer (`render_markdown_lines{,_with_hits}`), syntect code-block
//! highlighting, table/list/blockquote layout, and the single-line
//! `parse_md_line` used for streaming. Extracted from `tui::app`.
#![allow(clippy::collapsible_match)]

use std::sync::OnceLock;

use pulldown_cmark::{Alignment, CodeBlockKind, Event as MdEvent, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

use crate::tui::app::{LineAnswerHit, LineClickHit};
use crate::tui::render_helpers::truncate_chars;
use crate::tui::theme;

enum MdOpenTag {
    Strong,
    Emphasis,
    Strike,
    Link,
    Heading,
    BlockQuote,
    Paragraph,
    List,
    Item,
    CodeBlock,
    Other,
}

#[derive(Debug, Clone)]
enum MdListState {
    Unordered,
    Ordered(u64),
}

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();

/// Load the syntax and theme sets on a background thread (~150 ms cold),
/// so the first code block — or a resumed history — doesn't pay for it.
pub fn warm_up_highlighting() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines);
            THEME_SET.get_or_init(ThemeSet::load_defaults);
        });
    });
}

fn syntect_theme() -> &'static Theme {
    let ts = THEME_SET.get_or_init(ThemeSet::load_defaults);
    // Light terminals get a light syntax palette.
    let name = if super::theme::is_light() {
        "InspiredGitHub"
    } else {
        "base16-ocean.dark"
    };
    ts.themes
        .get(name)
        .or_else(|| ts.themes.values().next())
        .expect("syntect theme set must not be empty")
}

fn syntect_style_to_ratatui(style: syntect::highlighting::Style) -> Style {
    // ANSI-only themes never emit 24-bit colours: keep the text colour.
    let fg = if super::theme::ansi_only() {
        super::theme::text()
    } else {
        Color::Rgb(style.foreground.r, style.foreground.g, style.foreground.b)
    };
    let mut out = Style::default().fg(fg);
    if style.font_style.contains(FontStyle::BOLD) {
        out = out.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        out = out.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        out = out.add_modifier(Modifier::UNDERLINED);
    }
    out
}

/// Stateful syntax highlighter for a contiguous run of lines (e.g. a diff
/// hunk). Unlike a per-line call, it preserves syntect parser state across
/// `line` calls, so multi-line strings / block comments highlight correctly.
/// Reset (recreate) it at hunk boundaries so unrelated regions don't bleed
/// state into each other.
pub(crate) struct DiffHighlighter {
    inner: HighlightLines<'static>,
}

impl DiffHighlighter {
    /// Build a highlighter for `language`, or `None` if the language is unknown
    /// (caller falls back to plain styling).
    pub(crate) fn new(language: &str) -> Option<Self> {
        let ps = SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines);
        let syntax = ps.find_syntax_by_token(language)?;
        Some(Self {
            inner: HighlightLines::new(syntax, syntect_theme()),
        })
    }

    /// Highlight one line, advancing parser state. Returns `(style, text)`
    /// chunks, or an empty vec on failure.
    pub(crate) fn line(&mut self, code: &str) -> Vec<(Style, String)> {
        let ps = SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines);
        match self.inner.highlight_line(code, ps) {
            Ok(spans) => spans
                .into_iter()
                .map(|(style, text)| (syntect_style_to_ratatui(style), text.to_string()))
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// Blocks longer than this show line numbers.
const LONG_CODE_BLOCK: usize = 15;

/// The code blocks of a Markdown text (newest last), for `/copy code`.
pub fn code_blocks(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<&str>> = None;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            match cur.take() {
                Some(body) => out.push(body.join("\n")),
                None => cur = Some(Vec::new()),
            }
        } else if let Some(body) = cur.as_mut() {
            body.push(line);
        }
    }
    out
}

fn render_code_block_lines(
    out: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    language: Option<String>,
    code: &str,
    code_line_numbers: bool,
) {
    let ps = SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines);
    let is_diff = language
        .as_deref()
        .map(|l| matches!(l.trim().to_ascii_lowercase().as_str(), "diff" | "patch"))
        .unwrap_or(false);
    let syntax = language
        .as_deref()
        .and_then(|lang| ps.find_syntax_by_token(lang))
        .unwrap_or_else(|| ps.find_syntax_plain_text());
    let mut highlighter = HighlightLines::new(syntax, syntect_theme());
    let line_count = code.split('\n').count().max(1);
    let line_num_width = line_count.to_string().len();
    let copy_payload = code.to_string();
    // Long blocks get line numbers even when they're off, to find a line.
    let code_line_numbers = code_line_numbers || line_count > LONG_CODE_BLOCK;

    // Label chip on top of the block (the language, or "code"), with a
    // click-to-copy affordance and the key that copies the latest block.
    {
        let lang = language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .unwrap_or("code");
        out.push(Line::from(vec![
            Span::styled(
                format!(" {lang} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(theme::tool())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "  copy",
                Style::default()
                    .fg(theme::muted())
                    .add_modifier(Modifier::UNDERLINED),
            ),
            Span::styled(
                format!("  {line_count} lines · /copy code"),
                Style::default().fg(theme::muted()),
            ),
        ]));
        hits.push(Some(LineClickHit::CopyText(copy_payload.clone())));
    }

    let code_bg = theme::surface();
    for (idx, raw) in code.split('\n').enumerate() {
        let highlights = if is_diff {
            Vec::new()
        } else {
            highlighter.highlight_line(raw, ps).unwrap_or_default()
        };
        let mut spans: Vec<Span<'static>> = Vec::new();
        // Left border gutter so the code block reads as a framed region.
        spans.push(Span::styled(
            "▏ ",
            Style::default().fg(theme::border()).bg(code_bg),
        ));
        if code_line_numbers {
            spans.push(Span::styled(
                format!("{:>width$} │ ", idx + 1, width = line_num_width),
                Style::default().fg(theme::muted()).bg(code_bg),
            ));
        }
        if is_diff {
            let (lane, style) = if raw.starts_with("+++")
                || raw.starts_with("---")
                || raw.starts_with("@@")
                || raw.starts_with("diff ")
                || raw.starts_with("index ")
            {
                ("▌", Style::default().fg(theme::warn()).bg(theme::surface()))
            } else if raw.starts_with('+') {
                (
                    "▌",
                    Style::default().fg(theme::success()).bg(theme::surface()),
                )
            } else if raw.starts_with('-') {
                (
                    "▌",
                    Style::default().fg(theme::error()).bg(theme::surface()),
                )
            } else {
                (
                    "▌",
                    Style::default().fg(theme::muted()).bg(theme::surface()),
                )
            };
            spans.push(Span::styled(format!("{lane} "), style));
            spans.push(Span::styled(raw.to_string(), style));
        } else if highlights.is_empty() {
            spans.push(Span::styled(
                raw.to_string(),
                Style::default().fg(theme::tool()).bg(theme::surface()),
            ));
        } else {
            spans.extend(highlights.into_iter().map(|(style, text)| {
                Span::styled(
                    text.to_string(),
                    syntect_style_to_ratatui(style).bg(theme::surface()),
                )
            }));
        }
        out.push(Line::from(spans));
        hits.push(Some(LineClickHit::CopyText(copy_payload.clone())));
    }
}

fn flush_md_render_line(
    out: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    current: &mut Vec<Span<'static>>,
) {
    if current.is_empty() {
        out.push(Line::default());
    } else {
        out.push(Line::from(std::mem::take(current)));
    }
    hits.push(None);
}

fn md_current_style(open: &[MdOpenTag], quote_depth: usize, link_url: Option<&str>) -> Style {
    let mut style = Style::default().fg(theme::text());
    if quote_depth > 0 {
        style = style.fg(theme::muted()).add_modifier(Modifier::ITALIC);
    }
    if open.iter().any(|t| matches!(t, MdOpenTag::Heading)) {
        style = style.fg(theme::assistant()).add_modifier(Modifier::BOLD);
    }
    if open.iter().any(|t| matches!(t, MdOpenTag::Strong)) {
        style = style.add_modifier(Modifier::BOLD);
    }
    if open.iter().any(|t| matches!(t, MdOpenTag::Emphasis)) {
        style = style.add_modifier(Modifier::ITALIC);
    }
    if open.iter().any(|t| matches!(t, MdOpenTag::Strike)) {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    if link_url.is_some() {
        style = style
            .fg(theme::assistant())
            .add_modifier(Modifier::UNDERLINED);
    }
    style
}

#[derive(Debug, Default)]
struct MdTableState {
    alignments: Vec<Alignment>,
    in_head: bool,
    current_row: Vec<String>,
    current_cell: String,
    header_rows: Vec<Vec<String>>,
    body_rows: Vec<Vec<String>>,
}

fn align_table_cell(text: &str, width: usize, alignment: Alignment) -> String {
    let normalized = if text.chars().count() > width {
        truncate_chars(text, width)
    } else {
        text.to_string()
    };
    let cell_width = normalized.chars().count();
    if cell_width >= width {
        return normalized;
    }
    let pad = width - cell_width;
    match alignment {
        Alignment::Right => format!("{}{}", " ".repeat(pad), normalized),
        Alignment::Center => {
            let left = pad / 2;
            let right = pad - left;
            format!("{}{}{}", " ".repeat(left), normalized, " ".repeat(right))
        }
        _ => format!("{}{}", normalized, " ".repeat(pad)),
    }
}

fn render_table_lines(
    out: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    table: &MdTableState,
    table_width: usize,
) {
    let col_count = table
        .header_rows
        .iter()
        .chain(table.body_rows.iter())
        .map(|r| r.len())
        .max()
        .unwrap_or(0);
    if col_count == 0 {
        return;
    }
    // Natural width = widest cell per column. Then fit columns to the
    // available transcript width: expand to content when there's room,
    // shrink proportionally (min 3) when the table would overflow.
    let mut col_widths = vec![0usize; col_count];
    for row in table.header_rows.iter().chain(table.body_rows.iter()) {
        for (cell, w) in row.iter().zip(col_widths.iter_mut()) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let chrome = TABLE_COL_SEP.chars().count() * col_count.saturating_sub(1);
    let cell_budget = table_width.saturating_sub(chrome).max(col_count * 3);
    let natural_total: usize = col_widths.iter().sum();
    if natural_total > cell_budget {
        for w in col_widths.iter_mut() {
            *w = ((*w * cell_budget) / natural_total.max(1)).max(3);
        }
        // Rounding and the min-3 floor can leave the sum over budget; trim
        // the widest columns one cell at a time until the row fits.
        let mut total: usize = col_widths.iter().sum();
        while total > cell_budget {
            let Some(widest) = col_widths.iter_mut().filter(|w| **w > 3).max() else {
                break;
            };
            *widest -= 1;
            total -= 1;
        }
    }
    for row in &table.header_rows {
        push_table_row(out, hits, row, true, &col_widths, &table.alignments);
    }
    if !table.header_rows.is_empty() {
        // Separator spans the actual rendered table width (columns + seps).
        let rule_width = col_widths.iter().sum::<usize>()
            + TABLE_COL_SEP.chars().count() * col_count.saturating_sub(1);
        out.push(Line::from(Span::styled(
            "─".repeat(rule_width.max(1)),
            Style::default().fg(theme::muted()),
        )));
        hits.push(None);
    }
    for row in &table.body_rows {
        push_table_row(out, hits, row, false, &col_widths, &table.alignments);
    }
}

const TABLE_COL_SEP: &str = "  ·  ";

/// Render one table row, wrapping long cells across multiple lines instead of
/// truncating. Continuation lines align under each column. Header rows are
/// bold accent; the separator rule under them marks the table shape (no
/// `table`/`row` gutter labels — they were pure noise).
fn push_table_row(
    out: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    row: &[String],
    is_header: bool,
    col_widths: &[usize],
    alignments: &[Alignment],
) {
    let col_count = col_widths.len();
    let wrapped: Vec<Vec<String>> = col_widths
        .iter()
        .enumerate()
        .map(|(i, &w)| wrap_cell(row.get(i).map(String::as_str).unwrap_or(""), w.max(1)))
        .collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let cell_style = if is_header {
        Style::default()
            .fg(theme::assistant())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::text())
    };
    for line_idx in 0..height {
        let mut spans = Vec::new();
        for (i, &cw) in col_widths.iter().enumerate() {
            let cell_line = wrapped[i].get(line_idx).map(String::as_str).unwrap_or("");
            let aligned = align_table_cell(
                cell_line,
                cw,
                alignments.get(i).copied().unwrap_or(Alignment::None),
            );
            spans.push(Span::styled(aligned, cell_style));
            if i + 1 != col_count {
                spans.push(Span::styled(
                    TABLE_COL_SEP,
                    Style::default().fg(theme::muted()),
                ));
            }
        }
        out.push(Line::from(spans));
        hits.push(None);
    }
}

/// Word-wrap a cell to `width`, hard-splitting words longer than the column.
fn wrap_cell(text: &str, width: usize) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let mut word = word;
        // Hard-split a single word that can't fit the column.
        while word.chars().count() > width {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            let head: String = word.chars().take(width).collect();
            let consumed = head.len();
            lines.push(head);
            word = &word[consumed..];
        }
        let cur_len = cur.chars().count();
        if cur.is_empty() {
            cur.push_str(word);
        } else if cur_len + 1 + word.chars().count() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// pulldown-cmark knows only `$…$` and `$$…$$`; models also write LaTeX's
/// `\\(…\\)` and `\\[…\\]`. Rewrite those to dollars outside code (fenced
/// blocks and backtick spans), so they are drawn as math too.
fn tex_delimiters(md: &str) -> std::borrow::Cow<'_, str> {
    if !md.contains("\\(") && !md.contains("\\[") {
        return std::borrow::Cow::Borrowed(md);
    }
    let chars: Vec<char> = md.chars().collect();
    let mut s = String::with_capacity(md.len());
    let mut i = 0;
    let mut in_fence = false;
    let mut at_line_start = true;
    while i < chars.len() {
        let c = chars[i];
        if at_line_start {
            // A fence line (opening or closing) is copied whole.
            let j = i + chars[i..].iter().take_while(|&&c| c == ' ').count();
            if chars
                .get(j..j + 3)
                .is_some_and(|w| w == ['`'; 3] || w == ['~'; 3])
            {
                in_fence = !in_fence;
                let end = (i..chars.len())
                    .find(|&k| chars[k] == '\n')
                    .map_or(chars.len(), |k| k + 1);
                s.extend(&chars[i..end]);
                i = end;
                continue;
            }
        }
        at_line_start = c == '\n';
        if in_fence {
            s.push(c);
            i += 1;
            continue;
        }
        if c == '`' {
            // An inline code span: copy through its closing run.
            let run = chars[i..].iter().take_while(|&&c| c == '`').count();
            let close = (i + run..chars.len()).find(|&k| {
                chars[k..].iter().take_while(|&&c| c == '`').count() == run
                    && (k == 0 || chars[k - 1] != '`')
            });
            let end = close.map(|k| k + run).unwrap_or(i + run);
            s.extend(&chars[i..end]);
            i = end;
            continue;
        }
        if c == '\\' && matches!(chars.get(i + 1), Some('(') | Some('[')) {
            let display = chars[i + 1] == '[';
            let close = if display { ']' } else { ')' };
            let found = (i + 2..chars.len().saturating_sub(1))
                .find(|&k| chars[k] == '\\' && chars[k + 1] == close);
            if let Some(k) = found {
                let inner: String = chars[i + 2..k].iter().collect();
                let one_line = !inner.contains('\n');
                if !inner.trim().is_empty() && (display || one_line) {
                    if display {
                        s.push_str("$$");
                        s.push_str(inner.trim());
                        s.push_str("$$");
                    } else {
                        s.push('$');
                        s.push_str(inner.trim());
                        s.push('$');
                    }
                    i = k + 2;
                    continue;
                }
            }
        }
        s.push(c);
        i += 1;
    }
    std::borrow::Cow::Owned(s)
}

pub(crate) fn render_markdown_lines_with_hits(
    markdown: &str,
    code_line_numbers: bool,
    table_width: usize,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut hits: Vec<LineAnswerHit> = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut open: Vec<MdOpenTag> = Vec::new();
    let mut list_stack: Vec<MdListState> = Vec::new();
    let mut quote_depth = 0usize;
    let mut pending_item_prefix: Option<String> = None;
    let mut active_link_url: Option<String> = None;
    let mut code_language: Option<String> = None;
    let mut code_buf = String::new();
    let mut table_state: Option<MdTableState> = None;
    // Code blocks and tables are laid out already; everything else wraps.
    let mut no_wrap: Vec<std::ops::Range<usize>> = Vec::new();

    let markdown = &*tex_delimiters(markdown);
    let parser = Parser::new_ext(markdown, Options::all());

    for ev in parser {
        if let Some(table) = table_state.as_mut() {
            match ev {
                MdEvent::Start(Tag::TableHead) => table.in_head = true,
                MdEvent::Start(Tag::TableRow) => table.current_row.clear(),
                MdEvent::Start(Tag::TableCell) => table.current_cell.clear(),
                MdEvent::Text(t)
                | MdEvent::Code(t)
                | MdEvent::InlineMath(t)
                | MdEvent::DisplayMath(t) => table.current_cell.push_str(&t),
                MdEvent::SoftBreak | MdEvent::HardBreak => table.current_cell.push(' '),
                MdEvent::End(TagEnd::TableCell) => {
                    table
                        .current_row
                        .push(table.current_cell.trim().to_string());
                    table.current_cell.clear();
                }
                MdEvent::End(TagEnd::TableRow) => {
                    if table.in_head {
                        table.header_rows.push(table.current_row.clone());
                    } else {
                        table.body_rows.push(table.current_row.clone());
                    }
                    table.current_row.clear();
                }
                MdEvent::End(TagEnd::TableHead) => {
                    // pulldown-cmark emits header cells directly inside
                    // TableHead without a TableRow wrapper, so the row must
                    // be flushed here or the header is silently dropped.
                    table.in_head = false;
                    if !table.current_row.is_empty() {
                        table
                            .header_rows
                            .push(std::mem::take(&mut table.current_row));
                    }
                }
                MdEvent::End(TagEnd::Table) => {
                    if !current.is_empty() {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    if let Some(done) = table_state.take() {
                        let start = out.len();
                        render_table_lines(&mut out, &mut hits, &done, table_width);
                        no_wrap.push(start..out.len());
                    }
                    out.push(Line::default());
                    hits.push(None);
                }
                _ => {}
            }
            continue;
        }

        if code_language.is_some() {
            match ev {
                MdEvent::Text(t)
                | MdEvent::Code(t)
                | MdEvent::InlineMath(t)
                | MdEvent::DisplayMath(t) => {
                    code_buf.push_str(&t);
                }
                MdEvent::SoftBreak | MdEvent::HardBreak => code_buf.push('\n'),
                MdEvent::End(_) => {
                    if matches!(open.pop(), Some(MdOpenTag::CodeBlock)) {
                        if !current.is_empty() {
                            flush_md_render_line(&mut out, &mut hits, &mut current);
                        }
                        let start = out.len();
                        let lang = code_language.take();
                        let mermaid = lang
                            .as_deref()
                            .is_some_and(|l| l.trim().eq_ignore_ascii_case("mermaid"));
                        render_code_block_lines(
                            &mut out,
                            &mut hits,
                            lang,
                            &code_buf,
                            code_line_numbers,
                        );
                        if mermaid {
                            out.push(Line::from(Span::styled(
                                "◇ diagram — Ctrl+] or /diagram to view it drawn",
                                Style::default()
                                    .fg(crate::tui::theme::accent())
                                    .add_modifier(Modifier::ITALIC),
                            )));
                            hits.push(None);
                        }
                        no_wrap.push(start..out.len());
                        code_buf.clear();
                        out.push(Line::default());
                        hits.push(None);
                    }
                }
                _ => {}
            }
            continue;
        }

        match ev {
            MdEvent::Start(tag) => match tag {
                Tag::Strong => open.push(MdOpenTag::Strong),
                Tag::Emphasis => open.push(MdOpenTag::Emphasis),
                Tag::Strikethrough => open.push(MdOpenTag::Strike),
                Tag::Link { dest_url, .. } => {
                    active_link_url = Some(dest_url.to_string());
                    open.push(MdOpenTag::Link);
                }
                Tag::Paragraph => open.push(MdOpenTag::Paragraph),
                Tag::Heading { level, .. } => {
                    if !current.is_empty() {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    let _ = level;
                    open.push(MdOpenTag::Heading);
                }
                Tag::BlockQuote(_) => {
                    quote_depth += 1;
                    open.push(MdOpenTag::BlockQuote);
                }
                Tag::List(start) => {
                    list_stack.push(match start {
                        Some(n) => MdListState::Ordered(n),
                        None => MdListState::Unordered,
                    });
                    open.push(MdOpenTag::List);
                }
                Tag::Item => {
                    if !current.is_empty() {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    pending_item_prefix = Some(match list_stack.last_mut() {
                        Some(MdListState::Ordered(next)) => {
                            let label = format!("{}. ", *next);
                            *next += 1;
                            label
                        }
                        _ => "• ".to_string(),
                    });
                    open.push(MdOpenTag::Item);
                }
                Tag::CodeBlock(kind) => {
                    if !current.is_empty() {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    code_language = Some(match kind {
                        CodeBlockKind::Indented => String::new(),
                        CodeBlockKind::Fenced(info) => info
                            .split_whitespace()
                            .next()
                            .unwrap_or_default()
                            .to_string(),
                    });
                    open.push(MdOpenTag::CodeBlock);
                }
                Tag::Table(alignments) => {
                    if !current.is_empty() {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    table_state = Some(MdTableState {
                        alignments,
                        ..Default::default()
                    });
                }
                _ => open.push(MdOpenTag::Other),
            },
            MdEvent::End(_) => {
                let ended = open.pop();
                match ended {
                    Some(MdOpenTag::Paragraph) => {
                        if !current.is_empty() {
                            flush_md_render_line(&mut out, &mut hits, &mut current);
                        }
                        // Add extra vertical rhythm between top-level paragraphs.
                        if list_stack.is_empty() && quote_depth == 0 {
                            push_markdown_blank_line_if_needed(&mut out, &mut hits);
                        }
                    }
                    Some(MdOpenTag::Heading) | Some(MdOpenTag::Item) => {
                        if !current.is_empty() {
                            flush_md_render_line(&mut out, &mut hits, &mut current);
                        }
                    }
                    Some(MdOpenTag::BlockQuote) => {
                        quote_depth = quote_depth.saturating_sub(1);
                        if !current.is_empty() {
                            flush_md_render_line(&mut out, &mut hits, &mut current);
                        }
                    }
                    Some(MdOpenTag::Link) => {
                        active_link_url = None;
                    }
                    Some(MdOpenTag::List) => {
                        list_stack.pop();
                        if !current.is_empty() {
                            flush_md_render_line(&mut out, &mut hits, &mut current);
                        }
                        // A blank line after a top-level list, like after a
                        // paragraph.
                        if list_stack.is_empty() && quote_depth == 0 {
                            push_markdown_blank_line_if_needed(&mut out, &mut hits);
                        }
                    }
                    _ => {}
                }
            }
            MdEvent::Text(t) => {
                let style = md_current_style(&open, quote_depth, active_link_url.as_deref());
                let text = t.to_string();
                for (idx, seg) in text.split('\n').enumerate() {
                    if idx > 0 {
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                    if current.is_empty() {
                        if quote_depth > 0 {
                            current.push(Span::styled(
                                "▎ ".repeat(quote_depth),
                                Style::default().fg(theme::warn()),
                            ));
                        }
                        if let Some(prefix) = pending_item_prefix.take() {
                            current.push(Span::styled(
                                prefix,
                                Style::default().fg(theme::assistant()),
                            ));
                        }
                    }
                    if !seg.is_empty() {
                        current.push(Span::styled(seg.to_string(), style));
                    }
                }
            }
            MdEvent::Code(code) => {
                let style = Style::default().fg(theme::tool()).bg(theme::surface());
                current.push(Span::styled(code.to_string(), style));
            }
            // `$…$`: TeX drawn as Unicode, italic (it used to vanish).
            MdEvent::InlineMath(tex) => {
                let style = md_current_style(&open, quote_depth, active_link_url.as_deref())
                    .add_modifier(Modifier::ITALIC);
                current.push(Span::styled(crate::tui::math::to_unicode(&tex), style));
            }
            // `$$…$$`: on its own lines, indented.
            MdEvent::DisplayMath(tex) => {
                if !current.is_empty() {
                    flush_md_render_line(&mut out, &mut hits, &mut current);
                }
                let style = Style::default()
                    .fg(theme::assistant())
                    .add_modifier(Modifier::ITALIC);
                for line in crate::tui::math::to_unicode(&tex).lines() {
                    let line = line.trim();
                    if !line.is_empty() {
                        current.push(Span::styled(format!("    {line}"), style));
                        flush_md_render_line(&mut out, &mut hits, &mut current);
                    }
                }
            }
            MdEvent::SoftBreak | MdEvent::HardBreak => {
                flush_md_render_line(&mut out, &mut hits, &mut current);
            }
            MdEvent::Rule => {
                if !current.is_empty() {
                    flush_md_render_line(&mut out, &mut hits, &mut current);
                }
                out.push(Line::from(Span::styled(
                    "────────────────",
                    Style::default().fg(theme::muted()),
                )));
                hits.push(None);
            }
            MdEvent::Html(html) | MdEvent::InlineHtml(html) => {
                current.push(Span::styled(
                    html.to_string(),
                    Style::default().fg(theme::muted()),
                ));
            }
            MdEvent::FootnoteReference(name) => {
                current.push(Span::styled(
                    format!("[^{}]", name),
                    Style::default().fg(theme::muted()),
                ));
            }
            MdEvent::TaskListMarker(done) => {
                let marker = if done { "[x] " } else { "[ ] " };
                current.push(Span::styled(
                    marker,
                    Style::default().fg(theme::assistant()),
                ));
            }
        }
    }

    if !current.is_empty() {
        flush_md_render_line(&mut out, &mut hits, &mut current);
    }

    // Trailing blank from the last block is not content.
    while out.len() > 1 && out.last().is_some_and(|l| l.spans.is_empty()) {
        out.pop();
        hits.pop();
    }

    if out.is_empty() {
        (vec![Line::default()], vec![None])
    } else {
        // Prose wraps at a comfortable reading width on very wide
        // terminals; code blocks and tables keep the full width.
        wrap_rendered(out, hits, &no_wrap, table_width.min(PROSE_MAX_W))
    }
}

/// Paragraphs wrap at no more than this many columns (lines much longer
/// are hard to read); code and tables are not affected.
pub(crate) const PROSE_MAX_W: usize = 100;

/// Word-wrap rendered lines to `width`, keeping styles. List items and
/// quotes get a hanging indent so continuation lines align with the text.
fn wrap_rendered(
    lines: Vec<Line<'static>>,
    hits: Vec<LineAnswerHit>,
    no_wrap: &[std::ops::Range<usize>],
    width: usize,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let width = width.max(16);
    let mut out = Vec::with_capacity(lines.len());
    let mut out_hits = Vec::with_capacity(hits.len());
    for (i, (line, hit)) in lines.into_iter().zip(hits).enumerate() {
        if no_wrap.iter().any(|r| r.contains(&i)) || line_width(&line) <= width {
            out.push(line);
            out_hits.push(hit);
            continue;
        }
        let indent = hanging_indent(&line);
        for wrapped in wrap_spans(line, width, indent) {
            out.push(wrapped);
            out_hits.push(hit.clone());
        }
    }
    (out, out_hits)
}

fn str_width(s: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(s)
}

fn line_width(line: &Line<'_>) -> usize {
    line.spans.iter().map(|s| str_width(&s.content)).sum()
}

/// Width of leading quote markers and list bullets/numbers on a line.
fn hanging_indent(line: &Line<'_>) -> usize {
    let mut indent = 0;
    for span in &line.spans {
        let t = span.content.as_ref();
        let is_quote = !t.trim().is_empty() && t.trim().chars().all(|c| c == '▎');
        let is_marker = t == "• "
            || t == "[x] "
            || t == "[ ] "
            || (t.ends_with(". ") && t.trim_end_matches(". ").chars().all(|c| c.is_ascii_digit()));
        if is_quote || is_marker {
            indent += str_width(t);
        } else {
            break;
        }
    }
    indent
}

/// Greedy word wrap over styled spans; words longer than a line are split.
fn wrap_spans(line: Line<'static>, width: usize, indent: usize) -> Vec<Line<'static>> {
    let indent = indent.min(width / 2);
    // Split into (text, style) tokens: runs of spaces or runs of non-spaces.
    let mut tokens: Vec<(String, Style)> = Vec::new();
    for span in line.spans {
        let mut cur = String::new();
        let mut cur_space: Option<bool> = None;
        for ch in span.content.chars() {
            let space = ch == ' ';
            if cur_space.is_some_and(|s| s != space) {
                tokens.push((std::mem::take(&mut cur), span.style));
            }
            cur_space = Some(space);
            cur.push(ch);
        }
        if !cur.is_empty() {
            tokens.push((cur, span.style));
        }
    }

    let mut out: Vec<Line<'static>> = Vec::new();
    let mut cur: Vec<Span<'static>> = Vec::new();
    let mut cur_w = 0usize;
    let new_line = |out: &mut Vec<Line<'static>>, cur: &mut Vec<Span<'static>>| {
        out.push(Line::from(std::mem::take(cur)));
    };
    for (text, style) in tokens {
        let is_space = text.starts_with(' ');
        let w = str_width(&text);
        if cur_w + w <= width {
            cur.push(Span::styled(text, style));
            cur_w += w;
            continue;
        }
        if is_space {
            // Break at the space; drop it.
            new_line(&mut out, &mut cur);
            cur.push(Span::raw(" ".repeat(indent)));
            cur_w = indent;
            continue;
        }
        if cur_w > indent {
            new_line(&mut out, &mut cur);
            cur.push(Span::raw(" ".repeat(indent)));
            cur_w = indent;
        }
        // Hard-split words that do not fit on a line of their own.
        let mut piece = String::new();
        for ch in text.chars() {
            let cw = str_width(ch.encode_utf8(&mut [0; 4]));
            if cur_w + str_width(&piece) + cw > width && !piece.is_empty() {
                cur.push(Span::styled(std::mem::take(&mut piece), style));
                new_line(&mut out, &mut cur);
                cur.push(Span::raw(" ".repeat(indent)));
                cur_w = indent;
            }
            piece.push(ch);
        }
        cur_w += str_width(&piece);
        cur.push(Span::styled(piece, style));
    }
    if !cur.is_empty() {
        new_line(&mut out, &mut cur);
    }
    // Drop trailing spaces left at line ends.
    for l in &mut out {
        while l.spans.last().is_some_and(|s| s.content.trim().is_empty()) && l.spans.len() > 1 {
            l.spans.pop();
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn render_markdown_lines(markdown: &str) -> Vec<Line<'static>> {
    render_markdown_lines_with_hits(markdown, false, 80).0
}

fn push_markdown_blank_line_if_needed(out: &mut Vec<Line<'static>>, hits: &mut Vec<LineAnswerHit>) {
    if out.last().is_some_and(|line| line.spans.is_empty()) {
        return;
    }
    out.push(Line::default());
    hits.push(None);
}

#[allow(dead_code)]
fn flush_md_plain(spans: &mut Vec<Span<'static>>, plain: &mut String, base: Style) {
    if !plain.is_empty() {
        spans.push(Span::styled(std::mem::take(plain), base));
    }
}

#[allow(dead_code)]
fn parse_md_inline(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut plain = String::new();
    let mut i = 0usize;

    while i < text.len() {
        let rest = &text[i..];

        if let Some(inner) = rest.strip_prefix("**")
            && let Some(end) = inner.find("**")
        {
            flush_md_plain(&mut spans, &mut plain, base);
            spans.push(Span::styled(
                inner[..end].to_string(),
                base.add_modifier(Modifier::BOLD),
            ));
            i += 2 + end + 2;
            continue;
        }

        if let Some(inner) = rest.strip_prefix("~~")
            && let Some(end) = inner.find("~~")
        {
            flush_md_plain(&mut spans, &mut plain, base);
            spans.push(Span::styled(
                inner[..end].to_string(),
                base.add_modifier(Modifier::CROSSED_OUT),
            ));
            i += 2 + end + 2;
            continue;
        }

        if let Some(inner) = rest.strip_prefix('`')
            && let Some(end) = inner.find('`')
        {
            flush_md_plain(&mut spans, &mut plain, base);
            spans.push(Span::styled(
                inner[..end].to_string(),
                base.fg(theme::tool()).bg(theme::surface()),
            ));
            i += 1 + end + 1;
            continue;
        }

        if let Some(inner) = rest.strip_prefix('*')
            && !rest.starts_with("**")
            && let Some(end) = inner.find('*')
        {
            flush_md_plain(&mut spans, &mut plain, base);
            spans.push(Span::styled(
                inner[..end].to_string(),
                base.add_modifier(Modifier::ITALIC),
            ));
            i += 1 + end + 1;
            continue;
        }

        if let Some(inner) = rest.strip_prefix('_')
            && !rest.starts_with("__")
            && let Some(end) = inner.find('_')
        {
            flush_md_plain(&mut spans, &mut plain, base);
            spans.push(Span::styled(
                inner[..end].to_string(),
                base.add_modifier(Modifier::ITALIC),
            ));
            i += 1 + end + 1;
            continue;
        }

        if let Some(inner) = rest.strip_prefix('[')
            && let Some(label_end) = inner.find("](")
        {
            let after = &inner[label_end + 2..];
            if let Some(url_end) = after.find(')') {
                flush_md_plain(&mut spans, &mut plain, base);
                let label = &inner[..label_end];
                let url = &after[..url_end];
                spans.push(Span::styled(
                    label.to_string(),
                    base.fg(theme::assistant())
                        .add_modifier(Modifier::UNDERLINED),
                ));
                if !url.is_empty() {
                    spans.push(Span::styled(
                        format!(" ({url})"),
                        base.fg(theme::muted()).add_modifier(Modifier::ITALIC),
                    ));
                }
                i += 1 + label_end + 2 + url_end + 1;
                continue;
            }
        }

        let mut iter = rest.char_indices();
        if let Some((_, ch)) = iter.next() {
            plain.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    flush_md_plain(&mut spans, &mut plain, base);
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), base));
    }
    spans
}

#[allow(dead_code)]
fn split_markdown_heading(text: &str) -> Option<(usize, &str)> {
    let level = text.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&level) && text.chars().nth(level) == Some(' ') {
        Some((level, &text[level + 1..]))
    } else {
        None
    }
}

#[allow(dead_code)]
pub(crate) fn parse_md_line(line: &str) -> Line<'static> {
    let base = Style::default().fg(theme::text());
    let trimmed = line.trim_start();
    let leading = &line[..line.len().saturating_sub(trimmed.len())];

    if trimmed.starts_with("```") {
        return Line::from(Span::styled(
            line.to_string(),
            Style::default().fg(theme::muted()),
        ));
    }

    if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-') {
        return Line::from(Span::styled(
            "─".repeat(trimmed.len()),
            Style::default().fg(theme::muted()),
        ));
    }

    if let Some((_heading_level, text)) = split_markdown_heading(trimmed) {
        let mut spans = Vec::new();
        if !leading.is_empty() {
            spans.push(Span::styled(leading.to_string(), base));
        }
        spans.extend(parse_md_inline(
            text,
            Style::default()
                .fg(theme::assistant())
                .add_modifier(Modifier::BOLD),
        ));
        return Line::from(spans);
    }

    if let Some(text) = trimmed.strip_prefix("> ") {
        let mut spans = Vec::new();
        if !leading.is_empty() {
            spans.push(Span::styled(leading.to_string(), base));
        }
        spans.push(Span::styled("▎ ", Style::default().fg(theme::warn())));
        let quoted = if let Some((_level, content)) = split_markdown_heading(text) {
            content
        } else {
            text
        };
        spans.extend(parse_md_inline(
            quoted,
            Style::default()
                .fg(theme::muted())
                .add_modifier(Modifier::ITALIC),
        ));
        return Line::from(spans);
    }

    if let Some(text) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        let mut spans = Vec::new();
        if !leading.is_empty() {
            spans.push(Span::styled(leading.to_string(), base));
        }
        spans.push(Span::styled("• ", Style::default().fg(theme::assistant())));
        spans.extend(parse_md_inline(text, base));
        return Line::from(spans);
    }

    if let Some(dot) = trimmed.find(". ")
        && !trimmed[..dot].is_empty()
        && trimmed[..dot].chars().all(|c| c.is_ascii_digit())
    {
        let mut spans = Vec::new();
        if !leading.is_empty() {
            spans.push(Span::styled(leading.to_string(), base));
        }
        spans.push(Span::styled(
            format!("{}. ", &trimmed[..dot]),
            Style::default().fg(theme::assistant()),
        ));
        spans.extend(parse_md_inline(&trimmed[dot + 2..], base));
        return Line::from(spans);
    }

    Line::from(parse_md_inline(line, base))
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn text_of(lines: &[Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    const TABLE_MD: &str = "\
| Feature | Status | Notes |
| --- | :---: | ---: |
| Streaming reasoning tokens | done | see the thinking chip |
| Landlock sandbox for shell commands | opt-in | Linux only, best-effort on old kernels |
| Windows support | pending | needs a Windows machine to verify |
";

    #[test]
    fn table_lines_fit_requested_width() {
        for width in [80usize, 48, 28] {
            let (lines, _) = render_markdown_lines_with_hits(TABLE_MD, false, width);
            for line in text_of(&lines) {
                assert!(
                    line.chars().count() <= width,
                    "line overflows width {width}: {:?} ({} chars)",
                    line,
                    line.chars().count()
                );
            }
        }
    }

    #[test]
    fn table_renders_header_row_and_separator() {
        let (lines, _) = render_markdown_lines_with_hits(TABLE_MD, false, 80);
        let text = text_of(&lines);
        let header = text
            .iter()
            .find(|l| l.contains("Feature"))
            .expect("header row rendered");
        assert!(header.contains("Notes"), "header cells present: {header:?}");
        assert!(
            text.iter().any(|l| l.starts_with('─')),
            "separator rule under header"
        );
        assert!(
            text.iter()
                .any(|l| l.contains("Streaming reasoning tokens")),
            "body rows still rendered"
        );
        // Gutter labels were removed — no `table`/`row` prefixes.
        assert!(
            !text
                .iter()
                .any(|l| l.starts_with(" table ") || l.starts_with(" row ")),
            "no gutter labels: {text:#?}"
        );
    }

    #[test]
    fn table_without_header_still_renders_body() {
        // Degenerate table (parser can produce empty header cells).
        let md = "| a | b |\n| --- | --- |\n| 1 | 2 |\n";
        let (lines, _) = render_markdown_lines_with_hits(md, false, 40);
        let text = text_of(&lines);
        assert!(text.iter().any(|l| l.contains('1') && l.contains('2')));
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    fn texts(lines: &[Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn long_paragraphs_and_list_items_wrap_with_hanging_indent() {
        let md = "Intro paragraph that is quite long and must wrap across several lines here.\n\n\
                  1. First item text that is also long enough to need wrapping onto a new line.\n\
                  2. Short\n\nAfter the list.";
        let (lines, hits) = render_markdown_lines_with_hits(md, false, 30);
        assert_eq!(lines.len(), hits.len());
        let t = texts(&lines);
        assert!(
            t.iter()
                .all(|l| unicode_width::UnicodeWidthStr::width(l.as_str()) <= 30),
            "{t:#?}"
        );
        let first = t.iter().position(|l| l.starts_with("1. ")).unwrap();
        assert!(t[first + 1].starts_with("   "), "hanging indent: {t:#?}");
        // Blank line after the list, before the next paragraph.
        let after = t.iter().position(|l| l == "After the list.").unwrap();
        assert_eq!(t[after - 1], "", "{t:#?}");
    }

    #[test]
    fn paragraphs_after_a_list_keep_their_spacing() {
        let md = "- a\n- b\n\nOne.\n\nTwo.";
        let t = texts(&render_markdown_lines_with_hits(md, false, 80).0);
        assert_eq!(t, vec!["• a", "• b", "", "One.", "", "Two."]);
    }

    #[test]
    fn code_blocks_are_found_for_copying() {
        let md = "Run this:\n```sh\ncargo test\n```\nthen\n```\nline 1\nline 2\n```";
        assert_eq!(
            code_blocks(md),
            vec!["cargo test".to_string(), "line 1\nline 2".to_string()]
        );
        // An unlabelled block gets a label row too (so it can be copied).
        let t = texts(&render_markdown_lines_with_hits("```\nx\n```", false, 40).0);
        assert!(
            t.iter()
                .any(|l| l.contains("code") && l.contains("/copy code")),
            "{t:#?}"
        );
        // A long block numbers its lines even with numbers off.
        let long: String = (1..=20).map(|i| format!("l{i}\n")).collect();
        let t = texts(&render_markdown_lines_with_hits(&format!("```\n{long}```"), false, 60).0);
        assert!(t.iter().any(|l| l.contains("20 │")), "{t:#?}");
    }

    #[test]
    fn prose_wraps_at_a_reading_width_but_code_does_not() {
        let para = "word ".repeat(60);
        let code = "x".repeat(150);
        let md = format!("{para}\n\n```\n{code}\n```");
        let t = texts(&render_markdown_lines_with_hits(&md, false, 200).0);
        let prose_rows: Vec<&String> = t.iter().filter(|l| l.contains("word")).collect();
        assert!(prose_rows.len() >= 3, "{t:#?}");
        assert!(
            prose_rows.iter().all(|l| l.chars().count() <= PROSE_MAX_W),
            "{t:#?}"
        );
        assert!(
            t.iter().any(|l| l.contains(&code)),
            "code keeps its width: {t:#?}"
        );
    }

    #[test]
    fn math_is_drawn_and_money_is_not_math() {
        let text = |md: &str| -> Vec<String> {
            render_markdown_lines(md)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect()
        };
        let lines = text("The area is $\\pi r^2$ here.");
        assert_eq!(lines, ["The area is π r² here."]);
        let lines = text("It costs $5 and $10 today.");
        assert_eq!(lines, ["It costs $5 and $10 today."]);
        let lines = text("Sum:\n\n$$\\sum_{i=1}^n i$$\n\nend");
        assert!(lines.iter().any(|l| l == "    ∑ᵢ₌₁ⁿ i"), "{lines:?}");
    }

    #[test]
    fn latex_parens_and_brackets_are_math_too() {
        let text = |md: &str| -> Vec<String> {
            render_markdown_lines(md)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect()
        };
        assert_eq!(text("Area \\( \\pi r^2 \\) here."), ["Area π r² here."]);
        let lines = text("Sum:\n\n\\[\n\\sum_{i=1}^n i\n\\]\n\nend");
        assert!(lines.iter().any(|l| l == "    ∑ᵢ₌₁ⁿ i"), "{lines:?}");
        // Code is left alone.
        assert_eq!(
            tex_delimiters("`\\(x\\)` and\n```\n\\(y\\)\n```\n\\(z\\)"),
            "`\\(x\\)` and\n```\n\\(y\\)\n```\n$z$"
        );
    }

    #[test]
    fn code_blocks_are_not_rewrapped() {
        let long = "x".repeat(50);
        let md = format!("```\n{long}\n```");
        let t = texts(&render_markdown_lines_with_hits(&md, false, 20).0);
        assert!(t.iter().any(|l| l.contains(&long)), "{t:#?}");
    }
}
