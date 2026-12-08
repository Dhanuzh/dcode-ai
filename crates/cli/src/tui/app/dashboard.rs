//! Full-screen dashboard (hybrid UI, `Ctrl+\` / `/dashboard`):
//! session rail · session pane · context rail, on the alternate screen.

use super::frame::draw_session_pane;
use super::*;
use crate::tui::diff_review::DiffReview;
use crate::tui::render_helpers::truncate_chars;
use crate::tui::state::{DashTarget, RailTab};

pub(super) const LEFT_W: u16 = 26;
pub(super) const RIGHT_W: u16 = 44;
/// Both rails need this many columns to leave a usable centre pane.
const BOTH_RAILS_MIN_W: u16 = 120;
/// Below this only the centre pane is shown.
const RIGHT_RAIL_MIN_W: u16 = 90;

/// Narrowest a dragged rail can get, and the centre pane's minimum.
pub(super) const RAIL_MIN_W: u16 = 16;
pub(super) const CENTRE_MIN_W: u16 = 40;

/// Split the screen into (session rail, centre pane, context rail).
/// `left_w` / `right_w` are the widths the user dragged to (0 = default).
pub(super) fn dashboard_columns(
    area: Rect,
    left_w: u16,
    right_w: u16,
) -> (Option<Rect>, Rect, Option<Rect>) {
    let right_w = if right_w == 0 { RIGHT_W } else { right_w };
    let left_w = if left_w == 0 { LEFT_W } else { left_w };
    if area.width >= BOTH_RAILS_MIN_W.max(left_w + right_w + CENTRE_MIN_W) {
        let cols = Layout::horizontal([
            Constraint::Length(left_w),
            Constraint::Min(CENTRE_MIN_W),
            Constraint::Length(right_w),
        ])
        .split(area);
        (Some(cols[0]), cols[1], Some(cols[2]))
    } else if area.width >= RIGHT_RAIL_MIN_W.max(right_w + CENTRE_MIN_W) {
        let cols = Layout::horizontal([Constraint::Min(CENTRE_MIN_W), Constraint::Length(right_w)])
            .split(area);
        (None, cols[0], Some(cols[1]))
    } else {
        (None, area, None)
    }
}

/// Draw one dashboard frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_dashboard_frame(
    frame: &mut ratatui::Frame<'_>,
    g: &mut TuiSessionState,
    slash_filtered: &[&SlashEntry],
    at_matches: &[String],
    chrome_h: u16,
    transcript_cache: &mut TranscriptRenderCache,
) {
    let area = frame.area();
    frame.render_widget(ClearWidget, area);
    frame.render_widget(
        Block::default().style(Style::default().bg(theme::bg())),
        area,
    );

    // Alt+Z on the terminal pane: the shell gets the whole screen.
    if g.dash_hits.zoom
        && g.terminal_focused()
        && let Some(t) = g.split.term.clone()
    {
        g.dash_hits.targets.clear();
        g.dash_hits.transcript = None;
        crate::tui::split::render_terminal(frame, area, &t, true);
        return;
    }
    let (mut left, mut centre, mut right) =
        dashboard_columns(area, g.dash_hits.left_w, g.dash_hits.right_w);
    // Panels switched off give their room to the centre.
    if g.dash_hits.hide_left
        && let Some(l) = left.take()
    {
        centre = centre.union(l);
    }
    if g.dash_hits.hide_right
        && let Some(r) = right.take()
    {
        centre = centre.union(r);
    }
    // Zoomed: the focused panel (the right one when it has focus, else the
    // conversation) takes the whole screen.
    let zoom_right = g.dash_hits.zoom && g.rail_focus && right.is_some();
    if g.dash_hits.zoom {
        left = None;
        if zoom_right {
            right = Some(area);
        } else {
            right = None;
            centre = area;
        }
    }
    g.dash_hits.targets.clear();
    g.dash_hits.transcript = None;
    g.dash_hits.left_rail = left;
    g.dash_hits.right_rail = right;
    if let Some(rect) = left {
        render_session_rail(frame, rect, g);
    }
    if let Some(rect) = right {
        render_right_rail(frame, rect, g);
    }
    if zoom_right {
        return;
    }
    // The split workspace: panes beside or below the conversation.
    g.settle_side_answer();
    if !g.dash_hits.zoom && g.split.is_split() {
        let agents = g.subagents.clone();
        g.split.fill_placeholders(&agents);
        let (main, panes) = crate::tui::split::layout(centre, &g.split);
        let live = g
            .btw
            .as_ref()
            .filter(|v| !v.done)
            .map(|v| (v.question.clone(), v.answer.clone()));
        let kinds = g.split.panes.clone();
        for (i, (rect, kind)) in panes.iter().zip(kinds.iter()).enumerate() {
            let focused = g.split.focus == i + 1;
            match (kind, g.split.term.as_deref()) {
                (crate::tui::split::PaneKind::Terminal, Some(t)) => {
                    crate::tui::split::render_terminal(frame, *rect, t, focused)
                }
                _ => crate::tui::split::render_pane(
                    frame,
                    *rect,
                    kind,
                    &g.subagents,
                    &g.split.side,
                    live.as_ref().map(|(q, a)| (q.as_str(), a.as_str())),
                    focused,
                ),
            }
            g.dash_hits.targets.push((*rect, DashTarget::Pane(i)));
        }
        centre = main;
    }
    draw_session_pane(
        frame,
        centre,
        g,
        slash_filtered,
        at_matches,
        chrome_h,
        transcript_cache,
    );
}

fn rail_block(title: &str) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme::border()))
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD),
        ))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(theme::bg()))
}

fn heading(text: &str) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::default()
            .fg(theme::muted())
            .add_modifier(Modifier::BOLD),
    ))
}

fn muted(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(
        text.into(),
        Style::default().fg(theme::muted()),
    ))
}

fn plain(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(
        text.into(),
        Style::default().fg(theme::text()),
    ))
}

fn wrapped(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    textwrap::wrap(text, width.max(8))
        .into_iter()
        .map(|l| Line::from(Span::styled(l.into_owned(), style)))
        .collect()
}

/// Last 8 chars of the most distinctive (longest) `-`-separated segment:
/// `session-1791887456044093-0` → `56044093`, `…-child-abcdef12` → `abcdef12`.
fn short_id(id: &str) -> &str {
    let seg = id
        .split('-')
        .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
        .max_by_key(|s| s.len())
        .unwrap_or(id);
    if seg.len() > 8 {
        &seg[seg.len() - 8..]
    } else {
        seg
    }
}

#[cfg(test)]
fn session_rail_lines(g: &TuiSessionState, width: usize) -> Vec<Line<'static>> {
    session_rail_layout(g, width).0
}

