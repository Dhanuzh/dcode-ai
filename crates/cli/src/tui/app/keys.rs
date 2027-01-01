//! Keyboard handling for the session TUI.

use super::*;

mod find;
mod pickers;
mod prompts;

/// `Ctrl+\`. Terminals in legacy mode report it as `Ctrl+4` (ASCII FS).
pub(super) fn is_view_toggle(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('\\') | KeyCode::Char('4'))
}

/// AltGr on Windows: the console reports AltGr+key as Ctrl+Alt+<the
/// produced char> (`@`, `\`, `{`, `€` … on German, French, Nordic, Polish
/// and other layouts). Without this those characters were dropped by the
/// composer, or ran Ctrl shortcuts (AltGr+ß = `\` toggled the dashboard).
/// A Ctrl+Alt key whose char is not an ASCII letter or digit is the typed
/// character; Ctrl+Alt+letter shortcuts keep working.
pub(super) fn altgr_as_text(key: KeyEvent, windows: bool) -> KeyEvent {
    let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
    match key.code {
        KeyCode::Char(c)
            if windows
                && key.modifiers.contains(ctrl_alt)
                && !c.is_ascii_alphanumeric()
                && !c.is_control() =>
        {
            KeyEvent {
                modifiers: key.modifiers - ctrl_alt,
                ..key
            }
        }
        _ => key,
    }
}

/// Two Esc presses within this window open the rewind picker.
const DOUBLE_ESC_WINDOW: std::time::Duration = std::time::Duration::from_millis(800);

/// Time for the second Ctrl-C / Ctrl-D that exits.
const EXIT_WINDOW: Duration = Duration::from_millis(2000);

/// What the main loop should do after a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyFlow {
    Continue,
    Exit,
}

