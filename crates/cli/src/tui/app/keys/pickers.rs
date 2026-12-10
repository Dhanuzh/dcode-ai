//! Keys for the list pickers and info popups (model, connect, provider,
//! project, branch, permission, theme, agent, session, pins, info).

use super::*;

/// Info modal (read-only scrollable popup).
pub(super) fn info(key: KeyEvent, g: &mut TuiSessionState) -> KeyFlow {
    // A sub-agent's view: `m` decides what happens to its changes.
    if key.code == KeyCode::Char('m')
        && key.modifiers == KeyModifiers::NONE
        && crate::tui::subagent_nav::merge_prompt(g)
    {
        return KeyFlow::Continue;
    }
    // `t` folds tool calls, `]` / `[` jump between messages.
    if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT {
        let done = match key.code {
            KeyCode::Char('t') => crate::tui::subagent_nav::toggle_tools(g),
            KeyCode::Char(']') => crate::tui::subagent_nav::jump_message(g, true),
            KeyCode::Char('[') => crate::tui::subagent_nav::jump_message(g, false),
            _ => false,
        };
        if done {
            return KeyFlow::Continue;
        }
    }
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) | (KeyCode::Enter, _) | (KeyCode::Char('q'), KeyModifiers::NONE) => {
            Some(InfoModalKey::Close)
        }
        (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => Some(InfoModalKey::ScrollUp),
        (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
            Some(InfoModalKey::ScrollDown)
        }
        (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
            Some(InfoModalKey::ScrollLeft)
        }
        (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
            Some(InfoModalKey::ScrollRight)
        }
        (KeyCode::Home, _) => Some(InfoModalKey::Home),
        (KeyCode::End, _) => Some(InfoModalKey::End),
        _ => None,
    };
    if let Some(k) = mapped {
        g.apply_info_modal_key(k);
    }
    KeyFlow::Continue
}

/// Model picker popup.
pub(super) fn model_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(ModelPickerKey::Cancel),
        (KeyCode::Up, _) => Some(ModelPickerKey::Up),
        (KeyCode::Down, _) => Some(ModelPickerKey::Down),
        (KeyCode::Enter, _) => Some(ModelPickerKey::Accept),
        (KeyCode::Backspace, _) => Some(ModelPickerKey::Backspace),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(ModelPickerKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(action) = g.apply_model_picker_key(k)
    {
        match action {
            ModelPickerAction::SwitchProvider(p) => {
                let _ = cmd_tx.send(TuiCmd::ApplyModelProvider(p));
            }
            ModelPickerAction::ApplyModel(m) => {
                let _ = cmd_tx.send(TuiCmd::ApplyModel(m));
            }
        }
    }
    KeyFlow::Continue
}

/// Connect provider (OpenCode-style `/connect`).
pub(super) fn connect(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(ConnectModalKey::Cancel),
        (KeyCode::Up, _) => Some(ConnectModalKey::Up),
        (KeyCode::Down, _) => Some(ConnectModalKey::Down),
        (KeyCode::Enter, _) => Some(ConnectModalKey::Accept),
        (KeyCode::Backspace, _) => Some(ConnectModalKey::Backspace),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(ConnectModalKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(action) = g.apply_connect_modal_key(k)
    {
        match action {
            ConnectAction::OAuthLogin(slug) => {
                let store = AuthStore::load().unwrap_or_default();
                if oauth_logged_in_for_slug(&store, slug) {
                    if let Some(cmd) = oauth_switch_command_for_slug(slug) {
                        let _ = cmd_tx.send(TuiCmd::Submit(cmd.to_string()));
                    } else {
                        let _ = cmd_tx.send(TuiCmd::Submit(format!("/login {slug}")));
                    }
                } else {
                    let _ = cmd_tx.send(TuiCmd::Submit(format!("/login {slug}")));
                }
            }
        }
    }
    KeyFlow::Continue
}

/// Project picker keyboard handling.
pub(super) fn project_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    use crate::tui::state::ProjectPickerKey;
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(ProjectPickerKey::Cancel),
        (KeyCode::Up, _) => Some(ProjectPickerKey::Up),
        (KeyCode::Down, _) => Some(ProjectPickerKey::Down),
        (KeyCode::Enter, _) => Some(ProjectPickerKey::Accept),
        (KeyCode::Delete, _) | (KeyCode::Backspace, KeyModifiers::CONTROL) => {
            Some(ProjectPickerKey::Remove)
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(idx) = g.apply_project_picker_key(k)
    {
        let _ = cmd_tx.send(TuiCmd::SwitchProject(idx));
    }
    KeyFlow::Continue
}

/// Branch picker keyboard handling.
pub(super) fn branch_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(BranchPickerKey::Cancel),
        (KeyCode::Up, _) => Some(BranchPickerKey::Up),
        (KeyCode::Down, _) => Some(BranchPickerKey::Down),
        (KeyCode::Enter, _) => Some(BranchPickerKey::Accept),
        (KeyCode::Backspace, _) => Some(BranchPickerKey::Backspace),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(BranchPickerKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(cmd) = g.apply_branch_picker_key(k)
    {
        let _ = cmd_tx.send(cmd);
    }
    KeyFlow::Continue
}

/// Permission picker keyboard handling.
pub(super) fn permission_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    // Every mode `permission_mode_from_index` knows (Auto is the last).
    const PERM_COUNT: usize = crate::tui::render::prompt_box::PERMISSION_LABELS.len();
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => {
            g.close_permission_picker();
        }
        (KeyCode::Up, _) => {
            g.permission_picker_index = g.permission_picker_index.saturating_sub(1);
        }
        (KeyCode::Down, _) => {
            g.permission_picker_index = (g.permission_picker_index + 1).min(PERM_COUNT - 1);
        }
        (KeyCode::Enter, _) => {
            let idx = g.permission_picker_index;
            g.close_permission_picker();
            let _ = cmd_tx.send(TuiCmd::ApplyPermission(idx));
        }
        _ => {}
    }
    KeyFlow::Continue
}

