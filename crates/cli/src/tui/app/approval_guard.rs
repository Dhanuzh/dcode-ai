//! Keeps a message typed while the agent works from answering a permission
//! prompt that opens in the middle of it.
//!
//! The prompt's answers are single keys (`1`/`y`, `2`/`a`, `3`/`n`, `h`), and
//! `/dive` invites people to type while it works: "add coffee" must not mean
//! "always allow". So a single key answers only once no other key followed it
//! for [`ALONE`]; anything else is text, kept in the composer. Enter right
//! after typing doesn't answer either.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::tui::state::{Modal, TuiSessionState};

/// How long an answer key must stand alone.
const ALONE: Duration = Duration::from_millis(350);
/// Typing this recent is still going on.
const TYPING: Duration = Duration::from_millis(700);

#[derive(Debug, Default)]
pub struct ApprovalGuard {
    /// An answer key waiting to see whether more keys follow, and the
    /// request it was pressed for.
    pending: Option<(char, Instant, String)>,
    /// When text was last typed into the composer.
    typed_at: Option<Instant>,
    /// The next key is a confirmed answer.
    replay: bool,
    /// What's typed continues the message the prompt interrupted.
    pub(crate) continues: bool,
}

impl ApprovalGuard {
    pub fn typed(&mut self) {
        self.typed_at = Some(Instant::now());
    }

    fn typing(&self) -> bool {
        self.typed_at.is_some_and(|t| t.elapsed() < TYPING)
    }

    /// A new prompt opened.
    pub fn reset(&mut self) {
        self.pending = None;
        self.replay = false;
        self.continues = false;
    }
}

fn is_answer(c: char) -> bool {
    matches!(c.to_ascii_lowercase(), 'y' | 'a' | 'n' | 'h' | '1'..='3')
}

fn on(g: &TuiSessionState) -> bool {
    g.active_modal() == Some(Modal::Approval) && !g.approval_hunk_mode
}

/// A key while a permission prompt may be open. `None`: taken as text, or
/// held until [`due`]; otherwise the key to handle.
pub(super) fn filter(g: &mut TuiSessionState, key: KeyEvent) -> Option<KeyEvent> {
    if !on(g) {
        return Some(key);
    }
    if std::mem::take(&mut g.approval_guard.replay) {
        return Some(key);
    }
    let plain = matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT);
    let id = g
        .active_approval
        .as_ref()
        .map(|r| r.call_id.clone())
        .unwrap_or_default();
    let pending = g.approval_guard.pending.take().filter(|p| p.2 == id);
    match key.code {
        KeyCode::Char(c) if plain => {
            let empty = g.input_buffer.is_empty();
            // Mid-message: something unsent was in the composer. A message
            // already sent is over, however recent.
            let unsent = g
                .draft_before_prompt
                .as_ref()
                .is_some_and(|d| !d.is_empty());
            let continuing = empty && unsent && g.approval_guard.typing();
            if empty && !continuing && is_answer(c) {
                match pending {
                    // Held down: still one answer.
                    Some(p) if p.0 == c => {
                        g.approval_guard.pending = Some(p);
                        return None;
                    }
                    None => {
                        g.approval_guard.pending = Some((c, Instant::now(), id));
                        return None;
                    }
                    Some(_) => {}
                }
            }
            if continuing {
                g.approval_guard.continues = true;
            }
            if let Some((p, ..)) = pending {
                g.insert_input_char(p);
            }
            g.insert_input_char(c);
            g.approval_guard.typed();
            g.touch_transcript();
            None
        }
        KeyCode::Enter if plain => {
            if let Some((c, ..)) = pending {
                return Some(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            // Meant for the message the prompt interrupted, which comes back
            // once the prompt is answered.
            if g.input_buffer.is_empty() && g.approval_guard.typing() {
                g.show_toast(
                    "Answer the question first (your message is kept)",
                    crate::tui::state::ToastKind::Info,
                );
                return None;
            }
            Some(key)
        }
        KeyCode::Esc => {
            // "No" — but the typed text is kept.
            g.keep_typed_as_draft();
            Some(key)
        }
        _ => Some(key),
    }
}

/// The answer key that has now stood alone long enough, to be handled as a
/// key press.
pub(super) fn due(g: &mut TuiSessionState) -> Option<KeyEvent> {
    let (_, at, _) = g.approval_guard.pending.as_ref()?;
    if at.elapsed() < ALONE {
        return None;
    }
    let (c, _, id) = g.approval_guard.pending.take()?;
    if !on(g) || g.active_approval.as_ref().is_none_or(|r| r.call_id != id) {
        return None;
    }
    g.approval_guard.replay = true;
    Some(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

/// Passes on an answer given with the Dive panel's buttons. It counts only
/// for the prompt it was given to, and only while that one is open. What's
/// typed in the terminal is kept.
pub(super) fn from_panel(
    g: &mut TuiSessionState,
    tx: Option<&tokio::sync::mpsc::UnboundedSender<super::ApprovalAnswer>>,
) {
    use super::ApprovalAnswer;
    use crate::dive_panel::Choice;
    let Some((call_id, choice)) = g.panel_answer.take() else {
        return;
    };
    let Some(req) = g.active_approval.take_if(|r| r.call_id == call_id) else {
        return;
    };
    g.keep_typed_as_draft();
    g.approval_option_index = 0;
    g.approval_hunk_mode = false;
    g.approval_hunk_selection.clear();
    let answer = match choice {
        Choice::Always => {
            let pattern = req.allow_pattern();
            g.push_block(crate::tui::state::DisplayBlock::System(format!(
                "Always allowing: {pattern}"
            )));
            ApprovalAnswer::AllowPattern { call_id, pattern }
        }
        _ => ApprovalAnswer::Verdict {
            call_id,
            approved: choice == Choice::Yes,
        },
    };
    g.touch_transcript();
    if let Some(tx) = tx {
        let _ = tx.send(answer);
    }
}

#[cfg(test)]
impl ApprovalGuard {
    /// Tests: as if the last key was a while ago.
    pub fn age(&mut self) {
        let old = Instant::now() - TYPING * 2;
        self.typed_at = self.typed_at.map(|_| old);
        if let Some(p) = self.pending.as_mut() {
            p.1 = old;
        }
    }
}
