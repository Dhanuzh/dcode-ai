//! Claude-style decision prompts drawn in place of the composer: tool
//! permission, `/rewind` (message, then scope) and plan → build.
//!
//! ```text
//! ╭ Edit file ─────────────────────────────────╮
//! │  10   line 10                               │
//! │  11 - line 11                               │
//! │  11 + line ELEVEN                           │
//! │                                             │
//! │ Do you want to make this edit to a.txt?     │
//! │ ❯ 1. Yes                                    │
//! │   2. Yes, and don't ask again for edit:*    │
//! │   3. No, and tell dcode-ai what to do (esc) │
//! ╰ ↑↓ or 1-3 · enter choose · esc no ──────────╯
//! ```

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Clear as ClearWidget, Paragraph},
};

use crate::tool_ui;
use crate::tui::popup;
use crate::tui::render::modals::approval_hunk_lines;
use crate::tui::render::tool_detail::{approval_diff_preview, tool_input_path, tool_input_preview};
use crate::tui::render_helpers::{truncate_chars, wrap_text};
use crate::tui::state::{ApprovalRequest, Modal, QuestionRows, RewindScope, TuiSessionState};
use crate::tui::theme;
use dcode_ai_common::event::InteractiveQuestionPayload;

/// Options shown when a plan-mode turn finishes.
pub(crate) const PLAN_EXIT_OPTIONS: [&str; 3] = [
    "Yes, and auto-accept edits",
    "Yes, and manually approve edits",
    "No, keep planning",
];

pub(crate) struct PromptBox {
    pub title: String,
    pub color: Color,
    pub lines: Vec<Line<'static>>,
    /// The last `keep_tail` lines (the question and its choices) always
    /// show: when the box is taller than the space, the preview above them
    /// is shortened instead of the choices being cut off.
    pub keep_tail: usize,
    /// The keys, on the card's bottom edge.
    pub hint: String,
}

/// The prompt that currently owns the composer area, if any.
/// Only the popup that owns the keys (`TuiSessionState::active_modal`) is
/// drawn, so what is on screen is always what the keys go to.
pub(crate) fn active_prompt_box(g: &TuiSessionState, inner_w: usize) -> Option<PromptBox> {
    let modal = g.active_modal();
    let is = |m: Modal| modal == Some(m);
    if is(Modal::Approval)
        && let Some(req) = &g.active_approval
    {
        return Some(approval_box(g, req, inner_w));
    }
    if is(Modal::Question)
        && let Some(q) = &g.active_question
    {
        return Some(question_box(g, q, inner_w));
    }
    if is(Modal::Btw)
        && let Some(v) = &g.btw
    {
        return Some(btw_box(v, inner_w));
    }
    if is(Modal::ThemePicker) {
        return Some(theme_box(g, inner_w));
    }
    if is(Modal::Find) {
        return Some(find_box(g, inner_w));
    }
    if is(Modal::Choice)
        && let Some(c) = g.active_choice()
    {
        let mut lines: Vec<Line<'static>> = c
            .body
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let style = if i == 0 {
                    Style::default()
                        .fg(theme::text())
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme::muted())
                };
                Line::from(Span::styled(
                    truncate_chars(l, inner_w.saturating_sub(1)),
                    style,
                ))
            })
            .collect();
        lines.push(Line::default());
        lines.extend(numbered_options(&c.options, c.index, inner_w));
        let mut hint = format!("enter or 1-{} choose", c.options.len());
        if let Some(h) = &c.hint {
            hint.push_str(" · ");
            hint.push_str(h);
        }
        return Some(PromptBox {
            title: c.title.clone(),
            color: theme::accent(),
            lines,
            keep_tail: 0,
            hint,
        });
    }
    if is(Modal::Rewind)
        && let Some(pending) = &g.rewind_pending
    {
        let mut lines = vec![
            muted("Restore the code and/or conversation to before:"),
            Line::from(Span::styled(
                format!(
                    "> {}",
                    truncate_chars(one_line(&pending.text).as_str(), inner_w.saturating_sub(4))
                ),
                Style::default().fg(theme::text()),
            )),
            Line::default(),
        ];
        // What restoring the code would change.
        match &pending.preview {
            None => lines.push(muted("checking which files would change…")),
            Some(p) if p.is_empty() => lines.push(muted("no file changes since then")),
            Some(p) => {
                lines.push(muted(format!(
                    "Restoring the code changes {} file{}:",
                    p.len(),
                    if p.len() == 1 { "" } else { "s" }
                )));
                for l in p.iter().take(6) {
                    lines.push(Line::from(Span::styled(
                        format!("  {}", truncate_chars(l, inner_w.saturating_sub(4))),
                        Style::default().fg(theme::text()),
                    )));
                }
                if p.len() > 6 {
                    lines.push(muted(format!("  … {} more", p.len() - 6)));
                }
            }
        }
        lines.push(Line::default());
        let labels: Vec<String> = RewindScope::ALL
            .iter()
            .map(|s| s.label().to_string())
            .collect();
        lines.extend(numbered_options(&labels, pending.index, inner_w));
        return Some(PromptBox {
            title: "Rewind".into(),
            color: theme::accent(),
            lines,
            keep_tail: 0,
            hint: "enter or 1-3 choose · esc cancel".into(),
        });
    }
    if is(Modal::Backtrack) {
        let labels = g.backtrack_labels();
        let mut lines = vec![
            muted("Pick a message to rewind to (newest first):"),
            Line::default(),
        ];
        const VISIBLE: usize = 8;
        let start = g
            .backtrack_index
            .saturating_sub(VISIBLE - 1)
            .min(labels.len().saturating_sub(VISIBLE));
        for (i, label) in labels.iter().enumerate().skip(start).take(VISIBLE) {
            lines.push(option_line(
                i == g.backtrack_index,
                &format!("> {label}"),
                inner_w,
            ));
        }
        if labels.len() > VISIBLE {
            lines.push(muted(format!("  {} messages", labels.len())));
        }
        return Some(PromptBox {
            title: "Rewind".into(),
            color: theme::accent(),
            lines,
            keep_tail: 0,
            hint: "↑↓ move · enter choose · esc cancel".into(),
        });
    }
    match modal {
        Some(Modal::HistorySearch) => return Some(history_box(g, inner_w)),
        Some(Modal::Pins) => return Some(pins_box(g, inner_w)),
        Some(Modal::BranchPicker) => return Some(branch_box(g, inner_w)),
        Some(Modal::PermissionPicker) => return Some(permission_box(g, inner_w)),
        Some(Modal::AnthropicOauth) => return Some(oauth_box(g, inner_w)),
        _ => {}
    }
    if is(Modal::PlanExit)
        && let Some(index) = g.plan_exit_index
    {
        let mut lines = vec![
            muted("dcode-ai has finished planning. Start coding?"),
            Line::default(),
        ];
        let labels: Vec<String> = PLAN_EXIT_OPTIONS.iter().map(|s| s.to_string()).collect();
        lines.extend(numbered_options(&labels, index, inner_w));
        return Some(PromptBox {
            title: "Ready to code?".into(),
            color: theme::accent(),
            lines,
            keep_tail: 0,
            hint: "enter or 1-3 choose · esc keep planning".into(),
        });
    }
    None
}

