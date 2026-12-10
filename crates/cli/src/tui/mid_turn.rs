//! Slash commands that run at once while a turn is going. They touch only
//! the terminal UI (or the browser choice), never the session runtime the
//! turn is using, so they don't wait in the "after this turn" queue.

use std::sync::{Arc, Mutex};

use crate::tui::state::{DisplayBlock, ToastKind, TuiSessionState};

/// Whether `line` is a command that runs while a turn is going.
pub fn runs_mid_turn(line: &str) -> bool {
    let t = line.trim();
    let mut words = t.split_whitespace();
    let Some(cmd) = words.next() else {
        return false;
    };
    let rest: Vec<&str> = words.collect();
    match cmd {
        "/term" | "/terminal" => rest.is_empty(),
        "/split" => rest.len() == 1 && crate::tui::split::SplitAction::parse(rest[0]).is_some(),
        "/btw" => !rest.is_empty(),
        "/agents" => rest == ["running"],
        "/browser" => matches!(rest.as_slice(), [] | ["status"] | ["use", _]),
        _ => false,
    }
}

/// Run a command [`runs_mid_turn`] accepted. Returns `false` when it isn't
/// one (the caller queues it as before).
pub async fn run(line: &str, st: &Arc<Mutex<TuiSessionState>>) -> bool {
    if !runs_mid_turn(line) {
        return false;
    }
    let t = line.trim();
    let (cmd, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    let rest = rest.trim();
    match cmd {
        "/term" | "/terminal" => {
            if let Ok(mut g) = st.lock() {
                let msg = g.split_action(crate::tui::split::SplitAction::Term);
                g.show_toast(msg, ToastKind::Info);
            }
        }
        "/split" => {
            if let Some(a) = crate::tui::split::SplitAction::parse(rest)
                && let Ok(mut g) = st.lock()
            {
                let msg = g.split_action(a);
                g.show_toast(msg, ToastKind::Info);
            }
        }
        "/btw" => {
            if let Ok(mut g) = st.lock() {
                g.ask_btw(rest);
            }
        }
        "/agents" => {
            if let Ok(mut g) = st.lock() {
                if g.subagents.is_empty() {
                    g.push_block(DisplayBlock::System(
                        "No sub-agents in this session yet.".into(),
                    ));
                    g.touch_transcript();
                } else {
                    g.open_subagent_modal();
                }
            }
        }
        "/browser" => {
            // The browser may be busy with the agent's step (its page lock
            // is held), so this runs on its own and reports when done.
            let st = Arc::clone(st);
            let rest = rest.to_string();
            tokio::spawn(async move {
                use dcode_ai_core::browser;
                let msg = match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
                    ["use", name] => browser::use_backend(name).await,
                    _ => Ok(browser::status().await),
                };
                if let Ok(mut g) = st.lock() {
                    match msg {
                        Ok(m) => g.push_block(DisplayBlock::System(format!("[browser] {m}"))),
                        Err(e) => g.push_error(format!("[browser] {e}")),
                    }
                    g.touch_transcript();
                }
            });
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::runs_mid_turn;

    #[test]
    fn ui_only_commands_run_mid_turn() {
        assert!(runs_mid_turn("/term"));
        assert!(runs_mid_turn("  /split right "));
        assert!(runs_mid_turn("/btw what is this?"));
        assert!(runs_mid_turn("/agents running"));
        assert!(runs_mid_turn("/browser use chrome"));
        assert!(runs_mid_turn("/browser"));
    }

    #[test]
    fn runtime_commands_wait_for_the_turn() {
        assert!(!runs_mid_turn("/compact"));
        assert!(!runs_mid_turn("/agents"));
        assert!(!runs_mid_turn("/browser open"));
        assert!(!runs_mid_turn("/split nowhere"));
        assert!(!runs_mid_turn("/btw"));
        assert!(!runs_mid_turn("hello"));
    }
}
