//! Transcript rendering — Claude Code-style inline output.
//!
//! User: `> text` (muted)
//! Assistant: `● text`, two-space continuation
//! Tool: `● Name(args)` (green ok / red error / muted running), result
//! lines under `  ⎿  ` (dim): summaries, diffs, todo lists, errors
//! Thinking: `✻ Thinking…` (dim italic, collapsed preview)

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use dcode_ai_common::event::QuestionSelection;

use crate::tool_ui;
use crate::tui::app::{
    LineAnswerHit, LineClickHit, line_has_text, prefixed_line, push_transcript_line,
};
use crate::tui::markdown::render_markdown_lines_with_hits;
use crate::tui::render::tool_detail::tool_header_detail_spans;
use crate::tui::render_helpers::{truncate_chars, wrap_text};
use crate::tui::state::{DisplayBlock, TuiSessionState};
use crate::tui::theme;

const DIM: Modifier = Modifier::DIM;
const BOLD: Modifier = Modifier::BOLD;
const ITALIC: Modifier = Modifier::ITALIC;

fn dim() -> Style {
    Style::default().add_modifier(DIM)
}
/// De-emphasised colour for reasoning/thinking text (follows the theme).
fn thinking_grey() -> Color {
    theme::muted()
}

/// Whether the active theme is meant for a light background.
fn theme_is_light() -> bool {
    theme::is_light()
}

/// Diff background tints from the active theme (`Color::Reset` = none).
pub(crate) fn diff_add_bg() -> Color {
    theme::diff_add()
}
pub(crate) fn diff_del_bg() -> Color {
    theme::diff_del()
}

/// Index of the first line of a unified diff within a tool-output `detail`,
/// or `None` when there's no diff. Recognizes `git diff` headers, `---`/`+++`
/// file markers, and bare `@@` hunk headers.
fn diff_body_line_index(detail: &str) -> Option<usize> {
    detail
        .lines()
        .position(|l| l.starts_with("@@ ") || l.starts_with("--- ") || l.starts_with("diff "))
}

/// Derive a syntect language token from a file path's extension, e.g.
/// `src/foo.rs` → `rs`. Returns `None` when there's no usable extension.
fn lang_from_path_ext(path: &str) -> Option<String> {
    std::path::Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_string())
}

/// Parse a `@@ -old[,n] +new[,m] @@` hunk header into
/// `(old_start, new_start, max_line_seen)`. Returns `None` for non-headers.
fn parse_hunk_header(s: &str) -> Option<(usize, usize, usize)> {
    let body = s.strip_prefix("@@ ")?;
    let end = body.find(" @@")?;
    let mut parts = body[..end].split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let pair = |p: &str| -> (usize, usize) {
        let mut it = p.split(',');
        let start = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let count = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
        (start, count)
    };
    let (os, oc) = pair(old);
    let (ns, nc) = pair(new);
    Some((os, ns, (os + oc).max(ns + nc)))
}

/// Render a unified diff Codex-style: a right-aligned line-number gutter, a
/// `+`/`-`/` ` sign column, green/red foreground over subtle background tints,
/// and `⋮` separators between hunks. Caps output at `max_preview` rendered
/// lines with a fold hint, matching the rest of the tool-output preview model.
fn render_unified_diff(
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    diff: &str,
    width: usize,
    max_preview: usize,
    lang: Option<&str>,
) {
    // Pre-scan hunk headers so the gutter width fits the widest line number.
    let mut max_line = 1usize;
    for l in diff.lines() {
        if let Some((_, _, m)) = parse_hunk_header(l) {
            max_line = max_line.max(m);
        }
    }
    let gutter_w = max_line.to_string().len().max(2);

    let mut old_ln = 0usize;
    let mut new_ln = 0usize;
    let mut first_hunk = true;
    let mut shown = 0usize;
    let mut total = 0usize;
    // Stateful highlighter, reset at each hunk boundary so syntect parser state
    // (multi-line strings/comments) carries correctly within a hunk but doesn't
    // leak across the `⋮` gaps.
    let mut hl = lang.and_then(crate::tui::markdown::DiffHighlighter::new);

    for raw in diff.lines() {
        // The block header already names the file; skip diff file headers.
        if raw.starts_with("--- ")
            || raw.starts_with("+++ ")
            || raw.starts_with("diff ")
            || raw.starts_with("index ")
        {
            continue;
        }
        if let Some((os, ns, _)) = parse_hunk_header(raw) {
            old_ln = os;
            new_ln = ns;
            hl = lang.and_then(crate::tui::markdown::DiffHighlighter::new);
            if !first_hunk {
                total += 1;
                if shown < max_preview {
                    push_transcript_line(
                        lines,
                        hits,
                        Line::from(Span::styled(
                            format!("{RESULT_INDENT} {:>gutter_w$} ⋮", ""),
                            dim(),
                        )),
                        None,
                    );
                    shown += 1;
                }
            }
            first_hunk = false;
            continue;
        }

        let first = raw.chars().next().unwrap_or(' ');
        let (sign, content, fg, bg, num) = if first == '+' {
            let n = new_ln;
            new_ln += 1;
            ('+', &raw[1..], theme::success(), Some(diff_add_bg()), n)
        } else if first == '-' {
            let n = old_ln;
            old_ln += 1;
            ('-', &raw[1..], theme::error(), Some(diff_del_bg()), n)
        } else {
            let c = raw.strip_prefix(' ').unwrap_or(raw);
            let n = new_ln;
            old_ln += 1;
            new_ln += 1;
            (' ', c, theme::muted(), None, n)
        };

        total += 1;
        if shown >= max_preview {
            continue;
        }

        // On light themes the pastel background carries the add/delete signal,
        // so content uses a dark foreground; the sign char keeps green/red.
        let content_fg = if bg.is_some() && theme_is_light() {
            theme::text()
        } else {
            fg
        };
        let mut sign_style = Style::default().fg(fg);
        let mut content_style = Style::default().fg(content_fg);
        if let Some(b) = bg {
            sign_style = sign_style.bg(b);
            content_style = content_style.bg(b);
        }
        let num_str = format!("{num:>gutter_w$}");
        // Result indent + gutter + " " + sign char.
        let prefix_cols = RESULT_INDENT.len() + gutter_w + 2;
        let avail = width.saturating_sub(prefix_cols).max(8);
        let wrapped = wrap_text(content, avail);

        // Feed every content line to the stateful highlighter so syntect parser
        // state stays in sync even for lines we render plain (wrapped). Use the
        // highlighted spans only when the line fits on one row. The diff
        // add/delete signal stays on the background tint + sign char; deletes get
        // a DIM overlay like Codex.
        let hl_spans = hl.as_mut().map(|h| h.line(content));
        let syntax_spans = if wrapped.len() == 1 && !content.trim().is_empty() {
            hl_spans.filter(|s| !s.is_empty())
        } else {
            None
        };

        if let Some(syn) = syntax_spans {
            let mut row_spans = vec![
                Span::styled(format!("{RESULT_INDENT}{num_str} "), dim()),
                Span::styled(sign.to_string(), sign_style),
            ];
            for (st, text) in syn {
                let mut s = st;
                if let Some(b) = bg {
                    s = s.bg(b);
                }
                if first == '-' {
                    s = s.add_modifier(DIM);
                }
                row_spans.push(Span::styled(text, s));
            }
            push_transcript_line(lines, hits, Line::from(row_spans), None);
            shown += 1;
        } else {
            for (i, wl) in wrapped.into_iter().enumerate() {
                if shown >= max_preview {
                    break;
                }
                let row = if i == 0 {
                    Line::from(vec![
                        Span::styled(format!("{RESULT_INDENT}{num_str} "), dim()),
                        Span::styled(sign.to_string(), sign_style),
                        Span::styled(wl, content_style),
                    ])
                } else {
                    Line::from(vec![
                        Span::styled(format!("{RESULT_INDENT}{:gutter_w$}  ", ""), dim()),
                        Span::styled(wl, content_style),
                    ])
                };
                push_transcript_line(lines, hits, row, None);
                shown += 1;
            }
        }
    }

    if total > shown {
        push_transcript_line(
            lines,
            hits,
            Line::from(Span::styled(
                format!(
                    "{RESULT_INDENT}… +{} lines (ctrl+o to expand)",
                    total - shown
                ),
                dim(),
            )),
            None,
        );
    }
}

/// Render a range of committed blocks into styled lines for flushing to
/// terminal scrollback via `insert_before`. Uses a temporary state view
/// that skips streaming content.
pub(crate) fn render_blocks_range(
    state: &TuiSessionState,
    start: usize,
    end: usize,
    width: u16,
) -> Vec<Line<'static>> {
    render_blocks_range_with_hits(state, start, end, width).0
}