/// Theme picker keyboard handling.
pub(super) fn theme_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let count = g.theme_picker_entries.len();
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => {
            // Undo the live preview.
            if let Some(original) = g.theme_picker_original.take() {
                theme::set_by_name(Some(&original));
            }
            g.close_theme_picker();
            g.touch_transcript();
        }
        (KeyCode::Char(c @ '1'..='9'), _) => {
            let idx = (c as usize) - ('1' as usize);
            if let Some(n) = g.theme_picker_entries.get(idx).cloned() {
                g.theme_picker_original = None;
                g.close_theme_picker();
                theme::set_by_name(Some(&n));
                g.touch_transcript();
                let _ = cmd_tx.send(TuiCmd::ApplyTheme(n));
            }
        }
        (KeyCode::Up, _) => {
            if count > 0 {
                g.theme_picker_index = g.theme_picker_index.saturating_sub(1);
                // Live preview: apply selected theme immediately.
                if let Some(name) = g.theme_picker_entries.get(g.theme_picker_index) {
                    theme::set_by_name(Some(name));
                }
                g.touch_transcript();
            }
        }
        (KeyCode::Down, _) => {
            if count > 0 {
                g.theme_picker_index = (g.theme_picker_index + 1).min(count - 1);
                if let Some(name) = g.theme_picker_entries.get(g.theme_picker_index) {
                    theme::set_by_name(Some(name));
                }
                g.touch_transcript();
            }
        }
        (KeyCode::Enter, _) => {
            let name = g.theme_picker_entries.get(g.theme_picker_index).cloned();
            g.theme_picker_original = None;
            g.close_theme_picker();
            if let Some(n) = name {
                let _ = cmd_tx.send(TuiCmd::ApplyTheme(n));
            }
        }
        _ => {}
    }
    KeyFlow::Continue
}

/// Agent profile picker keyboard handling.
pub(super) fn agent_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    const AGENT_COUNT: usize = 5;
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => {
            g.close_agent_picker();
        }
        (KeyCode::Up, _) => {
            g.agent_picker_index = g.agent_picker_index.saturating_sub(1);
        }
        (KeyCode::Down, _) => {
            g.agent_picker_index = (g.agent_picker_index + 1).min(AGENT_COUNT - 1);
        }
        (KeyCode::Enter, _) => {
            let idx = g.agent_picker_index;
            g.close_agent_picker();
            let _ = cmd_tx.send(TuiCmd::SwitchAgent(idx));
        }
        _ => {}
    }
    KeyFlow::Continue
}

/// Session picker keyboard handling.
pub(super) fn session_picker(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(SessionPickerKey::Cancel),
        (KeyCode::Up, _) => Some(SessionPickerKey::Up),
        (KeyCode::Down, _) => Some(SessionPickerKey::Down),
        (KeyCode::Enter, _) => Some(SessionPickerKey::Accept),
        (KeyCode::Backspace, _) => Some(SessionPickerKey::Backspace),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(SessionPickerKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(id) = g.apply_session_picker_key(k)
    {
        let _ = cmd_tx.send(TuiCmd::ResumeSession(id));
    }
    KeyFlow::Continue
}

/// The pins list (`Ctrl+X K`).
pub(super) fn pins(key: KeyEvent, g: &mut TuiSessionState) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(PinsModalKey::Close),
        (KeyCode::Up, _) => Some(PinsModalKey::Up),
        (KeyCode::Down, _) => Some(PinsModalKey::Down),
        (KeyCode::Backspace, _) => Some(PinsModalKey::Delete),
        (KeyCode::Enter, _) => Some(PinsModalKey::Accept),
        (KeyCode::F(6), _) => Some(PinsModalKey::Copy),
        _ => None,
    };
    if let Some(k) = mapped
        && g.apply_pins_modal_key(k)
    {
        // Copy requested: clipboard write + status line stay in the loop.
        let msg = if let Some(note) = g.pinned_notes.get(g.pins_modal_index) {
            match copy_to_clipboard(&note.body) {
                Ok(_) => "Copied pinned note".to_string(),
                Err(e) => format!("Clipboard copy failed: {e}"),
            }
        } else {
            "No pinned note selected".to_string()
        };
        g.push_block(DisplayBlock::System(msg));
        g.touch_transcript();
        g.transcript_follow_tail = true;
        g.notification_count = 0;
    }
    KeyFlow::Continue
}
