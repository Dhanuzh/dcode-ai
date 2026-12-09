//! Moving between the main agent and its sub-agents: the read-only view of a
//! sub-agent's conversation (Enter in the agents panel), the report `i`
//! puts in the composer, and the background agents of a session switched
//! away from (`r`), whose results still reach it once it is current again.

use crate::tui::render_helpers::truncate_chars;
use crate::tui::state::{DisplayBlock, ParkedAgents, SubagentRow, TuiSessionState};
use dcode_ai_common::message::{Message, Role};

/// Longest text shown per message in the view (the rest is cut).
const VIEW_TEXT_CHARS: usize = 4_000;
/// Longest tool-call argument preview.
const VIEW_ARGS_CHARS: usize = 120;

/// The view's lines: header, conversation, then the live activity log.
pub fn view_lines(row: Option<&SubagentRow>, id: &str, messages: &[Message]) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(r) = row {
        out.push(format!("Task: {}", r.task.lines().next().unwrap_or("")));
        let status = if r.running {
            "running".to_string()
        } else if r.failed() {
            format!("failed · {}", r.detail)
        } else if r.phase == "done" {
            format!("done · {}", r.detail)
        } else {
            "idle".to_string()
        };
        out.push(format!("Status: {status}"));
        if let Some(b) = &r.branch {
            out.push(format!("Branch: {b}"));
        }
        if let Some(w) = &r.workspace {
            out.push(format!("Workspace: {}", w.display()));
        }
    }
    out.push(format!("Session: {id}"));
    out.push("enter/esc close · r in the list switches to it · /back returns".into());
    out.push(String::new());

    let mut any = false;
    for m in messages {
        match m.role {
            Role::System => {}
            Role::User => {
                let t = m.content.user_event_preview();
                if t.is_empty() {
                    continue;
                }
                any = true;
                push_text(&mut out, "> ", &t);
            }
            Role::Assistant => {
                let t = m.content.event_preview();
                if !t.trim().is_empty() {
                    any = true;
                    push_text(&mut out, "⏺ ", t.trim());
                }
                for c in m.tool_calls.iter().flatten() {
                    any = true;
                    let args = c.arguments.to_string().replace('\n', " ");
                    out.push(format!(
                        "  ⎿ {}({})",
                        c.name,
                        truncate_chars(&args, VIEW_ARGS_CHARS)
                    ));
                }
            }
            Role::Tool => {}
        }
    }
    if !any {
        out.push("(nothing saved yet — it may still be starting)".into());
    }

    if let Some(r) = row.filter(|r| !r.log.is_empty()) {
        out.push(String::new());
        out.push("Recent activity:".into());
        out.extend(r.log.iter().map(|l| format!("  {l}")));
    }
    out
}

fn push_text(out: &mut Vec<String>, lead: &str, text: &str) {
    let text = truncate_chars(text, VIEW_TEXT_CHARS);
    for (i, line) in text.lines().enumerate() {
        let pad = if i == 0 { lead } else { "  " };
        out.push(format!("{pad}{line}"));
    }
    out.push(String::new());
}

/// A sub-agent's final report: what its registry record holds once it
/// settled, else its last assistant text on disk.
pub fn report(registry_output: Option<&str>, messages: &[Message]) -> Option<String> {
    if let Some(o) = registry_output.map(str::trim).filter(|o| !o.is_empty()) {
        return Some(o.to_string());
    }
    messages
        .iter()
        .rev()
        .filter(|m| m.role == Role::Assistant)
        .map(|m| m.content.event_preview())
        .find(|t| !t.trim().is_empty())
        .map(|t| t.trim().to_string())
}

/// What `i` puts in the composer.
pub fn report_for_composer(id: &str, report: &str) -> String {
    format!("Sub-agent {id} reported:\n{report}\n\n")
}

/// Settled output in a registry, if the agent finished.
pub fn registry_output(
    registry: &dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
    id: &str,
) -> Option<String> {
    let map = registry.lock().ok()?;
    let r = map.get(id)?;
    (r.status != "running").then(|| r.output.clone())
}