/// `ask_question`, Claude-style: the question, numbered options with a
/// one-line description each, then "Type something." for a written answer.
fn question_box(g: &TuiSessionState, q: &InteractiveQuestionPayload, inner_w: usize) -> PromptBox {
    let rows = QuestionRows::of(q);
    let selected = g.question_modal_index.min(rows.total - 1);
    let mut lines: Vec<Line<'static>> = wrap_text(&q.prompt, inner_w.saturating_sub(1))
        .into_iter()
        .map(|l| {
            Line::from(Span::styled(
                l,
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD),
            ))
        })
        .collect();
    lines.push(Line::default());
    // `/bestof`: the attempts side by side, the other answers below.
    let columns = crate::tui::attempts::columns(&g.attempts, q, selected, inner_w);
    let in_columns = columns.is_some();
    if let Some(c) = columns {
        lines.extend(c);
        lines.push(Line::default());
    }
    for (i, o) in q.options.iter().enumerate() {
        let attempt = g.attempts.iter().find(|a| a.option == i);
        if in_columns && attempt.is_some() {
            continue;
        }
        let mut label = format!("{}. ", i + 1);
        if q.multi_select {
            let on = g.question_checked.get(i).copied().unwrap_or(false);
            label.push_str(if on { "[✔] " } else { "[ ] " });
        }
        label.push_str(&o.label);
        if o.id == q.suggested_answer || o.label == q.suggested_answer {
            label.push_str(" (Recommended)");
        }
        lines.push(option_line(i == selected, &label, inner_w));
        if let Some(a) = attempt {
            lines.push(muted(format!(
                "     {}",
                crate::tui::attempts::stat_line(a)
            )));
        }
        if let Some(d) = o.description.as_deref() {
            let indent = if q.multi_select { 9 } else { 5 };
            for dl in wrap_text(d, inner_w.saturating_sub(indent + 1))
                .into_iter()
                .take(2)
            {
                lines.push(muted(format!("{}{dl}", " ".repeat(indent))));
            }
        }
    }
    if let Some(row) = rows.custom {
        let n = row + 1;
        if row == selected {
            let typed = &g.question_custom;
            let shown = truncate_chars(typed, inner_w.saturating_sub(8));
            lines.push(Line::from(vec![
                Span::styled("❯ ", Style::default().fg(theme::accent())),
                Span::styled(
                    format!("{n}. "),
                    Style::default()
                        .fg(theme::accent())
                        .add_modifier(Modifier::BOLD),
                ),
                if typed.is_empty() {
                    Span::styled("Type something.", Style::default().fg(theme::muted()))
                } else {
                    Span::styled(shown, Style::default().fg(theme::text()))
                },
                Span::styled("▏", Style::default().fg(theme::accent())),
            ]));
        } else if g.question_custom.is_empty() {
            lines.push(option_line(
                false,
                &format!("{n}. Type something."),
                inner_w,
            ));
        } else {
            lines.push(option_line(
                false,
                &format!("{n}. {}", g.question_custom),
                inner_w,
            ));
        }
    }
    if let Some(row) = rows.submit {
        lines.push(option_line(row == selected, "Submit", inner_w));
    }
    let pick = if q.multi_select {
        "space or enter tick · ↑↓ move · submit to send"
    } else {
        "enter choose · ↑↓ move · 1-9 pick"
    };
    let esc = if q.allow_custom {
        " · esc answer in chat"
    } else {
        ""
    };
    let title = match q.header.as_deref() {
        Some(h) => format!("☐ {h}"),
        None => "☐ Question".to_string(),
    };
    PromptBox {
        title,
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: format!("{pick}{esc}"),
    }
}