/// `render_blocks_range`, with each row's click action (code blocks carry
/// their source to copy).
pub(crate) fn render_blocks_range_with_hits(
    state: &TuiSessionState,
    start: usize,
    end: usize,
    width: u16,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let w = width.max(20) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut hits: Vec<LineAnswerHit> = Vec::new();
    // A long history (resume): render slices on every core — markdown and
    // syntax colours for a thousand messages take a second on one.
    let n = end.saturating_sub(start);
    let groups = &step_groups(state, start, end);
    let cores = std::thread::available_parallelism()
        .map(|c| c.get())
        .unwrap_or(1);
    if n >= 128 && cores > 1 {
        let per = n.div_ceil(cores);
        let parts: Vec<(Vec<Line<'static>>, Vec<LineAnswerHit>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (start..end)
                .step_by(per)
                .map(|from| {
                    let to = (from + per).min(end);
                    scope.spawn(move || {
                        let (mut l, mut h) = (Vec::new(), Vec::new());
                        for idx in from..to {
                            match groups.get(&idx) {
                                None => {
                                    render_block(&state.blocks[idx], idx, state, w, &mut l, &mut h)
                                }
                                Some(g) => render_group(g, state, w, &mut l, &mut h),
                            }
                        }
                        (l, h)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        for (l, h) in parts {
            lines.extend(l);
            hits.extend(h);
        }
    } else {
        for (offset, block) in state.blocks[start..end].iter().enumerate() {
            let idx = start + offset;
            match groups.get(&idx) {
                None => render_block_cached(block, idx, state, w, &mut lines, &mut hits),
                Some(g) => render_group(g, state, w, &mut lines, &mut hits),
            }
        }
    }
    collapse_blank_runs(lines, hits)
}

/// A step that belongs in a group: a finished look at the code, folded.
fn groupable(state: &TuiSessionState, b: &DisplayBlock) -> bool {
    matches!(b, DisplayBlock::ToolDone { name, call_id, ok: true, .. }
        if group_key(b).is_some() && state.folds_into_group(call_id, name))
}

/// Steps with the same key go into one group: looks at the code together,
/// and calls of the same connected tool and operation.
fn group_key(b: &DisplayBlock) -> Option<String> {
    let (DisplayBlock::ToolDone { name, input, .. }
    | DisplayBlock::ToolRunning { name, input, .. }) = b
    else {
        return None;
    };
    if step_kind(name).is_some() {
        return Some(String::new());
    }
    dcode_ai_core::mcp_label::title(name, &serde_json::from_str(input).unwrap_or_default())
}

/// Draws nothing, so it doesn't end a run of steps.
fn draws_nothing(b: &DisplayBlock) -> bool {
    matches!(b, DisplayBlock::ApprovalResolved { approved: true, .. })
}

#[derive(Clone, Copy, PartialEq)]
enum StepKind {
    Read,
    Search,
    List,
    Lookup,
}

fn step_kind(name: &str) -> Option<StepKind> {
    Some(match name {
        "Read" | "read_file" => StepKind::Read,
        "Grep" | "search" | "search_code" | "Glob" => StepKind::Search,
        "List" | "list_directory" => StepKind::List,
        "code_intel" | "code_intel_tool" => StepKind::Lookup,
        _ => return None,
    })
}

/// Runs of two or more steps that go together among blocks `start..end`: the first
/// one's index has the run's members, the others an empty list (not drawn).
fn step_groups(
    state: &TuiSessionState,
    start: usize,
    end: usize,
) -> std::collections::HashMap<usize, Vec<usize>> {
    let mut out = std::collections::HashMap::new();
    if state.focus_view {
        return out;
    }
    let mut run: Vec<usize> = Vec::new();
    let mut close = |run: &mut Vec<usize>| {
        if run.len() > 1 {
            for &i in &run[1..] {
                out.insert(i, Vec::new());
            }
            out.insert(run[0], std::mem::take(run));
        }
        run.clear();
    };
    for i in start..end.min(state.blocks.len()) {
        let b = &state.blocks[i];
        if groupable(state, b) {
            if run
                .last()
                .is_some_and(|&l| group_key(&state.blocks[l]) != group_key(b))
            {
                close(&mut run);
            }
            run.push(i);
        } else if !draws_nothing(b) {
            close(&mut run);
        }
    }
    close(&mut run);
    out
}

/// Where to stop flushing blocks to the scrollback (`flushed..target` are
/// ready): before a run of steps at the end that may still grow.
pub(crate) fn hold_open_group(state: &TuiSessionState, flushed: usize, target: usize) -> usize {
    // The run's key; before the first step is seen, the running one's.
    let mut key = None;
    // Something that ends the run already follows it.
    if let Some(next) = state.blocks.get(target) {
        key = group_key(next).filter(|_| matches!(next, DisplayBlock::ToolRunning { .. }));
        if key.is_none() {
            return target;
        }
    }
    let mut at = target;
    for i in (flushed..target).rev() {
        let b = &state.blocks[i];
        if groupable(state, b) {
            let k = group_key(b);
            if key.is_some() && key != k {
                break;
            }
            key = k;
            at = i;
        } else if !draws_nothing(b) {
            break;
        }
    }
    at
}

/// `● Read 6 files, searched 3 times` and what they were.
fn render_group(
    members: &[usize],
    state: &TuiSessionState,
    w: usize,
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
) {
    if members.is_empty() {
        return;
    }
    if let DisplayBlock::ToolDone { name, input, .. } = &state.blocks[members[0]]
        && name.starts_with("mcp__")
    {
        let value = serde_json::from_str(input).unwrap_or_default();
        let head = format!("{} ×{}", tool_ui::call_label(name, &value), members.len());
        let (mut ids, mut briefs) = (Vec::new(), Vec::new());
        for &i in members {
            if let DisplayBlock::ToolDone {
                name,
                input,
                call_id,
                ..
            } = &state.blocks[i]
            {
                ids.push(call_id.clone());
                briefs.push(tool_ui::preview_from_display_input(name, input));
            }
        }
        let what = dcode_ai_core::mcp_label::join_briefs(&briefs);
        let checked = ids.iter().any(|id| state.auto_checked.contains(id));
        push_group(head, what, checked, ids, w, lines, hits);
        return;
    }
    let mut ids = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut files = std::collections::HashSet::new();
    let (mut searches, mut lists, mut lookups) = (0, 0, 0);
    for &i in members {
        let DisplayBlock::ToolDone {
            name,
            call_id,
            input,
            ..
        } = &state.blocks[i]
        else {
            continue;
        };
        ids.push(call_id.clone());
        let path = crate::tui::render::tool_detail::tool_input_path(name, input);
        let short = |p: &str| {
            let t = p.trim_end_matches(['/', '\\']);
            t.rsplit(['/', '\\']).next().unwrap_or(t).to_string()
        };
        let what = match step_kind(name) {
            Some(StepKind::Read) => {
                let p = path.unwrap_or_else(|| call_id.clone());
                let what = short(&p);
                files.insert(p);
                what
            }
            Some(StepKind::List) => {
                lists += 1;
                format!("{}/", short(path.as_deref().unwrap_or(".")))
            }
            kind => {
                if kind == Some(StepKind::Lookup) {
                    lookups += 1;
                } else {
                    searches += 1;
                }
                let v: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
                ["pattern", "query", "symbol", "name"]
                    .iter()
                    .find_map(|k| v[*k].as_str())
                    .map(|p| format!("“{}”", truncate_chars(p, 24)))
                    .unwrap_or_default()
            }
        };
        if !what.is_empty() && !names.contains(&what) {
            names.push(what);
        }
    }
    let mut parts = Vec::new();
    if !files.is_empty() {
        parts.push(format!("read {}", count_noun(files.len(), "file", "files")));
    }
    if searches > 0 {
        parts.push(format!(
            "searched {}",
            count_noun(searches, "time", "times")
        ));
    }
    if lists > 0 {
        parts.push(format!("listed {}", count_noun(lists, "folder", "folders")));
    }
    if lookups > 0 {
        parts.push(format!(
            "looked up {}",
            count_noun(lookups, "symbol", "symbols")
        ));
    }
    let mut head = parts.join(", ");
    if let Some(c) = head.get(..1) {
        head = format!("{}{}", c.to_uppercase(), &head[1..]);
    }
    push_group(head, names.join(", "), false, ids, w, lines, hits);
}

/// A group's two lines: what ran, and on what.
fn push_group(
    head: String,
    what: String,
    checked: bool,
    ids: Vec<String>,
    w: usize,
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
) {
    let open = Some(LineClickHit::OpenGroup(ids));
    push_transcript_line(lines, hits, Line::default(), None);
    let mut header = vec![
        bullet(theme::success()),
        Span::styled(head, Style::default().fg(theme::text()).add_modifier(BOLD)),
    ];
    if checked {
        header.push(Span::styled(CHECKED, dim()));
    }
    push_transcript_line(lines, hits, Line::from(header), open.clone());
    // In a narrow pane the names matter more than the hint.
    let hint = if w < 60 {
        " (ctrl+o)"
    } else {
        " (ctrl+o to expand)"
    };
    push_transcript_line(
        lines,
        hits,
        result_line(
            true,
            vec![
                Span::styled(
                    truncate_chars(&what, w.saturating_sub(8 + hint.len())),
                    Style::default().fg(theme::muted()),
                ),
                Span::styled(hint, dim()),
            ],
        ),
        open,
    );
}

/// For a width-resize reflow, return the first block index to re-emit so the
/// restored scrollback stays within `max_rows` rendered rows. Walks backward
/// from the transcript tail (newest first), mirroring Codex's row-capped reflow:
/// older blocks beyond the cap are dropped from scrollback but kept in memory
/// for the transcript overlay. Returns 0 when everything fits (or there are no
/// blocks), so small transcripts behave exactly as before.
pub(crate) fn reflow_start_block(state: &TuiSessionState, width: u16, max_rows: usize) -> usize {
    let n = state.blocks.len();
    let mut rows = 0usize;
    let mut start = n;
    while start > 0 {
        let candidate = start - 1;
        rows += render_blocks_range(state, candidate, start, width).len();
        // Always include this block (so the newest block shows even if it alone
        // exceeds the cap), then stop once we've crossed the row budget.
        start = candidate;
        if rows > max_rows {
            break;
        }
    }
    start
}

/// Live-pane transcript: blocks not yet flushed to terminal scrollback, plus
/// streaming output. The dashboard has no scrollback, so it renders every
/// block from the start.
pub(crate) fn transcript_lines_and_hits(
    state: &TuiSessionState,
    width: u16,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let start = if state.view_mode == crate::tui::state::ViewMode::Dashboard {
        0
    } else {
        state.flushed_block_count
    };
    transcript_lines_and_hits_from(state, width, start)
}

pub(crate) fn transcript_lines_and_hits_from(
    state: &TuiSessionState,
    width: u16,
    start: usize,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let w = width.max(20) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut hits: Vec<LineAnswerHit> = Vec::new();

    let start = start.min(state.blocks.len());
    let groups = step_groups(state, start, state.blocks.len());
    for (offset, block) in state.blocks[start..].iter().enumerate() {
        let idx = start + offset;
        match groups.get(&idx) {
            None => render_block_cached(block, idx, state, w, &mut lines, &mut hits),
            Some(g) => render_group(g, state, w, &mut lines, &mut hits),
        }
    }

    // ── Streaming thinking ── `✻ Thinking…` with the last few lines.
    if let Some(thinking) = &state.streaming_thinking
        && !thinking.is_empty()
    {
        let think_style = Style::default().fg(thinking_grey()).add_modifier(ITALIC);
        push_transcript_line(&mut lines, &mut hits, Line::default(), None);
        push_transcript_line(
            &mut lines,
            &mut hits,
            Line::from(Span::styled("✻ Thinking…", think_style)),
            Some(LineClickHit::ToggleThinking),
        );
        let wrapped = wrap_text(thinking, w.saturating_sub(4));
        let shown = if state.thinking_expanded {
            wrapped.len()
        } else {
            6
        };
        let start = wrapped.len().saturating_sub(shown);
        for text_line in wrapped.iter().skip(start) {
            push_transcript_line(
                &mut lines,
                &mut hits,
                Line::from(Span::styled(format!("  {text_line}"), think_style)),
                None,
            );
        }
    }

    // ── Streaming assistant ── identical styling to the finalized block so
    // there's no visual jump when generation completes.
    if let Some(stream) = &state.streaming_assistant
        && !strip_wrapper_lines(stream).trim().is_empty()
    {
        let stream = strip_wrapper_lines(stream);
        let (md_lines, md_hits) = streaming_lines(state, &stream, w.saturating_sub(3));
        if !md_lines.is_empty() {
            push_transcript_line(&mut lines, &mut hits, Line::default(), None);
        }
        for (i, (md_line, md_hit)) in md_lines.into_iter().zip(md_hits).enumerate() {
            let prefix = if i == 0 {
                bullet(theme::text())
            } else {
                Span::raw("  ")
            };
            push_transcript_line(
                &mut lines,
                &mut hits,
                prefixed_line(prefix, md_line),
                md_hit,
            );
        }
    }

    // ── Empty state ──
    if lines.is_empty() {
        push_transcript_line(&mut lines, &mut hits, Line::default(), None);
    }

    let (lines, mut hits) = collapse_blank_runs(lines, hits);

    for (i, hit) in hits.iter_mut().enumerate() {
        if hit.is_some() {
            continue;
        }
        if let Some(line) = lines.get(i) {
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            if let Some(url) = extract_first_url(&text) {
                *hit = Some(LineClickHit::OpenLink(url));
            } else if let Some((path, line)) = extract_first_file(&text, &state.workspace_root) {
                *hit = Some(LineClickHit::OpenFile(path, line));
            }
        }
    }

    (lines, hits)
}

/// Feeds `Debug` output straight into a hasher (no allocation).
struct HashWriter<'a>(&'a mut std::collections::hash_map::DefaultHasher);

impl std::fmt::Write for HashWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        use std::hash::Hasher;
        self.0.write(s.as_bytes());
        Ok(())
    }
}

/// Everything a finished block's rendering depends on.
fn block_key(block: &DisplayBlock, idx: usize, state: &TuiSessionState, w: usize) -> u64 {
    use std::fmt::Write as _;
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let _ = write!(HashWriter(&mut h), "{block:?}");
    (idx, w, state.code_line_numbers, state.thinking_expanded).hash(&mut h);
    theme::current().name.hash(&mut h);
    state.collapsed_assistant_blocks.contains(&idx).hash(&mut h);
    if let DisplayBlock::ToolDone { call_id, name, .. } = block {
        state.auto_checked.contains(call_id).hash(&mut h);
        if name == "run_script" {
            script_calls(state, idx, call_id).hash(&mut h);
        }
    }
    match block {
        DisplayBlock::ToolDone { call_id, name, .. } => state
            .is_tool_block_collapsed_for(call_id, name)
            .hash(&mut h),
        DisplayBlock::Question(q) => {
            let _ = write!(
                HashWriter(&mut h),
                "{:?}",
                state.answered_questions.get(&q.question_id)
            );
        }
        _ => {}
    }
    h.finish()
}

/// Rendered lines of finished blocks, by index (re-rendering markdown and
/// syntax colours for the whole history on every streamed word made long
/// sessions — and the dashboard, which draws everything — lag).
type RenderedBlock = (u64, Vec<Line<'static>>, Vec<LineAnswerHit>);

thread_local! {
    static BLOCK_CACHE: std::cell::RefCell<std::collections::HashMap<usize, RenderedBlock>> =
        Default::default();
}

fn render_block_cached(
    block: &DisplayBlock,
    idx: usize,
    state: &TuiSessionState,
    w: usize,
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
) {
    // Animated or still changing: always fresh.
    if matches!(
        block,
        DisplayBlock::ToolRunning { .. } | DisplayBlock::ApprovalPending(_)
    ) {
        render_block(block, idx, state, w, lines, hits);
        return;
    }
    let key = block_key(block, idx, state, w);
    let hit = BLOCK_CACHE.with(|c| {
        c.borrow().get(&idx).and_then(|(k, l, h)| {
            (*k == key).then(|| {
                lines.extend(l.iter().cloned());
                hits.extend(h.iter().cloned());
            })
        })
    });
    if hit.is_some() {
        return;
    }
    let (mut l, mut h) = (Vec::new(), Vec::new());
    render_block(block, idx, state, w, &mut l, &mut h);
    lines.extend(l.iter().cloned());
    hits.extend(h.iter().cloned());
    BLOCK_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        // Blocks shrank (/clear, /new): forget what's gone.
        if c.len() > state.blocks.len() + 64 {
            let n = state.blocks.len();
            c.retain(|i, _| *i < n);
        }
        c.insert(idx, (key, l, h));
    });
}

/// `● ` in `color` — the Claude-style item bullet.
fn bullet(color: Color) -> Span<'static> {
    Span::styled("● ", Style::default().fg(color))
}

