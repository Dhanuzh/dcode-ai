//! Claude-style chrome around the composer: the working spinner row above
//! it and the mode / model footer below it.

use super::*;

/// dcode-ai's working bar: a lit block sweeping back and forth.
const BAR_CELLS: usize = 6;
const BAR_LIT: usize = 2;
const BAR_FRAME_MS: u128 = 110;

/// `▰▰▱▱▱▱` with the lit block at the frame for `elapsed_ms`.
fn working_bar(elapsed_ms: u128) -> String {
    let span = (BAR_CELLS - BAR_LIT) as u128;
    let step = (elapsed_ms / BAR_FRAME_MS) % (2 * span);
    let at = if step <= span { step } else { 2 * span - step } as usize;
    (0..BAR_CELLS)
        .map(|i| {
            if (at..at + BAR_LIT).contains(&i) {
                '▰'
            } else {
                '▱'
            }
        })
        .collect()
}

/// `●○○`, `○●○`, `○○●` — the `dots` working style.
fn working_dots(elapsed_ms: u128) -> &'static str {
    ["●○○", "○●○", "○○●", "○●○"][((elapsed_ms / 250) % 4) as usize]
}

/// What the agent is doing, in plain words: `thinking`, `writing`, or the
/// running tool (`running bash`, `reading files`).
fn working_label(g: &TuiSessionState) -> String {
    match g.current_busy_state {
        BusyState::Streaming => "writing".into(),
        BusyState::ToolRunning if !g.process_title.trim().is_empty() => {
            g.process_title.trim().to_lowercase()
        }
        BusyState::ToolRunning => "running a tool".into(),
        _ => "thinking".into(),
    }
}

/// The label with a soft highlight sweeping across it.
fn shimmer(label: &str, elapsed_ms: u128) -> Vec<Span<'static>> {
    let chars: Vec<char> = label.chars().collect();
    let n = chars.len().max(1) as u128;
    // Sweep, then rest a moment before the next pass.
    let at = ((elapsed_ms / 70) % (n + 6)) as usize;
    chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let style = if i + 1 >= at && i <= at + 1 {
                Style::default()
                    .fg(theme::text())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::accent())
            };
            Span::styled(c.to_string(), style)
        })
        .collect()
}

fn compact_count(n: u64) -> String {
    if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// `▰▰▱▱▱▱ writing · 12s · ↓ 1.2k tokens · esc to stop` while a turn runs.
pub(super) fn spinner_line(g: &TuiSessionState) -> Option<Line<'static>> {
    let busy = g.busy || g.current_busy_state.is_active();
    if !busy && g.active_approval.is_none() {
        return waiting_line(g);
    }
    if !busy || g.active_approval.is_some() {
        return None;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let started = g.turn_started_at.unwrap_or(now_ms);
    let secs = now_ms.saturating_sub(started) / 1000;
    let took = if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    let muted = Style::default().fg(theme::muted());
    let anim = now_ms as u128;
    let reduced = crate::tui::motion::reduced();
    let style = if reduced {
        "plain"
    } else {
        g.working_style.as_str()
    };
    let mut spans = match style {
        "plain" => vec![Span::styled("● ", Style::default().fg(theme::accent()))],
        "dots" => vec![Span::styled(
            format!("{} ", working_dots(anim)),
            Style::default().fg(theme::accent()),
        )],
        _ => vec![
            Span::styled(working_bar(anim), Style::default().fg(theme::accent())),
            Span::raw(" "),
        ],
    };
    let label = working_label(g);
    if g.shimmer && style != "plain" {
        spans.extend(shimmer(&label, anim));
    } else {
        spans.push(Span::styled(label, Style::default().fg(theme::accent())));
    }
    let mut detail = format!(" · {took}");
    if g.turn_output_tokens > 0 {
        detail.push_str(&format!(
            " · ↓ {} tokens",
            compact_count(g.turn_output_tokens)
        ));
    }
    detail.push_str(" · esc to stop");
    spans.push(Span::styled(detail, muted));
    Some(Line::from(spans))
}

/// Permission-mode indicator for the footer, `None` in the default mode.
/// Rows for messages typed during a turn: `↳ text · next step` for ones the
/// agent reads at its next step, `↳ text · after this turn` for queued ones,
/// plus a hint row. At most four messages are listed.
pub(super) fn queued_lines(g: &TuiSessionState, width: usize) -> Vec<Line<'static>> {
    let steering = g.steering_pending();
    let total = steering.len() + g.followup_queue.len();
    if total == 0 {
        return Vec::new();
    }
    let muted = Style::default().fg(theme::muted());
    let text = Style::default().fg(theme::text());
    let rows = steering.iter().map(|m| (m.as_str(), "next step")).chain(
        g.followup_queue
            .iter()
            .map(|m| (m.as_str(), "after this turn")),
    );
    let mut out: Vec<Line<'static>> = Vec::new();
    for (msg, when) in rows.take(4) {
        let first = msg
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        let room = width.saturating_sub(when.len() + 7).max(8);
        let shown: String = if first.chars().count() > room {
            first
                .chars()
                .take(room.saturating_sub(1))
                .chain(['…'])
                .collect()
        } else {
            first.to_string()
        };
        out.push(Line::from(vec![
            Span::styled("  ↳ ", muted),
            Span::styled(shown, text),
            Span::styled(format!(" · {when}"), muted),
        ]));
    }
    let more = total.saturating_sub(4);
    let hint = if more > 0 {
        format!("    +{more} more · ↑ to edit · /queue to drop")
    } else {
        "    ↑ to edit · /queue to drop".to_string()
    };
    out.push(Line::from(Span::styled(hint, muted)));
    out
}