/// Session rail lines plus `(line index, sub-agent index)` for click mapping.
fn session_rail_layout(
    g: &TuiSessionState,
    width: usize,
) -> (Vec<Line<'static>>, Vec<(usize, usize)>) {
    let mut agent_rows = Vec::new();
    let mut lines = vec![
        Line::from(vec![
            Span::styled("◆ ", Style::default().fg(theme::accent())),
            Span::styled(
                g.model.clone(),
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        match super::chrome::mode_indicator(&g.permission_mode) {
            // Short form of the footer's mode indicator.
            Some((label, color)) => Line::from(Span::styled(
                label.split(" (").next().unwrap_or(&label).to_string(),
                Style::default().fg(color),
            )),
            None => muted(format!("{} · default mode", g.agent_profile)),
        },
    ];
    if !g.session_id.is_empty() {
        lines.push(muted(format!("session {}", short_id(&g.session_id))));
    }
    lines.push(Line::default());
    lines.push(heading("agents"));

    let (dot, color, state) = if g.busy || g.current_busy_state.is_active() {
        ("●", theme::warn(), "working")
    } else {
        ("●", theme::success(), "idle")
    };
    lines.push(Line::from(vec![
        Span::styled(format!("{dot} "), Style::default().fg(color)),
        Span::styled("main ", Style::default().fg(theme::text())),
        Span::styled(state, Style::default().fg(theme::muted())),
    ]));
    for (idx, agent) in g.subagents.iter().enumerate() {
        agent_rows.push((lines.len(), idx));
        let (dot, color) = if agent.running {
            ("◐", theme::warn())
        } else {
            ("○", theme::muted())
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{dot} "), Style::default().fg(color)),
            Span::styled(
                format!("{} ", short_id(&agent.id)),
                Style::default().fg(theme::text()),
            ),
            Span::styled(agent.phase.clone(), Style::default().fg(theme::muted())),
        ]));
        if !agent.task.is_empty() {
            let task = truncate_chars(&agent.task, width.saturating_sub(2) * 2);
            for l in wrapped(
                &task,
                width.saturating_sub(2),
                Style::default().fg(theme::muted()),
            ) {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(l.spans);
                agent_rows.push((lines.len(), idx));
                lines.push(Line::from(spans));
            }
        }
    }
    if g.subagents.is_empty() {
        lines.push(muted("  no sub-agents"));
    } else {
        lines.push(muted("click / Ctrl+G attach"));
    }
    lines.push(Line::default());
    lines.push(muted("Ctrl+\\ inline view"));
    (lines, agent_rows)
}

pub(super) fn context_rail_lines(g: &TuiSessionState, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![heading("plan")];
    match g.current_plan.as_deref().map(str::trim) {
        Some(plan) if !plan.is_empty() => {
            for raw in plan.lines() {
                lines.extend(wrapped(raw, width, Style::default().fg(theme::text())));
            }
        }
        _ => lines.push(muted("no plan yet")),
    }

    lines.push(Line::default());
    lines.push(heading("usage"));
    lines.push(plain(format!(
        "in {} · out {}",
        compact_tokens(g.input_tokens),
        compact_tokens(g.output_tokens)
    )));
    if dcode_ai_common::config::per_token_billing() {
        lines.push(plain(format!("cost ${:.4} (est.)", g.cost_usd)));
    } else {
        lines.push(muted("on your plan · /usage"));
    }

    let window = dcode_ai_runtime::model_limits::effective_context_window(&g.model) as u64;
    if window > 0 && g.context_tokens > 0 {
        let pct = (g.context_tokens.saturating_mul(100) / window).min(100);
        let filled = (pct as usize * 10 / 100).min(10);
        let color = if pct >= 85 {
            theme::error()
        } else if pct >= 60 {
            theme::warn()
        } else {
            theme::success()
        };
        lines.push(Line::from(vec![
            Span::styled("ctx ", Style::default().fg(theme::text())),
            Span::styled(
                format!("{}{}", "▰".repeat(filled), "▱".repeat(10 - filled)),
                Style::default().fg(color),
            ),
            Span::styled(format!(" {pct}%"), Style::default().fg(theme::text())),
        ]));
        lines.push(muted(format!(
            "{} / {}",
            compact_tokens(g.context_tokens),
            compact_tokens(window)
        )));
    }
    if g.context_compacted {
        lines.push(muted("context compacted"));
    }
    if !g.mcp_server_statuses.is_empty() {
        use dcode_ai_common::event::McpStartupStatus;
        lines.push(Line::default());
        lines.push(heading("mcp"));
        let mut servers: Vec<_> = g.mcp_server_statuses.iter().collect();
        servers.sort_by(|a, b| a.0.cmp(b.0));
        for (name, status) in servers {
            let (dot, color) = match status {
                McpStartupStatus::Ready => ("●", theme::success()),
                McpStartupStatus::Failed { .. } => ("●", theme::error()),
                _ => ("◐", theme::warn()),
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{dot} "), Style::default().fg(color)),
                Span::styled(
                    truncate_chars(name, width.saturating_sub(2)),
                    Style::default().fg(theme::text()),
                ),
            ]));
        }
    }
    lines
}

fn compact_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1_000_000.0),
        n if n >= 1_000 => format!("{:.1}k", n as f64 / 1_000.0),
        n => n.to_string(),
    }
}

fn render_session_rail(frame: &mut ratatui::Frame<'_>, rect: Rect, g: &mut TuiSessionState) {
    let block = rail_block("session");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let (lines, agent_rows) = session_rail_layout(g, inner.width as usize);
    for (line, idx) in agent_rows {
        if (line as u16) < inner.height {
            let row = Rect::new(inner.x, inner.y + line as u16, inner.width, 1);
            g.dash_hits.targets.push((row, DashTarget::Subagent(idx)));
        }
    }
    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
}

