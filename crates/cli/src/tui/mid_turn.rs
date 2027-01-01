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
        "/btw" => !rest.is_empty() && crate::tui::btw::is_question(&rest.join(" ")),
        "/agents" => rest == ["running"],
        "/workflows" => rest.is_empty(),
        "/browser" => matches!(rest.as_slice(), [] | ["status"] | ["use", _]),
        "/queue" => match rest.as_slice() {
            [] | ["clear"] => true,
            ["drop", n] => n.parse::<usize>().is_ok_and(|n| n > 0),
            _ => false,
        },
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
        "/workflows" => {
            if let Ok(mut g) = st.lock() {
                g.workflows_open = true;
            }
        }
        "/queue" => {
            if let Ok(mut g) = st.lock() {
                let msg = queue_command(&mut g, rest);
                g.push_block(DisplayBlock::System(msg));
                g.touch_transcript();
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

/// `/queue`: list the messages typed during the turn (ones the agent reads
/// at its next step first, then the ones waiting for the turn to end),
/// `/queue drop <n>` removes one, `/queue clear` all.
fn queue_command(g: &mut TuiSessionState, rest: &str) -> String {
    let steering = g.steering_pending();
    let queued: Vec<String> = g.followup_queue.iter().cloned().collect();
    let words: Vec<&str> = rest.split_whitespace().collect();
    match words.as_slice() {
        ["clear"] => {
            let n = steering.len() + queued.len();
            g.take_unsent();
            format!("[queue] removed {n} message(s)")
        }
        ["drop", n] => {
            let Some(i) = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
                return "[queue] usage: /queue drop <number from /queue>".into();
            };
            let removed = if i < steering.len() {
                g.steer_inbox
                    .as_ref()
                    .and_then(|inbox| inbox.lock().ok())
                    .and_then(|mut inbox| {
                        // Other sessions' messages in it aren't in the list.
                        let at = inbox
                            .iter()
                            .enumerate()
                            .filter(|(_, l)| !dcode_ai_common::peer_message::is_peer_message(l))
                            .nth(i)?
                            .0;
                        Some(inbox.remove(at))
                    })
            } else {
                g.followup_queue.remove(i - steering.len())
            };
            match removed {
                Some(m) => format!("[queue] removed: {}", first_line(&m)),
                None => format!("[queue] no message {}", i + 1),
            }
        }
        _ => {
            if steering.is_empty() && queued.is_empty() {
                return "[queue] empty".into();
            }
            let mut lines = vec!["[queue]".to_string()];
            let rows = steering
                .iter()
                .map(|m| (m, "next step"))
                .chain(queued.iter().map(|m| (m, "after this turn")));
            for (i, (m, when)) in rows.enumerate() {
                lines.push(format!("  {}. {} · {when}", i + 1, first_line(m)));
            }
            lines.push("  /queue drop <n> removes one · /queue clear removes all · ↑ edits".into());
            lines.join("\n")
        }
    }
}

fn first_line(m: &str) -> String {
    let l = m
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if l.chars().count() > 80 {
        l.chars().take(79).chain(['…']).collect()
    } else {
        l.to_string()
    }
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
        assert!(runs_mid_turn("/workflows"));
        assert!(!runs_mid_turn("/workflows run port"));
        assert!(runs_mid_turn("/queue"));
        assert!(runs_mid_turn("/queue drop 2"));
        assert!(runs_mid_turn("/queue clear"));
    }

    #[test]
    fn queue_drop_and_clear() {
        let mut g = crate::tui::state::TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            std::path::PathBuf::from("/tmp"),
            false,
        );
        g.followup_queue.push_back("first".into());
        g.followup_queue.push_back("second".into());
        let list = super::queue_command(&mut g, "");
        assert!(list.contains("1. first · after this turn"), "{list}");
        let r = super::queue_command(&mut g, "drop 1");
        assert!(r.contains("removed: first"), "{r}");
        assert_eq!(g.followup_queue.len(), 1);
        super::queue_command(&mut g, "clear");
        assert!(g.followup_queue.is_empty());
    }

    #[test]
    fn runtime_commands_wait_for_the_turn() {
        assert!(!runs_mid_turn("/compact"));
        assert!(!runs_mid_turn("/agents"));
        assert!(!runs_mid_turn("/browser open"));
        assert!(!runs_mid_turn("/split nowhere"));
        assert!(!runs_mid_turn("/btw"));
        assert!(!runs_mid_turn("/btw chat"));
        assert!(!runs_mid_turn("/btw --task tidy the docs"));
        assert!(runs_mid_turn("/btw chat rooms: who keeps them?"));
        assert!(!runs_mid_turn("/queue drop x"));
        assert!(!runs_mid_turn("hello"));
    }
}
