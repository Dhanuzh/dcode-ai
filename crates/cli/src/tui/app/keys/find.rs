//! Keys for the search boxes: `Ctrl+F` find in conversation, `Ctrl+R`
//! prompt history.

use super::*;

pub(super) fn find(
    key: KeyEvent,
    g: &mut TuiSessionState,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> KeyFlow {
    match (key.code, key.modifiers) {
        // The same query in past sessions: the `/resume` picker, searched.
        (KeyCode::Char('s'), KeyModifiers::CONTROL) => {
            let q = g.transcript_search_query.trim().to_string();
            if !q.is_empty() {
                g.close_transcript_search();
                g.session_picker_preset = Some(q);
                let _ = cmd_tx.send(TuiCmd::OpenSessions);
            }
        }
        (KeyCode::Esc, _) | (KeyCode::Char('f'), KeyModifiers::CONTROL) => {
            g.close_transcript_search();
        }
        (KeyCode::Backspace, _) => {
            g.transcript_search_query.pop();
            g.transcript_search_index = 0;
        }
        (KeyCode::Up, _) | (KeyCode::BackTab, _) | (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
            let matches = g.transcript_matches();
            if !matches.is_empty() {
                if g.transcript_search_index == 0 {
                    g.transcript_search_index = matches.len().saturating_sub(1);
                } else {
                    g.transcript_search_index = g.transcript_search_index.saturating_sub(1);
                }
            }
        }
        (KeyCode::Down, _) | (KeyCode::Tab, _) | (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
            let matches = g.transcript_matches();
            if !matches.is_empty() {
                g.transcript_search_index = (g.transcript_search_index + 1) % matches.len();
            }
        }
        // Go to the selected match in the full transcript.
        (KeyCode::Enter, _) => g.jump_to_transcript_match(),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            g.transcript_search_query.push(c);
            g.transcript_search_index = 0;
        }
        _ => {}
    }
    KeyFlow::Continue
}

pub(super) fn history_search(
    key: KeyEvent,
    g: &mut TuiSessionState,
    composer_history: &[String],
) -> KeyFlow {
    let mapped = match (key.code, key.modifiers) {
        (KeyCode::Esc, _) | (KeyCode::Char('r'), KeyModifiers::CONTROL) => {
            Some(HistorySearchKey::Cancel)
        }
        (KeyCode::Backspace, _) => Some(HistorySearchKey::Backspace),
        (KeyCode::Up, _) => Some(HistorySearchKey::Up),
        (KeyCode::Down, _) => Some(HistorySearchKey::Down),
        (KeyCode::Enter, _) => Some(HistorySearchKey::Accept),
        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
            Some(HistorySearchKey::Char(c))
        }
        _ => None,
    };
    if let Some(k) = mapped {
        g.apply_history_search_key(k, composer_history);
    }
    KeyFlow::Continue
}