fn render_right_rail(frame: &mut ratatui::Frame<'_>, rect: Rect, g: &mut TuiSessionState) {
    let focused = g.rail_focus;

    // Tabs live in the top border: `╭ context │ changes ─╮`, each clickable.
    let tabs = [
        (RailTab::Context, "context"),
        (RailTab::Changes, "changes"),
        (RailTab::Agents, "agents"),
        (RailTab::Files, "files"),
        (RailTab::Office, "office"),
        (RailTab::Team, "team"),
        (RailTab::Scratch, "scratch"),
        (RailTab::Swarm, "swarm"),
    ];
    // A narrow rail gets short names, so every tab stays clickable.
    let full: usize = tabs
        .iter()
        .map(|(_, l)| l.chars().count() + 1)
        .sum::<usize>()
        + 3;
    let short = |t: RailTab| match t {
        RailTab::Context => "ctx",
        RailTab::Changes => "diff",
        RailTab::Agents => "agt",
        RailTab::Files => "files",
        RailTab::Office => "office",
        RailTab::Team => "team",
        RailTab::Scratch => "scr",
        RailTab::Swarm => "swm",
    };
    // The team tab only once people can be here (`/invite`, joined).
    let team = g.team_visible();
    let tabs: Vec<(RailTab, &str)> = tabs
        .iter()
        .filter(|(t, _)| *t != RailTab::Team || team)
        .map(|(t, l)| {
            (
                *t,
                if full > rect.width as usize {
                    short(*t)
                } else {
                    *l
                },
            )
        })
        .collect();
    if !team && g.rail_tab == RailTab::Team {
        g.rail_tab = RailTab::Context;
    }
    let mut spans = vec![Span::raw(" ")];
    let mut x = rect.x + 2;
    for (i, (tab, label)) in tabs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("│", Style::default().fg(theme::border())));
            x += 1;
        }
        let style = if *tab == g.rail_tab {
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::muted())
        };
        let w = label.chars().count() as u16;
        g.dash_hits
            .targets
            .push((Rect::new(x, rect.y, w, 1), DashTarget::Tab(*tab)));
        spans.push(Span::styled(*label, style));
        x += w;
    }
    spans.push(Span::raw(" "));

    let border = if focused {
        theme::accent()
    } else {
        theme::border()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title(Line::from(spans))
        .title_bottom(Line::from(Span::styled(
            if focused && g.file_view.is_some() {
                " ↑↓ PgUp/PgDn · e editor · Esc close "
            } else if focused {
                " ←/→ tabs · Esc back "
            } else {
                " Alt+1-8 · Ctrl+D focus "
            },
            Style::default().fg(theme::muted()),
        )))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(theme::bg()));
    let body = block.inner(rect);
    frame.render_widget(block, rect);
    if body.height == 0 {
        return;
    }
    // A file opened from the transcript covers the tab until closed.
    if let Some(view) = g.file_view.as_mut() {
        let head = Line::from(vec![
            Span::styled(
                view.label.clone(),
                Style::default()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                view.line.map(|l| format!(":{l}")).unwrap_or_default(),
                Style::default().fg(theme::muted()),
            ),
            Span::styled(
                format!("  {} lines", view.len()),
                Style::default().fg(theme::muted()),
            ),
        ]);
        let mut rows = vec![head];
        rows.extend(
            view.visible(body.height.saturating_sub(1) as usize)
                .iter()
                .cloned(),
        );
        frame.render_widget(Paragraph::new(Text::from(rows)), body);
        return;
    }
    match g.rail_tab {
        RailTab::Context => frame.render_widget(
            Paragraph::new(Text::from(context_rail_lines(g, body.width as usize))),
            body,
        ),
        RailTab::Changes => {
            let (lines, item_rows) = changes_lines(
                &g.diff_review,
                body.width as usize,
                body.height as usize,
                focused,
            );
            for (line, item) in item_rows {
                let row = Rect::new(body.x, body.y + line as u16, body.width, 1);
                g.dash_hits
                    .targets
                    .push((row, DashTarget::ReviewItem(item)));
            }
            frame.render_widget(Paragraph::new(Text::from(lines)), body);
        }
        RailTab::Agents => frame.render_widget(
            Paragraph::new(Text::from(agents_lines(
                &g.subagents,
                body.width as usize,
                body.height as usize,
            ))),
            body,
        ),
        RailTab::Office => {
            use crate::tui::office::PersonRole;
            g.office.tidy();
            let tick = crate::tui::app::office_tick();
            // Who is here, under the room.
            let mut here: Vec<Line> = vec![muted("here now")];
            for p in g.office.people_ordered() {
                let (role, color) = match p.role {
                    PersonRole::Owner => ("you", theme::accent()),
                    PersonRole::Joined => ("joined", ratatui::style::Color::Rgb(0x3f, 0x7f, 0xbf)),
                    PersonRole::Watching => ("watching", theme::muted()),
                };
                here.push(Line::from(vec![
                    Span::styled("  ● ", Style::default().fg(color)),
                    Span::styled(
                        truncate_chars(&p.name, (body.width as usize).saturating_sub(16)),
                        Style::default().fg(theme::text()),
                    ),
                    Span::styled(format!("  {role}"), Style::default().fg(theme::muted())),
                ]));
            }
            let list_h = (here.len() as u16 + 1).min(body.height / 3);
            let n = g.office.stations().len();
            // A team: everyone small, so five or more fit in the panel.
            let compact = n > 2;
            let room_h = if compact {
                crate::tui::office::mini_height(body.width, n)
            } else {
                crate::tui::office::office_layout(body.width, body.height.saturating_sub(list_h), n)
                    .1
            };
            let room = Rect {
                height: room_h.min(body.height.saturating_sub(list_h).max(4)),
                ..body
            };
            if compact {
                frame.render_widget(
                    crate::tui::office::MiniOfficeView {
                        office: &g.office,
                        tick,
                    },
                    room,
                );
            } else {
                frame.render_widget(
                    crate::tui::office::OfficeView {
                        office: &g.office,
                        tick,
                        selected: None,
                    },
                    room,
                );
            }
            let below = Rect {
                y: room.y + room.height + 1,
                height: body.height.saturating_sub(room.height + 1),
                ..body
            };
            if below.height > 0 {
                frame.render_widget(Paragraph::new(Text::from(here)), below);
            }
        }
        RailTab::Team => render_team(frame, body, g),
        RailTab::Scratch => render_scratch(frame, body, g),
        RailTab::Swarm => render_swarm(frame, body, g),
        RailTab::Files if g.explorer.touched_only => frame.render_widget(
            Paragraph::new(Text::from(files_lines(
                &g.file_map,
                body.width as usize,
                body.height as usize,
            ))),
            body,
        ),
        RailTab::Files => render_explorer(frame, body, g),
    }
}