/// Handle one key event: overlay/modal key machines, approvals, questions,
/// composer editing and global shortcuts. Runs with the state lock held.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_key_event(
    key: KeyEvent,
    g: &mut TuiSessionState,
    terminal_size: Option<ratatui::layout::Size>,
    slash_entries: &[SlashEntry],
    workspace_files: &[String],
    transcript_cache: &mut TranscriptRenderCache,
    scroll_buffer: &mut crate::tui::scroll_buffer::ScrollBuffer,
    scroll_speed: u16,
    composer_history: &mut Vec<String>,
    composer_history_index: &mut Option<usize>,
    composer_history_draft: &mut String,
    ctrl_c_armed_at: &mut Option<std::time::Instant>,
    cmd_tx: &UnboundedSender<TuiCmd>,
    question_answer_tx: Option<&UnboundedSender<(String, QuestionSelection)>>,
    approval_answer_tx: Option<&UnboundedSender<ApprovalAnswer>>,
    cancel_flag: Option<&Arc<std::sync::atomic::AtomicBool>>,
) -> KeyFlow {
    if matches!(key.kind, KeyEventKind::Release) {
        // Terminals that report key release: let go of push-to-talk now.
        if key.code == KeyCode::Char(' ')
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && let Some(call) = g.office.voice.as_ref()
        {
            call.release();
        }
        return KeyFlow::Continue;
    }
    let key = altgr_as_text(key, cfg!(windows));
    // A prompt that arrived since the last tick takes the composer first.
    g.sync_prompt_draft();
    // Customizable keybindings: translate the key through the
    // user's remap (rewrite custom→default, suppress reassigned
    // defaults). No-op when nothing is remapped.
    let key = if g.key_bindings.is_empty() {
        key
    } else {
        match translate_key(key, &g.key_bindings) {
            Some(k) => k,
            None => return KeyFlow::Continue,
        }
    };

    // Hybrid UI: Ctrl+\ toggles inline ⇄ full-screen dashboard.
    if is_view_toggle(&key) {
        g.toggle_view_mode();
        return KeyFlow::Continue;
    }
    // Dashboard paging scrolls the full transcript directly (the inline
    // scroll buffer models the scrollback viewport, not this pane).
    if g.view_mode == crate::tui::state::ViewMode::Dashboard
        && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
        && !g.terminal_focused()
    {
        let page = terminal_size
            .map(|s| s.height.saturating_sub(8).max(4) as usize)
            .unwrap_or(10);
        if key.code == KeyCode::PageUp {
            g.transcript_follow_tail = false;
            g.scroll_lines = g.scroll_lines.saturating_sub(page);
        } else {
            g.scroll_lines = g.scroll_lines.saturating_add(page);
        }
        return KeyFlow::Continue;
    }

    // Emacs-style list navigation: while a list overlay is
    // active, Ctrl+N/Ctrl+P act as Down/Up. Exceptions keep
    // their stronger meanings: Ctrl+P still toggles the
    // command palette closed, and Ctrl+N still answers "no"
    // on an approval prompt.
    let list_nav_active = g.model_picker_open
        || g.session_picker_open
        || g.connect_modal_open
        || g.permission_picker_open
        || g.agent_picker_open
        || g.theme_picker_open
        || g.project_picker_open
        || g.branch_picker_open
        || g.question_modal_open
        || g.pins_modal_open
        || g.subagent_modal_open
        || g.backtrack_open
        || g.composer_history_search_open
        || slash_panel_visible(&g.input_buffer)
        || at_completion_active(&g.input_buffer, g.cursor_char_idx);
    let key = if (list_nav_active || g.command_palette_open)
        && key.modifiers == KeyModifiers::CONTROL
        && g.active_approval.is_none()
    {
        match key.code {
            KeyCode::Char('n') => KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            KeyCode::Char('p') if !g.command_palette_open => {
                KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
            }
            _ => key,
        }
    } else {
        key
    };

    // Any keystroke clears active mouse text selection.
    if g.mouse_selection.is_some() {
        g.mouse_selection = None;
    }

    // The sudo password popup owns the keyboard while open.
    if let Some(prompt) = g.sudo_prompt.as_mut() {
        use crate::tui::sudo_prompt::SudoKey;
        match prompt.handle_key(key) {
            SudoKey::Handled => {}
            SudoKey::Cancel => {
                g.sudo_prompt = None;
                match g.askpass_reply.take() {
                    Some(tx) => {
                        let _ = tx.send(None);
                    }
                    None => {
                        let _ = cmd_tx.send(TuiCmd::SudoCancelled);
                    }
                }
            }
            SudoKey::Submit(password) => {
                g.sudo_prompt = None;
                match g.askpass_reply.take() {
                    // A running command's sudo is waiting for it.
                    Some(tx) => {
                        let _ = tx.send(Some(password));
                    }
                    None => {
                        let _ = cmd_tx.send(TuiCmd::SudoPassword(password));
                    }
                }
            }
        }
        return KeyFlow::Continue;
    }

    // `/setup` picker owns the keyboard while open (Ctrl+C still exits).
    if let Some(picker) = g.setup_picker.as_mut()
        && !(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
    {
        use crate::tui::setup_picker::SetupKey;
        match picker.handle_key(key) {
            SetupKey::Handled => {}
            SetupKey::Close => g.setup_picker = None,
            SetupKey::Install(ids) => {
                g.setup_picker = None;
                let _ = cmd_tx.send(TuiCmd::Submit(format!("/setup {}", ids.join(" "))));
            }
        }
        return KeyFlow::Continue;
    }

    // `/mcp` panel owns the keyboard while open (Ctrl+C still exits).
    if let Some(panel) = g.mcp_panel.as_mut()
        && !(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
    {
        use crate::tui::mcp_panel::McpKey;
        match panel.handle_key(key) {
            McpKey::Handled => {}
            McpKey::Close => g.mcp_panel = None,
            McpKey::Run(action) => {
                let _ = cmd_tx.send(TuiCmd::McpAction(action));
            }
        }
        return KeyFlow::Continue;
    }

    // `/plugins` browser owns the keyboard while open (Ctrl+C still exits).
    if let Some(browser) = g.plugin_browser.as_mut()
        && !(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
    {
        use crate::tui::plugin_browser::BrowserKey;
        match browser.handle_key(key) {
            BrowserKey::Handled => {}
            BrowserKey::Close => g.plugin_browser = None,
            BrowserKey::Run(action) => {
                browser.busy = Some(action.progress());
                browser.status = None;
                let _ = cmd_tx.send(TuiCmd::PluginAction(action));
            }
        }
        return KeyFlow::Continue;
    }

    // A message typed while it works never answers the prompt by accident.
    let Some(key) = super::approval_guard::filter(g, key) else {
        return KeyFlow::Continue;
    };

    // Permission prompt: 1 yes · 2 always · 3 no, same as y / a / n; Esc is
    // "No, and tell dcode-ai what to do differently (esc)", as the box says.
    let key = if g.active_approval.is_some()
        && !g.approval_hunk_mode
        && key.modifiers == KeyModifiers::NONE
    {
        match key.code {
            KeyCode::Char('1') => KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            KeyCode::Char('2') => KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            KeyCode::Char('3') | KeyCode::Esc => {
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE)
            }
            _ => key,
        }
    } else {
        key
    };

    // Dashboard changes tab: Ctrl+D focuses it; while focused it owns
    // navigation keys. Overlays, approvals and questions keep priority.
    let dashboard_free = g.view_mode == crate::tui::state::ViewMode::Dashboard
        && !list_nav_active
        && !g.command_palette_open
        && g.active_approval.is_none()
        && g.active_question.is_none();
    // The split workspace on Alt keys (Ctrl+X is taken by many terminals
    // and editors as "cut"): Alt+\\ or Alt+| right, Alt+- below, and with
    // panes open Alt+O next, Alt+W close, Alt+A change what it shows.
    let split_free = !list_nav_active
        && !g.command_palette_open
        && g.active_approval.is_none()
        && g.active_question.is_none();
    if split_free
        && key.modifiers.contains(KeyModifiers::ALT)
        && !key.modifiers.contains(KeyModifiers::CONTROL)
    {
        use crate::tui::split::SplitAction as A;
        let open = g.split.is_split() && g.view_mode == crate::tui::state::ViewMode::Dashboard;
        let action = match key.code {
            KeyCode::Char('\\') | KeyCode::Char('|') => Some(A::Right),
            KeyCode::Char('-') | KeyCode::Char('_') => Some(A::Below),
            KeyCode::Char('o') | KeyCode::Char('O') if open => Some(A::Next),
            // Alt+W also ends a terminal that is hidden or not focused.
            KeyCode::Char('w') | KeyCode::Char('W') if open || g.split.term.is_some() => {
                Some(A::Close)
            }
            KeyCode::Char('a') | KeyCode::Char('A') if open => Some(A::Show),
            KeyCode::Char('t') | KeyCode::Char('T') => Some(A::Term),
            _ => None,
        };
        if let Some(a) = action {
            let msg = g.split_action(a);
            g.show_toast(msg, crate::tui::state::ToastKind::Info);
            return KeyFlow::Continue;
        }
    }
    // The terminal pane has focus: every other key is the shell's.
    let zoom_key = key.modifiers == KeyModifiers::ALT
        && matches!(key.code, KeyCode::Char('z') | KeyCode::Char('Z'));
    if split_free && g.terminal_focused() && !zoom_key {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let term = g.split.term.clone();
        if let Some(t) = term {
            match key.code {
                KeyCode::PageUp if shift => t.scroll_by(10),
                KeyCode::PageDown if shift => t.scroll_by(-10),
                KeyCode::Enter if t.exited() => {
                    let msg = match g.open_terminal() {
                        Ok(()) => "New shell".to_string(),
                        Err(e) => format!("Couldn't start a shell: {e}"),
                    };
                    g.show_toast(msg, crate::tui::state::ToastKind::Info);
                }
                _ if t.exited() => {}
                _ => t.send_key(&key),
            }
        }
        return KeyFlow::Continue;
    }
    if dashboard_free && key.code == KeyCode::Char('d') && key.modifiers == KeyModifiers::CONTROL {
        g.toggle_changes_focus();
        return KeyFlow::Continue;
    }
    // Alt+←/→ resize the right panel, Alt+Shift+←/→ the left one; Alt+Z
    // zooms the focused panel (Esc returns). All remembered.
    if dashboard_free
        && key.modifiers.contains(KeyModifiers::ALT)
        && matches!(key.code, KeyCode::Left | KeyCode::Right)
    {
        use super::dashboard::{LEFT_W, RAIL_MIN_W, RIGHT_W};
        let cols = crossterm::terminal::size().map(|s| s.0).unwrap_or(120);
        let step = if key.code == KeyCode::Right { 4 } else { -4 };
        let max = cols / 2;
        if key.modifiers.contains(KeyModifiers::SHIFT) {
            g.dash_hits.left_w = crate::tui::dash_prefs::nudge_width(
                g.dash_hits.left_w,
                LEFT_W,
                step,
                RAIL_MIN_W,
                max,
            );
        } else {
            // The right panel's edge moves with the arrow: ← makes it wider.
            g.dash_hits.right_w = crate::tui::dash_prefs::nudge_width(
                g.dash_hits.right_w,
                RIGHT_W,
                -step,
                RAIL_MIN_W,
                max,
            );
        }
        let mut p = crate::tui::dash_prefs::load();
        p.left_w = g.dash_hits.left_w;
        p.right_w = g.dash_hits.right_w;
        crate::tui::dash_prefs::save(&p);
        g.touch_transcript();
        return KeyFlow::Continue;
    }
    // Alt+L / Alt+R hide or show the left (session, agents) and right
    // (context, changes, …) panels; remembered like `/dashboard left off`.
    if dashboard_free
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, KeyCode::Char('l' | 'L' | 'r' | 'R'))
    {
        let left = matches!(key.code, KeyCode::Char('l' | 'L'));
        let shown = g.toggle_dash_panel(left);
        g.show_toast(
            format!(
                "{} panel {}",
                if left { "left" } else { "right" },
                if shown { "shown" } else { "hidden" }
            ),
            crate::tui::state::ToastKind::Info,
        );
        return KeyFlow::Continue;
    }
    if dashboard_free
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, KeyCode::Char('z') | KeyCode::Char('Z'))
    {
        g.dash_hits.zoom = !g.dash_hits.zoom;
        g.touch_transcript();
        return KeyFlow::Continue;
    }
    if dashboard_free && g.dash_hits.zoom && key.code == KeyCode::Esc {
        g.dash_hits.zoom = false;
        g.touch_transcript();
        return KeyFlow::Continue;
    }
    // Alt+1/2/3/4 pick the right-rail tab (context, changes, agents, files).
    if dashboard_free && key.modifiers == KeyModifiers::ALT {
        use crate::tui::state::RailTab;
        let tab = match key.code {
            KeyCode::Char('1') => Some(RailTab::Context),
            KeyCode::Char('2') => Some(RailTab::Changes),
            KeyCode::Char('3') => Some(RailTab::Agents),
            KeyCode::Char('4') => Some(RailTab::Files),
            KeyCode::Char('5') => Some(RailTab::Office),
            KeyCode::Char('6') => Some(RailTab::Team),
            KeyCode::Char('7') => Some(RailTab::Scratch),
            KeyCode::Char('8') => Some(RailTab::Swarm),
            _ => None,
        };
        if let Some(tab) = tab {
            g.select_rail_tab(tab);
            return KeyFlow::Continue;
        }
    }
    // Typing in the team tab's chat box.
    if dashboard_free && g.rail_tab == crate::tui::state::RailTab::Team && g.team_typing {
        match key.code {
            KeyCode::Esc => {
                g.team_typing = false;
                return KeyFlow::Continue;
            }
            KeyCode::Enter => {
                let text = std::mem::take(&mut g.team_input).trim().to_string();
                if !text.is_empty() {
                    match g.chat_sink.clone() {
                        Some(sink) => sink(text),
                        None => {
                            let _ = cmd_tx.send(TuiCmd::Submit(format!("/chat {text}")));
                        }
                    }
                }
                return KeyFlow::Continue;
            }
            KeyCode::Backspace => {
                g.team_input.pop();
                return KeyFlow::Continue;
            }
            // A screenshot on the clipboard goes to the chat.
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                g.chat_paste_request = true;
                return KeyFlow::Continue;
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                g.team_input.push(c);
                return KeyFlow::Continue;
            }
            _ => {}
        }
    }
    // The scratch tab, focused.
    if dashboard_free
        && g.rail_focus
        && g.rail_tab == crate::tui::state::RailTab::Scratch
        && handle_scratch_key(key, g)
    {
        return KeyFlow::Continue;
    }
    // A file opened from the transcript, in the rail.
    if dashboard_free && g.rail_focus && g.file_view.is_some() && handle_file_view_key(key, g) {
        return KeyFlow::Continue;
    }
    // The files tab's explorer, focused.
    if dashboard_free
        && g.rail_focus
        && g.rail_tab == crate::tui::state::RailTab::Files
        && handle_explorer_key(key, g)
    {
        return KeyFlow::Continue;
    }
    if dashboard_free && g.rail_focus && handle_changes_key(key, g) {
        return KeyFlow::Continue;
    }

    // Ctrl+C, like Claude Code:
    // 1) a turn is running → interrupt it;
    // 2) the /btw panel is open → close it;
    // 3) the prompt has text → clear it (↑ brings it back);
    // 4) otherwise "Press Ctrl-C again to exit" in the footer; a second
    //    press within 2s exits. Ctrl+D on an empty prompt works the same.
    let ctrl =
        key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT);
    let is_ctrl_c = ctrl && matches!(key.code, KeyCode::Char('c'));
    let is_ctrl_d = ctrl
        && matches!(key.code, KeyCode::Char('d'))
        && g.input_buffer.is_empty()
        && !escape_cancels_active_turn(g);
    if is_ctrl_c || is_ctrl_d {
        if is_ctrl_c && escape_cancels_active_turn(g) {
            request_turn_cancel(g, cancel_flag, cmd_tx);
            *ctrl_c_armed_at = None;
        } else if is_ctrl_c && g.btw.is_some() {
            g.btw = None;
            *ctrl_c_armed_at = None;
        } else if is_ctrl_c && !g.input_buffer.is_empty() {
            let text = g.take_input_text();
            if !text.trim().is_empty() && composer_history.last() != Some(&text) {
                composer_history.push(text);
            }
            *composer_history_index = None;
            composer_history_draft.clear();
            *ctrl_c_armed_at = None;
        } else {
            let now = std::time::Instant::now();
            let armed = ctrl_c_armed_at.is_some_and(|t| now.duration_since(t) <= EXIT_WINDOW);
            if armed {
                g.should_exit = true;
                let _ = cmd_tx.send(TuiCmd::Exit);
                return KeyFlow::Exit;
            }
            *ctrl_c_armed_at = Some(now);
            g.exit_hint = Some((
                now + EXIT_WINDOW,
                if is_ctrl_c {
                    "Press Ctrl-C again to exit"
                } else {
                    "Press Ctrl-D again to exit"
                },
            ));
        }
        g.touch_transcript();
        return KeyFlow::Continue;
    } else {
        *ctrl_c_armed_at = None;
        g.exit_hint = None;
    }

    // One popup owns the keys: the same one that is drawn (see `Modal`).
    let modal = g.active_modal();
    let is = |m: Modal| modal == Some(m);

    match modal {
        Some(Modal::AnthropicOauth) => return prompts::anthropic_oauth(key, g, cmd_tx),
        Some(Modal::CommandPalette) => return prompts::command_palette(key, g, cmd_tx),
        Some(Modal::Info) => return pickers::info(key, g),
        Some(Modal::ModelPicker) => return pickers::model_picker(key, g, cmd_tx),
        Some(Modal::Connect) => return pickers::connect(key, g, cmd_tx),
        Some(Modal::ProjectPicker) => return pickers::project_picker(key, g, cmd_tx),
        Some(Modal::BranchPicker) => return pickers::branch_picker(key, g, cmd_tx),
        Some(Modal::PermissionPicker) => return pickers::permission_picker(key, g, cmd_tx),
        Some(Modal::ThemePicker) => return pickers::theme_picker(key, g, cmd_tx),
        Some(Modal::AgentPicker) => return pickers::agent_picker(key, g, cmd_tx),
        Some(Modal::Backtrack) => return prompts::backtrack(key, g, cmd_tx),
        Some(Modal::PlanExit) => return prompts::plan_exit(key, g, cmd_tx),
        Some(Modal::Rewind) => return prompts::rewind(key, g, cmd_tx),
        Some(Modal::Pins) => return pickers::pins(key, g),
        Some(Modal::SessionPicker) => return pickers::session_picker(key, g, cmd_tx),
        Some(Modal::Find) => return find::find(key, g, cmd_tx),
        Some(Modal::HistorySearch) => return find::history_search(key, g, composer_history),
        _ => {}
    }

    // The `/btw` answer panel: Esc/Enter/Space close it, ↑↓ scroll; any
    // other key closes it and goes on to the composer.
    if is(Modal::Btw)
        && let Some(view) = g.btw.as_mut()
    {
        let consumed = match key.code {
            KeyCode::Up => {
                view.scroll = view.scroll.saturating_sub(1);
                true
            }
            KeyCode::Down => {
                view.scroll = view.scroll.saturating_add(1);
                true
            }
            KeyCode::PageUp => {
                view.scroll = view.scroll.saturating_sub(8);
                true
            }
            KeyCode::PageDown => {
                view.scroll = view.scroll.saturating_add(8);
                true
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') => {
                g.btw = None;
                true
            }
            _ => {
                g.btw = None;
                false
            }
        };
        g.touch_transcript();
        if consumed {
            return KeyFlow::Continue;
        }
    }

    // A decision prompt (sub-agent merge, memory tidy) owns the keys while
    // the composer is empty; typing a message dismisses nothing.
    if is(Modal::Choice)
        && let Some(prompt) = g.active_choice_mut()
    {
        use crate::tui::choice::{ChoiceKey, ChoiceOutcome};
        let mapped = match (key.code, key.modifiers) {
            (KeyCode::Up, _) => Some(ChoiceKey::Up),
            (KeyCode::Down, _) => Some(ChoiceKey::Down),
            (KeyCode::Enter, _) => Some(ChoiceKey::Accept),
            (KeyCode::Esc, _) => Some(ChoiceKey::Cancel),
            (KeyCode::Char(c), m) if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                Some(ChoiceKey::Char(c))
            }
            _ => None,
        };
        // Any other letter starts a message instead (the prompt waits).
        let outcome = mapped.map(|k| prompt.handle_key(k));
        if let Some(outcome) = outcome
            && !matches!(outcome, ChoiceOutcome::Key(c) if c != 'd')
        {
            match outcome {
                ChoiceOutcome::Chosen(action, index) => {
                    g.choice_prompts.pop_front();
                    let _ = cmd_tx.send(TuiCmd::Choice(action, index));
                }
                ChoiceOutcome::Key(_) => {
                    if let Some(p) = g.choice_prompts.front() {
                        let _ = cmd_tx.send(TuiCmd::ChoiceDetail(p.action.clone()));
                    }
                }
                ChoiceOutcome::Stay => {}
            }
            g.touch_transcript();
            return KeyFlow::Continue;
        }
    }

    // Question modal keyboard handling.
    if is(Modal::Question) {
        // The startup "approve all tools?" popup: Esc (or just starting to
        // type) keeps the default approval flow. Typed keys then go to the
        // composer, so a first message is never swallowed by the popup.
        let startup_popup = g
            .active_question
            .as_ref()
            .is_some_and(|q| q.question_id == STARTUP_APPROVE_ALL_QUESTION_ID);
        let typing = matches!(key.code, KeyCode::Char(_))
            && !key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT)
            && !matches!(key.code, KeyCode::Char('j' | 'k' | '1'..='9'));
        if startup_popup && (key.code == KeyCode::Esc || typing) {
            // Esc / typing = the safe choice (Manual).
            let decline = g
                .active_question
                .as_ref()
                .and_then(|q| {
                    q.options
                        .iter()
                        .position(|o| o.id == "manual" || o.id == "keep_default")
                })
                .unwrap_or(0);
            g.question_modal_index = decline;
            if let QuestionModalOutcome::Answer { selection, .. } =
                g.apply_question_modal_key(QuestionModalKey::Accept)
            {
                let _ = cmd_tx.send(TuiCmd::QuestionAnswer(selection));
            }
            if !typing {
                return KeyFlow::Continue;
            }
        } else {
            let mapped = match (key.code, key.modifiers) {
                (KeyCode::Esc, _) => Some(QuestionModalKey::Cancel),
                (KeyCode::Up, _) | (KeyCode::BackTab, _) => Some(QuestionModalKey::Up),
                (KeyCode::Down, _) | (KeyCode::Tab, _) => Some(QuestionModalKey::Down),
                (KeyCode::Enter, _) => Some(QuestionModalKey::Accept),
                (KeyCode::Backspace, _) => Some(QuestionModalKey::Backspace),
                (KeyCode::Char(c), m)
                    if !m.contains(KeyModifiers::CONTROL) && !m.contains(KeyModifiers::ALT) =>
                {
                    Some(QuestionModalKey::Char(c))
                }
                _ => None,
            };
            if let Some(k) = mapped
                && let QuestionModalOutcome::Answer {
                    question_id,
                    selection,
                } = g.apply_question_modal_key(k)
            {
                // Route the answer. STARTUP_APPROVE_ALL keeps active_question
                // so its follow-up flow still sees it.
                if question_id != STARTUP_APPROVE_ALL_QUESTION_ID {
                    g.active_question = None;
                }
                if question_id == STARTUP_APPROVE_ALL_QUESTION_ID {
                    let _ = cmd_tx.send(TuiCmd::QuestionAnswer(selection));
                } else if let Some(tx) = question_answer_tx {
                    let _ = tx.send((question_id, selection));
                } else {
                    let _ = cmd_tx.send(TuiCmd::QuestionAnswer(selection));
                }
            }
            return KeyFlow::Continue;
        }
    }

    // Typing while the agents panel has focus goes back to the composer
    // (`x` stays the panel's stop key).
    if is(Modal::SubAgents)
        && matches!(key.code, KeyCode::Char(c) if !matches!(c, 'x' | 'r' | 'i'))
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        g.close_subagent_modal();
    }

    // The block above may have just closed it.
    if is(Modal::SubAgents) && g.subagent_modal_open {
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) | (KeyCode::Char('g'), KeyModifiers::CONTROL) => {
                g.close_subagent_modal();
            }
            (KeyCode::Up, _) => {
                // Above the first agent: back to the composer.
                if g.subagent_modal_index == 0 {
                    g.close_subagent_modal();
                } else {
                    g.subagent_modal_index -= 1;
                }
            }
            (KeyCode::Down, _) => {
                if !g.subagents.is_empty() {
                    g.subagent_modal_index =
                        (g.subagent_modal_index + 1).min(g.subagents.len().saturating_sub(1));
                }
            }
            // Read-only view: the main agent stays current.
            (KeyCode::Enter, _) => {
                if let Some(row) = g.subagents.get(g.subagent_modal_index) {
                    let id = row.id.clone();
                    let _ = cmd_tx.send(TuiCmd::ViewSubagent(id));
                }
            }
            // Switch to its session; risky while work is going on, so then
            // a second `r` confirms.
            (KeyCode::Char('r'), _) => {
                if let Some(row) = g.subagents.get(g.subagent_modal_index) {
                    let id = row.id.clone();
                    if let Some(warning) = switch_warning(g, &id) {
                        g.switch_confirm = Some((id, std::time::Instant::now()));
                        g.show_toast(warning, crate::tui::state::ToastKind::Info);
                    } else {
                        g.switch_confirm = None;
                        g.close_subagent_modal();
                        let _ = cmd_tx.send(TuiCmd::SwitchToSubagent(id));
                    }
                }
            }
            (KeyCode::Char('i'), _) => {
                if let Some(row) = g.subagents.get(g.subagent_modal_index) {
                    let id = row.id.clone();
                    g.close_subagent_modal();
                    let _ = cmd_tx.send(TuiCmd::InsertSubagentResult(id));
                }
            }
            // Stop the selected background sub-agent.
            (KeyCode::Char('x'), _) => {
                if let Some(row) = g.subagents.get(g.subagent_modal_index).cloned() {
                    let parked = crate::tui::subagent_nav::stop_parked(g, &row.id);
                    let msg = match (&g.agents_registry, row.running) {
                        (_, false) => format!("{} isn't running", row.id),
                        _ if parked.is_some() => parked.unwrap_or_default(),
                        (Some(reg), true) => {
                            let (found, text) = dcode_ai_core::tools::spawn_subagent::stop_agent(
                                reg,
                                &row.id,
                                "Stopped by the user.",
                            );
                            if found {
                                text
                            } else {
                                "only background agents can be stopped here — Esc stops the turn"
                                    .into()
                            }
                        }
                        (None, true) => "Esc stops the turn (and its sub-agent)".into(),
                    };
                    g.show_toast(msg, crate::tui::state::ToastKind::Info);
                }
            }
            _ => {}
        }
        return KeyFlow::Continue;
    }

    // Ctrl+X leader key dispatch.
    if g.leader_pending {
        g.leader_pending = false;
        match key.code {
            KeyCode::Char('m') | KeyCode::Char('M') => {
                let _ = cmd_tx.send(TuiCmd::OpenModelPicker);
            }
            KeyCode::Char('e') | KeyCode::Char('E') => {
                let _ = cmd_tx.send(TuiCmd::OpenEditor);
            }
            KeyCode::Char('l') | KeyCode::Char('L') => {
                let _ = cmd_tx.send(TuiCmd::OpenSessions);
            }
            KeyCode::Char('n') | KeyCode::Char('N') => {
                let _ = cmd_tx.send(TuiCmd::NewSession);
            }
            KeyCode::Char('c') | KeyCode::Char('C') => {
                let _ = cmd_tx.send(TuiCmd::RunCompact);
            }
            KeyCode::Char('s') | KeyCode::Char('S') => {
                let _ = cmd_tx.send(TuiCmd::OpenStatus);
            }
            KeyCode::Char('b') | KeyCode::Char('B') => {
                let _ = cmd_tx.send(TuiCmd::OpenStatus);
            }
            KeyCode::Char('a') | KeyCode::Char('A') if g.split.focus == 0 => {
                let _ = cmd_tx.send(TuiCmd::OpenAgentPicker);
            }
            KeyCode::Char('h') | KeyCode::Char('H') => {
                let _ = cmd_tx.send(TuiCmd::OpenHelp);
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => {
                g.should_exit = true;
                let _ = cmd_tx.send(TuiCmd::Exit);
                return KeyFlow::Exit;
            }
            KeyCode::Char('f') => {
                let toggled = g.toggle_last_tool_block();
                let msg = if toggled {
                    "Toggled latest tool block (collapsed/expanded)".to_string()
                } else {
                    "No tool blocks to toggle yet".to_string()
                };
                g.push_block(DisplayBlock::System(msg));
                g.touch_transcript();
            }
            KeyCode::Char('F') => {
                g.toggle_all_tool_blocks();
                let state_msg = if g.all_tools_collapsed {
                    "All tool output folded"
                } else if g.all_tools_open {
                    "All tool output open"
                } else {
                    "Tool output as usual (reads folded)"
                };
                g.push_block(DisplayBlock::System(state_msg.into()));
                g.touch_transcript();
            }
            KeyCode::Char('p') | KeyCode::Char('P') => {
                let _ = cmd_tx.send(TuiCmd::OpenProjectPicker);
            }
            // The replies you pinned with Ctrl+K.
            KeyCode::Char('k') | KeyCode::Char('K') => g.open_pins_modal(),
            KeyCode::Char('v') | KeyCode::Char('V') => {
                g.transcript_overlay_open = true;
                g.transcript_overlay_scroll = usize::MAX; // start at bottom
            }
            // The split workspace (also Alt+\\ / Alt+- and `/split`).
            KeyCode::Char('|') | KeyCode::Char('\\') | KeyCode::Char('-') => {
                use crate::tui::split::SplitAction as A;
                let a = if key.code == KeyCode::Char('-') {
                    A::Below
                } else {
                    A::Right
                };
                let msg = g.split_action(a);
                g.show_toast(msg, crate::tui::state::ToastKind::Info);
            }
            KeyCode::Char('x') if g.split.is_split() => {
                let msg = g.split_action(crate::tui::split::SplitAction::Close);
                g.show_toast(msg, crate::tui::state::ToastKind::Info);
            }
            KeyCode::Char('o') | KeyCode::Right | KeyCode::Down if g.split.is_split() => {
                let msg = g.split_action(crate::tui::split::SplitAction::Next);
                g.show_toast(msg, crate::tui::state::ToastKind::Info);
            }
            KeyCode::Left | KeyCode::Up if g.split.is_split() => {
                let msg = g.split_action(crate::tui::split::SplitAction::Prev);
                g.show_toast(msg, crate::tui::state::ToastKind::Info);
            }
            KeyCode::Char('a') if g.split.focus > 0 => {
                let msg = g.split_action(crate::tui::split::SplitAction::Show);
                g.show_toast(msg, crate::tui::state::ToastKind::Info);
            }
            _ => {}
        }
        return KeyFlow::Continue;
    }

    // `/vim`: NORMAL-mode keys edit the prompt; Esc still interrupts a
    // running turn first.
    if !(key.code == KeyCode::Esc && escape_cancels_active_turn(g))
        && super::vim::handle_vim_key(key, g)
    {
        return KeyFlow::Continue;
    }

    // Push-to-talk: Ctrl+Space held (a held key repeats in every terminal).
    if key.code == KeyCode::Char(' ')
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && let Some(call) = g.office.voice.as_ref().filter(|c| c.ptt())
    {
        call.hold();
        return KeyFlow::Continue;
    }

    match (key.code, key.modifiers) {
        // A shell command running: Esc stops just it (the agent goes on);
        // Esc again soon after stops the whole turn.
        (KeyCode::Esc, _)
            if g.active_approval.is_none()
                && g.shell_stopped_at
                    .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(3))
                && g.blocks.iter().rev().take(64).any(|b| {
                    matches!(b, DisplayBlock::ToolRunning { name, .. } if name == "execute_bash")
                }) =>
        {
            dcode_ai_runtime::bash_tool::stop_signal().notify_waiters();
            g.shell_stopped_at = Some(std::time::Instant::now());
            g.show_toast(
                "stopped the command · Esc again stops the whole turn",
                crate::tui::state::ToastKind::Info,
            );
        }
        (KeyCode::Esc, _) if escape_cancels_active_turn(g) => {
            g.shell_stopped_at = None;
            request_turn_cancel(g, cancel_flag, cmd_tx);
        }
        // Idle Esc twice with an empty composer: open the rewind picker
        // (restore code and/or conversation to a past message).
        (KeyCode::Esc, _) if !g.busy && g.input_buffer.is_empty() => {
            let now = std::time::Instant::now();
            let double = g
                .last_esc_at
                .is_some_and(|t| now.duration_since(t) <= DOUBLE_ESC_WINDOW);
            if double {
                g.last_esc_at = None;
                g.toast = None;
                g.open_backtrack();
            } else {
                g.last_esc_at = Some(now);
                g.show_toast("Esc again to rewind", crate::tui::state::ToastKind::Info);
            }
        }
        (KeyCode::Char('q'), KeyModifiers::CONTROL) => {
            g.should_exit = true;
            let _ = cmd_tx.send(TuiCmd::Exit);
            return KeyFlow::Exit;
        }
        (KeyCode::F(6), _) => {
            let msg = if let Some(text) = latest_copyable_text(g) {
                match copy_to_clipboard(&text) {
                    Ok(_) => "Copied latest assistant response".to_string(),
                    Err(e) => format!("Clipboard copy failed: {e}"),
                }
            } else {
                "Nothing to copy yet".to_string()
            };
            g.push_block(DisplayBlock::System(msg));
            g.touch_transcript();
            g.transcript_follow_tail = true;
            g.notification_count = 0;
        }
        (KeyCode::F(7), _) => {
            let detail = g.blocks.iter().rev().find_map(|b| {
                if let DisplayBlock::ToolDone { detail, .. } = b {
                    if !detail.trim().is_empty() {
                        Some(detail.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
            });
            let msg = if let Some(text) = detail {
                match copy_to_clipboard(&text) {
                    Ok(_) => "Copied last tool output".to_string(),
                    Err(e) => format!("Clipboard copy failed: {e}"),
                }
            } else {
                "No tool output to copy yet".to_string()
            };
            g.push_block(DisplayBlock::System(msg));
            g.touch_transcript();
            g.transcript_follow_tail = true;
            g.notification_count = 0;
        }
        (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
            // Handled earlier in Event::Key with double-press semantics.
        }
        (KeyCode::Char('l'), KeyModifiers::CONTROL) => {
            g.blocks.clear();
            g.block_timestamps.clear();
            g.flushed_block_count = 0;
            g.streaming_assistant = None;
            g.streaming_thinking = None;
            g.request_clear = true;
            g.touch_transcript();
            g.scroll_lines = 0;
            g.transcript_follow_tail = true;
            g.notification_count = 0;
            *composer_history_index = None;
            composer_history_draft.clear();
        }
        (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
            g.command_palette_open = true;
            g.command_palette_query.clear();
            g.palette_index = 0;
            // It searches slash commands, recent prompts and files too.
            // It searches commands, prompts, files, sessions, checkpoints
            // and settings too.
            g.palette_sources = crate::tui::palette::gather_sources(
                &g.workspace_root.clone(),
                composer_history.clone(),
                workspace_files.to_vec(),
                &g.model.clone(),
                &g.permission_mode.clone(),
            );
            g.palette_sources.convo = g
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match b {
                    DisplayBlock::User(t) => Some((i, true, t.clone())),
                    DisplayBlock::Assistant(t) => Some((i, false, t.clone())),
                    _ => None,
                })
                .collect();
        }
        // Ctrl+] (some terminals send it as Ctrl+5): the diagram viewer.
        (KeyCode::Char(']') | KeyCode::Char('5'), KeyModifiers::CONTROL) => {
            g.diagram_open = true;
        }
        (KeyCode::Char('t'), KeyModifiers::CONTROL) => {
            // Toggle reasoning/thinking, then re-render ALL history
            // (purge + re-flush) so already-scrolled content reflects
            // the new state — not just the live pane.
            g.thinking_expanded = !g.thinking_expanded;
            g.request_clear = true;
            g.touch_transcript();
        }
        (KeyCode::Char('o'), KeyModifiers::CONTROL) => {
            // Fold / unfold ALL tool output across the whole
            // transcript (re-flushes flushed history too).
            g.toggle_all_tool_blocks();
            g.show_toast(
                if g.all_tools_open {
                    "all tool output open · ctrl+o folds it"
                } else if g.all_tools_collapsed {
                    "all tool output folded · ctrl+o back to usual"
                } else {
                    "tool output as usual"
                },
                crate::tui::state::ToastKind::Info,
            );
            g.request_clear = true;
            g.touch_transcript();
        }
        (KeyCode::Char('g'), KeyModifiers::CONTROL) => {
            if g.subagents.is_empty() {
                g.push_block(DisplayBlock::System(
                    "No sub-agents to focus right now.".into(),
                ));
                g.touch_transcript();
                g.transcript_follow_tail = true;
                g.notification_count = 0;
            } else {
                g.open_subagent_modal();
            }
        }
        (KeyCode::Char('k'), KeyModifiers::CONTROL) => {
            // When composer has text and no approval is pending,
            // Ctrl+K kills to end of line (Emacs-style).
            // Otherwise it pins the latest assistant message.
            let has_text = !g.input_buffer.trim().is_empty();
            if has_text && g.active_approval.is_none() {
                g.kill_input_to_end();
            } else {
                let msg = if let Some(note) = latest_pinnable_note(g) {
                    let exists = g.pinned_notes.iter().any(|n| n.body == note.body);
                    if !exists {
                        g.pinned_notes.insert(0, note);
                        if g.pinned_notes.len() > 20 {
                            g.pinned_notes.pop();
                        }
                        "Pinned latest message — Ctrl+X K lists your pins".to_string()
                    } else {
                        "Latest message is already pinned".to_string()
                    }
                } else {
                    "Nothing pinnable yet".to_string()
                };
                g.push_block(DisplayBlock::System(msg));
                g.touch_transcript();
                g.transcript_follow_tail = true;
                g.notification_count = 0;
            }
        }
        (KeyCode::Char('f'), KeyModifiers::CONTROL) => {
            g.open_transcript_search();
        }
        (KeyCode::Char('r'), KeyModifiers::CONTROL) => {
            g.composer_history_search_open = true;
            g.composer_history_search_query.clear();
            g.composer_history_search_index = 0;
            // What the box lists (the history itself lives in the loop).
            g.composer_history_search_items = composer_history.clone();
        }
        (KeyCode::Char('b'), KeyModifiers::CONTROL) => {
            // Claude Code: Ctrl+B moves a running shell command to the
            // background; otherwise it opens the status view.
            let shell_running = g.blocks.iter().rev().take(64).any(
                |b| matches!(b, DisplayBlock::ToolRunning { name, .. } if name == "execute_bash"),
            );
            if shell_running {
                dcode_ai_runtime::bash_tool::background_signal().notify_waiters();
                g.show_toast(
                    "Moving the command to the background…",
                    crate::tui::state::ToastKind::Info,
                );
            } else {
                let _ = cmd_tx.send(TuiCmd::OpenStatus);
            }
        }
        (KeyCode::Char('x'), KeyModifiers::CONTROL) => {
            g.leader_pending = true;
        }
        // Alt+V is the reliable image-paste binding on Windows,
        // where the terminal itself owns Ctrl+V (and sends no
        // event at all when the clipboard holds only an image).
        (KeyCode::Char('v'), mods)
            if (mods.contains(KeyModifiers::CONTROL) && !mods.contains(KeyModifiers::ALT))
                || mods == KeyModifiers::ALT =>
        {
            if g.active_approval.is_some() || g.active_question.is_some() {
                return KeyFlow::Continue;
            }
            // Reading the clipboard can take a moment (WSL goes through
            // PowerShell): the main loop runs it in the background.
            g.paste_request = Some(true);
        }
        (KeyCode::Char('i'), KeyModifiers::CONTROL) => {
            *composer_history_index = None;
            composer_history_draft.clear();
            g.insert_input_char('\n');
        }
        // Shift+Tab cycles permission modes (Claude-style).
        (KeyCode::BackTab, _) => {
            let _ = cmd_tx.send(TuiCmd::CyclePermissionMode);
        }
        (KeyCode::Tab, mods)
            if mods.contains(KeyModifiers::CONTROL) && !mods.contains(KeyModifiers::ALT) =>
        {
            *composer_history_index = None;
            composer_history_draft.clear();
            g.insert_input_char('\n');
        }
        // Tab while a turn runs: queue the message for after the turn.
        (KeyCode::Tab, KeyModifiers::NONE)
            if (g.busy || g.current_busy_state.is_active())
                && !g.input_buffer.trim().is_empty()
                && !slash_panel_visible(&g.input_buffer)
                && apply_selected_at_completion(
                    workspace_files,
                    &g.input_buffer,
                    g.cursor_char_idx,
                    g.at_menu_index,
                    false,
                )
                .is_none() =>
        {
            let line = g.take_input_text();
            let expanded = expand_paste_tokens(&line, &g.paste_store);
            g.paste_store.clear();
            g.paste_counter = 0;
            *composer_history_index = None;
            composer_history_draft.clear();
            g.followup_queue.push_back(expanded);
        }
        // Tab on an empty prompt takes the suggested next message.
        (KeyCode::Tab, KeyModifiers::NONE)
            if g.input_buffer.is_empty() && g.prompt_suggestion.is_some() =>
        {
            if let Some(s) = g.prompt_suggestion.take() {
                g.set_input_text(&s);
            }
        }
        (KeyCode::Tab, _) => {
            // A completed file ends with a space (folders stay open), so the
            // next Enter sends instead of completing again.
            if let Some((buf, cidx)) = apply_selected_at_completion(
                workspace_files,
                &g.input_buffer,
                g.cursor_char_idx,
                g.at_menu_index,
                true,
            ) {
                g.set_input_text_with_cursor(buf, cidx);
            } else {
                let slash_filtered = filter_slash_entries(slash_entries, &g.input_buffer);
                if !slash_filtered.is_empty() && slash_panel_visible(&g.input_buffer) {
                    let pick = g.slash_menu_index % slash_filtered.len();
                    g.set_input_text(slash_filtered[pick].completion());
                    g.slash_menu_index = 0;
                } else {
                    let _ = cmd_tx.send(TuiCmd::CycleAgent);
                }
            }
        }
        (KeyCode::F(1), _) => {
            let sheet = keybindings_cheatsheet(&g.key_bindings);
            g.open_info_modal("Keybindings", sheet);
        }
        // `?` on an empty prompt shows the shortcuts (footer hint).
        (KeyCode::Char('?'), KeyModifiers::NONE | KeyModifiers::SHIFT)
            if g.input_buffer.is_empty() && !g.busy =>
        {
            let sheet = keybindings_cheatsheet(&g.key_bindings);
            g.open_info_modal("Shortcuts", sheet);
        }
        (KeyCode::F(2), KeyModifiers::NONE) => {
            let _ = cmd_tx.send(TuiCmd::CycleModel(true));
        }
        (KeyCode::F(2), KeyModifiers::SHIFT) => {
            let _ = cmd_tx.send(TuiCmd::CycleModel(false));
        }
        // Transcript zoom: Ctrl+Plus / Ctrl+Minus / Ctrl+0
        // to avoid stealing -, +, = from the composer.
        (KeyCode::Char('+'), KeyModifiers::CONTROL)
        | (KeyCode::Char('='), KeyModifiers::CONTROL) => {
            g.transcript_zoom_offset = (g.transcript_zoom_offset + 4).min(40);
            g.touch_transcript();
        }
        (KeyCode::Char('-'), KeyModifiers::CONTROL) => {
            g.transcript_zoom_offset = (g.transcript_zoom_offset - 4).max(-20);
            g.touch_transcript();
        }
        (KeyCode::Char('0'), KeyModifiers::CONTROL) => {
            g.transcript_zoom_offset = 0;
            g.touch_transcript();
        }
        (KeyCode::Up, KeyModifiers::NONE) if g.active_approval.is_some() => {
            g.approval_option_index = g.approval_option_index.saturating_sub(1);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        (KeyCode::Down, KeyModifiers::NONE) if g.active_approval.is_some() => {
            g.approval_option_index = (g.approval_option_index + 1).min(2);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        (KeyCode::Char('y'), KeyModifiers::NONE) | (KeyCode::Char('Y'), KeyModifiers::NONE)
            if g.active_approval.is_some() =>
        {
            if let Some(req) = g.active_approval.clone() {
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::Verdict {
                        call_id,
                        approved: true,
                    });
                }
                return KeyFlow::Continue;
            }
        }
        (KeyCode::Char('n'), KeyModifiers::NONE) | (KeyCode::Char('N'), KeyModifiers::NONE)
            if g.active_approval.is_some() =>
        {
            if let Some(req) = g.active_approval.clone() {
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::Verdict {
                        call_id,
                        approved: false,
                    });
                }
                return KeyFlow::Continue;
            }
        }
        (KeyCode::Char('a'), KeyModifiers::NONE) | (KeyCode::Char('A'), KeyModifiers::NONE)
            if g.active_approval.is_some() =>
        {
            if let Some(req) = g.active_approval.clone() {
                let pattern = req.allow_pattern();
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                g.push_block(DisplayBlock::System(format!("Always allowing: {pattern}")));
                g.touch_transcript();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::AllowPattern { call_id, pattern });
                }
                return KeyFlow::Continue;
            }
        }
        // Toggle hunk-selection mode for file-writing approvals.
        (KeyCode::Char('h'), KeyModifiers::NONE)
            if g.active_approval.is_some() && !g.approval_hunk_mode =>
        {
            if let Some(req) = g.active_approval.as_ref() {
                let hunks = extract_approval_hunks(&req.tool, &req.input, &g.workspace_root);
                if !hunks.is_empty() {
                    g.approval_hunk_selection = vec![true; hunks.len()];
                    g.approval_hunk_cursor = 0;
                    g.approval_hunk_mode = true;
                    g.touch_transcript();
                }
            }
            return KeyFlow::Continue;
        }
        // Hunk mode navigation.
        (KeyCode::Up, KeyModifiers::NONE) if g.approval_hunk_mode => {
            g.approval_hunk_cursor = g.approval_hunk_cursor.saturating_sub(1);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        (KeyCode::Down, KeyModifiers::NONE) if g.approval_hunk_mode => {
            let max = g.approval_hunk_selection.len().saturating_sub(1);
            g.approval_hunk_cursor = (g.approval_hunk_cursor + 1).min(max);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        // Toggle current hunk.
        (KeyCode::Char(' '), KeyModifiers::NONE) if g.approval_hunk_mode => {
            let idx = g.approval_hunk_cursor;
            if let Some(val) = g.approval_hunk_selection.get_mut(idx) {
                *val = !*val;
            }
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        // Accept current hunk.
        (KeyCode::Char('y'), KeyModifiers::NONE) if g.approval_hunk_mode => {
            let idx = g.approval_hunk_cursor;
            if let Some(val) = g.approval_hunk_selection.get_mut(idx) {
                *val = true;
            }
            let max = g.approval_hunk_selection.len().saturating_sub(1);
            g.approval_hunk_cursor = (g.approval_hunk_cursor + 1).min(max);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        // Reject current hunk.
        (KeyCode::Char('n'), KeyModifiers::NONE) if g.approval_hunk_mode => {
            let idx = g.approval_hunk_cursor;
            if let Some(val) = g.approval_hunk_selection.get_mut(idx) {
                *val = false;
            }
            let max = g.approval_hunk_selection.len().saturating_sub(1);
            g.approval_hunk_cursor = (g.approval_hunk_cursor + 1).min(max);
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        // Exit hunk mode without applying.
        (KeyCode::Esc, _) if g.approval_hunk_mode => {
            g.approval_hunk_mode = false;
            g.approval_hunk_selection.clear();
            g.touch_transcript();
            return KeyFlow::Continue;
        }
        (KeyCode::Char('y'), KeyModifiers::CONTROL) => {
            if let Some(req) = g.active_approval.clone() {
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::Verdict {
                        call_id,
                        approved: true,
                    });
                }
                return KeyFlow::Continue;
            } else {
                // Yank from kill ring when not in an approval prompt.
                g.yank_input();
            }
        }
        (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
            if let Some(req) = g.active_approval.clone() {
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::Verdict {
                        call_id,
                        approved: false,
                    });
                }
                return KeyFlow::Continue;
            }
        }
        (KeyCode::Char('u'), KeyModifiers::CONTROL) => {
            if let Some(req) = g.active_approval.clone() {
                let pattern = req.allow_pattern();
                let call_id = req.call_id.clone();
                g.active_approval = None;
                g.approval_option_index = 0;
                g.clear_input();
                g.push_block(DisplayBlock::System(format!("Always allowing: {pattern}")));
                g.touch_transcript();
                if let Some(tx) = approval_answer_tx {
                    let _ = tx.send(ApprovalAnswer::AllowPattern { call_id, pattern });
                }
                return KeyFlow::Continue;
            } else {
                // No approval pending: Emacs-style kill to start of line.
                g.kill_input_to_start();
            }
        }
        (KeyCode::Enter, mods) => {
            if mods.contains(KeyModifiers::SHIFT)
                && !mods.contains(KeyModifiers::CONTROL)
                && !mods.contains(KeyModifiers::ALT)
            {
                *composer_history_index = None;
                composer_history_draft.clear();
                g.insert_input_char('\n');
                return KeyFlow::Continue;
            }
            // `\` then Enter = newline, in any terminal (Claude Code's
            // fallback where Shift+Enter can't be told apart).
            if g.cursor_char_idx > 0
                && g.input_buffer.chars().nth(g.cursor_char_idx - 1) == Some('\\')
            {
                g.backspace_input();
                g.insert_input_char('\n');
                return KeyFlow::Continue;
            }
            // `/btw <question>` is answered on the side, even mid-turn.
            if let Some(rest) = g.input_buffer.trim_start().strip_prefix("/btw")
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
                && crate::tui::btw::is_question(rest)
            {
                let question = rest.to_string();
                g.take_input_text();
                g.ask_btw(&question);
                return KeyFlow::Continue;
            }
            if let Some((buf, cidx)) = apply_selected_at_completion(
                workspace_files,
                &g.input_buffer,
                g.cursor_char_idx,
                g.at_menu_index,
                true,
            ) && !crate::tui::composer_input::at_mention_already_complete(
                workspace_files,
                &g.input_buffer,
                g.cursor_char_idx,
                g.at_menu_index,
            ) {
                g.set_input_text_with_cursor(buf, cidx);
                g.at_menu_index = 0;
                return KeyFlow::Continue;
            }
            // Slash completion (Codex-style): if the slash panel is
            // open and the typed text is a *partial* command, Enter
            // completes to the highlighted command before running —
            // so `/age` + Enter runs `/agent`, not an unknown command.
            if slash_panel_visible(&g.input_buffer) {
                let typed = g.input_buffer.trim().to_string();
                // `/talk ` (options showing) is not a finished command:
                // Enter picks the highlighted option.
                // An old name of a merged command (`/side`) is one too: the
                // menu doesn't list it and would pick a similar name.
                let is_exact = !g.input_buffer.ends_with(' ')
                    && (slash_entries.iter().any(|e| e.command_str() == typed)
                        || crate::slash_commands::current_name(&typed, "").is_some());
                if !is_exact {
                    let filtered = filter_slash_entries(slash_entries, &g.input_buffer);
                    // An option is only completed from its own beginning
                    // (`/memory fo` → forget); other words after a
                    // command are its text (`/memory the build is slow`).
                    let typed_raw = g.input_buffer.clone();
                    let filtered: Vec<_> = filtered
                        .into_iter()
                        .filter(|e| {
                            !matches!(e, SlashEntry::Option { .. } | SlashEntry::Value { .. })
                                || typed_raw.ends_with(' ')
                                || e.command_str()
                                    .to_lowercase()
                                    .starts_with(&typed_raw.to_lowercase())
                        })
                        .collect();
                    if !filtered.is_empty() {
                        let pick = g.slash_menu_index.min(filtered.len() - 1);
                        // An option that needs more text waits for it.
                        if filtered[pick].needs_more() {
                            let text = filtered[pick].completion();
                            g.set_input_text(text);
                            g.slash_menu_index = 0;
                            return KeyFlow::Continue;
                        }
                        let cmd = filtered[pick].command_str();
                        g.set_input_text(cmd);
                    }
                }
            }
            let line = g.take_input_text();
            g.slash_menu_index = 0;
            let active_approval = g.active_approval.clone();
            let active_q = g.active_question.clone();
            if let Some(req) = active_approval {
                let t = line.trim();
                if t.is_empty() {
                    let call_id = req.call_id.clone();

                    // If in hunk mode, apply partial selection.
                    if g.approval_hunk_mode && !g.approval_hunk_selection.is_empty() {
                        let modified_input = build_hunk_modified_input(
                            &req.tool,
                            &req.input,
                            &g.approval_hunk_selection,
                            &g.workspace_root,
                        );
                        let all_selected = g.approval_hunk_selection.iter().all(|&s| s);
                        let none_selected = !g.approval_hunk_selection.iter().any(|&s| s);
                        g.approval_hunk_mode = false;
                        g.approval_hunk_selection.clear();
                        g.active_approval = None;
                        g.approval_option_index = 0;
                        if let Some(tx) = approval_answer_tx {
                            if all_selected {
                                let _ = tx.send(ApprovalAnswer::Verdict {
                                    call_id,
                                    approved: true,
                                });
                            } else if none_selected {
                                let _ = tx.send(ApprovalAnswer::Verdict {
                                    call_id,
                                    approved: false,
                                });
                            } else if let Some(modified) = modified_input {
                                let _ = tx.send(ApprovalAnswer::ModifiedApproval {
                                    call_id,
                                    modified_input: modified,
                                });
                            } else {
                                // The file changed since the prompt: never
                                // apply more than was chosen.
                                g.push_error(
                                    "Couldn't apply only the chosen hunks (the file changed) — denied".into(),
                                );
                                let _ = tx.send(ApprovalAnswer::Verdict {
                                    call_id,
                                    approved: false,
                                });
                            }
                        }
                        return KeyFlow::Continue;
                    }

                    let selection = g.approval_option_index.min(2);
                    g.active_approval = None;
                    g.approval_option_index = 0;
                    if let Some(tx) = approval_answer_tx {
                        match selection {
                            0 => {
                                let _ = tx.send(ApprovalAnswer::Verdict {
                                    call_id,
                                    approved: true,
                                });
                            }
                            1 => {
                                let pattern = req.allow_pattern();
                                let _ = tx.send(ApprovalAnswer::AllowPattern { call_id, pattern });
                            }
                            _ => {
                                let _ = tx.send(ApprovalAnswer::Verdict {
                                    call_id,
                                    approved: false,
                                });
                            }
                        }
                    } else {
                        let _ = cmd_tx.send(TuiCmd::CancelTurn);
                    }
                    return KeyFlow::Continue;
                }
                if t.starts_with('/') {
                    let lower = t.to_lowercase();
                    let slash_verdict = match lower.as_str() {
                        "/approve" | "/y" | "/yes" | "/ok" => Some(true),
                        "/deny" | "/n" | "/no" => Some(false),
                        _ => None,
                    };
                    if let Some(approved) = slash_verdict {
                        let call_id = req.call_id.clone();
                        g.active_approval = None;
                        g.approval_option_index = 0;
                        if let Some(tx) = approval_answer_tx {
                            let _ = tx.send(ApprovalAnswer::Verdict { call_id, approved });
                        } else {
                            let _ = cmd_tx.send(TuiCmd::CancelTurn);
                        }
                        return KeyFlow::Continue;
                    }
                    let _ = cmd_tx.send(TuiCmd::Submit(line));
                    return KeyFlow::Continue;
                }
                if !g.approval_guard.continues
                    && let Some(approved) = parse_approval_verdict(t)
                {
                    let call_id = req.call_id.clone();
                    g.active_approval = None;
                    g.approval_option_index = 0;
                    if let Some(tx) = approval_answer_tx {
                        let _ = tx.send(ApprovalAnswer::Verdict { call_id, approved });
                    } else {
                        let _ = cmd_tx.send(TuiCmd::CancelTurn);
                    }
                    return KeyFlow::Continue;
                }
                // A message, not an answer: the agent reads it at its next
                // step, and the prompt stays open.
                g.set_input_text(line);
                g.keep_typed_as_draft();
                g.approval_guard.reset();
                let text = g.draft_before_prompt.replace(String::new());
                let text = expand_paste_tokens(&text.unwrap_or_default(), &g.paste_store);
                if !g.steer(text.clone()) {
                    g.followup_queue.push_back(text);
                }
                g.show_toast(
                    "Message sent; the question still needs your answer",
                    crate::tui::state::ToastKind::Info,
                );
                g.touch_transcript();
                return KeyFlow::Continue;
            }
            if let Some(ref q) = active_q {
                let t = line.trim();
                // `/auto-answer` must go through the side channel: `run_turn` is often
                // blocked on this question, so `cmd_rx` is not polled for Submit.
                if t == "/auto-answer" {
                    let qid = q.question_id.clone();
                    if qid == STARTUP_APPROVE_ALL_QUESTION_ID {
                        let _ = cmd_tx.send(TuiCmd::QuestionAnswer(QuestionSelection::Suggested));
                    } else if let Some(tx) = question_answer_tx {
                        let _ = tx.send((qid, QuestionSelection::Suggested));
                    } else {
                        let _ = cmd_tx.send(TuiCmd::QuestionAnswer(QuestionSelection::Suggested));
                    }
                    return KeyFlow::Continue;
                }
                if t.starts_with('/') {
                    let _ = cmd_tx.send(TuiCmd::Submit(line));
                    return KeyFlow::Continue;
                }
                if let Some(sel) = parse_tui_question_answer(&line, q) {
                    let qid = q.question_id.clone();
                    if qid == STARTUP_APPROVE_ALL_QUESTION_ID {
                        let _ = cmd_tx.send(TuiCmd::QuestionAnswer(sel));
                    } else if let Some(tx) = question_answer_tx {
                        let _ = tx.send((qid, sel));
                    } else {
                        let _ = cmd_tx.send(TuiCmd::QuestionAnswer(sel));
                    }
                    return KeyFlow::Continue;
                }
                g.push_block(DisplayBlock::System(
                    "Invalid answer: use Enter/0 for suggested, 1–n for an option, or custom text."
                        .into(),
                ));
                g.touch_transcript();
                return KeyFlow::Continue;
            }
            let expanded = expand_paste_tokens(&line, &g.paste_store);
            g.paste_store.clear();
            g.paste_counter = 0;
            if !expanded.trim().is_empty() && composer_history.last() != Some(&expanded) {
                composer_history.push(expanded.clone());
                if composer_history.len() > 200 {
                    composer_history.remove(0);
                }
            }
            *composer_history_index = None;
            composer_history_draft.clear();
            // A focused pane takes the message (commands still go to the
            // session).
            if !matches!(expanded.trim_start().chars().next(), Some('/' | '!' | '#'))
                && g.send_to_focused_pane(&expanded)
            {
                return KeyFlow::Continue;
            }
            let busy_turn = g.busy || g.current_busy_state.is_active();
            if busy_turn {
                // Enter: the agent reads it at its next step. Alt+Enter, and
                // commands (`/…`, `!…`, `#…`), wait for the turn to end.
                let command = matches!(expanded.trim_start().chars().next(), Some('/' | '!' | '#'));
                // UI-only commands (`/term`, `/split …`, `/browser use …`)
                // run now: the session loop takes them between turn steps.
                if command && crate::tui::mid_turn::runs_mid_turn(&expanded) {
                    let _ = cmd_tx.send(TuiCmd::Submit(expanded));
                    return KeyFlow::Continue;
                }
                if mods.contains(KeyModifiers::ALT) || command || !g.steer(expanded.clone()) {
                    g.followup_queue.push_back(expanded);
                }
                return KeyFlow::Continue;
            }
            if let Err(e) = stage_pasted_image_paths(g, &expanded, false) {
                g.push_error(format!("[image] {e}"));
            }
            // A new message ends the `Ctrl+F` highlight.
            g.transcript_find = None;
            g.find_current_row = None;
            let _ = cmd_tx.send(TuiCmd::Submit(expanded));
        }
        (KeyCode::Char('j'), KeyModifiers::CONTROL) => {
            *composer_history_index = None;
            composer_history_draft.clear();
            g.insert_input_char('\n');
        }
        (KeyCode::Char('a'), KeyModifiers::CONTROL) => {
            g.move_input_home_line();
        }
        (KeyCode::Char('e'), KeyModifiers::CONTROL) => {
            g.move_input_end_line();
        }
        // ── Word movement (Ctrl+←/→  and  Alt+B/F) ──────────
        (KeyCode::Left, mods) if mods.contains(KeyModifiers::CONTROL) => {
            g.move_input_word_backward();
        }
        (KeyCode::Right, mods) if mods.contains(KeyModifiers::CONTROL) => {
            g.move_input_word_forward();
        }
        (KeyCode::Char('b'), KeyModifiers::ALT) => {
            g.move_input_word_backward();
        }
        (KeyCode::Char('f'), KeyModifiers::ALT) => {
            g.move_input_word_forward();
        }
        // ── Word deletion (Ctrl+W / Alt+Backspace / Alt+D) ───
        (KeyCode::Char('w'), KeyModifiers::CONTROL) => {
            g.delete_input_word_backward();
        }
        (KeyCode::Char('z'), KeyModifiers::CONTROL) => {
            g.undo_input();
        }
        (KeyCode::Backspace, KeyModifiers::ALT) => {
            g.delete_input_word_backward();
        }
        (KeyCode::Char('d'), KeyModifiers::ALT) => {
            g.delete_input_word_forward();
        }
        // ── Home / End on current logical line ───────────────
        (KeyCode::Home, _) => {
            g.move_input_home_line();
        }
        (KeyCode::End, _) => {
            g.move_input_end_line();
        }
        // ── Char movement ────────────────────────────────────
        (KeyCode::Left, _) => {
            g.move_input_left();
        }
        (KeyCode::Right, _) => {
            g.move_input_right();
        }
        (KeyCode::PageUp, _) => {
            if let Some(sz) = terminal_size {
                let area = Rect::new(0, 0, sz.width, sz.height);
                let (main_area, _) = layout_with_sidebar(area, g.sidebar_open);
                let sh = composer_chrome_height(
                    slash_entries,
                    workspace_files,
                    &g.input_buffer,
                    g.cursor_char_idx,
                );
                let input_h = if should_hide_composer_when_scrolling(g) {
                    0
                } else {
                    composer_input_height(g, main_area.width)
                };
                let (tr, _, _, _) =
                    layout_chunks(main_area, sh, input_h, g.unsent_count(), g.subagents.len());
                let (lines, _hits, _) =
                    transcript_cache.get_or_rebuild(g, tr.width.saturating_sub(2));
                let th = tr.height.saturating_sub(2) as usize;
                let w = tr.width.saturating_sub(2) as usize;
                scroll_buffer.replace_lines(lines.to_vec());
                scroll_buffer.set_from_top(g.scroll_lines, th, w);
                let step = th.max(scroll_speed as usize).max(1);
                scroll_buffer.scroll_up(step, w, th);
                let (from_top, _) = scroll_buffer.scroll_position_from_top(th, w);
                g.scroll_lines = from_top as usize;
                g.transcript_follow_tail = scroll_buffer.is_sticky();
            }
        }
        (KeyCode::PageDown, _) => {
            if let Some(sz) = terminal_size {
                let area = Rect::new(0, 0, sz.width, sz.height);
                let (main_area, _) = layout_with_sidebar(area, g.sidebar_open);
                let sh = composer_chrome_height(
                    slash_entries,
                    workspace_files,
                    &g.input_buffer,
                    g.cursor_char_idx,
                );
                let input_h = if should_hide_composer_when_scrolling(g) {
                    0
                } else {
                    composer_input_height(g, main_area.width)
                };
                let (tr, _, _, _) =
                    layout_chunks(main_area, sh, input_h, g.unsent_count(), g.subagents.len());
                let (lines, _hits, _) =
                    transcript_cache.get_or_rebuild(g, tr.width.saturating_sub(2));
                let th = tr.height.saturating_sub(2) as usize;
                let w = tr.width.saturating_sub(2) as usize;
                scroll_buffer.replace_lines(lines.to_vec());
                scroll_buffer.set_from_top(g.scroll_lines, th, w);
                let step = th.max(scroll_speed as usize).max(1);
                scroll_buffer.scroll_down(step);
                let (from_top, _) = scroll_buffer.scroll_position_from_top(th, w);
                g.scroll_lines = from_top as usize;
                g.transcript_follow_tail = scroll_buffer.is_sticky();
            }
        }
        // Up on an empty prompt with messages not yet sent: take them back
        // into the prompt to edit (Claude Code's "↑ to edit queued").
        (KeyCode::Up, KeyModifiers::NONE)
            if g.input_buffer.is_empty()
                && (!g.followup_queue.is_empty() || !g.steering_pending().is_empty()) =>
        {
            let text = g.take_unsent().join("\n");
            g.set_input_text(text);
        }
        (KeyCode::Up, _) => {
            let at_matches =
                at_completion_matches(workspace_files, &g.input_buffer, g.cursor_char_idx);
            if !at_matches.is_empty() && at_completion_active(&g.input_buffer, g.cursor_char_idx) {
                g.at_menu_index = g.at_menu_index.saturating_sub(1);
            } else {
                let slash_filtered = filter_slash_entries(slash_entries, &g.input_buffer);
                if !slash_filtered.is_empty() && slash_panel_visible(&g.input_buffer) {
                    g.slash_menu_index = g.slash_menu_index.saturating_sub(1);
                } else {
                    // Multiline: try moving up one visual line first.
                    let composer_w = terminal_size
                        .ok_or(())
                        .map(|sz| sz.width.saturating_sub(8) as usize)
                        .unwrap_or(80);
                    let moved_up = g.move_input_up(composer_w);
                    if moved_up {
                        // Moved within the composer — don't touch history.
                    } else {
                        let can_history = !composer_history.is_empty()
                            && (g.input_buffer.is_empty() || composer_history_index.is_some());
                        if can_history {
                            if composer_history_index.is_none() {
                                *composer_history_draft = g.input_buffer.clone();
                                *composer_history_index =
                                    Some(composer_history.len().saturating_sub(1));
                            } else if let Some(idx) = *composer_history_index {
                                *composer_history_index = Some(idx.saturating_sub(1));
                            }
                            if let Some(idx) = *composer_history_index
                                && let Some(entry) = composer_history.get(idx)
                            {
                                g.set_input_text(entry.clone());
                            }
                        } else {
                            if let Some(sz) = terminal_size {
                                let area = Rect::new(0, 0, sz.width, sz.height);
                                let (main_area, _) = layout_with_sidebar(area, g.sidebar_open);
                                let sh = composer_chrome_height(
                                    slash_entries,
                                    workspace_files,
                                    &g.input_buffer,
                                    g.cursor_char_idx,
                                );
                                let input_h = if should_hide_composer_when_scrolling(g) {
                                    0
                                } else {
                                    composer_input_height(g, main_area.width)
                                };
                                let (tr, _, _, _) = layout_chunks(
                                    main_area,
                                    sh,
                                    input_h,
                                    g.unsent_count(),
                                    g.subagents.len(),
                                );
                                let (lines, _hits, _) =
                                    transcript_cache.get_or_rebuild(g, tr.width.saturating_sub(2));
                                let th = tr.height.saturating_sub(2) as usize;
                                let w = tr.width.saturating_sub(2) as usize;
                                scroll_buffer.replace_lines(lines.to_vec());
                                scroll_buffer.set_from_top(g.scroll_lines, th, w);
                                scroll_buffer.scroll_up(scroll_speed as usize, w, th);
                                let (from_top, _) = scroll_buffer.scroll_position_from_top(th, w);
                                g.scroll_lines = from_top as usize;
                                g.transcript_follow_tail = scroll_buffer.is_sticky();
                            }
                        }
                    } // end else (moved_up)
                }
            }
        }
        // `↓` on an empty composer focuses the agents panel (Claude Code's
        // "↓ to manage"); history browsing and menus keep `↓` otherwise.
        (KeyCode::Down, KeyModifiers::NONE)
            if g.input_buffer.is_empty()
                && composer_history_index.is_none()
                && crate::tui::agents_panel::visible(g) =>
        {
            let first = crate::tui::agents_panel::rows(g).first().copied();
            g.open_subagent_modal();
            g.subagent_modal_index = first.unwrap_or(0);
        }
        (KeyCode::Down, _) => {
            let at_matches =
                at_completion_matches(workspace_files, &g.input_buffer, g.cursor_char_idx);
            if !at_matches.is_empty() && at_completion_active(&g.input_buffer, g.cursor_char_idx) {
                let n = at_matches.len();
                g.at_menu_index = (g.at_menu_index + 1) % n;
            } else {
                let slash_filtered = filter_slash_entries(slash_entries, &g.input_buffer);
                if !slash_filtered.is_empty() && slash_panel_visible(&g.input_buffer) {
                    let n = slash_filtered.len();
                    g.slash_menu_index = (g.slash_menu_index + 1) % n;
                } else {
                    // Multiline: try moving down one visual line first.
                    let composer_w = terminal_size
                        .ok_or(())
                        .map(|sz| sz.width.saturating_sub(8) as usize)
                        .unwrap_or(80);
                    let moved_down = g.move_input_down(composer_w);
                    if moved_down {
                        // Moved within composer — leave history alone.
                    } else {
                        if let Some(idx) = *composer_history_index {
                            if idx + 1 < composer_history.len() {
                                *composer_history_index = Some(idx + 1);
                                if let Some(entry) = composer_history.get(idx.saturating_add(1)) {
                                    g.set_input_text(entry.clone());
                                }
                            } else {
                                *composer_history_index = None;
                                g.set_input_text(composer_history_draft.clone());
                            }
                        } else {
                            let sz = terminal_size;
                            if let Some(sz) = sz {
                                let area = Rect::new(0, 0, sz.width, sz.height);
                                let (main_area, _) = layout_with_sidebar(area, g.sidebar_open);
                                let sh = composer_chrome_height(
                                    slash_entries,
                                    workspace_files,
                                    &g.input_buffer,
                                    g.cursor_char_idx,
                                );
                                let input_h = if should_hide_composer_when_scrolling(g) {
                                    0
                                } else {
                                    composer_input_height(g, main_area.width)
                                };
                                let (tr, _, _, _) = layout_chunks(
                                    main_area,
                                    sh,
                                    input_h,
                                    g.unsent_count(),
                                    g.subagents.len(),
                                );
                                let (lines, _hits, _) =
                                    transcript_cache.get_or_rebuild(g, tr.width.saturating_sub(2));
                                let th = tr.height.saturating_sub(2) as usize;
                                let w = tr.width.saturating_sub(2) as usize;
                                scroll_buffer.replace_lines(lines.to_vec());
                                scroll_buffer.set_from_top(g.scroll_lines, th, w);
                                scroll_buffer.scroll_down(scroll_speed as usize);
                                let (from_top, _) = scroll_buffer.scroll_position_from_top(th, w);
                                g.scroll_lines = from_top as usize;
                                g.transcript_follow_tail = scroll_buffer.is_sticky();
                            }
                        }
                    } // end else (moved_down)
                }
            }
        }
        (KeyCode::Backspace, _) => {
            *composer_history_index = None;
            composer_history_draft.clear();
            if g.cursor_char_idx > 0 {
                if let Some((buf, cidx)) =
                    delete_completed_at_mention(&g.input_buffer, g.cursor_char_idx)
                {
                    g.set_input_text_with_cursor(buf, cidx);
                } else {
                    g.backspace_input();
                }
                if slash_panel_visible(&g.input_buffer) {
                    let f = filter_slash_entries(slash_entries, &g.input_buffer);
                    if !f.is_empty() {
                        g.slash_menu_index = g.slash_menu_index.min(f.len().saturating_sub(1));
                    } else {
                        g.slash_menu_index = 0;
                    }
                }
            }
        }
        (KeyCode::Delete, _) => {
            *composer_history_index = None;
            composer_history_draft.clear();
            g.delete_input();
        }
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            *composer_history_index = None;
            composer_history_draft.clear();
            g.insert_input_char(c);
            g.approval_guard.typed();
            // The `@` list is ranked again: start from the best match.
            g.at_menu_index = 0;
            if slash_panel_visible(&g.input_buffer) {
                let f = filter_slash_entries(slash_entries, &g.input_buffer);
                if !f.is_empty() {
                    g.slash_menu_index = g.slash_menu_index.min(f.len().saturating_sub(1));
                }
            }
        }
        _ => {}
    }
    KeyFlow::Continue
}

