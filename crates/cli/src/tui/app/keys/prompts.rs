//! Keys for the prompts that take the composer's place or the screen:
//! sign-in code, command palette, video timeline, rewind, plan → build.

use super::*;

pub(super) fn anthropic_oauth(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => {
            g.close_anthropic_oauth_modal();
            if g.onboarding_mode {
                g.open_connect_modal();
            }
        }
        (KeyCode::Enter, _) => {
            let code = g.anthropic_oauth_code_input.trim().to_string();
            let verifier = g.anthropic_oauth_code_verifier.clone();
            if code.is_empty() {
                g.push_error("[login] paste authorization code, then press Enter".into());
            } else {
                g.close_anthropic_oauth_modal();
                let _ = cmd_tx.send(TuiCmd::CompleteAnthropicOAuth {
                    code_verifier: verifier,
                    authorization_code: code,
                });
            }
        }
        (KeyCode::Backspace, _) => {
            g.anthropic_oauth_code_input.pop();
        }
        (KeyCode::Insert, mods) if mods.contains(KeyModifiers::SHIFT) => {
            match paste_text_from_clipboard() {
                Ok(pasted) => {
                    let normalized = pasted.replace('\r', "");
                    let value = normalized.trim_end_matches('\n');
                    g.anthropic_oauth_code_input.push_str(value);
                }
                Err(e) => g.push_error(format!("[login] clipboard paste failed: {e}")),
            }
        }
        (KeyCode::Char(c), mods)
            if c.eq_ignore_ascii_case(&'v')
                && mods.contains(KeyModifiers::CONTROL)
                && !mods.contains(KeyModifiers::ALT) =>
        {
            match paste_text_from_clipboard() {
                Ok(pasted) => {
                    let normalized = pasted.replace('\r', "");
                    let value = normalized.trim_end_matches('\n');
                    g.anthropic_oauth_code_input.push_str(value);
                }
                Err(e) => g.push_error(format!("[login] clipboard paste failed: {e}")),
            }
        }
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            g.anthropic_oauth_code_input.push(c);
        }
        _ => {}
    }
    KeyFlow::Continue
}

pub(super) fn command_palette(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) | (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
            Some(CommandPaletteKey::Cancel)
        }
        (KeyCode::Up, _) => Some(CommandPaletteKey::Up),
        (KeyCode::Down, _) => Some(CommandPaletteKey::Down),
        (KeyCode::Enter, _) => Some(CommandPaletteKey::Accept),
        (KeyCode::Backspace, _) => Some(CommandPaletteKey::Backspace),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(CommandPaletteKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped {
        g.apply_command_palette_key(k);
    }
    if let Some(cmd) = g.palette_run.take() {
        let _ = cmd_tx.send(TuiCmd::Submit(cmd));
    }
    KeyFlow::Continue
}

/// `/video timeline edit`.
pub(super) fn video_timeline(key: KeyEvent, g: &mut TuiSessionState) -> KeyFlow {
    let Some(ed) = g.video_timeline.as_mut() else {
        return KeyFlow::Continue;
    };
    use crate::tui::video_timeline::{TimelineKey, TimelineOutcome};
    let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
        1.0
    } else {
        0.1
    };
    let mapped = match key.code {
        KeyCode::Up | KeyCode::Char('k') => Some(TimelineKey::Up),
        KeyCode::Down | KeyCode::Char('j') => Some(TimelineKey::Down),
        KeyCode::Left | KeyCode::Char('h') => Some(TimelineKey::Move(-step)),
        KeyCode::Right | KeyCode::Char('l') => Some(TimelineKey::Move(step)),
        KeyCode::Char('H') => Some(TimelineKey::Move(-1.0)),
        KeyCode::Char('L') => Some(TimelineKey::Move(1.0)),
        KeyCode::Enter => Some(TimelineKey::Save),
        KeyCode::Esc | KeyCode::Char('q') => Some(TimelineKey::Cancel),
        _ => None,
    };
    if let Some(k) = mapped {
        match ed.key(k) {
            TimelineOutcome::Stay => {}
            TimelineOutcome::Cancel => {
                g.video_timeline = None;
                g.push_block(DisplayBlock::System("[video] timeline unchanged".into()));
            }
            TimelineOutcome::Save(moves) => {
                let (id, dir) = (ed.id.clone(), ed.dir.clone());
                g.video_timeline = None;
                let msg = if moves.is_empty() {
                    "[video] timeline unchanged".to_string()
                } else {
                    match dcode_ai_core::video::render::set_times(&dir, &moves) {
                        Ok(done) => format!(
                            "[video] {id}: {} — /video render {id} to see it",
                            done.join(", ")
                        ),
                        Err(e) => format!("[video] couldn't save: {e}"),
                    }
                };
                g.push_block(DisplayBlock::System(msg));
            }
        }
        g.touch_transcript();
    }
    KeyFlow::Continue
}

/// Backtrack picker keyboard handling (Esc while idle).
pub(super) fn backtrack(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(BacktrackKey::Cancel),
        (KeyCode::Up, _) => Some(BacktrackKey::Up),
        (KeyCode::Down, _) => Some(BacktrackKey::Down),
        (KeyCode::Enter, _) => Some(BacktrackKey::Accept),
        _ => None,
    };
    if let Some(k) = mapped {
        g.apply_backtrack_key(k);
        // The scope step opened: ask which files would come back.
        if let Some(p) = &g.rewind_pending
            && p.preview.is_none()
        {
            let _ = cmd_tx.send(TuiCmd::RewindPreview {
                user_index_from_end: p.user_index_from_end,
                text: p.text.clone(),
            });
        }
    }
    KeyFlow::Continue
}

/// Plan → build prompt: 1 auto-accept edits · 2 approve edits · 3 keep planning.
pub(super) fn plan_exit(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let Some(index) = g.plan_exit_index else {
        return KeyFlow::Continue;
    };
    let pick = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(2),
        (KeyCode::Up, _) => {
            g.plan_exit_index = Some(index.saturating_sub(1));
            None
        }
        (KeyCode::Down, _) => {
            g.plan_exit_index = Some((index + 1).min(2));
            None
        }
        (KeyCode::Enter, _) => Some(index),
        (KeyCode::Char(c @ '1'..='3'), _) => Some((c as usize) - ('1' as usize)),
        _ => None,
    };
    if let Some(pick) = pick {
        g.plan_exit_index = None;
        if pick < 2 {
            let _ = cmd_tx.send(TuiCmd::ExitPlan {
                accept_edits: pick == 0,
            });
        }
    }
    KeyFlow::Continue
}

/// Rewind scope step: 1 code+conversation · 2 conversation · 3 code.
pub(super) fn rewind(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(BacktrackKey::Cancel),
        (KeyCode::Up, _) => Some(BacktrackKey::Up),
        (KeyCode::Down, _) => Some(BacktrackKey::Down),
        (KeyCode::Enter, _) => Some(BacktrackKey::Accept),
        (KeyCode::Char(c @ '1'..='3'), _) => {
            if let Some(p) = g.rewind_pending.as_mut() {
                p.index = (c as usize) - ('1' as usize);
            }
            Some(BacktrackKey::Accept)
        }
        _ => None,
    };
    if let Some(k) = mapped
        && let Some(rewind) = g.apply_rewind_scope_key(k)
    {
        let _ = cmd_tx.send(TuiCmd::Backtrack {
            user_index_from_end: rewind.user_index_from_end,
            text: rewind.text,
            scope: rewind.scope,
        });
    }
    KeyFlow::Continue
}