/// The team tab like a chat app: the shared to-dos on top, the messages as
/// bubbles (yours on the right), and a box to type in at the bottom.
fn render_team(frame: &mut ratatui::Frame<'_>, body: Rect, g: &TuiSessionState) {
    let w = body.width as usize;
    // To-dos (open ones; at most 4 lines).
    let open: Vec<(usize, &crate::tui::team::TeamTodo)> = g
        .team
        .todos
        .iter()
        .enumerate()
        .filter(|(_, t)| t.done_by.is_none())
        .collect();
    let mut top = vec![muted(format!(
        "to-dos · {} open · /todo <text> · /todo done",
        open.len()
    ))];
    for (i, t) in open.iter().take(4) {
        top.push(Line::from(vec![
            Span::styled(
                format!(" #{} ☐ ", i + 1),
                Style::default().fg(theme::accent()),
            ),
            Span::styled(
                truncate_chars(&t.text, w.saturating_sub(8)),
                Style::default().fg(theme::text()),
            ),
        ]));
    }
    if open.len() > 4 {
        top.push(muted(format!("  … {} more (/todo)", open.len() - 4)));
    }
    // Who's here — or how to get someone here.
    let others: Vec<String> = g
        .office
        .people_ordered()
        .into_iter()
        .filter(|p| p.leaving.is_none())
        .filter(|p| match &g.office.me {
            Some(me) => *me != p.id,
            None => p.role != crate::tui::office::PersonRole::Owner,
        })
        .map(|p| match p.role {
            crate::tui::office::PersonRole::Watching => format!("{} (watching)", p.name),
            crate::tui::office::PersonRole::Owner => format!("{} (host)", p.name),
            _ => p.name.clone(),
        })
        .collect();
    top.push(Line::default());
    if others.is_empty() {
        top.push(muted(
            "Nobody else is here yet — /invite to bring someone in",
        ));
        top.push(muted(
            "(or dcode-ai join <session-id> from another terminal)",
        ));
    } else {
        top.push(Line::from(vec![
            Span::styled("● ", Style::default().fg(theme::success())),
            Span::styled(
                truncate_chars(
                    &format!("here: {}", others.join(" · ")),
                    w.saturating_sub(2),
                ),
                Style::default().fg(theme::text()),
            ),
        ]));
    }
    let top_h = (top.len() as u16 + 1).min(body.height / 2);
    let input_h = 3u16.min(body.height.saturating_sub(top_h));
    let chat_h = body.height.saturating_sub(top_h + input_h);
    let rows = Layout::vertical([
        Constraint::Length(top_h),
        Constraint::Length(chat_h),
        Constraint::Length(input_h),
    ])
    .split(body);
    frame.render_widget(Paragraph::new(Text::from(top)), rows[0]);

    // Messages, newest at the bottom.
    let me = match &g.office.me {
        Some(id) => g
            .office
            .people
            .iter()
            .find(|p| p.id == *id)
            .map(|p| p.name.clone()),
        None => g
            .office
            .people
            .iter()
            .find(|p| p.role == crate::tui::office::PersonRole::Owner)
            .map(|p| p.name.clone()),
    }
    .unwrap_or_default();
    let bubble_w = (w * 4 / 5).max(10);
    let mut lines: Vec<Line> = Vec::new();
    if g.team.chat.is_empty() {
        lines.push(muted(
            "no messages yet — only people see these, not the agent",
        ));
    }
    for c in &g.team.chat {
        let mine = c.name == me;
        let pad = |text: String| -> String {
            if mine {
                let n = text.chars().count();
                format!("{}{text}", " ".repeat(w.saturating_sub(n)))
            } else {
                text
            }
        };
        lines.push(Line::default());
        let header = if mine {
            format!("{} · you", c.at.strftime("%H:%M"))
        } else {
            format!("{} · {}", c.name, c.at.strftime("%H:%M"))
        };
        lines.push(Line::from(Span::styled(
            pad(header),
            Style::default()
                .fg(if mine {
                    theme::muted()
                } else {
                    theme::accent()
                })
                .add_modifier(ratatui::style::Modifier::BOLD),
        )));
        let bubble = Style::default().fg(theme::text()).bg(theme::surface());
        if !c.text.is_empty() {
            for part in textwrap::wrap(&c.text, bubble_w.saturating_sub(2)) {
                lines.push(Line::from(Span::styled(pad(format!(" {part} ")), bubble)));
            }
        }
        if let Some(img) = &c.image {
            let thumb_w = c.thumb.first().map_or(0, |l| l.spans.len());
            let indent = if mine { w.saturating_sub(thumb_w) } else { 0 };
            for row in &c.thumb {
                let mut spans = vec![Span::raw(" ".repeat(indent))];
                spans.extend(row.spans.iter().cloned());
                lines.push(Line::from(spans));
            }
            lines.push(Line::from(Span::styled(
                pad(format!("▣ {} · {}×{} · /chat open", img.name, img.w, img.h)),
                Style::default().fg(theme::muted()),
            )));
        }
    }
    let skip = lines.len().saturating_sub(rows[1].height as usize);
    let shown: Vec<Line> = lines.into_iter().skip(skip).collect();
    frame.render_widget(Paragraph::new(Text::from(shown)), rows[1]);

    // The box to type in.
    let typing = g.team_typing;
    let text = if g.team_input.is_empty() && !typing {
        Span::styled(
            "Alt+6 or /chat to type…",
            Style::default().fg(theme::muted()),
        )
    } else if g.team_input.is_empty() {
        Span::styled(
            "message the team… (Enter send · Ctrl+V a screenshot · Esc back)",
            Style::default().fg(theme::muted()),
        )
    } else {
        let room = w.saturating_sub(4);
        let n = g.team_input.chars().count();
        let shown: String = g.team_input.chars().skip(n.saturating_sub(room)).collect();
        Span::styled(format!("{shown}▏"), Style::default().fg(theme::text()))
    };
    frame.render_widget(
        Paragraph::new(Line::from(text)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(if typing {
                    theme::accent()
                } else {
                    theme::border()
                })),
        ),
        rows[2],
    );
}

thread_local! {
    /// The swarm board as last read: (file, modified time, posts).
    static SWARM_CACHE: std::cell::RefCell<(
        std::path::PathBuf,
        Option<std::time::SystemTime>,
        Vec<dcode_ai_common::swarm::Post>,
    )> = Default::default();
}

/// The swarm board's posts, read again only when the file changed.
pub(crate) fn swarm_posts(path: &std::path::Path) -> Vec<dcode_ai_common::swarm::Post> {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    SWARM_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != path || c.1 != mtime {
            *c = (
                path.to_path_buf(),
                mtime,
                dcode_ai_common::swarm::load(path),
            );
        }
        c.2.clone()
    })
}

/// The swarm board lines for a panel `w` wide and `h` high: open claims,
/// then the newest posts (wrapped), newest at the bottom.
pub(crate) fn swarm_lines(
    posts: &[dcode_ai_common::swarm::Post],
    w: usize,
    h: usize,
) -> Vec<Line<'static>> {
    use dcode_ai_common::swarm;
    if posts.is_empty() {
        return vec![
            muted("no posts yet"),
            muted("sub-agents claim work, share findings"),
            muted("and ask each other questions here"),
        ];
    }
    let mut lines = Vec::new();
    let open = swarm::open_claims(posts);
    if !open.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("working on ({})", open.len()),
            Style::default().fg(theme::accent()),
        )));
        for p in open.iter().take(6) {
            let t = format!("⚑ {}: {}", p.who, p.text);
            lines.push(Line::from(truncate_cols(&t, w)));
        }
        lines.push(Line::from(""));
    }
    let mut body: Vec<Line<'static>> = Vec::new();
    for p in posts {
        let color = match p.kind.as_str() {
            "claim" => theme::accent(),
            "finding" => theme::tool(),
            "question" => theme::warn(),
            "done" => theme::success(),
            _ => theme::muted(),
        };
        let head = format!("{} {} ", swarm::icon(&p.kind), p.who);
        let indent = 2;
        let room = w.saturating_sub(head.chars().count()).max(8);
        let mut rest: Vec<char> = p.text.chars().collect();
        let first: String = rest.drain(..rest.len().min(room)).collect();
        body.push(Line::from(vec![
            Span::styled(head, Style::default().fg(color)),
            Span::raw(first),
        ]));
        while !rest.is_empty() {
            let take = rest.len().min(w.saturating_sub(indent).max(8));
            let chunk: String = rest.drain(..take).collect();
            body.push(Line::from(format!("{}{chunk}", " ".repeat(indent))));
        }
    }
    let room = h.saturating_sub(lines.len());
    let skip = body.len().saturating_sub(room);
    lines.extend(body.into_iter().skip(skip));
    lines
}