/// Keys for the focused dashboard rail (Ctrl+D). Returns false for keys it
/// does not own; those drop focus and fall through to the composer.
fn handle_changes_key(key: KeyEvent, g: &mut TuiSessionState) -> bool {
    let plain = key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT;
    // The diff keys only on the changes tab; the others just switch tabs.
    let diff = g.rail_tab == crate::tui::state::RailTab::Changes;
    match key.code {
        KeyCode::Down | KeyCode::Char('j') if plain && diff => g.diff_review.move_file(1),
        KeyCode::Up | KeyCode::Char('k') if plain && diff => g.diff_review.move_file(-1),
        KeyCode::Char('r') if plain && diff => {
            let ws = g.workspace_root.clone();
            if let Some(msg) = g.diff_review.press_revert(&ws) {
                let kind = if msg.starts_with("Reverted") {
                    crate::tui::state::ToastKind::Success
                } else if msg.starts_with("Revert failed") {
                    crate::tui::state::ToastKind::Error
                } else {
                    crate::tui::state::ToastKind::Info
                };
                g.show_toast(msg, kind);
            }
        }
        KeyCode::Char('g') if plain && diff => {
            let ws = g.workspace_root.clone();
            g.diff_review.refresh(&ws);
        }
        // The full-screen diff, opened on the selected file.
        KeyCode::Enter if diff => g.diff_overlay_open = true,
        // Move between the rail tabs; focus stays on the rail.
        KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h')
            if plain || key.code == KeyCode::BackTab =>
        {
            g.cycle_rail_tab(-1)
        }
        KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') if plain => g.cycle_rail_tab(1),
        KeyCode::Esc => g.rail_focus = false,
        _ => {
            g.rail_focus = false;
            g.diff_review.confirm_revert = false;
            return false;
        }
    }
    true
}