thread_local! {
    /// The streamed reply's finished part, rendered: (source, width, line
    /// numbers) → lines. Re-rendered only when a finished line is added.
    #[allow(clippy::type_complexity)]
    static STREAM_CACHE: std::cell::RefCell<Option<(String, usize, bool, Vec<Line<'static>>, Vec<LineAnswerHit>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The streamed reply as shown: its finished lines (as many as the pacing
/// reveals) rendered as Markdown once each time one is added, then the
/// unfinished line on its own — plain inside an open code block — so it
/// isn't re-parsed with everything before it on every frame.
fn streaming_lines(
    state: &TuiSessionState,
    stream: &str,
    width: usize,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    let shown = match &state.stream_pacer {
        Some(p) if !crate::tui::motion::reduced() => p.shown,
        _ => usize::MAX,
    };
    let (done, partial) = crate::tui::stream_pacing::split_shown(stream, shown);
    let numbers = state.code_line_numbers;
    let (mut lines, mut hits) = if done.trim().is_empty() {
        (Vec::new(), Vec::new())
    } else {
        STREAM_CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if let Some((src, w, n, l, h)) = c.as_ref()
                && src == done
                && *w == width
                && *n == numbers
            {
                return (l.clone(), h.clone());
            }
            let (l, h) = render_markdown_lines_with_hits(done, numbers, width);
            *c = Some((done.to_string(), width, numbers, l.clone(), h.clone()));
            (l, h)
        })
    };
    if let Some(partial) = partial.filter(|p| !p.trim().is_empty()) {
        let open_fence = done
            .lines()
            .filter(|l| l.trim_start().starts_with("```"))
            .count()
            % 2
            == 1;
        if open_fence {
            for row in wrap_text(partial, width.max(1)) {
                lines.push(Line::from(Span::styled(
                    row,
                    Style::default().fg(theme::text()),
                )));
                hits.push(None);
            }
        } else {
            let (l, h) = render_markdown_lines_with_hits(partial, numbers, width);
            lines.extend(l);
            hits.extend(h);
        }
    }
    (lines, hits)
}

/// Blink phase for a running tool's bullet (Claude's ● flashes while a tool
/// works): on for 600 ms, off for 600 ms. Always on in tests.
pub(crate) fn tool_blink_on() -> bool {
    if cfg!(test) || crate::tui::motion::reduced() {
        return true;
    }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    (ms / 600).is_multiple_of(2)
}