/// Rows of answer shown at once in the `/btw` panel.
const BTW_ROWS: usize = 12;

/// `/btw`: the side question and its (streaming) answer.
fn btw_box(v: &crate::tui::btw::BtwView, inner_w: usize) -> PromptBox {
    let mut lines = vec![Line::from(vec![
        Span::styled("> ", Style::default().fg(theme::muted())),
        Span::styled(
            truncate_chars(&v.question, inner_w.saturating_sub(3)),
            Style::default()
                .fg(theme::text())
                .add_modifier(Modifier::BOLD),
        ),
    ])];
    lines.push(Line::default());
    // The answer drawn as Markdown (headings, lists, bold, code), like
    // replies in the conversation.
    let body: Vec<Line<'static>> = if let Some(e) = &v.error {
        vec![Line::from(Span::styled(
            format!("✗ {e}"),
            Style::default().fg(theme::error()),
        ))]
    } else if v.answer.trim().is_empty() {
        vec![muted("Thinking…")]
    } else {
        crate::tui::markdown::render_markdown_lines_with_hits(
            v.answer.trim(),
            false,
            inner_w.saturating_sub(1).max(16),
        )
        .0
    };
    let start = v.scroll.min(body.len().saturating_sub(BTW_ROWS));
    lines.extend(body.iter().skip(start).take(BTW_ROWS).cloned());
    let more = if body.len() > BTW_ROWS {
        "↑↓ scroll · "
    } else {
        ""
    };
    let state = if v.done { "" } else { "answering… · " };
    PromptBox {
        title: "Side question".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: format!("{state}{more}not added to the conversation · esc close"),
    }
}

/// `/theme`: Claude-style list with a live preview of the selected theme.
fn theme_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let saved = g.theme_picker_original.as_deref().unwrap_or("");
    let mut lines = vec![Line::from(Span::styled(
        "Choose the text style that looks best with your terminal",
        Style::default().fg(theme::text()),
    ))];
    for (i, name) in g.theme_picker_entries.iter().enumerate() {
        let t = theme::resolve(Some(name));
        let mut label = format!("{}. {}", i + 1, t.label);
        if t.name == saved {
            label.push_str(" ✔");
        }
        lines.push(option_line(i == g.theme_picker_index, &label, inner_w));
    }
    lines.extend(theme_preview(inner_w));
    PromptBox {
        title: "Theme".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "↑↓ preview · enter choose · /theme <name> for more · esc cancel".into(),
    }
}

/// A small diff and status sample rendered in the active theme.
fn theme_preview(inner_w: usize) -> Vec<Line<'static>> {
    let w = inner_w.saturating_sub(2).max(20);
    let row = |num: &str, sign: &str, text: &str, fg: Color, bg: Color| {
        let body = format!(" {num} {sign} {text}");
        let pad = w.saturating_sub(body.chars().count());
        Line::from(Span::styled(
            format!("{body}{}", " ".repeat(pad)),
            Style::default().fg(fg).bg(bg),
        ))
    };
    vec![
        row("1", " ", "fn greet() {", theme::muted(), Color::Reset),
        row(
            "2",
            "-",
            "    println!(\"Hello, World!\");",
            theme::error(),
            theme::diff_del(),
        ),
        row(
            "2",
            "+",
            "    println!(\"Hello, dcode-ai!\");",
            theme::success(),
            theme::diff_add(),
        ),
        row("3", " ", "}", theme::muted(), Color::Reset),
    ]
}