fn truncate_cols(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(w.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn render_swarm(frame: &mut ratatui::Frame<'_>, body: Rect, g: &mut TuiSessionState) {
    let path = dcode_ai_common::swarm::board_path(&g.workspace_root, &g.session_id);
    let posts = swarm_posts(&path);
    let lines = swarm_lines(&posts, body.width as usize, body.height as usize);
    frame.render_widget(Paragraph::new(Text::from(lines)), body);
}

/// The scratch tab: the agent's working files (its sub-agents' too), newest
/// first, and the selected one previewed below.
fn render_scratch(frame: &mut ratatui::Frame<'_>, body: Rect, g: &mut TuiSessionState) {
    let mut dirs = vec![(
        String::new(),
        dcode_ai_common::scratch::scratch_dir(&g.workspace_root, &g.session_id),
    )];
    for s in &g.subagents {
        dirs.push((
            format!("@{}", s.id.chars().take(8).collect::<String>()),
            dcode_ai_common::scratch::scratch_dir(&g.workspace_root, &s.id),
        ));
    }
    g.scratch.refresh(&dirs);
    let focused = g.rail_focus;
    let w = body.width as usize;
    let list_rows = ((body.height as usize).saturating_sub(2) / 3).clamp(3, 12);
    let mut lines = vec![muted(if focused {
        "↑↓ · Enter @file · o open · ←→ tabs"
    } else {
        "the agent's logs, screenshots, API responses · click to browse"
    })];
    lines.extend(g.scratch.list_lines(w, list_rows, focused));
    let used = lines.len() as u16 + 1;
    frame.render_widget(Paragraph::new(Text::from(lines)), body);
    if body.height > used + 2
        && let Some(f) = g.scratch.selected_file().cloned()
    {
        let area = Rect {
            y: body.y + used,
            height: body.height - used,
            ..body
        };
        let head = Line::from(Span::styled(
            format!("── {} ", f.name),
            Style::default().fg(theme::accent()),
        ));
        let mut preview = vec![head];
        preview.extend(
            g.scratch
                .preview_lines(area.width, area.height.saturating_sub(1)),
        );
        frame.render_widget(Paragraph::new(Text::from(preview)), area);
    }
}

/// The project explorer: every file in the project (minus .gitignore'd),
/// what the agent touched marked; folders open and close.
fn render_explorer(frame: &mut ratatui::Frame<'_>, body: Rect, g: &mut TuiSessionState) {
    use crate::tui::activity::{ago, fresh};
    let root = g.workspace_root.clone();
    g.explorer.refresh(&root, &g.file_map);
    let w = body.width as usize;
    let focused = g.rail_focus;
    let mut lines = vec![
        muted(if focused {
            "↑↓ · Enter open/@file · ←→ tabs · t touched"
        } else {
            "project files · click to browse · t touched"
        }),
        muted("✎ edited · read ◉ now ● inside"),
    ];
    if g.explorer.scanning() {
        lines.push(muted("reading the project…"));
        frame.render_widget(Paragraph::new(Text::from(lines)), body);
        return;
    }
    let rows = g.explorer.rows(&g.file_map);
    if rows.is_empty() {
        lines.push(muted("no files here"));
    }
    let room =
        (body.height as usize).saturating_sub(lines.len() + usize::from(g.explorer.truncated));
    let cursor = g.explorer.cursor.min(rows.len().saturating_sub(1));
    // Keep the cursor in view.
    let start = cursor
        .saturating_sub(room.saturating_sub(1))
        .min(rows.len().saturating_sub(room));
    let first_y = body.y + lines.len() as u16;
    let mut hits = Vec::new();
    for (i, r) in rows.iter().enumerate().skip(start).take(room) {
        let indent = "  ".repeat(r.depth);
        let (icon, icon_color) = if r.dir {
            (if r.open { "▾ " } else { "▸ " }, theme::muted())
        } else if let Some(t) = r.touch {
            if fresh(t) {
                ("◉ ", theme::accent())
            } else if t.edits > 0 {
                ("✎ ", theme::warn())
            } else {
                ("· ", theme::muted())
            }
        } else {
            ("  ", theme::muted())
        };
        let extra = match r.touch {
            Some(t) if t.edits > 0 => format!(" {}✎ {}", t.edits, ago(t.last_at)),
            Some(t) => format!(" {}r {}", t.reads, ago(t.last_at)),
            None if r.touched_inside => " ●".into(),
            None => String::new(),
        };
        let name = if r.dir {
            format!("{}/", r.name)
        } else {
            r.name.clone()
        };
        let room_name = w.saturating_sub(indent.len() + 2 + extra.chars().count());
        let mut style = Style::default().fg(if r.dir || r.touch.is_some_and(|t| t.edits > 0) {
            theme::text()
        } else {
            theme::muted()
        });
        if focused && i == cursor {
            style = style.bg(theme::surface()).add_modifier(Modifier::BOLD);
        }
        let row_y = first_y + (i - start) as u16;
        hits.push((
            Rect {
                x: body.x,
                y: row_y,
                width: body.width,
                height: 1,
            },
            crate::tui::state::DashTarget::ExplorerRow(i),
        ));
        lines.push(Line::from(vec![
            Span::raw(indent),
            Span::styled(icon, Style::default().fg(icon_color)),
            Span::styled(truncate_chars(&name, room_name), style),
            Span::styled(
                extra,
                Style::default().fg(if r.touched_inside && r.touch.is_none() {
                    theme::accent()
                } else {
                    theme::muted()
                }),
            ),
        ]));
    }
    if g.explorer.truncated {
        lines.push(muted("(large project: first 20,000 entries)"));
    }
    drop(rows);
    g.explorer.cursor = cursor;
    g.dash_hits.targets.extend(hits);
    frame.render_widget(Paragraph::new(Text::from(lines)), body);
}

/// The files the agent touched as a tree: edits bright with their count,
/// reads dim, the file it is on now (or just touched) marked `◉`.
pub(super) fn files_lines(
    map: &crate::tui::activity::FileMap,
    width: usize,
    height: usize,
) -> Vec<Line<'static>> {
    use crate::tui::activity::{ago, fresh};
    if map.files.is_empty() && map.listed.is_empty() {
        return vec![
            muted("no files touched yet"),
            Line::default(),
            muted("files the agent reads and"),
            muted("edits light up here live"),
        ];
    }
    let mut lines = vec![
        muted(format!(
            "{} files · {} edited — what the agent touched",
            map.files.len(),
            map.edited()
        )),
        muted("· read (2r = twice) · ✎ edited (4✎) · ◉ now · time = last touched"),
    ];
    let tree = map.tree();
    // The newest stay visible when the tree is long.
    let room = height.saturating_sub(2);
    let skip = tree.len().saturating_sub(room);
    for (depth, name, touch) in tree.into_iter().skip(skip) {
        let indent = "  ".repeat(depth);
        let Some(t) = touch else {
            lines.push(muted(truncate_chars(&format!("{indent}{name}"), width)));
            continue;
        };
        let live = fresh(t);
        let (mark, color) = if live {
            ("◉ ", theme::accent())
        } else if t.edits > 0 {
            ("✎ ", theme::warn())
        } else {
            ("· ", theme::muted())
        };
        let counts = if t.edits > 0 {
            format!(" {}✎", t.edits)
        } else {
            format!(" {}r", t.reads)
        };
        let when = format!(" {}", ago(t.last_at));
        let room = width.saturating_sub(indent.len() + 2 + counts.len() + when.len());
        let mut style = Style::default().fg(if t.edits > 0 {
            theme::text()
        } else {
            theme::muted()
        });
        if live {
            style = style.add_modifier(Modifier::BOLD);
        }
        lines.push(Line::from(vec![
            Span::raw(indent),
            Span::styled(mark, Style::default().fg(color)),
            Span::styled(truncate_chars(&name, room), style),
            Span::styled(counts, Style::default().fg(color)),
            Span::styled(when, Style::default().fg(theme::muted())),
        ]));
    }
    lines
}

/// Live sub-agent activity: running agents first, each with its task and
/// as many recent activity lines as fit.
pub(super) fn agents_lines(
    agents: &[crate::tui::state::SubagentRow],
    width: usize,
    height: usize,
) -> Vec<Line<'static>> {
    if agents.is_empty() {
        return vec![
            muted("no sub-agents yet"),
            Line::default(),
            muted("the agent starts them with"),
            muted("spawn_subagent; their tool"),
            muted("activity streams here"),
        ];
    }
    let mut order: Vec<&crate::tui::state::SubagentRow> = agents.iter().collect();
    order.sort_by_key(|a| !a.running);
    // Header (+ up to two task lines + gap) per agent; the rest is logs.
    let fixed = order.len() * 4;
    let per_log = (height.saturating_sub(fixed) / order.len()).max(1);
    let mut lines = Vec::new();
    for a in order {
        let (dot, color) = if a.running {
            ("◐", theme::warn())
        } else {
            ("●", theme::success())
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{dot} "), Style::default().fg(color)),
            Span::styled(
                short_id(&a.id).to_string(),
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}", if a.running { "running" } else { "done" }),
                Style::default().fg(theme::muted()),
            ),
        ]));
        // The task wraps to two lines (words kept whole), not cut mid-word.
        lines.extend(
            wrapped(
                &truncate_chars(&a.task, width.saturating_mul(2)),
                width,
                Style::default().fg(theme::text()),
            )
            .into_iter()
            .take(2),
        );
        let start = a.log.len().saturating_sub(per_log);
        for entry in &a.log[start..] {
            lines.push(Line::from(Span::styled(
                format!("  {}", truncate_chars(entry, width.saturating_sub(2))),
                Style::default().fg(theme::muted()),
            )));
        }
        lines.push(Line::default());
    }
    lines
}