/// Whether any of the newest blocks is a tool still running (so the
/// transcript must redraw to animate its bullet).
pub(crate) fn has_running_tool(state: &TuiSessionState) -> bool {
    state
        .blocks
        .iter()
        .rev()
        .take(64)
        .any(|b| matches!(b, DisplayBlock::ToolRunning { .. }))
}

/// A `spawn_subagent` call that started its agent in the background.
fn is_background_spawn(name: &str, detail: &str) -> bool {
    name == "spawn_subagent"
        && detail.starts_with("Agent ")
        && detail
            .lines()
            .next()
            .is_some_and(|l| l.contains(" started in the background"))
}

/// Indent of result lines under a tool header (`  ⎿  `).
const RESULT_INDENT: &str = "     ";

/// First result line: `  ⎿  text`; later lines indent to match.
fn result_line(first: bool, spans: Vec<Span<'static>>) -> Line<'static> {
    let lead = if first { "  ⎿  " } else { RESULT_INDENT };
    let mut out = vec![Span::styled(lead, dim())];
    out.extend(spans);
    Line::from(out)
}

/// Plural-aware `N thing(s)`.
fn count_noun(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One-line summary of a finished tool call, shown when its output is
/// collapsed (or as the first result line).
fn tool_result_summary(name: &str, detail: &str) -> String {
    let n = detail.lines().count();
    match name {
        "read_file" => format!("Read {}", count_noun(n, "line", "lines")),
        "list_directory" => format!("Listed {}", count_noun(n, "path", "paths")),
        "search" | "search_code" => format!("Found {}", count_noun(n, "line", "lines")),
        "fetch_url" => format!("Fetched {}", count_noun(n, "line", "lines")),
        "web_search" => "Searched the web".to_string(),
        "git_status" | "git_diff" => count_noun(n, "line", "lines"),
        _ => {
            let first = detail.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            if first.is_empty() {
                "(No content)".to_string()
            } else {
                first.trim().to_string()
            }
        }
    }
}

/// `Updated path with N additions and M removals` for an edit diff.
fn edit_summary(path: &str, adds: usize, dels: usize) -> String {
    let mut s = format!("Updated {path}");
    if adds > 0 || dels > 0 {
        s.push_str(" with ");
        let mut parts = Vec::new();
        if adds > 0 {
            parts.push(count_noun(adds, "addition", "additions"));
        }
        if dels > 0 {
            parts.push(count_noun(dels, "removal", "removals"));
        }
        s.push_str(&parts.join(" and "));
    }
    s
}

/// Marks a call auto mode's safety check let run.
const CHECKED: &str = "  ✓ checked";

/// How many calls a finished script (block `idx`) made, and how many failed.
fn script_calls(state: &TuiSessionState, idx: usize, id: &str) -> (usize, usize) {
    let prefix = format!("{id}.");
    state.blocks[(idx + 1).min(state.blocks.len())..]
        .iter()
        .take_while(|b| !matches!(b, DisplayBlock::User(_)))
        .fold((0, 0), |(n, failed), b| match b {
            DisplayBlock::ToolDone { call_id, ok, .. } if call_id.starts_with(&prefix) => {
                (n + 1, failed + usize::from(!ok))
            }
            _ => (n, failed),
        })
}

/// `Script done · 3 calls · all ok`, and what it printed when that is short.
fn script_summary((calls, failed): (usize, usize), detail: &str) -> String {
    let mut s = "Script done".to_string();
    if calls > 0 {
        s.push_str(&format!(" · {}", count_noun(calls, "call", "calls")));
        s.push_str(&match failed {
            0 => " · all ok".to_string(),
            n => format!(" · {n} failed"),
        });
    }
    let mut lines = detail.lines().filter(|l| !l.trim().is_empty());
    if let (Some(only), None) = (lines.next(), lines.next())
        && only.chars().count() <= 60
        && !only.starts_with("(script finished;")
    {
        s.push_str(&format!(" · {}", only.trim()));
    }
    s
}

/// `Name(args)` header spans in plain text (Claude style: no colouring of
/// the arguments); `Server · tool · what` for connected tools.
fn tool_header(name: &str, input: &str, dot: Color, w: usize) -> Line<'static> {
    if name.starts_with("mcp__") {
        let value = serde_json::from_str(input).unwrap_or_default();
        let mut spans = vec![
            bullet(dot),
            Span::styled(
                tool_ui::call_label(name, &value),
                Style::default().fg(theme::text()).add_modifier(BOLD),
            ),
        ];
        let what = tool_ui::preview_from_value(name, &value);
        if !what.is_empty() {
            let budget = w.saturating_sub(spans_width(&spans) + 3).max(8);
            spans.push(Span::styled(
                format!(" · {}", truncate_chars(&what, budget)),
                Style::default().fg(theme::text()),
            ));
        }
        return Line::from(spans);
    }
    let ui = tool_ui::metadata(name);
    let mut spans = vec![
        bullet(dot),
        Span::styled(
            ui.label,
            Style::default().fg(theme::text()).add_modifier(BOLD),
        ),
    ];
    // File tools name their file; everything else shows its main argument.
    let args: String = crate::tui::render::tool_detail::tool_input_path(name, input)
        .unwrap_or_else(|| {
            tool_header_detail_spans(name, input)
                .iter()
                .map(|s| s.content.as_ref())
                .collect()
        });
    let args = args.trim();
    if !args.is_empty() {
        let budget = w.saturating_sub(spans_width(&spans) + 2).max(8);
        spans.push(Span::styled(
            format!("({})", truncate_chars(args, budget)),
            Style::default().fg(theme::text()),
        ));
    }
    Line::from(spans)
}

fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

/// `update_plan` output (`[x] done`, `[~] doing`, `[ ] todo`) as a
/// Claude-style checklist.
fn render_todos(
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
    detail: &str,
    w: usize,
) {
    let mut first = true;
    for raw in detail.lines() {
        let t = raw.trim();
        let (mark, text, style) = if let Some(rest) = t.strip_prefix("[x]") {
            (
                "☒ ",
                rest,
                Style::default()
                    .fg(theme::muted())
                    .add_modifier(Modifier::CROSSED_OUT),
            )
        } else if let Some(rest) = t.strip_prefix("[~]") {
            (
                "☐ ",
                rest,
                Style::default().fg(theme::accent()).add_modifier(BOLD),
            )
        } else if let Some(rest) = t.strip_prefix("[ ]") {
            ("☐ ", rest, Style::default().fg(theme::text()))
        } else {
            continue;
        };
        let text = truncate_chars(text.trim(), w.saturating_sub(10));
        push_transcript_line(
            lines,
            hits,
            result_line(
                first,
                vec![
                    Span::styled(mark, style.remove_modifier(Modifier::CROSSED_OUT)),
                    Span::styled(text, style),
                ],
            ),
            None,
        );
        first = false;
    }
    if first {
        push_transcript_line(
            lines,
            hits,
            result_line(true, vec![Span::styled("(no todos)", dim())]),
            None,
        );
    }
}

/// Tags some models wrap tool output in and then write into their reply as
/// text (`<retrieval_document>` … `</retrieval_document>`).
const WRAPPER_TAGS: &[&str] = &[
    "retrieval_document",
    "function_results",
    "function_calls",
    "search_results",
    "search_result",
    "document",
    "documents",
    "document_content",
    "result",
    "results",
];

/// Whether `line` is nothing but one of those tags (open, close, or with
/// attributes): `<retrieval_document>`, `</function_results>`, `<document index="1">`.
fn is_wrapper_tag_line(line: &str) -> bool {
    let t = line.trim();
    let Some(inner) = t.strip_prefix('<').and_then(|r| r.strip_suffix('>')) else {
        return false;
    };
    let inner = inner.strip_prefix('/').unwrap_or(inner);
    let name = inner
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("");
    WRAPPER_TAGS.contains(&name)
}

/// The reply without lines that are only wrapper markup (outside code
/// fences, where such tags are an example the user may want to see).
pub(crate) fn strip_wrapper_lines(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('<') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut fence = false;
    let mut dropped = false;
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| {
            if l.trim_start().starts_with("```") {
                fence = !fence;
                return true;
            }
            let drop = !fence && is_wrapper_tag_line(l);
            dropped |= drop;
            !drop
        })
        .collect();
    if !dropped {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(kept.join("\n"))
}

/// `/focus`: only your prompts, the replies, and what needs you (approvals,
/// questions, errors) stay; tool calls, thinking and status lines go.
pub(crate) fn hidden_in_focus(block: &DisplayBlock) -> bool {
    matches!(
        block,
        DisplayBlock::ToolRunning { .. }
            | DisplayBlock::ToolDone { .. }
            | DisplayBlock::Thinking(_)
            | DisplayBlock::System(_)
            | DisplayBlock::Notice { .. }
            | DisplayBlock::TurnSummary { .. }
            | DisplayBlock::AgentsLaunched { .. }
            | DisplayBlock::ApprovalResolved { .. }
    )
}

fn render_block(
    block: &DisplayBlock,
    idx: usize,
    state: &TuiSessionState,
    w: usize,
    lines: &mut Vec<Line<'static>>,
    hits: &mut Vec<LineAnswerHit>,
) {
    if state.focus_view && hidden_in_focus(block) {
        return;
    }
    match block {
        DisplayBlock::User(content) => {
            // `> prompt`, bold on a soft band, so your turns stand out.
            push_transcript_line(lines, hits, Line::default(), None);
            let style = Style::default().fg(theme::text()).add_modifier(BOLD);
            let mark = Style::default().fg(theme::accent()).add_modifier(BOLD);
            let mut first_row = true;
            // `/dive …` as typed, not the page of instructions it stands for.
            let dive = content
                .strip_prefix(dcode_ai_core::dive::DIVE_PROMPT)
                .map(|t| format!("/dive {}", t.trim_start_matches("Task:").trim()));
            let content = dive.as_deref().unwrap_or(content);
            for raw_line in content.lines() {
                for wl in wrap_text(raw_line, w.saturating_sub(3)) {
                    let prefix = if first_row { "> " } else { "  " };
                    first_row = false;
                    push_transcript_line(
                        lines,
                        hits,
                        crate::tui::popup::banded(
                            Line::from(vec![Span::styled(prefix, mark), Span::styled(wl, style)]),
                            theme::prompt_band(),
                            w,
                        ),
                        None,
                    );
                }
            }
        }

        DisplayBlock::Assistant(content) => {
            // `● reply`. Long replies collapse to a one-line preview on click
            // (see LineClickHit::ToggleAssistant). Markup a model wrapped tool
            // output in isn't shown; a reply of nothing else isn't either.
            let stripped = strip_wrapper_lines(content);
            let content: &str = &stripped;
            if content.trim().is_empty() {
                return;
            }
            push_transcript_line(lines, hits, Line::default(), None);
            let collapsed = state.collapsed_assistant_blocks.contains(&idx);
            if collapsed {
                let line_count = content.lines().count();
                let first_line = content.lines().next().unwrap_or("").trim();
                let preview = truncate_chars(first_line, w.saturating_sub(24));
                let spans = vec![
                    bullet(theme::text()),
                    Span::styled(preview.to_string(), Style::default().fg(theme::text())),
                    Span::styled(format!("  ({line_count} lines, click to expand)"), dim()),
                ];
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(spans),
                    Some(LineClickHit::ToggleAssistant(idx)),
                );
            } else {
                let (md_lines, md_hits) = render_markdown_lines_with_hits(
                    content,
                    state.code_line_numbers,
                    w.saturating_sub(3),
                );
                for (i, (md_line, md_hit)) in md_lines.into_iter().zip(md_hits).enumerate() {
                    let prefix = if i == 0 {
                        bullet(theme::text())
                    } else {
                        Span::raw("  ")
                    };
                    // The first row also toggles collapse when it isn't
                    // already carrying a more specific hit (e.g. a link).
                    let hit = if i == 0 {
                        md_hit.or(Some(LineClickHit::ToggleAssistant(idx)))
                    } else {
                        md_hit
                    };
                    push_transcript_line(lines, hits, prefixed_line(prefix, md_line), hit);
                }
            }
        }
        DisplayBlock::ToolRunning {
            name,
            input,
            output,
            call_id,
        } => {
            push_transcript_line(lines, hits, Line::default(), None);
            push_transcript_line(
                lines,
                hits,
                {
                    let mut header = tool_header(name, input, theme::text(), w);
                    if !tool_blink_on() {
                        header.spans[0] = Span::raw("  ");
                    }
                    header
                },
                None,
            );
            // Last few lines of streamed output.
            let all: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
            let live = &all[all.len().saturating_sub(4)..];
            // How long it has run, so a slow command doesn't look stuck.
            let secs = state
                .tool_started
                .get(call_id)
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(0);
            let spin = crate::tui::motion::frame(
                &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
                crate::tui::app::office_tick() as usize,
            );
            let keys = if name == "execute_bash" {
                " · esc stop · ctrl+b background"
            } else {
                ""
            };
            let status = Span::styled(
                format!("{spin} running {}{keys}", elapsed_label(secs)),
                dim(),
            );
            if live.is_empty() {
                push_transcript_line(lines, hits, result_line(true, vec![status]), None);
            } else {
                for (i, l) in live.iter().enumerate() {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(
                            i == 0,
                            vec![Span::styled(
                                truncate_chars(l, w.saturating_sub(8)),
                                Style::default().fg(theme::muted()),
                            )],
                        ),
                        None,
                    );
                }
                push_transcript_line(lines, hits, result_line(false, vec![status]), None);
            }
        }
        // A background sub-agent's start is shown by its `AgentsLaunched`
        // block; the tool call itself adds nothing.
        DisplayBlock::ToolDone {
            name, ok, detail, ..
        } if *ok && is_background_spawn(name, detail) => {}
        DisplayBlock::ToolDone {
            name,
            call_id,
            input,
            ok,
            detail,
        } => {
            let dot_color = if *ok {
                theme::success()
            } else {
                theme::error()
            };
            // Read-only tools (file reads, grep, status) collapse to a summary
            // by default; edits stay expanded so the diff is visible.
            let collapsed = state.is_tool_block_collapsed_for(call_id, name);
            push_transcript_line(lines, hits, Line::default(), None);
            let checked = state.auto_checked.contains(call_id);
            let head_w = w.saturating_sub(if checked { CHECKED.chars().count() } else { 0 });
            let mut header = if input.trim().is_empty() {
                // Older blocks without input: recover the path from the detail.
                let first_line = detail.lines().next().unwrap_or("");
                let path = ["Wrote ", "Edited ", "Patched ", "Created ", "Deleted "]
                    .iter()
                    .find_map(|p| first_line.strip_prefix(p))
                    .map(|fp| {
                        fp.trim()
                            .split(" (")
                            .next()
                            .unwrap_or(fp)
                            .trim()
                            .to_string()
                    });
                let mut line = tool_header(name, "", dot_color, head_w);
                if let Some(p) = path {
                    line.spans.push(Span::styled(
                        format!("({})", truncate_chars(&p, 48)),
                        Style::default().fg(theme::text()),
                    ));
                }
                line
            } else {
                tool_header(name, input, dot_color, head_w)
            };
            if checked {
                header.spans.push(Span::styled(CHECKED, dim()));
            }
            push_transcript_line(
                lines,
                hits,
                header,
                if detail.trim().is_empty() {
                    None
                } else {
                    Some(LineClickHit::CopyText(detail.clone()))
                },
            );

            if !*ok {
                // Errors: red, a few lines, never collapsed.
                let err = Style::default().fg(theme::error());
                let body: Vec<&str> = detail.lines().filter(|l| !l.trim().is_empty()).collect();
                let code = parse_exit_code(detail);
                for (i, l) in body.iter().take(8).enumerate() {
                    let text = if i == 0 {
                        match code {
                            Some(c) => format!("Error (exit {c}): {l}"),
                            None => format!("Error: {l}"),
                        }
                    } else {
                        l.to_string()
                    };
                    for (j, wl) in wrap_text(&text, w.saturating_sub(8))
                        .into_iter()
                        .enumerate()
                    {
                        push_transcript_line(
                            lines,
                            hits,
                            result_line(i == 0 && j == 0, vec![Span::styled(wl, err)]),
                            None,
                        );
                    }
                }
                if body.is_empty() {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(true, vec![Span::styled("Error", err)]),
                        None,
                    );
                } else if body.len() > 8 {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(
                            false,
                            vec![Span::styled(format!("… +{} lines", body.len() - 8), dim())],
                        ),
                        None,
                    );
                }
                return;
            }

            if name == "update_plan" {
                render_todos(lines, hits, detail, w);
                return;
            }

            // Reads can contain `---` lines (PDF page markers, Markdown); only
            // tools that change files show a diff summary.
            let reads = matches!(
                name.as_str(),
                "read_file" | "search_code" | "list_directory" | "fetch_url" | "web_search"
            );
            let diff_idx = if reads {
                None
            } else {
                diff_body_line_index(detail)
            };
            if let Some(di) = diff_idx {
                let diff_body = detail.lines().skip(di).collect::<Vec<_>>().join("\n");
                let (adds, dels) = crate::tui::render::tool_detail::diff_change_counts(&diff_body);
                let path = crate::tui::render::tool_detail::tool_input_path(name, input)
                    .unwrap_or_else(|| "file".to_string());
                let text = if name == "write_file" && dels == 0 {
                    format!("Wrote {} to {path}", count_noun(adds, "line", "lines"))
                } else {
                    edit_summary(&path, adds, dels)
                };
                let mut summary = vec![Span::styled(text, Style::default().fg(theme::muted()))];
                if collapsed {
                    summary.push(Span::styled(" (ctrl+o to expand)", dim()));
                }
                push_transcript_line(lines, hits, result_line(true, summary), None);
                if !collapsed {
                    let lang = lang_from_path_ext(&path);
                    render_unified_diff(lines, hits, &diff_body, w, 40, lang.as_deref());
                }
                return;
            }

            let summary = if name == "run_script" {
                script_summary(script_calls(state, idx, call_id), detail)
            } else {
                tool_result_summary(name, detail)
            };
            if collapsed || detail.trim().is_empty() {
                let mut spans = vec![Span::styled(
                    truncate_chars(&summary, w.saturating_sub(28)),
                    Style::default().fg(theme::muted()),
                )];
                if !detail.trim().is_empty() && detail.lines().count() > 1 {
                    spans.push(Span::styled(" (ctrl+o to expand)", dim()));
                }
                push_transcript_line(lines, hits, result_line(true, spans), None);
                return;
            }

            // Short output in full; long output as its start and its end
            // (where test results and errors are) around "… +N lines".
            const MAX_PREVIEW: usize = 14;
            const HEAD: usize = 6;
            const TAIL: usize = 6;
            let style_of = |raw: &str| {
                if raw.starts_with('+') && !raw.starts_with("+++") {
                    Style::default().fg(theme::success())
                } else if raw.starts_with('-') && !raw.starts_with("---") {
                    Style::default().fg(theme::error())
                } else {
                    Style::default().fg(theme::muted())
                }
            };
            let all: Vec<&str> = detail.lines().collect();
            // Very long output: only its two ends are wrapped.
            let ends: Vec<&str> = if all.len() > 400 {
                all[..200]
                    .iter()
                    .chain(&all[all.len() - 200..])
                    .copied()
                    .collect()
            } else {
                all.clone()
            };
            let mut rows: Vec<(String, Style)> = Vec::new();
            for raw in ends.iter().copied() {
                let st = style_of(raw);
                for wl in wrap_text(raw, w.saturating_sub(8)) {
                    rows.push((wl, st));
                }
            }
            let hidden_extra = all.len() - ends.len();
            if rows.len() <= MAX_PREVIEW && hidden_extra == 0 {
                for (k, (wl, st)) in rows.into_iter().enumerate() {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(k == 0, vec![Span::styled(wl, st)]),
                        None,
                    );
                }
            } else {
                let hidden = rows.len().saturating_sub(HEAD + TAIL) + hidden_extra;
                let tail_from = rows.len().saturating_sub(TAIL);
                for (k, (wl, st)) in rows.iter().take(HEAD).enumerate() {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(k == 0, vec![Span::styled(wl.clone(), *st)]),
                        None,
                    );
                }
                push_transcript_line(
                    lines,
                    hits,
                    result_line(
                        false,
                        vec![Span::styled(
                            format!("… +{hidden} lines (ctrl+o to expand)"),
                            dim(),
                        )],
                    ),
                    None,
                );
                for (wl, st) in rows.iter().skip(tail_from.max(HEAD)) {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(false, vec![Span::styled(wl.clone(), *st)]),
                        None,
                    );
                }
            }
        }
        DisplayBlock::ApprovalPending(req) => {
            push_transcript_line(lines, hits, Line::default(), None);
            push_transcript_line(
                lines,
                hits,
                tool_header(&req.tool, &req.input, theme::warn(), w),
                None,
            );
            push_transcript_line(
                lines,
                hits,
                result_line(true, vec![Span::styled("Waiting for permission…", dim())]),
                None,
            );
        }
        DisplayBlock::ApprovalResolved { tool, approved } => {
            // An approval just lets the tool run; only a denial is news.
            if !*approved {
                push_transcript_line(
                    lines,
                    hits,
                    result_line(
                        true,
                        vec![Span::styled(
                            format!("You denied {}", tool_ui::metadata(tool).label),
                            Style::default().fg(theme::error()),
                        )],
                    ),
                    None,
                );
            }
        }
        DisplayBlock::System(s) => {
            if s.is_empty() {
                return;
            }
            push_transcript_line(lines, hits, Line::default(), None);
            let mut first = true;
            for part in s.lines() {
                if part.is_empty() {
                    push_transcript_line(lines, hits, Line::default(), None);
                    continue;
                }
                for wl in wrap_text(part, w.saturating_sub(8)) {
                    push_transcript_line(
                        lines,
                        hits,
                        result_line(first, vec![Span::styled(wl, dim())]),
                        None,
                    );
                    first = false;
                }
            }
        }
        DisplayBlock::Notice { text, ok } => {
            push_transcript_line(lines, hits, Line::default(), None);
            let color = if *ok {
                theme::success()
            } else {
                theme::error()
            };
            for (i, wl) in wrap_text(text, w.saturating_sub(4)).into_iter().enumerate() {
                let lead = if i == 0 {
                    bullet(color)
                } else {
                    Span::raw("  ")
                };
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![
                        lead,
                        Span::styled(wl, Style::default().fg(theme::text())),
                    ]),
                    None,
                );
            }
        }
        DisplayBlock::Picture { title, rows } => {
            push_transcript_line(
                lines,
                hits,
                Line::from(Span::styled(
                    truncate_chars(title, w.saturating_sub(2)),
                    dim(),
                )),
                None,
            );
            // Too wide to show whole (a QR code cut off can't be scanned):
            // say how wide the window needs to be instead.
            let need = rows.first().map_or(0, |r| r.len());
            if need > w {
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(Span::styled(
                        format!(
                            "  (the code needs {need} columns — widen this window and run the command again, or open the link)"
                        ),
                        Style::default().fg(theme::warn()),
                    )),
                    None,
                );
                return;
            }
            for row in rows {
                let spans: Vec<Span> = row
                    .iter()
                    .take(w)
                    .map(|(t, b)| {
                        Span::styled(
                            "▀",
                            Style::default()
                                .fg(ratatui::style::Color::Rgb(t[0], t[1], t[2]))
                                .bg(ratatui::style::Color::Rgb(b[0], b[1], b[2])),
                        )
                    })
                    .collect();
                push_transcript_line(lines, hits, Line::from(spans), None);
            }
        }
        DisplayBlock::AgentsLaunched { agents } => {
            push_transcript_line(lines, hits, Line::default(), None);
            // Drawn once into the scrollback, so nothing here may depend on
            // the agents' live state.
            let n = agents.len();
            let what = if n == 1 { "agent" } else { "agents" };
            let head = vec![
                bullet(theme::success()),
                Span::styled(
                    format!("{n} {what} launched"),
                    Style::default().fg(theme::text()),
                ),
                Span::styled(" (↓ to manage)", dim()),
            ];
            push_transcript_line(lines, hits, Line::from(head), None);
            for (i, (_, task)) in agents.iter().enumerate() {
                let branch = if i + 1 == n { "  └ " } else { "  ├ " };
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![
                        Span::styled(branch, dim()),
                        Span::styled(
                            truncate_chars(task, w.saturating_sub(6)),
                            Style::default().fg(theme::text()),
                        ),
                    ]),
                    None,
                );
            }
        }
        DisplayBlock::TurnSummary { text, end } => {
            use crate::tui::turn_recap::TurnEnd;
            push_transcript_line(lines, hits, Line::default(), None);
            let (mark, color) = match end {
                TurnEnd::Done => ("✓ ", theme::success()),
                TurnEnd::Stopped => ("■ ", theme::warn()),
                TurnEnd::Failed => ("✗ ", theme::error()),
            };
            let muted = Style::default().fg(theme::muted());
            for (i, l) in text.lines().enumerate() {
                let mut spans = vec![if i == 0 {
                    Span::styled(mark, Style::default().fg(color))
                } else {
                    Span::raw("  ")
                }];
                // What needs a look stands out from the rest.
                for (k, part) in truncate_chars(l, w.saturating_sub(4))
                    .split(" · ")
                    .enumerate()
                {
                    if k > 0 {
                        spans.push(Span::styled(" · ", dim()));
                    }
                    let style = if part == "tests failed" {
                        Style::default().fg(theme::error())
                    } else if i == 0 && (k == 0 || part.contains(" changed +")) {
                        Style::default().fg(theme::text())
                    } else {
                        muted
                    };
                    spans.push(Span::styled(part.to_string(), style));
                }
                push_transcript_line(lines, hits, Line::from(spans), None);
            }
        }
        DisplayBlock::Question(q) => {
            // Asked and answered, Claude-style: `⏺ question` / `⎿ answer`.
            // The live choice is drawn in the prompt box, not here.
            push_transcript_line(lines, hits, Line::default(), None);
            for (i, text_line) in wrap_text(&q.prompt, w.saturating_sub(4))
                .into_iter()
                .enumerate()
            {
                let prefix = if i == 0 {
                    bullet(theme::accent())
                } else {
                    Span::raw("  ")
                };
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![
                        prefix,
                        Span::styled(text_line, Style::default().fg(theme::text())),
                    ]),
                    None,
                );
            }
            if let Some(sel) = state.answered_questions.get(&q.question_id) {
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![
                        Span::styled("  ⎿  ", dim()),
                        Span::styled(
                            truncate_chars(&question_answer_label(q, sel), w.saturating_sub(8)),
                            Style::default().fg(theme::text()).add_modifier(BOLD),
                        ),
                    ]),
                    None,
                );
            }
        }
        DisplayBlock::Thinking(content) => {
            // `✻ Thinking…` collapsed to a dim italic preview; ctrl+t expands.
            let think_style = Style::default().fg(thinking_grey()).add_modifier(ITALIC);
            push_transcript_line(lines, hits, Line::default(), None);
            if state.thinking_expanded {
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(Span::styled("✻ Thinking…", think_style)),
                    Some(LineClickHit::ToggleThinking),
                );
                for text_line in wrap_text(content, w.saturating_sub(4)) {
                    push_transcript_line(
                        lines,
                        hits,
                        Line::from(Span::styled(format!("  {text_line}"), think_style)),
                        Some(LineClickHit::ToggleThinking),
                    );
                }
            } else {
                let preview =
                    truncate_chars(content.lines().next().unwrap_or(""), w.saturating_sub(34));
                let multiline =
                    content.lines().count() > 1 || content.chars().count() > w.saturating_sub(34);
                let hint = if multiline { " (ctrl+t to expand)" } else { "" };
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![
                        Span::styled(format!("✻ Thinking… {preview}"), think_style),
                        Span::styled(hint.to_string(), dim()),
                    ]),
                    Some(LineClickHit::ToggleThinking),
                );
            }
        }
        DisplayBlock::ErrorLine(s) => {
            let err = Style::default().fg(theme::error());
            push_transcript_line(lines, hits, Line::default(), None);
            for (i, wl) in wrap_text(s, w.saturating_sub(4)).into_iter().enumerate() {
                let prefix = if i == 0 {
                    bullet(theme::error())
                } else {
                    Span::raw("  ")
                };
                push_transcript_line(
                    lines,
                    hits,
                    Line::from(vec![prefix, Span::styled(wl, err)]),
                    None,
                );
            }
        }
    }
}