/// What a call would do, for its permission prompt. Whatever doesn't fit is
/// marked as cut, so nothing is approved unseen.
fn call_rows(req: &ApprovalRequest, inner_w: usize) -> Vec<Line<'static>> {
    let w = inner_w.saturating_sub(4).max(16);
    let text_style = Style::default().fg(theme::text());
    let input: serde_json::Value = serde_json::from_str(&req.input).unwrap_or_default();
    let known = input.as_object().is_some_and(|o| !o.is_empty());
    let own_words = !req.description.trim().is_empty()
        && !req.description.trim_end().ends_with("requires approval");

    let batch = dcode_ai_core::approval::batch_size(&req.description);
    if batch.is_none()
        && known
        && let Some((_, tool)) = dcode_ai_core::mcp_label::parts(&req.tool)
    {
        const MOST: usize = 10;
        let fields = dcode_ai_core::mcp_label::fields(&req.tool, &input);
        let key_w = fields
            .iter()
            .take(MOST)
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(0)
            .min(w / 2);
        let mut out = Vec::new();
        for (k, v) in fields.iter().take(MOST) {
            let key = truncate_chars(k, key_w);
            let pad = " ".repeat(key_w.saturating_sub(key.chars().count()) + 2);
            // Two lines of a long value, then `…`.
            let room = w.saturating_sub(key_w + 2).max(8);
            let mut rows = wrap_text(v, room);
            if rows.len() > 2 {
                rows.truncate(2);
                rows[1] = format!("{}…", truncate_chars(&rows[1], room.saturating_sub(1)));
            }
            let mut rows = rows.into_iter();
            out.push(Line::from(vec![
                Span::styled(format!("  {key}{pad}"), Style::default().fg(theme::muted())),
                Span::styled(rows.next().unwrap_or_default(), text_style),
            ]));
            for r in rows {
                out.push(Line::from(Span::styled(
                    format!("{}{r}", " ".repeat(key_w + 4)),
                    text_style,
                )));
            }
        }
        if fields.len() > MOST {
            out.push(muted(format!("  … +{} more fields", fields.len() - MOST)));
        }
        if dcode_ai_core::mcp_label::operation(&req.tool, &input).is_some() {
            out.push(muted(format!("  through {tool}")));
        }
        return out;
    }

    let text = if batch.is_some() {
        // Under its heading: the calls, one by one.
        req.description
            .split_once('\n')
            .map_or_else(String::new, |(_, list)| list.to_string())
    } else if let Some(cmd) = input["command"].as_str() {
        cmd.to_string()
    } else if own_words {
        req.description.clone()
    } else {
        let preview = tool_input_preview(&req.tool, &req.input);
        if preview.is_empty() {
            req.description.clone()
        } else {
            preview
        }
    };
    let rows: Vec<String> = text
        .trim()
        .lines()
        .flat_map(|l| wrap_text(l, w))
        .filter(|l| !l.trim().is_empty())
        .collect();
    // The start and the end: a command's last step matters as much.
    // A list of calls shows whole: each is something to agree to.
    let head: usize = if batch.is_some() { 60 } else { 8 };
    const TAIL: usize = 4;
    let mut out = Vec::new();
    let line = |r: &String| Line::from(Span::styled(format!("  {r}"), text_style));
    if rows.len() > head + TAIL + 1 {
        out.extend(rows[..head].iter().map(line));
        out.push(muted(format!(
            "  … {} more lines …",
            rows.len() - head - TAIL
        )));
        out.extend(rows[rows.len() - TAIL..].iter().map(line));
    } else {
        out.extend(rows.iter().map(line));
    }
    if input["command"].is_string() && own_words && req.description.trim() != text.trim() {
        out.push(muted(format!(
            "  {}",
            truncate_chars(req.description.trim(), w)
        )));
    }
    out
}

fn approval_box(g: &TuiSessionState, req: &ApprovalRequest, inner_w: usize) -> PromptBox {
    let ui = tool_ui::metadata(&req.tool);
    let path = tool_input_path(&req.tool, &req.input);
    let is_edit = matches!(ui.family, "edit");
    let creating = req.tool == "write_file"
        && path
            .as_deref()
            .is_some_and(|p| !g.workspace_root.join(p).exists());
    let title = match (ui.family, req.tool.as_str()) {
        ("shell", _) => "Bash command".to_string(),
        (_, "write_file") if creating => "Create file".to_string(),
        ("edit", _) => "Edit file".to_string(),
        _ => {
            let label = tool_ui::call_label(
                &req.tool,
                &serde_json::from_str(&req.input).unwrap_or_default(),
            );
            match dcode_ai_core::approval::batch_size(&req.description) {
                Some(n) => format!("{label} ×{n}"),
                None => label,
            }
        }
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    if g.approval_hunk_mode && !g.approval_hunk_selection.is_empty() {
        lines.extend(approval_hunk_lines(
            req,
            &g.workspace_root,
            &g.approval_hunk_selection,
            g.approval_hunk_cursor,
            inner_w,
        ));
        let on = g.approval_hunk_selection.iter().filter(|&&s| s).count();
        return PromptBox {
            title: format!(
                "{title} · {on} of {} hunks",
                g.approval_hunk_selection.len()
            ),
            color: theme::warn(),
            lines,
            keep_tail: 0,
            hint: "↑↓ move · space toggle · y/n accept / reject · enter apply".into(),
        };
    }

    let numbered = crate::tui::render::tool_detail::approval_numbered_diff(
        &req.tool,
        &req.input,
        &g.workspace_root,
        inner_w.saturating_sub(1),
        16,
    );
    let diff = if numbered.is_some() {
        Vec::new()
    } else {
        approval_diff_preview(&req.tool, &req.input, inner_w.saturating_sub(2))
    };
    if let Some(lines_with_numbers) = numbered {
        lines.extend(lines_with_numbers);
    } else if !diff.is_empty() {
        for l in diff {
            let mut spans = vec![Span::raw(" ")];
            spans.extend(l.spans);
            lines.push(Line::from(spans));
        }
    } else {
        lines.extend(call_rows(req, inner_w));
    }
    // From here on: the question and choices, never cut off.
    let tail_start = lines.len();
    lines.push(Line::default());

    let file = path.unwrap_or_else(|| "this file".into());
    let question = if creating {
        format!("Do you want to create {file}?")
    } else if is_edit {
        format!("Do you want to make this edit to {file}?")
    } else {
        "Do you want to proceed?".to_string()
    };
    lines.push(Line::from(Span::styled(
        truncate_chars(&question, inner_w),
        Style::default().fg(theme::text()),
    )));
    let options = vec![
        "Yes".to_string(),
        format!(
            "Yes, and don't ask again for {}",
            dcode_ai_core::approval::describe_allow_pattern(&req.allow_pattern())
        ),
        "No, and tell dcode-ai what to do differently (esc)".to_string(),
    ];
    lines.extend(numbered_options(
        &options,
        g.approval_option_index.min(2),
        inner_w,
    ));
    // Offered when the edit splits into more than one hunk to choose from.
    let mut hint = "↑↓ or 1-3 · enter choose · esc no".to_string();
    if is_edit
        && crate::tui::diff_hunk::extract_approval_hunks(&req.tool, &req.input, &g.workspace_root)
            .len()
            > 1
    {
        hint = "↑↓ or 1-3 · enter choose · h choose hunks · esc no".into();
    }
    if !g.input_buffer.is_empty() {
        lines.push(muted(truncate_chars(
            &format!("  ✎ {}▏ (Enter sends it as a message)", g.input_buffer),
            inner_w,
        )));
    }
    let keep_tail = lines.len() - tail_start;
    PromptBox {
        title,
        color: theme::warn(),
        lines,
        keep_tail,
        hint,
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn muted(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(
        text.into(),
        Style::default().fg(theme::muted()),
    ))
}

fn option_line(selected: bool, label: &str, inner_w: usize) -> Line<'static> {
    let text = truncate_chars(label, inner_w.saturating_sub(2));
    popup::row(
        selected,
        vec![Span::styled(text, popup::label_style(selected))],
        inner_w,
    )
}

fn numbered_options(labels: &[String], selected: usize, inner_w: usize) -> Vec<Line<'static>> {
    labels
        .iter()
        .enumerate()
        .map(|(i, l)| option_line(i == selected, &format!("{}. {l}", i + 1), inner_w))
        .collect()
}