/// Keys for the scratch tab. False = not ours (←/→ switch tabs).
fn handle_scratch_key(key: KeyEvent, g: &mut TuiSessionState) -> bool {
    let plain = key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT;
    if !plain {
        return false;
    }
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => g.scratch.move_selection(1),
        KeyCode::Up | KeyCode::Char('k') => g.scratch.move_selection(-1),
        KeyCode::PageDown => g.scratch.move_selection(10),
        KeyCode::PageUp => g.scratch.move_selection(-10),
        KeyCode::Enter => {
            let Some(f) = g.scratch.selected_file() else {
                return true;
            };
            let path = f
                .path
                .strip_prefix(&g.workspace_root)
                .unwrap_or(&f.path)
                .to_string_lossy()
                .into_owned();
            let mut text = g.input_buffer.clone();
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
            text.push_str(&format!("@{path} "));
            g.set_input_text(text);
            g.rail_focus = false;
        }
        KeyCode::Char('o') => {
            if let Some(f) = g.scratch.selected_file() {
                let target = f.path.to_string_lossy().into_owned();
                if let Err(e) = crate::tui::app::open_link_in_system(&target) {
                    g.show_toast(
                        format!("couldn't open it: {e}"),
                        crate::tui::state::ToastKind::Error,
                    );
                }
            }
        }
        KeyCode::Esc => g.rail_focus = false,
        _ => return false,
    }
    true
}