/// Keep the session `owner`'s background agents reachable after a switch.
pub fn park(g: &mut TuiSessionState, owner: &str) {
    let Some(registry) = g.agents_registry.clone() else {
        return;
    };
    let any_running = registry
        .lock()
        .map(|m| m.values().any(|r| r.status == "running"))
        .unwrap_or(false);
    if !any_running {
        return;
    }
    // Already settled ones were reported in that session.
    let done: std::collections::HashSet<String> = registry
        .lock()
        .map(|m| {
            m.iter()
                .filter(|(_, r)| r.status != "running")
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    g.parked_agents.retain(|p| p.owner != owner);
    g.parked_agents.push(ParkedAgents {
        owner: owner.to_string(),
        registry,
        settled: done.clone(),
        notified: done,
    });
}

/// Report parked agents that settled: their panel row is marked done, and
/// when their session (`current`) is the one on screen, the agent is told
/// (a task notification, like an agent that finished in place). Returns how
/// many notifications were queued.
pub fn tick_parked(g: &mut TuiSessionState, current: &str) -> usize {
    if g.parked_agents.is_empty() {
        return 0;
    }
    let mut queued = 0;
    let mut parked = std::mem::take(&mut g.parked_agents);
    for p in &mut parked {
        let settled: Vec<(String, String, String, String)> = match p.registry.lock() {
            Ok(m) => m
                .iter()
                .filter(|(_, r)| r.status != "running")
                .map(|(id, r)| {
                    (
                        id.clone(),
                        r.task.clone(),
                        r.status.clone(),
                        r.output.clone(),
                    )
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        for (id, task, status, output) in settled {
            if p.settled.insert(id.clone())
                && let Some(row) = g.subagents.iter_mut().find(|r| r.id == id)
            {
                row.running = false;
                row.phase = "done".into();
                row.detail = status.clone();
                row.finished.get_or_insert_with(std::time::Instant::now);
            }
            if p.owner == current && p.notified.insert(id.clone()) {
                g.push_block(DisplayBlock::System(format!(
                    "● Agent \"{}\" {status} while you were away ({id})",
                    truncate_chars(&task, 60)
                )));
                g.pending_job_notifications
                    .push(crate::tui::state::agent_notification(
                        &id, &task, &status, &output,
                    ));
                queued += 1;
            }
        }
    }
    // Done with a registry once all its agents settled and its owner heard.
    parked.retain(|p| {
        p.registry
            .lock()
            .map(|m| m.keys().any(|k| !p.notified.contains(k)))
            .unwrap_or(false)
    });
    g.parked_agents = parked;
    if queued > 0 {
        g.touch_transcript();
    }
    queued
}

/// Stop agent `id` in a parked registry. `None`: not parked here.
pub fn stop_parked(g: &TuiSessionState, id: &str) -> Option<String> {
    g.parked_agents.iter().find_map(|p| {
        let found = p.registry.lock().ok()?.contains_key(id);
        found.then(|| {
            dcode_ai_core::tools::spawn_subagent::stop_agent(
                &p.registry,
                id,
                "Stopped by the user.",
            )
            .1
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcode_ai_core::tools::spawn_subagent::{AgentRecord, BackgroundAgents};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    fn state() -> TuiSessionState {
        TuiSessionState::new(
            "s".into(),
            "m".into(),
            "@build".into(),
            "default".into(),
            PathBuf::from("/tmp"),
            false,
        )
    }

    fn registry(records: &[(&str, &str)]) -> BackgroundAgents {
        let reg: BackgroundAgents = Arc::new(Mutex::new(Default::default()));
        for (id, status) in records {
            let mut r = AgentRecord::new(&format!("task {id}"));
            r.status = (*status).into();
            r.output = format!("report of {id}");
            reg.lock().unwrap().insert((*id).into(), r);
        }
        reg
    }

    #[test]
    fn view_shows_header_conversation_and_tools() {
        let row = SubagentRow {
            id: "c1".into(),
            task: "audit the UI".into(),
            running: true,
            branch: Some("dcode-ai/c1".into()),
            log: vec!["read_file · src/main.rs".into()],
            ..Default::default()
        };
        let mut call = Message::assistant("Looking now.");
        call.tool_calls = Some(vec![dcode_ai_common::message::MessageToolCall {
            id: "t1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "src/main.rs"}),
        }]);
        let msgs = vec![
            Message::system("sys"),
            Message::user("audit the UI"),
            call,
            Message::tool("t1", "fn main() {}"),
            Message::assistant("All good."),
        ];
        let t = view_lines(Some(&row), "c1", &msgs).join("\n");
        assert!(t.contains("Task: audit the UI"), "{t}");
        assert!(t.contains("Status: running"), "{t}");
        assert!(t.contains("Branch: dcode-ai/c1"), "{t}");
        assert!(t.contains("> audit the UI"), "{t}");
        assert!(t.contains("⏺ Looking now."), "{t}");
        assert!(t.contains("⎿ read_file({\"path\":\"src/main.rs\"})"), "{t}");
        assert!(!t.contains("fn main"), "tool output is left out: {t}");
        assert!(!t.contains("sys"), "{t}");
        assert!(
            t.contains("Recent activity:\n  read_file · src/main.rs"),
            "{t}"
        );
    }

    #[test]
    fn view_of_an_unsaved_agent_says_so() {
        let t = view_lines(None, "c2", &[]).join("\n");
        assert!(t.contains("nothing saved yet"), "{t}");
    }

    #[test]
    fn report_prefers_the_registry_then_the_last_reply() {
        let msgs = vec![Message::assistant("first"), Message::assistant("final")];
        assert_eq!(report(Some(" done "), &msgs).as_deref(), Some("done"));
        assert_eq!(report(Some(""), &msgs).as_deref(), Some("final"));
        assert_eq!(report(None, &[]), None);
        assert!(report_for_composer("c1", "final").starts_with("Sub-agent c1 reported:\nfinal"));
    }

    #[test]
    fn parking_needs_a_running_agent() {
        let mut g = state();
        g.agents_registry = Some(registry(&[("a", "completed")]));
        park(&mut g, "parent");
        assert!(g.parked_agents.is_empty());
        g.agents_registry = Some(registry(&[("a", "completed"), ("b", "running")]));
        park(&mut g, "parent");
        assert_eq!(g.parked_agents.len(), 1);
    }

    #[test]
    fn parked_results_reach_their_session_once() {
        let mut g = state();
        let reg = registry(&[("old", "completed"), ("b", "running")]);
        g.agents_registry = Some(reg.clone());
        g.subagents.push(SubagentRow {
            id: "b".into(),
            running: true,
            ..Default::default()
        });
        park(&mut g, "parent");

        // Still running: nothing to say.
        assert_eq!(tick_parked(&mut g, "parent"), 0);

        // Finishes while the user is in another session: row done, no
        // notification there.
        reg.lock().unwrap().get_mut("b").unwrap().status = "completed".into();
        assert_eq!(tick_parked(&mut g, "child"), 0);
        assert!(!g.subagents[0].running);
        assert!(g.pending_job_notifications.is_empty());

        // Back in the parent: told once, then the registry is let go.
        assert_eq!(tick_parked(&mut g, "parent"), 1);
        assert!(g.pending_job_notifications[0].contains("report of b"));
        assert_eq!(tick_parked(&mut g, "parent"), 0);
        assert!(g.parked_agents.is_empty());
        // The one settled before the switch is not repeated.
        assert_eq!(g.pending_job_notifications.len(), 1);
    }

    #[test]
    fn stop_reaches_a_parked_agent() {
        let mut g = state();
        g.agents_registry = Some(registry(&[("b", "running")]));
        park(&mut g, "parent");
        assert!(stop_parked(&g, "b").is_some());
        assert!(stop_parked(&g, "nope").is_none());
    }
}