/// Height the card needs for `pb`, capped at `max`.
pub(crate) fn prompt_box_height(pb: &PromptBox, max: u16) -> u16 {
    (pb.lines.len() as u16 + popup::FRAME_H).min(max)
}

/// `lines` fitted into `rows`: when they don't fit, the last `keep_tail`
/// stay and the lines above them are cut, with a note of how many.
pub(crate) fn fit_lines(
    mut lines: Vec<Line<'static>>,
    keep_tail: usize,
    rows: usize,
) -> Vec<Line<'static>> {
    if lines.len() <= rows || keep_tail == 0 {
        return lines;
    }
    let keep_tail = keep_tail.min(lines.len());
    let tail = lines.split_off(lines.len() - keep_tail);
    if tail.len() >= rows {
        // Not even room for the choices: show as many of them as fit.
        return tail[tail.len() - rows..].to_vec();
    }
    let room = rows - tail.len() - 1;
    let hidden = lines.len() - room;
    lines.truncate(room);
    lines.push(Line::from(Span::styled(
        format!(
            "  … {hidden} more line{} above the choices",
            if hidden == 1 { "" } else { "s" }
        ),
        Style::default().fg(theme::muted()),
    )));
    lines.extend(tail);
    lines
}

pub(crate) fn render_prompt_box(frame: &mut ratatui::Frame<'_>, area: Rect, pb: PromptBox) {
    frame.render_widget(ClearWidget, area);
    let rows = area.height.saturating_sub(popup::FRAME_H) as usize;
    let lines = fit_lines(pb.lines, pb.keep_tail, rows);
    let block = popup::card(&pb.title, "", &pb.hint, pb.color, area.width);
    frame.render_widget(Paragraph::new(Text::from(lines)).block(block), area);
}

/// The `Ctrl+F` box shows results from this line on (query, blank line).
pub(crate) const FIND_FIRST_RESULT_LINE: u16 = 2;

/// The `Ctrl+F` results shown with `sel` selected of `n`: (first, count).
pub(crate) fn find_window(sel: usize, n: usize) -> (usize, usize) {
    const VISIBLE: usize = 7;
    let start = sel
        .saturating_sub(VISIBLE / 2)
        .min(n.saturating_sub(VISIBLE));
    (start, VISIBLE.min(n - start))
}

/// The permission picker's rows, in `permission_mode_from_index` order.
pub(crate) const PERMISSION_LABELS: [&str; 6] = [
    "Ask — ask before edits and commands",
    "Plan — read-only, plan first",
    "Accept edits — edit files without asking, ask for commands",
    "Don't ask — run only what's allowed, refuse the rest",
    "Bypass — never ask (dangerous)",
    "Auto — run ordinary work, ask for risky actions",
];

/// A window of `rows` around `sel` that fits `visible` lines.
fn window(len: usize, sel: usize, visible: usize) -> std::ops::Range<usize> {
    let start = sel
        .saturating_sub(visible / 2)
        .min(len.saturating_sub(visible));
    start..(start + visible).min(len)
}

/// `Ctrl+R`: search the prompts you sent.
fn history_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let matches = g.history_search_matches(&g.composer_history_search_items);
    let sel = g
        .composer_history_search_index
        .min(matches.len().saturating_sub(1));
    let mut lines = vec![popup::search(
        &g.composer_history_search_query,
        "type to search what you sent",
    )];
    lines.push(Line::default());
    if matches.is_empty() {
        lines.push(muted(if g.composer_history_search_items.is_empty() {
            "no prompts sent yet"
        } else {
            "no matches"
        }));
    }
    for i in window(matches.len(), sel, 8) {
        lines.push(option_line(i == sel, &one_line(&matches[i]), inner_w));
    }
    PromptBox {
        title: "Prompt history".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "↑↓ move · enter use · esc close".into(),
    }
}