/// Keys for the files tab's explorer. False = not ours.
/// Keys for a file shown in the rail. False = not ours (focus goes back
/// to the prompt; the file stays until Esc).
pub(super) fn handle_file_view_key(key: KeyEvent, g: &mut TuiSessionState) -> bool {
    let plain = key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT;
    let Some(view) = g.file_view.as_mut() else {
        return false;
    };
    match key.code {
        KeyCode::Down | KeyCode::Char('j') if plain => view.scroll_by(1),
        KeyCode::Up | KeyCode::Char('k') if plain => view.scroll_by(-1),
        KeyCode::PageDown | KeyCode::Char(' ') if plain => view.scroll_by(20),
        KeyCode::PageUp if plain => view.scroll_by(-20),
        KeyCode::Home | KeyCode::Char('g') if plain => view.scroll = Some(0),
        KeyCode::End | KeyCode::Char('G') if plain => view.scroll = Some(usize::MAX),
        KeyCode::Char('e') if plain => {
            let (path, line) = (view.path.clone(), view.line);
            if let Err(e) = crate::tui::app::open_file_in_editor(&path, line) {
                g.show_toast(
                    format!("✗ Couldn't open the editor: {e}"),
                    crate::tui::state::ToastKind::Error,
                );
            }
        }
        KeyCode::Esc => {
            g.file_view = None;
        }
        _ => {
            g.rail_focus = false;
            return false;
        }
    }
    true
}