/// Lines for the changes tab — a summary, then one row per file — scrolled
/// so the selected file is visible, plus `(line index, review item)` for
/// each clickable row (relative to the body). The diff itself opens full
/// screen (Enter / click).
pub(super) fn changes_lines(
    review: &DiffReview,
    width: usize,
    height: usize,
    focused: bool,
) -> (Vec<Line<'static>>, Vec<(usize, usize)>) {
    let footer = if focused {
        "Enter full diff · j/k file · Esc"
    } else {
        "click a file · Ctrl+D focus"
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut rows: Vec<(usize, usize)> = Vec::new();

    if let Some(err) = &review.error {
        lines.extend(wrapped(err, width, Style::default().fg(theme::error())));
    } else if review.loaded && review.files.is_empty() {
        lines.push(muted("no unstaged changes"));
    } else if !review.loaded {
        lines.push(muted("press Ctrl+D to load"));
    } else {
        let added: usize = review.files.iter().map(|f| f.added).sum();
        let removed: usize = review.files.iter().map(|f| f.removed).sum();
        let n = review.files.len();
        lines.push(Line::from(vec![
            Span::styled(
                format!("{n} file{} ", if n == 1 { "" } else { "s" }),
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("+{added}"), Style::default().fg(theme::success())),
            Span::styled(format!(" −{removed}"), Style::default().fg(theme::error())),
        ]));
        lines.push(Line::default());
    }

    let header_rows = lines.len();
    let selected = review.selected_file();
    for (fi, file) in review.files.iter().enumerate() {
        let sel = fi == selected;
        let counts = if file.removed > 0 {
            format!("+{} −{}", file.added, file.removed)
        } else {
            format!("+{}", file.added)
        };
        // File name first (it says the most), its folder dimmed after.
        let (dir, name) = match file.path.rsplit_once('/') {
            Some((d, n)) => (format!(" {d}/"), n.to_string()),
            None => (String::new(), file.path.clone()),
        };
        let room = width.saturating_sub(counts.chars().count() + 3);
        let name = truncate_chars(&name, room);
        let dir = truncate_chars(&dir, room.saturating_sub(name.chars().count()));
        let pad = width.saturating_sub(
            2 + name.chars().count() + dir.chars().count() + counts.chars().count(),
        );
        let name_style = if sel && focused {
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD)
        } else if sel {
            Style::default().fg(theme::accent())
        } else {
            Style::default().fg(theme::text())
        };
        rows.push((lines.len(), review.first_item_of(fi)));
        lines.push(Line::from(vec![
            Span::styled(
                if sel { "❯ " } else { "  " },
                Style::default().fg(theme::accent()),
            ),
            Span::styled(name, name_style),
            Span::styled(dir, Style::default().fg(theme::muted())),
            Span::raw(" ".repeat(pad)),
            Span::styled(
                format!("+{}", file.added),
                Style::default().fg(theme::success()),
            ),
            Span::styled(
                if file.removed > 0 {
                    format!(" −{}", file.removed)
                } else {
                    String::new()
                },
                Style::default().fg(theme::error()),
            ),
        ]));
    }

    // Keep the selected file on screen; the footer takes the last two rows.
    let avail = height.saturating_sub(2).max(1);
    let selected_line = header_rows + selected;
    let offset = (selected_line + 1).saturating_sub(avail);
    let mut visible: Vec<Line<'static>> = lines.into_iter().skip(offset).take(avail).collect();
    let rows = rows
        .into_iter()
        .filter(|(l, _)| *l >= offset && *l < offset + avail)
        .map(|(l, i)| (l - offset, i))
        .collect();
    while visible.len() < avail {
        visible.push(Line::default());
    }
    visible.push(Line::default());
    visible.push(muted(footer));
    (visible, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(lines: &[Line<'_>]) -> String {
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
    fn short_ids_use_the_distinctive_segment() {
        assert_eq!(short_id("session-1791887456044093-0"), "56044093");
        assert_eq!(short_id("session-123-child-abcdef12"), "abcdef12");
    }

    #[test]
    fn columns_adapt_to_width() {
        let (l, c, r) = dashboard_columns(Rect::new(0, 0, 160, 40), 0, 0);
        assert!(l.is_some() && r.is_some());
        assert_eq!(c.width, 160 - LEFT_W - RIGHT_W);

        let (l, _, r) = dashboard_columns(Rect::new(0, 0, 100, 40), 0, 0);
        assert!(l.is_none() && r.is_some());

        let (l, c, r) = dashboard_columns(Rect::new(0, 0, 70, 40), 0, 0);
        assert!(l.is_none() && r.is_none());
        assert_eq!(c.width, 70);

        // Dragged widths are used as given.
        let (l, c, r) = dashboard_columns(Rect::new(0, 0, 160, 40), 20, 50);
        assert_eq!((l.unwrap().width, c.width, r.unwrap().width), (20, 90, 50));
    }

    #[test]
    fn rails_show_agents_plan_and_usage() {
        let mut g = TuiSessionState::new(
            "session-1".into(),
            "claude-sonnet-5-5".into(),
            "@build".into(),
            "default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        g.subagents.push(crate::tui::state::SubagentRow {
            id: "session-123-child-abcdef12".into(),
            task: "fix the failing tests".into(),
            phase: "running".into(),
            detail: String::new(),
            running: true,
            skill: None,
            log: Vec::new(),
            ..Default::default()
        });
        g.current_plan = Some("1. read code\n2. fix bug".into());
        g.input_tokens = 12_400;
        g.output_tokens = 900;

        let left = text_of(&session_rail_lines(&g, 24));
        assert!(left.contains("claude-sonnet-5-5"));
        assert!(left.contains("main"));
        assert!(left.contains("abcdef12"));
        assert!(left.contains("fix the failing tests"));

        let right = text_of(&context_rail_lines(&g, 30));
        assert!(right.contains("2. fix bug"));
        assert!(right.contains("in 12.4k · out 900"));
    }

    #[test]
    fn agents_tab_shows_running_first_with_recent_activity() {
        let row = |id: &str, running: bool, log: &[&str]| crate::tui::state::SubagentRow {
            id: id.into(),
            task: format!("task {id}"),
            phase: String::new(),
            detail: String::new(),
            running,
            skill: None,
            log: log.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let agents = vec![
            row("child-aaaa1111", false, &["read_file · a.rs"]),
            row("child-bbbb2222", true, &["one", "two", "three", "four"]),
        ];
        let text = text_of(&agents_lines(&agents, 30, 12));
        let running = text.find("bbbb2222").unwrap();
        let done = text.find("aaaa1111").unwrap();
        assert!(running < done, "{text}");
        assert!(text.contains("four") && !text.contains("  one"), "{text}");
        assert!(text_of(&agents_lines(&[], 30, 10)).contains("no sub-agents"));
    }

    #[test]
    fn agents_tab_wraps_a_long_task_on_word_boundaries() {
        let agents = vec![crate::tui::state::SubagentRow {
            id: "child-cccc3333".into(),
            task: "review the sharepoint connector and the release notes".into(),
            phase: String::new(),
            detail: String::new(),
            running: true,
            skill: None,
            log: Vec::new(),
            ..Default::default()
        }];
        let lines = agents_lines(&agents, 24, 20);
        let task: Vec<String> = lines[1..3]
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(task[0].trim_end(), "review the sharepoint");
        assert!(task[1].starts_with("connector"), "{task:?}");
        assert!(lines[3].spans.iter().all(|s| s.content.trim().is_empty()));
    }

    #[test]
    fn ctrl_backslash_and_legacy_ctrl_4_toggle_the_view() {
        use crate::tui::app::keys::is_view_toggle;
        assert!(is_view_toggle(&KeyEvent::new(
            KeyCode::Char('\\'),
            KeyModifiers::CONTROL
        )));
        assert!(is_view_toggle(&KeyEvent::new(
            KeyCode::Char('4'),
            KeyModifiers::CONTROL
        )));
        assert!(!is_view_toggle(&KeyEvent::new(
            KeyCode::Char('\\'),
            KeyModifiers::NONE
        )));
    }

    #[test]
    fn ctrl_f_in_the_dashboard_scrolls_to_the_match_and_clicks_pick_one() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut g = TuiSessionState::new(
            "session-1".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        g.view_mode = crate::tui::state::ViewMode::Dashboard;
        for i in 0..40 {
            g.blocks.push(DisplayBlock::User(format!("question {i}")));
            let word = if i == 5 { "needle" } else { "hay" };
            g.blocks
                .push(DisplayBlock::Assistant(format!("answer {i} {word}")));
        }
        g.blocks.push(DisplayBlock::Assistant("last needle".into()));
        g.touch_transcript();
        let mut terminal = Terminal::new(TestBackend::new(130, 30)).expect("terminal");
        let mut cache = TranscriptRenderCache::default();
        let mut draw = |g: &mut TuiSessionState| {
            terminal
                .draw(|frame| draw_dashboard_frame(frame, g, &[], &[], 0, &mut cache))
                .expect("draw");
            let buffer = terminal.backend().buffer().clone();
            (0..buffer.area.height)
                .map(|y| {
                    (0..buffer.area.width)
                        .map(|x| buffer[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = draw(&mut g);
        assert!(!text.contains("answer 5 needle"), "starts at the tail");

        g.open_transcript_search();
        g.transcript_search_query = "needle".into();
        g.transcript_search_index = 0;
        let text = draw(&mut g);
        let (rows, first) = g.find_hits.expect("results were drawn");
        assert_eq!(first, 0);
        assert!(text.contains("Find in conversation"));
        // Click the second result: the last message.
        super::super::mouse::click_find_result(
            crossterm::event::MouseEvent {
                kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                column: rows.x + 4,
                row: rows.y + 1,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
            &mut g,
        );
        assert!(!g.transcript_search_open, "a click goes to the result");
        assert!(!g.transcript_overlay_open, "in place, not full screen");
        assert_eq!(g.transcript_jump, Some(g.blocks.len() - 1));

        // Enter on the first result scrolls the pane up to it.
        g.open_transcript_search();
        g.transcript_search_index = 0;
        g.jump_to_transcript_match();
        assert!(!g.transcript_overlay_open);
        let text = draw(&mut g);
        assert!(text.contains("answer 5 needle"), "{text}");
        assert!(!g.transcript_follow_tail);
        // The picked match is marked in the accent colour.
        let buffer = terminal.backend().buffer().clone();
        let marked: String = buffer
            .content()
            .iter()
            .filter(|c| c.bg == crate::tui::theme::accent())
            .map(|c| c.symbol())
            .collect();
        assert!(marked.contains("needle"), "marked: {marked:?}");
    }

    #[test]
    fn a_clicked_path_opens_in_the_rail_at_its_line() {
        use ratatui::{Terminal, backend::TestBackend};
        let dir = tempfile::tempdir().unwrap();
        let text: String = (1..=60).map(|n| format!("fn f{n}() {{}}\n")).collect();
        std::fs::write(dir.path().join("lib.rs"), text).unwrap();
        let mut g = TuiSessionState::new(
            "session-1".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            dir.path().to_path_buf(),
            false,
        );
        g.view_mode = crate::tui::state::ViewMode::Dashboard;
        g.blocks
            .push(DisplayBlock::Assistant("see lib.rs:40".into()));
        super::super::mouse::activate_line_hit(
            crate::tui::app::LineClickHit::OpenFile(dir.path().join("lib.rs"), Some(40)),
            &mut g,
        );
        assert!(g.file_view.is_some() && g.rail_focus);
        let mut terminal = Terminal::new(TestBackend::new(140, 30)).expect("terminal");
        let mut cache = TranscriptRenderCache::default();
        terminal
            .draw(|frame| draw_dashboard_frame(frame, &mut g, &[], &[], 0, &mut cache))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let screen: String = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("lib.rs:40"), "{screen}");
        assert!(screen.contains("▶40 fn f40() {}"), "{screen}");
        assert!(screen.contains("e editor · Esc close"), "{screen}");
        // Esc closes it, the tab comes back.
        assert!(super::super::keys::handle_file_view_key(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Esc,
                crossterm::event::KeyModifiers::NONE,
            ),
            &mut g,
        ));
        assert!(g.file_view.is_none());
    }

    #[test]
    fn snapshot_dashboard_frame() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut g = TuiSessionState::new(
            "session-1".into(),
            "claude-sonnet-5-5".into(),
            "@build".into(),
            "default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        g.view_mode = crate::tui::state::ViewMode::Dashboard;
        g.blocks
            .push(DisplayBlock::User("fix the expiry check".into()));
        g.blocks.push(DisplayBlock::Assistant(
            "Fixed the off-by-one in token expiry.".into(),
        ));
        g.current_plan = Some("1. read auth.rs\n2. fix comparison".into());
        g.input_tokens = 12_400;
        g.output_tokens = 900;
        g.touch_transcript();

        let mut terminal = Terminal::new(TestBackend::new(130, 22)).expect("terminal");
        let mut cache = TranscriptRenderCache::default();
        terminal
            .draw(|frame| draw_dashboard_frame(frame, &mut g, &[], &[], 0, &mut cache))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let text: String = (0..buffer.area.height)
            .map(|y| {
                let row: String = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect();
                row.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        // The status bar shows a live session timer; keep the snapshot stable.
        let text = mask_timer(&text);
        assert!(text.contains("session"));
        // A narrow rail names its tabs short (`ctx` for context).
        assert!(text.contains("ctx│diff") && text.contains("scr"), "{text}");
        assert!(text.contains("Fixed the off-by-one"));
        insta::assert_snapshot!("dashboard_frame", text);
    }

    #[test]
    fn changes_tab_lists_files_and_records_click_targets() {
        use crate::tui::diff_hunk::parse_diff_hunks;
        use crate::tui::diff_review::FileChange;
        let mut review = DiffReview {
            loaded: true,
            ..Default::default()
        };
        review.files.push(FileChange {
            path: "src/auth.rs".into(),
            untracked: false,
            added: 2,
            removed: 2,
            hunks: parse_diff_hunks(
                &(1..=30).map(|i| format!("l{i}\n")).collect::<String>(),
                &(1..=30)
                    .map(|i| match i {
                        2 => "two\n".to_string(),
                        28 => "twenty-eight\n".to_string(),
                        _ => format!("l{i}\n"),
                    })
                    .collect::<String>(),
            ),
        });
        review.cursor = 1;

        let (lines, rows) = changes_lines(&review, 30, 20, true);
        let text = text_of(&lines);
        assert!(text.contains("1 file +2 −2"), "{text}");
        assert!(text.contains("❯ auth.rs src/"), "{text}");
        assert!(
            !text.contains("twenty-eight"),
            "no hunk previews in the rail"
        );
        assert!(text.contains("Enter full diff"));
        // One click target per file, at its first hunk.
        assert_eq!(rows.iter().map(|(_, i)| *i).collect::<Vec<_>>(), vec![0]);

        // Tabs and the selected hunk row become click targets.
        let mut g = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        g.view_mode = crate::tui::state::ViewMode::Dashboard;
        g.rail_tab = RailTab::Changes;
        g.diff_review = review;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(130, 24)).expect("terminal");
        let mut cache = TranscriptRenderCache::default();
        terminal
            .draw(|frame| draw_dashboard_frame(frame, &mut g, &[], &[], 0, &mut cache))
            .expect("draw");
        let targets: Vec<_> = g.dash_hits.targets.iter().map(|(_, t)| *t).collect();
        assert!(targets.contains(&DashTarget::Tab(RailTab::Context)));
        assert!(targets.contains(&DashTarget::Tab(RailTab::Changes)));
        assert!(targets.contains(&DashTarget::ReviewItem(0)));
        assert!(g.dash_hits.transcript.is_some());
    }

    /// Replace `· <digits>s` (the status-bar session timer) with `· Ns`.
    fn mask_timer(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(pos) = rest.find("· ") {
            let (head, tail) = rest.split_at(pos + "· ".len());
            out.push_str(head);
            let digits = tail.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits > 0 && tail[digits..].starts_with('s') {
                out.push_str("Ns");
                rest = &tail[digits + 1..];
            } else {
                rest = tail;
            }
        }
        out.push_str(rest);
        out
    }
}