/// `Ctrl+X K`: the replies you pinned with `Ctrl+K`.
fn pins_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let n = g.pinned_notes.len();
    let sel = g.pins_modal_index.min(n.saturating_sub(1));
    let mut lines = Vec::new();
    if n == 0 {
        lines.push(muted("nothing pinned yet — Ctrl+K pins the latest reply"));
    }
    for i in window(n, sel, 8) {
        lines.push(option_line(
            i == sel,
            &one_line(&g.pinned_notes[i].body),
            inner_w,
        ));
    }
    PromptBox {
        title: "Pinned".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "↑↓ move · enter put in the prompt · f6 copy · backspace remove · esc close".into(),
    }
}

/// `/branch`: type to filter, Enter switches.
fn branch_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let shown = crate::tui::branch_picker::filtered_branch_indices(
        &g.branch_picker_branches,
        &g.branch_picker_query,
    );
    let sel = g.branch_picker_index.min(shown.len().saturating_sub(1));
    let mut lines = vec![popup::search(&g.branch_picker_query, "type to filter")];
    lines.push(Line::default());
    if shown.is_empty() {
        lines.push(muted("no matching branch"));
    }
    for i in window(shown.len(), sel, 8) {
        let name = &g.branch_picker_branches[shown[i]];
        lines.push(option_line(i == sel, name, inner_w));
    }
    PromptBox {
        title: "Branch".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "↑↓ move · enter switch · esc cancel".into(),
    }
}

fn permission_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let labels: Vec<String> = PERMISSION_LABELS.iter().map(|s| s.to_string()).collect();
    let mut lines = vec![
        muted("What may dcode-ai do without asking?"),
        Line::default(),
    ];
    lines.extend(numbered_options(
        &labels,
        g.permission_picker_index.min(labels.len() - 1),
        inner_w,
    ));
    PromptBox {
        title: "Permissions".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "↑↓ move · enter choose · esc cancel".into(),
    }
}

/// Console sign-in: open the link, paste the code it shows.
fn oauth_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let mut lines = vec![muted(
        "Open this link, sign in, then paste the code it shows:",
    )];
    for part in wrap_text(&g.anthropic_oauth_url, inner_w.saturating_sub(2).max(10)) {
        lines.push(Line::from(Span::styled(
            part,
            Style::default().fg(theme::accent()),
        )));
    }
    lines.push(Line::default());
    // The code is a secret: show only that something was pasted.
    let typed = g.anthropic_oauth_code_input.chars().count();
    lines.push(Line::from(vec![
        Span::styled("> ", Style::default().fg(theme::accent())),
        Span::styled(
            if typed == 0 {
                "▏".to_string()
            } else {
                format!("{}▏ ({typed} characters)", "•".repeat(typed.min(24)))
            },
            Style::default().fg(theme::text()),
        ),
    ]));
    PromptBox {
        title: "Sign in to Claude".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: "ctrl+v paste · enter sign in · esc cancel".into(),
    }
}