fn handle_explorer_key(key: KeyEvent, g: &mut TuiSessionState) -> bool {
    let plain = key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT;
    if !plain {
        return false;
    }
    if key.code == KeyCode::Char('t') {
        g.explorer.touched_only = !g.explorer.touched_only;
        return true;
    }
    if g.explorer.touched_only {
        return false;
    }
    let files = std::mem::take(&mut g.file_map);
    let handled = match key.code {
        KeyCode::Down | KeyCode::Char('j') => {
            g.explorer.move_cursor(&files, 1);
            true
        }
        KeyCode::Up | KeyCode::Char('k') => {
            g.explorer.move_cursor(&files, -1);
            true
        }
        KeyCode::PageDown => {
            g.explorer.move_cursor(&files, 15);
            true
        }
        KeyCode::PageUp => {
            g.explorer.move_cursor(&files, -15);
            true
        }
        // ←/→ stay free for switching tabs; h/l and Enter/Space open and close.
        KeyCode::Char('h') => {
            g.explorer.close_or_up(&files);
            true
        }
        KeyCode::Char('l') | KeyCode::Char(' ') | KeyCode::Enter => {
            let cursor = g.explorer.cursor;
            if let Some(path) = g.explorer.activate(&files, cursor)
                && key.code == KeyCode::Enter
            {
                // A file: mention it in the message being written.
                let mut text = g.input_buffer.clone();
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
                text.push_str(&format!("@{path} "));
                g.set_input_text(text);
                g.rail_focus = false;
            }
            true
        }
        KeyCode::Char('r') => {
            g.explorer.rescan();
            true
        }
        KeyCode::Esc => {
            g.rail_focus = false;
            true
        }
        _ => false,
    };
    g.file_map = files;
    handled
}