fn collapse_blank_runs(
    lines: Vec<Line<'static>>,
    hits: Vec<LineAnswerHit>,
) -> (Vec<Line<'static>>, Vec<LineAnswerHit>) {
    // Collapse runs of blank lines to a single blank so turns get exactly one
    // line of separation. Crucially we KEEP a block's leading blank: blocks flush
    // to scrollback one batch at a time, and trimming the leading blank made a
    // freshly-sent user message butt directly against the previous reply.
    // Trailing blanks are still trimmed so the composer sits under the last line.
    let mut out_lines: Vec<Line<'static>> = Vec::with_capacity(lines.len());
    let mut out_hits: Vec<LineAnswerHit> = Vec::with_capacity(hits.len());
    let mut blank_run = 0u8;
    for (line, hit) in lines.into_iter().zip(hits) {
        let blank = !line_has_text(&line);
        if blank {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out_lines.push(line);
        out_hits.push(hit);
    }
    while out_lines.last().is_some_and(|l| !line_has_text(l)) {
        out_lines.pop();
        out_hits.pop();
    }
    (out_lines, out_hits)
}

/// The first `path` or `path:line[:col]` on a line that names an existing
/// file in the project (relative to `root`, or absolute inside it).
pub(crate) fn extract_first_file(
    text: &str,
    root: &std::path::Path,
) -> Option<(std::path::PathBuf, Option<u32>)> {
    for word in text.split_whitespace() {
        let w = word.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '`' | ';' | '*'
            )
        });
        let w = w.trim_end_matches(['.', ':']);
        // Something path-like: a separator or an extension.
        if w.len() < 3 || w.contains("://") || !(w.contains('/') || w.contains('.')) {
            continue;
        }
        let mut parts = w.splitn(3, ':');
        let file = parts.next().unwrap_or("");
        let line = parts.next().and_then(|n| n.parse::<u32>().ok());
        if file.is_empty() || file.chars().all(|c| c.is_ascii_digit() || c == '.') {
            continue;
        }
        let p = std::path::Path::new(file);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            root.join(p)
        };
        if full.starts_with(root) && full.is_file() {
            return Some((full, line));
        }
    }
    None
}