pub(super) fn mode_indicator(permission_mode: &str) -> Option<(String, Color)> {
    let m = permission_mode
        .to_ascii_lowercase()
        .replace(['-', '_', ' '], "");
    let (label, color) = match m.as_str() {
        "acceptedits" => ("⏵⏵ accept edits on", Color::Rgb(175, 135, 255)),
        "plan" => ("⏸ plan mode on", Color::Rgb(72, 168, 158)),
        "bypasspermissions" => ("⏵⏵ bypass permissions on", theme::error()),
        "dontask" => ("⏵⏵ don't ask mode on", theme::warn()),
        "auto" => ("⏵⏵ auto mode on", Color::Rgb(232, 178, 64)),
        _ => return None,
    };
    Some((format!("{label} (shift+tab to cycle)"), color))
}

/// A model id short enough for a narrow status line:
/// `claude-opus-5-5` → `opus-5.5`, `claude-sonnet-4-5-20250929` →
/// `sonnet-4.5`; other names are kept.
pub(super) fn short_model_name(model: &str) -> String {
    let Some(rest) = model.strip_prefix("claude-") else {
        return model.to_string();
    };
    let mut parts: Vec<&str> = rest.split('-').collect();
    // A trailing date (8 digits) says nothing useful here.
    if parts
        .last()
        .is_some_and(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_digit()))
    {
        parts.pop();
    }
    let name: Vec<&str> = parts
        .iter()
        .copied()
        .take_while(|p| !p.chars().all(|c| c.is_ascii_digit()))
        .collect();
    let nums: Vec<&str> = parts[name.len()..].to_vec();
    if name.is_empty() || nums.is_empty() {
        return rest.to_string();
    }
    format!("{}-{}", name.join("-"), nums.join("."))
}

/// `✻ Waiting for 3 background agents to finish` between turns while
/// sub-agents still run (their reports start the next turn).
fn waiting_line(g: &TuiSessionState) -> Option<Line<'static>> {
    let n = crate::tui::agents_panel::running_count(g);
    if n == 0 {
        return None;
    }
    let what = if n == 1 { "agent" } else { "agents" };
    Some(Line::from(vec![
        Span::styled("✻ ", Style::default().fg(theme::accent())),
        Span::styled(
            format!("Waiting for {n} background {what} to finish"),
            Style::default().fg(theme::muted()),
        ),
    ]))
}

/// `3 agents · ↓ to manage` while sub-agents run.
pub(super) fn agents_badge(g: &TuiSessionState) -> Option<String> {
    match crate::tui::agents_panel::running_count(g) {
        0 => None,
        1 => Some("1 agent · ↓ to manage".into()),
        n => Some(format!("{n} agents · ↓ to manage")),
    }
}