/// Window for the second `r` that confirms a risky switch.
const SWITCH_CONFIRM_WINDOW: std::time::Duration = std::time::Duration::from_secs(3);

/// Why switching to sub-agent `id` needs a second `r` — the main agent is
/// mid-turn or sub-agents are running — or `None` when it can go now (or
/// this is the confirming press).
fn switch_warning(g: &crate::tui::state::TuiSessionState, id: &str) -> Option<String> {
    let confirmed = g
        .switch_confirm
        .as_ref()
        .is_some_and(|(pending, at)| pending == id && at.elapsed() <= SWITCH_CONFIRM_WINDOW);
    if confirmed {
        return None;
    }
    let busy = g.busy || g.current_busy_state.is_active();
    let running = g.subagents.iter().filter(|r| r.running).count();
    if !busy && running == 0 {
        return None;
    }
    let mut why = Vec::new();
    if busy {
        why.push("main agent busy (switches after this turn)".to_string());
    }
    if running > 0 {
        why.push(format!(
            "{running} sub-agent{} running (they keep going; results come back on /back)",
            if running == 1 { "" } else { "s" }
        ));
    }
    Some(format!("{} — r again to switch", why.join(" · ")))
}

#[cfg(test)]
mod altgr_tests {
    use super::*;

    fn k(c: char, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), m)
    }

    #[test]
    fn windows_altgr_chars_are_typed() {
        let ca = KeyModifiers::CONTROL | KeyModifiers::ALT;
        for c in ['@', '\\', '{', '}', '[', ']', '|', '~', '€', 'ł'] {
            let out = altgr_as_text(k(c, ca), true);
            assert_eq!(out.modifiers, KeyModifiers::NONE, "{c}");
            assert_eq!(out.code, KeyCode::Char(c));
            // Not a dashboard toggle.
            assert!(!is_view_toggle(&out) || c != '\\');
        }
        // Shift stays (AltGr+Shift layers).
        let out = altgr_as_text(k('}', ca | KeyModifiers::SHIFT), true);
        assert_eq!(out.modifiers, KeyModifiers::SHIFT);
    }

    #[test]
    fn shortcuts_and_other_platforms_are_untouched() {
        let ca = KeyModifiers::CONTROL | KeyModifiers::ALT;
        assert_eq!(altgr_as_text(k('a', ca), true).modifiers, ca);
        assert_eq!(altgr_as_text(k('4', ca), true).modifiers, ca);
        assert_eq!(altgr_as_text(k('@', ca), false).modifiers, ca);
        let ctrl = KeyModifiers::CONTROL;
        assert_eq!(altgr_as_text(k('\\', ctrl), true).modifiers, ctrl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::state::RailTab;

    fn state() -> TuiSessionState {
        let dir = std::env::temp_dir();
        TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "Default".into(),
            dir,
            false,
        )
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn ctrl_d_focuses_the_tab_showing() {
        let mut g = state();
        g.rail_tab = RailTab::Agents;
        g.toggle_changes_focus();
        assert!(g.rail_focus);
        assert_eq!(g.rail_tab, RailTab::Agents);
        g.toggle_changes_focus();
        assert!(!g.rail_focus);
    }

    #[test]
    fn arrows_switch_tabs_from_the_files_tab() {
        let mut g = state();
        g.rail_tab = RailTab::Files;
        g.rail_focus = true;
        // The explorer leaves ←/→ alone…
        assert!(!handle_explorer_key(press(KeyCode::Right), &mut g));
        // …so they move between tabs.
        assert!(handle_changes_key(press(KeyCode::Right), &mut g));
        assert_eq!(g.rail_tab, RailTab::Office);
        assert!(handle_changes_key(press(KeyCode::Left), &mut g));
        assert_eq!(g.rail_tab, RailTab::Files);
        assert!(g.rail_focus);
    }

    #[test]
    fn diff_keys_only_act_on_the_changes_tab() {
        let mut g = state();
        g.rail_tab = RailTab::Agents;
        g.rail_focus = true;
        assert!(!handle_changes_key(press(KeyCode::Enter), &mut g));
        assert!(!g.diff_overlay_open);
    }
}