fn extract_first_url(text: &str) -> Option<String> {
    for word in text.split_whitespace() {
        let trimmed = word.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',')
        });
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn parse_exit_code(detail: &str) -> Option<i32> {
    for line in detail.lines().rev().take(3) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("exit code: ") {
            return rest.trim().parse().ok();
        }
        if let Some(rest) = trimmed.strip_prefix("exit ") {
            return rest.trim().parse().ok();
        }
    }
    None
}

#[allow(dead_code)]
pub fn transcript_line_count_for_bench(state: &TuiSessionState, width: u16) -> usize {
    transcript_lines_and_hits(state, width).0.len()
}

#[allow(dead_code)]
fn fmt_wall_time(epoch_secs: u64) -> Option<String> {
    if epoch_secs == 0 {
        return None;
    }
    let secs_today = epoch_secs % 86400;
    Some(format!(
        "{:02}:{:02}",
        secs_today / 3600,
        (secs_today % 3600) / 60
    ))
}

/// What the user picked, in words: the option label(s) or their own text.
pub(crate) fn question_answer_label(
    q: &dcode_ai_common::event::InteractiveQuestionPayload,
    sel: &QuestionSelection,
) -> String {
    let label = |id: &str| {
        q.options
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.label.clone())
            .unwrap_or_else(|| id.to_string())
    };
    match sel {
        QuestionSelection::Suggested => label(&q.suggested_answer),
        QuestionSelection::Option { option_id } => label(option_id),
        QuestionSelection::Options { option_ids } if option_ids.is_empty() => "(none)".into(),
        QuestionSelection::Options { option_ids } => option_ids
            .iter()
            .map(|id| label(id))
            .collect::<Vec<_>>()
            .join(", "),
        QuestionSelection::Custom { text } => text.clone(),
    }
}