/// `Ctrl+F`: the query, how many matches, and the matching lines around the
/// selected one, the match highlighted.
fn find_box(g: &TuiSessionState, inner_w: usize) -> PromptBox {
    let query = g.transcript_search_query.clone();
    let matches = g.transcript_matches();
    let n = matches.len();
    let sel = if n == 0 {
        0
    } else {
        g.transcript_search_index.min(n - 1)
    };
    let count = if query.trim().is_empty() {
        "type to search the conversation".to_string()
    } else if n == 0 {
        "no matches".to_string()
    } else {
        format!("{} of {n}", sel + 1)
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("⌕ ", Style::default().fg(theme::accent())),
        Span::styled(
            format!("{query}▏"),
            Style::default()
                .fg(theme::text())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("   {count}"), Style::default().fg(theme::muted())),
    ])];
    lines.push(Line::default());
    let (start, shown) = find_window(sel, n);
    let needle = query.trim().to_lowercase();
    for (i, m) in matches.iter().enumerate().skip(start).take(shown) {
        let (who, text) = (m.who, &m.text);
        let mark = if i == sel { "❯ " } else { "  " };
        let room = inner_w.saturating_sub(who.len() + 6);
        // Keep the match in view on long lines.
        let lower = text.to_lowercase();
        let at = lower.find(&needle).unwrap_or(0);
        let skip = at.saturating_sub(room / 3);
        let skip = (0..=skip)
            .rev()
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(0);
        let shown: String = if skip > 0 {
            format!("…{}", &text[skip..])
        } else {
            text.to_string()
        };
        let shown = truncate_chars(&shown, room);
        let mut spans = vec![
            Span::styled(mark, Style::default().fg(theme::accent())),
            Span::styled(format!("{who:>8} "), Style::default().fg(theme::muted())),
        ];
        let base = if i == sel {
            Style::default().fg(theme::text())
        } else {
            Style::default().fg(theme::muted())
        };
        let hit = Style::default()
            .fg(theme::bg())
            .bg(theme::warn())
            .add_modifier(Modifier::BOLD);
        let lower_shown = shown.to_lowercase();
        let mut pos = 0;
        while !needle.is_empty()
            && let Some(rel) = lower_shown[pos..].find(&needle)
        {
            let a = pos + rel;
            let b = a + needle.len();
            if !shown.is_char_boundary(a) || !shown.is_char_boundary(b) {
                break;
            }
            spans.push(Span::styled(shown[pos..a].to_string(), base));
            spans.push(Span::styled(shown[a..b].to_string(), hit));
            pos = b;
        }
        spans.push(Span::styled(shown[pos..].to_string(), base));
        lines.push(if i == sel {
            // The match keeps its own colours on the band.
            let used: usize = spans.iter().map(|s| s.width()).sum();
            spans.push(Span::raw(" ".repeat(inner_w.saturating_sub(used))));
            for s in spans.iter_mut().filter(|s| s.style.bg.is_none()) {
                s.style = s.style.bg(theme::select_band());
            }
            Line::from(spans)
        } else {
            Line::from(spans)
        });
    }
    PromptBox {
        title: "Find in conversation".into(),
        color: theme::accent(),
        lines,
        keep_tail: 0,
        hint: if n == 0 && !query.trim().is_empty() {
            "ctrl+s search past sessions · esc close".into()
        } else {
            "enter go to · ↓ / ↑ next / previous · ctrl+s past sessions · esc close".into()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::state::{BacktrackKey, DisplayBlock};

    fn state() -> TuiSessionState {
        TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            std::path::PathBuf::from("/nonexistent-ws"),
            false,
        )
    }

    fn text(pb: &PromptBox) -> String {
        pb.lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .chain(std::iter::once(pb.hint.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn choices_stay_when_the_box_is_short() {
        let mut lines: Vec<Line<'static>> =
            (0..30).map(|i| Line::from(format!("diff {i}"))).collect();
        lines.push(Line::default());
        lines.push(Line::from("Do you want to create x?"));
        lines.push(Line::from("❯ 1. Yes"));
        lines.push(Line::from("  2. No"));
        let out = fit_lines(lines, 4, 10);
        let text: Vec<String> = out.iter().map(|l| l.to_string()).collect();
        assert_eq!(text.len(), 10);
        assert_eq!(text[0], "diff 0");
        assert!(text[5].contains("25 more lines"), "{text:?}");
        assert_eq!(text[9], "  2. No");
        assert_eq!(text[7], "Do you want to create x?");
        // Fits: unchanged.
        let short = vec![Line::from("a"), Line::from("b")];
        assert_eq!(fit_lines(short, 1, 5).len(), 2);
    }

    #[test]
    fn edit_approval_reads_like_claude() {
        let mut g = state();
        g.active_approval = Some(ApprovalRequest {
            call_id: "c1".into(),
            tool: "edit_file".into(),
            description: String::new(),
            input: r#"{"path":"a.txt","old_string":"line 11","new_string":"line ELEVEN"}"#.into(),
        });
        let pb = active_prompt_box(&g, 70).expect("prompt");
        let t = text(&pb);
        assert_eq!(pb.title, "Edit file");
        assert!(
            t.contains("- line 11") && t.contains("+ line ELEVEN"),
            "{t}"
        );
        assert!(t.contains("Do you want to make this edit to a.txt?"), "{t}");
        assert!(t.contains("❯ 1. Yes"), "{t}");
        assert!(t.contains("3. No, and tell dcode-ai what to do differently (esc)"));
    }

    #[test]
    fn edit_approval_shows_real_line_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let body: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        std::fs::write(dir.path().join("a.txt"), body).unwrap();
        let mut g = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            dir.path().to_path_buf(),
            false,
        );
        g.active_approval = Some(ApprovalRequest {
            call_id: "c1".into(),
            tool: "edit_file".into(),
            description: String::new(),
            input: r#"{"path":"a.txt","old_string":"line 15\n","new_string":"line FIFTEEN\n"}"#
                .into(),
        });
        let t = text(&active_prompt_box(&g, 80).expect("prompt"));
        assert!(t.contains("a.txt  +1 −1"), "{t}");
        assert!(t.contains("   15       - line 15"), "{t}");
        assert!(t.contains("         15 + line FIFTEEN"), "{t}");
        assert!(t.contains("Do you want to make this edit to a.txt?"), "{t}");
    }

    #[test]
    fn bash_approval_shows_the_command() {
        let mut g = state();
        g.active_approval = Some(ApprovalRequest {
            call_id: "c1".into(),
            tool: "execute_bash".into(),
            description: "Run the tests".into(),
            input: r#"{"command":"cargo test"}"#.into(),
        });
        g.approval_option_index = 1;
        let pb = active_prompt_box(&g, 70).expect("prompt");
        let t = text(&pb);
        assert_eq!(pb.title, "Bash command");
        assert!(t.contains("cargo test"), "{t}");
        assert!(t.contains("Do you want to proceed?"));
        assert!(t.contains("❯ 2. Yes, and don't ask again"), "{t}");
    }

    #[test]
    fn an_approval_shows_what_would_change() {
        let ask = |tool: &str, input: &str, description: &str| {
            let mut g = state();
            g.active_approval = Some(ApprovalRequest {
                call_id: "c1".into(),
                tool: tool.into(),
                description: description.into(),
                input: input.into(),
            });
            let pb = active_prompt_box(&g, 80).expect("prompt");
            (pb.title.clone(), text(&pb))
        };
        let (title, t) = ask(
            "mcp__tracker__executeDestructive",
            r#"{"cloudId":"c1","name":"deleteProject","inputs":{"projectId":9,"why":"old"}}"#,
            "Tool `x` requires approval",
        );
        assert_eq!(title, "Tracker · deleteProject");
        assert!(t.contains("projectId  9"), "{t}");
        assert!(t.contains("old") && t.contains("c1"), "{t}");
        assert!(t.contains("through executeDestructive"), "{t}");
        assert!(
            t.contains("don't ask again for Tracker · deleteProject"),
            "{t}"
        );
        // The end of a long command shows, not only its start.
        let long = format!("{} && rm -r out", "echo a && ".repeat(200));
        let input = serde_json::json!({ "command": long }).to_string();
        let (_, t) = ask("execute_bash", &input, "Tool `x` requires approval");
        assert!(t.contains("rm -r out") && t.contains("more lines"), "{t}");
        // A click is described by the agent, which knows the page.
        let (_, t) = ask(
            "browser",
            r#"{"action":"click","ref":53}"#,
            "click button \"Delete\"\non https://example.com",
        );
        assert!(t.contains("click button \"Delete\""), "{t}");
        assert!(t.contains("on https://example.com"), "{t}");
    }

    #[test]
    fn a_batch_prompt_lists_every_call() {
        let list: String = (1..=20).map(|n| format!("\n{n}. projectId {n}")).collect();
        let mut g = state();
        g.active_approval = Some(ApprovalRequest {
            call_id: "c1".into(),
            tool: "mcp__tracker__change".into(),
            description: format!("All 20 calls:{list}"),
            input: r#"{"name":"update","inputs":{"projectId":1}}"#.into(),
        });
        let pb = active_prompt_box(&g, 80).expect("prompt");
        assert_eq!(pb.title, "Tracker · update ×20");
        let t = text(&pb);
        for n in 1..=20 {
            assert!(t.contains(&format!("{n}. projectId {n}")), "{t}");
        }
    }

    #[test]
    fn rewind_flow_lists_messages_then_scopes() {
        let mut g = state();
        g.blocks.push(DisplayBlock::User("first ask".into()));
        g.blocks.push(DisplayBlock::Assistant("ok".into()));
        g.blocks.push(DisplayBlock::User("second ask".into()));
        assert!(g.open_backtrack());
        let t = text(&active_prompt_box(&g, 70).expect("picker"));
        assert!(
            t.contains("❯ > second ask") && t.contains("> first ask"),
            "{t}"
        );

        g.apply_backtrack_key(BacktrackKey::Accept);
        let pb = active_prompt_box(&g, 70).expect("scope");
        let t = text(&pb);
        assert_eq!(pb.title, "Rewind");
        assert!(t.contains("❯ 1. Restore code and conversation"), "{t}");
        assert!(t.contains("3. Restore code"));
    }

    #[test]
    fn plan_exit_offers_build_modes() {
        let mut g = state();
        g.plan_exit_index = Some(0);
        let pb = active_prompt_box(&g, 70).expect("plan exit");
        let t = text(&pb);
        assert_eq!(pb.title, "Ready to code?");
        assert!(t.contains("❯ 1. Yes, and auto-accept edits"));
        assert!(t.contains("3. No, keep planning"));
    }

    #[test]
    fn approval_outranks_other_prompts() {
        let mut g = state();
        g.plan_exit_index = Some(0);
        g.active_approval = Some(ApprovalRequest {
            call_id: "c1".into(),
            tool: "fetch_url".into(),
            description: "fetch".into(),
            input: r#"{"url":"https://example.com"}"#.into(),
        });
        assert_eq!(active_prompt_box(&g, 70).unwrap().title, "Fetch");
    }

    #[test]
    fn question_reads_like_claude() {
        use dcode_ai_common::event::QuestionOption;
        let mut g = state();
        g.active_question = Some(InteractiveQuestionPayload {
            question_id: "q1".into(),
            call_id: "c1".into(),
            prompt: "Which database?".into(),
            options: vec![
                QuestionOption {
                    id: "pg".into(),
                    label: "Postgres".into(),
                    description: Some("Relational, strong consistency".into()),
                },
                QuestionOption {
                    id: "sqlite".into(),
                    label: "SQLite".into(),
                    description: None,
                },
            ],
            allow_custom: true,
            suggested_answer: "pg".into(),
            header: Some("Database".into()),
            multi_select: false,
        });
        g.open_question_modal();
        let pb = active_prompt_box(&g, 70).expect("question box");
        let t = text(&pb);
        assert_eq!(pb.title, "☐ Database");
        assert!(t.contains("Which database?"), "{t}");
        assert!(t.contains("❯ 1. Postgres (Recommended)"), "{t}");
        assert!(t.contains("     Relational, strong consistency"), "{t}");
        assert!(t.contains("  2. SQLite"), "{t}");
        assert!(t.contains("3. Type something."), "{t}");
    }

    #[test]
    fn theme_picker_lists_claude_themes_with_preview() {
        let mut g = state();
        let names: Vec<String> = theme::CLAUDE_THEMES
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        g.open_theme_picker(names, 0);
        let t = text(&active_prompt_box(&g, 70).expect("theme box"));
        assert!(t.contains("❯ 1. Dark mode"), "{t}");
        assert!(t.contains("2. Light mode"));
        assert!(t.contains("Dark mode (colorblind-friendly)"));
        assert!(t.contains("Light mode (ANSI colors only)"));
        assert!(t.contains("Hello, dcode-ai!"), "preview: {t}");
    }
}