/// `⎇ sub-agent · /back` while the session on screen is a sub-agent's.
pub(super) fn subagent_badge(g: &TuiSessionState) -> Option<String> {
    g.parent_session
        .as_ref()
        .map(|_| "⎇ sub-agent · /back to main".to_string())
}

/// `1 shell` / `3 shells` while the agent's background jobs run.
pub(super) fn shells_badge(g: &TuiSessionState) -> Option<String> {
    match g.background_shells.len() {
        0 => None,
        1 => Some("1 shell".into()),
        n => Some(format!("{n} shells")),
    }
}

/// `(ready, total, failed)` MCP servers when any is not ready yet.
pub(super) fn mcp_health(g: &TuiSessionState) -> Option<(usize, usize, usize)> {
    use dcode_ai_common::event::McpStartupStatus;
    let total = g.mcp_server_count.max(g.mcp_server_statuses.len());
    if total == 0 {
        return None;
    }
    let ready = g
        .mcp_server_statuses
        .values()
        .filter(|s| matches!(s, McpStartupStatus::Ready))
        .count();
    let failed = g
        .mcp_server_statuses
        .values()
        .filter(|s| matches!(s, McpStartupStatus::Failed { .. }))
        .count();
    (ready < total).then_some((ready, total, failed))
}

/// Footer under the composer: mode indicator or `? for shortcuts` on the
/// left; model and context use on the right.
pub(super) fn render_footer(frame: &mut ratatui::Frame<'_>, rect: Rect, g: &TuiSessionState) {
    if rect.height == 0 {
        return;
    }
    let mut left: Vec<Span<'static>> = vec![Span::raw("  ")];
    if g.vim_enabled {
        let mode = if g.vim_normal {
            "-- NORMAL -- "
        } else {
            "-- INSERT -- "
        };
        left.push(Span::styled(mode, Style::default().fg(theme::muted())));
    }
    if let Some((_, hint)) = g
        .exit_hint
        .filter(|(until, _)| std::time::Instant::now() < *until)
    {
        left.push(Span::styled(hint, Style::default().fg(theme::muted())));
    } else if g.input_buffer.starts_with('!') {
        left.push(Span::styled(
            "! for shell mode",
            Style::default().fg(theme::bash_border()),
        ));
    } else if g.pasting {
        left.push(Span::styled(
            "⧗ pasting image…",
            Style::default().fg(theme::accent()),
        ));
    } else if let Some(toast) = g.toast.as_ref().filter(|t| !t.is_expired()) {
        left.push(Span::styled(
            toast.message.clone(),
            Style::default().fg(theme::muted()),
        ));
    } else if (g.busy || g.current_busy_state.is_active()) && !g.input_buffer.trim().is_empty() {
        left.push(Span::styled(
            "enter send now · tab queue for after",
            Style::default().fg(theme::muted()),
        ));
    } else if let Some((label, color)) = mode_indicator(&g.permission_mode) {
        left.push(Span::styled(label, Style::default().fg(color)));
    } else {
        left.push(Span::styled(
            "? for shortcuts",
            Style::default().fg(theme::muted()),
        ));
    }

    if let Some(goal) = &g.goal_label {
        left.push(Span::styled(
            format!(" · {goal}"),
            Style::default().fg(theme::accent()),
        ));
    }
    if g.focus_view {
        left.push(Span::styled(
            " · focus (/focus shows all)",
            Style::default().fg(theme::muted()),
        ));
    }
    if let Some(l) = &g.loop_label {
        left.push(Span::styled(
            format!(" · {l}"),
            Style::default().fg(theme::accent()),
        ));
    }

    if let Some(call) = &g.office.voice {
        let (icon, color) = if call.muted() {
            ("🔇", theme::warn())
        } else {
            ("🎙", theme::success())
        };
        let ptt = if !call.ptt() || call.muted() {
            ""
        } else if call.held() {
            " · ● talking"
        } else {
            " · hold ctrl+space"
        };
        left.push(Span::styled(
            format!(
                " · {icon} call · {} · {}{ptt}",
                g.office.in_call.len().max(1),
                crate::voice::clock(call.elapsed())
            ),
            Style::default().fg(color),
        ));
    }

    if let Some(badge) = subagent_badge(g) {
        left.push(Span::styled(
            format!(" · {badge}"),
            Style::default().fg(theme::warn()),
        ));
    }
    if let Some(badge) = shells_badge(g) {
        left.push(Span::styled(
            format!(" · {badge}"),
            Style::default().fg(theme::accent()),
        ));
    }
    if let Some(badge) = agents_badge(g) {
        left.push(Span::styled(
            format!(" · {badge}"),
            Style::default().fg(theme::accent()),
        ));
    }

    let mut right = g.model.clone();
    let win = dcode_ai_runtime::model_limits::effective_context_window(&g.model) as u64;
    let mut context_warning = None;
    if let Some(custom) = g.statusline_text.as_deref() {
        // `[ui] statusline_command` replaces the built-in right side.
        right = custom.to_string();
    } else if let Some((text, warn)) = context_note(
        g.context_tokens,
        win,
        dcode_ai_runtime::context_manager::auto_compact_percent(&g.model) as u64,
    ) {
        if warn.is_none() {
            right.push_str(&format!(" · {text}"));
        } else {
            context_warning = Some((text, warn));
        }
    }
    right.push_str("  ");
    let mut right_spans = Vec::new();
    if let Some((text, Some(color))) = context_warning {
        right_spans.push(Span::styled(
            format!("{text} · "),
            Style::default().fg(color),
        ));
    }
    if let Some((ready, total, failed)) = mcp_health(g) {
        // Only news is shown: servers still starting or failed.
        let color = if failed > 0 {
            theme::error()
        } else {
            theme::warn()
        };
        right_spans.push(Span::styled(
            format!("mcp {ready}/{total} · "),
            Style::default().fg(color),
        ));
    }
    right_spans.push(Span::styled(right, Style::default().fg(theme::muted())));

    // Too wide for the line: the least useful parts go first, so the model
    // never ends up cut off ("claude-opus-").
    let width = rect.width as usize;
    let len = |v: &[Span<'static>]| -> usize { v.iter().map(|s| s.content.chars().count()).sum() };
    const CYCLE_HINT: &str = " (shift+tab to cycle)";
    if len(&left) + len(&right_spans) > width {
        // 1. The mode's key hint.
        for s in left.iter_mut() {
            if let Some(short) = s.content.strip_suffix(CYCLE_HINT) {
                s.content = std::borrow::Cow::Owned(short.to_string());
            }
        }
    }
    if len(&left) + len(&right_spans) > width
        && let Some(last) = right_spans.last_mut()
    {
        // 2. The model's short name.
        let short = short_model_name(&g.model);
        if short != g.model {
            last.content = std::borrow::Cow::Owned(last.content.replacen(&g.model, &short, 1));
        }
    }
    if len(&left) + len(&right_spans) > width {
        // 3. MCP news (it shows in /mcp too).
        right_spans.retain(|s| !s.content.starts_with("mcp "));
    }
    // 4. Whatever still doesn't fit is cut from the left side's end.
    let room = width.saturating_sub(len(&right_spans));
    if len(&left) > room {
        let mut used = 0;
        let mut kept: Vec<Span<'static>> = Vec::new();
        for s in left {
            let n = s.content.chars().count();
            if used + n <= room {
                used += n;
                kept.push(s);
            } else {
                let fit = room.saturating_sub(used);
                if fit > 1 {
                    let cut: String = s.content.chars().take(fit - 1).collect();
                    kept.push(Span::styled(format!("{cut}…"), s.style));
                }
                break;
            }
        }
        left = kept;
    }

    let lw: usize = len(&left);
    let rw: usize = len(&right_spans);
    let gap = width.saturating_sub(lw + rw);
    left.push(Span::raw(" ".repeat(gap)));
    left.extend(right_spans);
    frame.render_widget(Paragraph::new(Line::from(left)), rect);
}

/// `▰▰▰▱▱ 58%`: how full the context window is, amber from ten points before
/// the automatic compaction on, when it also says so.
fn context_note(
    tokens: u64,
    window: u64,
    compact_at: u64,
) -> Option<(String, Option<ratatui::style::Color>)> {
    if window == 0 || tokens == 0 {
        return None;
    }
    const CELLS: u64 = 5;
    let used = tokens.min(window) * 100 / window;
    let compact_at = compact_at.clamp(10, 100);
    // Any use shows: an empty bar would read as nothing sent.
    let lit = (used * CELLS).div_ceil(100).clamp(1, CELLS) as usize;
    let bar = format!(
        "{}{} {used}%",
        "▰".repeat(lit),
        "▱".repeat(CELLS as usize - lit)
    );
    if used >= compact_at {
        Some((format!("{bar} · compacting soon"), Some(theme::warn())))
    } else if compact_at - used <= 10 {
        Some((
            format!("{bar} · compacts at {compact_at}%"),
            Some(theme::warn()),
        ))
    } else {
        Some((bar, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_note_warns_near_the_limit() {
        assert_eq!(context_note(0, 100, 77), None);
        assert_eq!(context_note(1, 1000, 77).unwrap().0, "▰▱▱▱▱ 0%");
        let calm = context_note(58, 100, 77).unwrap();
        assert_eq!(calm, ("▰▰▰▱▱ 58%".to_string(), None));
        let near = context_note(70, 100, 77).unwrap();
        assert!(near.1.is_some(), "amber close to the point");
        assert!(near.0.contains("compacts at 77%"), "{}", near.0);
        let over = context_note(80, 100, 77).unwrap().0;
        assert!(over.contains("compacting soon"), "{over}");
    }

    #[test]
    fn working_bar_sweeps_back_and_forth() {
        let frames: Vec<String> = (0..9).map(|i| working_bar(i * BAR_FRAME_MS)).collect();
        assert_eq!(frames[0], "▰▰▱▱▱▱");
        assert_eq!(frames[4], "▱▱▱▱▰▰");
        assert_eq!(frames[8], "▰▰▱▱▱▱");
    }

    #[test]
    fn mode_indicator_matches_claude_wording() {
        assert_eq!(
            mode_indicator("AcceptEdits").unwrap().0,
            "⏵⏵ accept edits on (shift+tab to cycle)"
        );
        assert!(
            mode_indicator("Plan")
                .unwrap()
                .0
                .starts_with("⏸ plan mode on")
        );
        assert_eq!(
            mode_indicator("Auto").unwrap().0,
            "⏵⏵ auto mode on (shift+tab to cycle)"
        );
        assert!(mode_indicator("Default").is_none());
    }

    #[test]
    fn mcp_health_only_reports_problems() {
        use dcode_ai_common::event::McpStartupStatus;
        let mut g = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        assert_eq!(mcp_health(&g), None);
        g.mcp_server_count = 2;
        g.mcp_server_statuses
            .insert("a".into(), McpStartupStatus::Ready);
        g.mcp_server_statuses.insert(
            "b".into(),
            McpStartupStatus::Failed {
                message: "boom".into(),
            },
        );
        assert_eq!(mcp_health(&g), Some((1, 2, 1)));
        g.mcp_server_statuses
            .insert("b".into(), McpStartupStatus::Ready);
        assert_eq!(mcp_health(&g), None);
    }

    #[test]
    fn working_label_says_what_is_happening() {
        let mut g = TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            std::path::PathBuf::from("."),
            false,
        );
        g.current_busy_state = BusyState::Streaming;
        assert_eq!(working_label(&g), "writing");
        g.current_busy_state = BusyState::ToolRunning;
        g.process_title = "Running bash".into();
        assert_eq!(working_label(&g), "running bash");
        g.current_busy_state = BusyState::Thinking;
        assert_eq!(working_label(&g), "thinking");
    }
}

#[cfg(test)]
mod short_model_tests {
    use super::short_model_name;

    #[test]
    fn model_names_shorten_for_narrow_lines() {
        assert_eq!(short_model_name("claude-opus-5-5"), "opus-5.5");
        assert_eq!(short_model_name("claude-sonnet-4-5-20250929"), "sonnet-4.5");
        assert_eq!(short_model_name("claude-haiku-5-5"), "haiku-5.5");
        assert_eq!(short_model_name("gpt-5"), "gpt-5");
        assert_eq!(short_model_name("claude-sonnet-5"), "sonnet-5");
    }
}