/// `12s`, `3m 05s`.
fn elapsed_label(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_paths_with_lines_are_found() {
        let root = std::env::temp_dir().join(format!("dcode-paths-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        let (p, line) =
            extract_first_file("The bug is in `src/main.rs:42` — see there.", &root).unwrap();
        assert_eq!(p, root.join("src/main.rs"));
        assert_eq!(line, Some(42));
        let (_, line) = extract_first_file("edit src/main.rs.", &root).unwrap();
        assert_eq!(line, None);
        assert!(extract_first_file("version 1.2.3 and src/missing.rs:3", &root).is_none());
        assert!(extract_first_file("https://x.dev/src/main.rs", &root).is_none());
        assert!(
            extract_first_file("/etc/hosts", &root).is_none(),
            "outside the project"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    use std::path::PathBuf;

    fn state_with_assistant_block(content: &str) -> TuiSessionState {
        let mut st = TuiSessionState::new(
            "session-x".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            PathBuf::from("/tmp"),
            false,
        );
        st.push_block(DisplayBlock::Assistant(content.to_string()));
        st
    }

    fn flat(lines: &[Line<'_>]) -> String {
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

    fn step(name: &str, id: &str, input: &str, ok: bool) -> DisplayBlock {
        DisplayBlock::ToolDone {
            name: name.into(),
            call_id: id.into(),
            input: input.into(),
            ok,
            detail: "a\nb\nc".into(),
        }
    }

    #[test]
    fn reads_in_a_row_become_one_line() {
        let mut st = state_with_assistant_block("Looking.");
        st.blocks.extend([
            step("read_file", "1", r#"{"path":"src/a.rs"}"#, true),
            DisplayBlock::ApprovalResolved {
                tool: "read_file".into(),
                approved: true,
            },
            step("read_file", "2", r#"{"path":"src/b.rs"}"#, true),
            step("read_file", "3", r#"{"path":"src/b.rs"}"#, true),
            step("search_code", "4", r#"{"pattern":"fn main"}"#, true),
            step("read_file", "5", r#"{"path":"gone.rs"}"#, false),
            step("read_file", "6", r#"{"path":"c.rs"}"#, true),
        ]);
        let n = st.blocks.len();
        let text = flat(&render_blocks_range(&st, 0, n, 100));
        assert!(text.contains("● Read 2 files, searched 1 time"), "{text}");
        assert!(text.contains("a.rs, b.rs, “fn main”"), "{text}");
        // A failure is never folded away, and one read alone stays itself.
        assert!(text.contains("Read(gone.rs)"), "{text}");
        assert!(text.contains("Error: a"), "{text}");
        assert!(text.contains("Read(c.rs)"), "{text}");
        // The live pane shows the same.
        let (live, hits) = transcript_lines_and_hits_from(&st, 100, 0);
        assert!(flat(&live).contains("Read 2 files, searched 1 time"));
        assert!(
            hits.iter()
                .flatten()
                .any(|h| matches!(h, LineClickHit::OpenGroup(ids) if ids.len() == 4))
        );
        // Ctrl+O: every step, with its output.
        st.toggle_all_tool_blocks();
        let text = flat(&render_blocks_range(&st, 0, n, 100));
        assert!(!text.contains("Read 2 files"), "{text}");
        assert!(text.contains("Read(src/a.rs)"), "{text}");
    }

    fn tracker(id: &str, op: &str, project: u32) -> DisplayBlock {
        let input = serde_json::json!({"name": op, "inputs": {"projectId": project}});
        step(
            "mcp__tracker__executeDestructive",
            id,
            &input.to_string(),
            true,
        )
    }

    #[test]
    fn a_script_and_its_calls_take_four_lines() {
        let mut st = state_with_assistant_block("Looking.");
        st.push_block(step("run_script", "s1", r#"{"code":"x"}"#, true));
        for i in 1..=3 {
            st.push_block(tracker(&format!("s1.{i}"), "updateProject", i));
        }
        st.push_block(tracker("d", "deleteProject", 9));
        st.apply_event(&dcode_ai_common::event::AgentEvent::AutoApproved {
            call_id: "s1.1".into(),
            label: "x".into(),
        });
        let (lines, _) = transcript_lines_and_hits(&st, 100);
        let t = flat(&lines);
        assert!(t.contains("Script done · 3 calls · all ok"), "{t}");
        assert!(t.contains("Tracker · updateProject ×3  ✓ checked"), "{t}");
        assert!(t.contains("projects 1, 2, 3"), "{t}");
        // Another operation is not part of the group.
        assert!(t.contains("Tracker · deleteProject · project 9"), "{t}");
        // Opened, each call shows on its own.
        st.all_tools_open = true;
        let (lines, _) = transcript_lines_and_hits(&st, 100);
        let t = flat(&lines);
        assert!(t.contains("Tracker · updateProject · project 2"), "{t}");
        assert!(!t.contains("×3"), "{t}");
    }

    #[test]
    fn a_failed_call_of_a_script_is_counted() {
        let mut st = state_with_assistant_block("Looking.");
        st.push_block(step("run_script", "s1", "{}", true));
        st.push_block(tracker("s1.1", "updateProject", 1));
        st.push_block(step("read_file", "s1.2", r#"{"path":"a"}"#, false));
        let (lines, _) = transcript_lines_and_hits(&st, 100);
        assert!(flat(&lines).contains("2 calls · 1 failed"));
        assert_eq!(script_summary((0, 0), "42"), "Script done · 42");
    }

    #[test]
    fn a_growing_run_waits_to_go_into_the_scrollback() {
        let mut st = state_with_assistant_block("Looking.");
        st.blocks
            .push(step("read_file", "1", r#"{"path":"a.rs"}"#, true));
        st.blocks
            .push(step("read_file", "2", r#"{"path":"b.rs"}"#, true));
        assert_eq!(hold_open_group(&st, 0, 3), 1);
        assert_eq!(hold_open_group(&st, 2, 3), 2, "never back past what is out");
        let running = |name: &str| DisplayBlock::ToolRunning {
            name: name.into(),
            call_id: "9".into(),
            input: "{}".into(),
            output: String::new(),
        };
        st.blocks.push(running("read_file"));
        assert_eq!(hold_open_group(&st, 0, 3), 1, "the next read may join");
        st.blocks.pop();
        st.blocks.push(running("execute_bash"));
        assert_eq!(hold_open_group(&st, 0, 3), 3, "a command ends the run");
        st.blocks.pop();
        st.blocks.push(DisplayBlock::Assistant("Found it.".into()));
        assert_eq!(hold_open_group(&st, 0, 4), 4);
    }

    #[test]
    fn edits_show_claude_summary_and_expanded_diff() {
        let mut st = state_with_assistant_block("done");
        st.push_block(DisplayBlock::ToolDone {
            name: "edit_file".into(),
            call_id: "c1".into(),
            input: r#"{"path":"a.txt","old_string":"x","new_string":"y"}"#.into(),
            ok: true,
            detail: "Edited a.txt\n@@ -1,3 +1,3 @@\n a\n-x\n+y\n b".into(),
        });
        st.push_block(DisplayBlock::ToolDone {
            name: "write_file".into(),
            call_id: "c2".into(),
            input: r#"{"path":"new.txt","content":"1\n2\n"}"#.into(),
            ok: true,
            detail: "Wrote new.txt\n@@ -0,0 +1,2 @@\n+1\n+2".into(),
        });
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        assert!(t.contains("● Update(a.txt)"), "{t}");
        assert!(
            t.contains("  ⎿  Updated a.txt with 1 addition and 1 removal\n"),
            "{t}"
        );
        assert!(t.contains("-x") && t.contains("+y"), "diff expanded: {t}");
        assert!(t.contains("● Write(new.txt)"), "{t}");
        assert!(t.contains("⎿  Wrote 2 lines to new.txt"), "{t}");
    }

    #[test]
    fn launched_agents_render_as_one_tree() {
        let mut st = state_with_assistant_block("ok");
        st.push_block(DisplayBlock::ToolDone {
            name: "spawn_subagent".into(),
            call_id: "c1".into(),
            input: "{}".into(),
            ok: true,
            detail: "Agent child-1 started in the background on: Rust browsers\n\
                     You get a <task-notification> when it finishes."
                .into(),
        });
        st.push_block(DisplayBlock::AgentsLaunched {
            agents: vec![
                ("child-1".into(), "Rust browsers".into()),
                ("child-2".into(), "Ardia repo deep dive".into()),
            ],
        });
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        assert!(t.contains("● 2 agents launched (↓ to manage)"), "{t}");
        assert!(t.contains("  ├ Rust browsers\n"), "{t}");
        assert!(t.contains("  └ Ardia repo deep dive"), "{t}");
        assert!(
            !t.contains("started in the background"),
            "the background spawn call itself is hidden: {t}"
        );
    }

    #[test]
    fn todos_render_as_checklist() {
        let mut st = state_with_assistant_block("ok");
        st.push_block(DisplayBlock::ToolDone {
            name: "update_plan".into(),
            call_id: "c1".into(),
            input: "{}".into(),
            ok: true,
            detail: "[x] read code\n[~] fix bug\n[ ] run tests".into(),
        });
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        assert!(t.contains("● Update Todos"), "{t}");
        assert!(t.contains("  ⎿  ☒ read code"), "{t}");
        assert!(
            t.contains("     ☐ fix bug") && t.contains("     ☐ run tests"),
            "{t}"
        );
    }

    #[test]
    fn failed_tools_show_red_error_result() {
        let mut st = state_with_assistant_block("ok");
        st.push_block(DisplayBlock::ToolDone {
            name: "execute_bash".into(),
            call_id: "c1".into(),
            input: r#"{"command":"cargo test"}"#.into(),
            ok: false,
            detail: "boom\nexit code: 101".into(),
        });
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        assert!(t.contains("● Bash(cargo test)"), "{t}");
        assert!(t.contains("⎿  Error (exit 101): boom"), "{t}");
    }

    #[test]
    fn long_tool_output_shows_its_start_and_its_end() {
        let mut st = state_with_assistant_block("ok");
        let detail: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        st.push_block(DisplayBlock::ToolDone {
            name: "execute_bash".into(),
            call_id: "c2".into(),
            input: r#"{"command":"cargo test"}"#.into(),
            ok: true,
            detail,
        });
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        // The first lines, the last lines (where results are), the count.
        assert!(t.contains("line 1") && t.contains("line 6"), "{t}");
        assert!(t.contains("line 35") && t.contains("line 40"), "{t}");
        assert!(!t.contains("line 20"), "{t}");
        assert!(t.contains("… +28 lines (ctrl+o to expand)"), "{t}");
        assert!(!t.contains("line 7\n"), "{t}");
    }

    #[test]
    fn wrapper_tags_alone_make_no_reply_block() {
        let st = state_with_assistant_block("<retrieval_document>");
        let (lines, _) = transcript_lines_and_hits(&st, 80);
        let t = flat(&lines);
        assert!(!t.contains("retrieval_document"), "{t}");
        assert!(!t.contains('●'), "{t}");
    }

    #[test]
    fn expanded_assistant_block_header_toggles_collapse() {
        let st = state_with_assistant_block("first line\nsecond line\nthird line");
        let (_, hits) = transcript_lines_and_hits(&st, 60);
        assert!(
            hits.iter()
                .any(|h| matches!(h, Some(LineClickHit::ToggleAssistant(0)))),
            "expanded assistant block must expose a click hit to collapse it: {hits:?}"
        );
    }

    #[test]
    fn collapsed_assistant_block_shows_preview_not_full_content() {
        let mut st = state_with_assistant_block("first line\nsecond line\nthird line");
        st.collapsed_assistant_blocks.insert(0);
        let (lines, hits) = transcript_lines_and_hits(&st, 60);

        let rendered: Vec<String> = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect();
        assert!(
            !rendered.iter().any(|l| l.contains("second line")),
            "collapsed block must not render its body: {rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .any(|l| l.contains("first line") && l.contains("click to expand")),
            "collapsed block must show a one-line preview with an expand hint: {rendered:?}"
        );
        assert!(
            hits.iter()
                .any(|h| matches!(h, Some(LineClickHit::ToggleAssistant(0)))),
            "collapsed assistant block must still expose a click hit to expand it: {hits:?}"
        );
    }

    #[test]
    fn cached_blocks_render_the_same_and_follow_display_changes() {
        let mut st = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "a".into(),
            "p".into(),
            std::path::PathBuf::from("."),
            false,
        );
        st.view_mode = crate::tui::state::ViewMode::Dashboard;
        st.push_block(DisplayBlock::User("hello".into()));
        st.push_block(DisplayBlock::Assistant(
            "# Title\n\nsome `code` here".into(),
        ));
        let text = |l: &[Line]| -> Vec<String> {
            l.iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect()
        };
        let (a, _) = transcript_lines_and_hits(&st, 80);
        let (b, _) = transcript_lines_and_hits(&st, 80);
        assert_eq!(text(&a), text(&b), "cached render is the same");
        // A block changed in place (same index) renders anew.
        st.blocks[1] = DisplayBlock::Assistant("changed".into());
        let (c, _) = transcript_lines_and_hits(&st, 80);
        assert!(text(&c).iter().any(|l| l.contains("changed")));
        // A narrower width re-renders too.
        let (d, _) = transcript_lines_and_hits(&st, 30);
        assert!(d.len() >= c.len());
    }
}

#[cfg(test)]
mod wrapper_tag_tests {
    use super::*;

    #[test]
    fn wrapper_markup_lines_are_not_shown() {
        assert_eq!(strip_wrapper_lines("<retrieval_document>"), "");
        assert_eq!(strip_wrapper_lines("  </retrieval_document>  "), "");
        assert_eq!(
            strip_wrapper_lines("Found it.\n<document index=\"1\">\nthe text\n</document>"),
            "Found it.\nthe text"
        );
        // Prose that mentions a tag, and tags inside code, stay.
        let prose = "The API returns <document> blocks.";
        assert_eq!(strip_wrapper_lines(prose), prose);
        let code = "```xml\n<document>\n```";
        assert_eq!(strip_wrapper_lines(code), code);
        // Other tags are left alone.
        assert_eq!(strip_wrapper_lines("<div>"), "<div>");
    }
}
