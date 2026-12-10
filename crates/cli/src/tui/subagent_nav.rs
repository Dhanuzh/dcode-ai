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
pub fn view_lines(
    row: Option<&SubagentRow>,
    id: &str,
    messages: &[Message],
    changes: &[String],
) -> Vec<String> {
    view_lines_with(row, id, messages, changes, false)
}

/// [`view_lines`], with tool-call lines left out when `hide_tools`.
pub fn view_lines_with(
    row: Option<&SubagentRow>,
    id: &str,
    messages: &[Message],
    changes: &[String],
    hide_tools: bool,
) -> Vec<String> {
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
    out.push(if changes.is_empty() {
        "esc close · ] / [ next / previous message · t tools · updates live · r in the list switches to it".into()
    } else {
        "esc close · m merge / keep / discard its changes · ] / [ messages · t tools · updates live".into()
    });
    out.push(String::new());
    if !changes.is_empty() {
        out.push("Changes:".into());
        out.extend(changes.iter().cloned());
        out.push(String::new());
    }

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
                let (task, hidden) = task_part(&t);
                if hidden {
                    out.push("  (spawn instructions and parent context hidden)".into());
                }
                push_text(&mut out, "> ", task);
            }
            Role::Assistant => {
                let t = m.content.event_preview();
                if !t.trim().is_empty() {
                    any = true;
                    push_text(&mut out, "● ", t.trim());
                }
                let n = m.tool_calls.as_ref().map_or(0, Vec::len);
                if n > 0 {
                    any = true;
                    if hide_tools {
                        out.push(format!(
                            "  ⎿ {n} tool call{} (t shows them)",
                            if n == 1 { "" } else { "s" }
                        ));
                    } else {
                        for c in m.tool_calls.iter().flatten() {
                            out.push(format!("  ⎿ {}", tool_call_summary(&c.name, &c.arguments)));
                        }
                    }
                    out.push(String::new());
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

/// A spawned agent's first message is its instructions, the parent's
/// context and then `## Your Task`: only the task is worth reading. Returns
/// the part to show and whether anything was left out.
fn task_part(text: &str) -> (&str, bool) {
    const MARK: &str = "## Your Task";
    match text.rfind(MARK) {
        Some(i) if i > 0 => (text[i + MARK.len()..].trim(), true),
        _ => (text, false),
    }
}

/// `browser navigate · https://…`, `read_file · src/main.rs`: the tool and
/// its telling arguments, not the raw JSON.
fn tool_call_summary(name: &str, args: &serde_json::Value) -> String {
    const KEYS: &[&str] = &[
        "url",
        "path",
        "file_path",
        "command",
        "query",
        "pattern",
        "ref",
        "text",
        "key",
        "task",
        "description",
        "prompt",
    ];
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some(obj) = args.as_object() else {
        let raw = one_line(&args.to_string());
        return if raw == "null" || raw.is_empty() {
            name.to_string()
        } else {
            format!("{name} · {}", truncate_chars(&raw, VIEW_ARGS_CHARS))
        };
    };
    let mut head = name.to_string();
    if let Some(a) = obj.get("action").and_then(|v| v.as_str()) {
        head.push(' ');
        head.push_str(a);
    }
    let mut parts: Vec<String> = KEYS
        .iter()
        .filter_map(|k| match obj.get(*k)? {
            serde_json::Value::String(v) if !v.trim().is_empty() => Some(one_line(v)),
            serde_json::Value::Number(n) => Some(format!("{k} {n}")),
            _ => None,
        })
        .take(2)
        .collect();
    if parts.is_empty() {
        let rest: serde_json::Map<String, serde_json::Value> = obj
            .iter()
            .filter(|(k, _)| k.as_str() != "action")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !rest.is_empty() {
            parts.push(one_line(&serde_json::Value::Object(rest).to_string()));
        }
    }
    if parts.is_empty() {
        head
    } else {
        format!(
            "{head} · {}",
            truncate_chars(&parts.join(" · "), VIEW_ARGS_CHARS)
        )
    }
}

fn push_text(out: &mut Vec<String>, lead: &str, text: &str) {
    let text = truncate_chars(text, VIEW_TEXT_CHARS);
    for (i, line) in text.lines().enumerate() {
        let pad = if i == 0 { lead } else { "  " };
        out.push(format!("{pad}{line}"));
    }
    out.push(String::new());
}

/// The open view of a sub-agent (Enter in the agents panel): kept fresh
/// while it is on screen.
#[derive(Debug, Clone)]
pub struct SubagentView {
    pub id: String,
    /// Its saved session (`<id>.json`), re-read when it changes.
    pub session_file: std::path::PathBuf,
    pub messages: Vec<Message>,
    /// `git diff --stat` + diff of its worktree against its base.
    pub changes: Vec<String>,
    /// For `m`: its worktree, base branch and branch summary.
    pub merge: Option<MergeTarget>,
    mtime: Option<std::time::SystemTime>,
    checked: std::time::Instant,
    /// (activity lines, running, messages) last drawn.
    drawn: (usize, bool, usize),
    /// `t`: tool-call lines folded into a count.
    pub hide_tools: bool,
}

#[derive(Debug, Clone)]
pub struct MergeTarget {
    pub worktree: std::path::PathBuf,
    pub base_branch: String,
    pub task: String,
    pub files: Vec<String>,
    pub insertions: usize,
    pub deletions: usize,
}

/// How often an open view looks for news.
const VIEW_REFRESH: std::time::Duration = std::time::Duration::from_secs(1);
/// Most diff lines shown in the view.
const VIEW_DIFF_LINES: usize = 600;

impl SubagentView {
    pub fn new(
        id: String,
        session_file: std::path::PathBuf,
        messages: Vec<Message>,
        changes: Vec<String>,
        merge: Option<MergeTarget>,
    ) -> Self {
        let mtime = std::fs::metadata(&session_file)
            .and_then(|m| m.modified())
            .ok();
        Self {
            id,
            session_file,
            messages,
            changes,
            merge,
            mtime,
            checked: std::time::Instant::now(),
            drawn: (usize::MAX, false, usize::MAX),
            hide_tools: false,
        }
    }
}

/// Show `view` in the info modal.
pub fn open_view(g: &mut TuiSessionState, view: SubagentView) {
    let row = g.subagents.iter().find(|r| r.id == view.id).cloned();
    let title = match &row {
        Some(r) => format!(
            "sub-agent · {}",
            truncate_chars(r.task.lines().next().unwrap_or(""), 50)
        ),
        None => format!("sub-agent {}", view.id),
    };
    g.open_info_modal(title, Vec::new());
    g.subagent_view = Some(view);
    refresh_view(g, true);
}

/// Each frame: an open view picks up new activity, and every second its
/// saved conversation if the file changed. Closed: forgotten.
pub fn tick_view(g: &mut TuiSessionState) {
    if !g.info_modal_open {
        g.subagent_view = None;
        return;
    }
    refresh_view(g, false);
}

fn refresh_view(g: &mut TuiSessionState, force: bool) {
    let Some(view) = g.subagent_view.as_mut() else {
        return;
    };
    if force || view.checked.elapsed() >= VIEW_REFRESH {
        view.checked = std::time::Instant::now();
        let mtime = std::fs::metadata(&view.session_file)
            .and_then(|m| m.modified())
            .ok();
        if mtime.is_some() && mtime != view.mtime {
            view.mtime = mtime;
            if let Some(state) = std::fs::read_to_string(&view.session_file)
                .ok()
                .and_then(|t| {
                    serde_json::from_str::<dcode_ai_common::session::SessionState>(&t).ok()
                })
            {
                view.messages = state.messages;
            }
        }
    }
    let row = g.subagents.iter().find(|r| r.id == view.id).cloned();
    let sig = (
        row.as_ref().map_or(0, |r| r.log.len()),
        row.as_ref().is_some_and(|r| r.running),
        view.messages.len(),
    );
    if !force && sig == view.drawn {
        return;
    }
    view.drawn = sig;
    let lines = view_lines_with(
        row.as_ref(),
        &view.id,
        &view.messages,
        &view.changes,
        view.hide_tools,
    );
    g.info_modal_lines = lines;
    g.touch_transcript();
}

/// `t` in the view: fold tool-call lines into a count, or show them again.
/// False when no sub-agent view is open.
pub fn toggle_tools(g: &mut TuiSessionState) -> bool {
    let Some(view) = g.subagent_view.as_mut() else {
        return false;
    };
    view.hide_tools = !view.hide_tools;
    refresh_view(g, true);
    true
}

/// `]` / `[` in the view: scroll to the next / previous message (yours or
/// the agent's). False when no sub-agent view is open.
pub fn jump_message(g: &mut TuiSessionState, forward: bool) -> bool {
    if g.subagent_view.is_none() {
        return false;
    }
    let starts = |l: &String| l.starts_with("> ") || l.starts_with("● ");
    let at = g.info_modal_scroll;
    let target = if forward {
        g.info_modal_lines
            .iter()
            .enumerate()
            .skip(at + 1)
            .find(|(_, l)| starts(l))
            .map(|(i, _)| i)
    } else {
        g.info_modal_lines
            .iter()
            .enumerate()
            .take(at)
            .rev()
            .find(|(_, l)| starts(l))
            .map(|(i, _)| i)
    };
    if let Some(i) = target {
        g.info_modal_scroll = i;
        g.touch_transcript();
    }
    true
}

/// `m` in the view: the sub-agent's merge / keep / discard prompt.
pub fn merge_prompt(g: &mut TuiSessionState) -> bool {
    let Some(view) = g.subagent_view.clone() else {
        return false;
    };
    let Some(m) = view.merge else {
        return false;
    };
    g.close_info_modal();
    g.subagent_view = None;
    g.close_subagent_modal();
    g.choice_prompts
        .push_back(crate::tui::choice::ChoicePrompt::subagent_changes(
            view.id.clone(),
            m.task,
            format!("dcode-ai/{}", view.id),
            m.base_branch,
            m.worktree,
            &m.files,
            m.insertions,
            m.deletions,
        ));
    true
}

/// A worktree's changes against `base` (committed and not), for the view:
/// the stat, then the diff, capped. Also the merge summary.
pub fn worktree_changes(
    worktree: &std::path::Path,
    base: &str,
    task: &str,
) -> (Vec<String>, Option<MergeTarget>) {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(worktree)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    };
    let stat = git(&["diff", "--stat", base]);
    if stat.trim().is_empty() {
        return (Vec::new(), None);
    }
    let mut lines: Vec<String> = stat.lines().map(|l| format!("  {l}")).collect();
    lines.push(String::new());
    let diff = git(&["diff", base]);
    let total = diff.lines().count();
    lines.extend(diff.lines().take(VIEW_DIFF_LINES).map(str::to_string));
    if total > VIEW_DIFF_LINES {
        lines.push(format!("… {} more diff lines", total - VIEW_DIFF_LINES));
    }
    let files: Vec<String> = git(&["diff", "--name-status", base])
        .lines()
        .filter_map(|l| {
            let (status, path) = l.split_once('\t')?;
            Some(format!("{} {path}", status.chars().next().unwrap_or('M')))
        })
        .collect();
    let (mut insertions, mut deletions) = (0, 0);
    for l in git(&["diff", "--numstat", base]).lines() {
        let mut p = l.split('\t');
        insertions += p.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        deletions += p.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    }
    let merge = MergeTarget {
        worktree: worktree.to_path_buf(),
        base_branch: base.to_string(),
        task: task.to_string(),
        files,
        insertions,
        deletions,
    };
    (lines, Some(merge))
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
        let t = view_lines(Some(&row), "c1", &msgs, &[]).join("\n");
        assert!(t.contains("Task: audit the UI"), "{t}");
        assert!(t.contains("Status: running"), "{t}");
        assert!(t.contains("Branch: dcode-ai/c1"), "{t}");
        assert!(t.contains("> audit the UI"), "{t}");
        assert!(t.contains("● Looking now."), "{t}");
        assert!(t.contains("⎿ read_file · src/main.rs"), "{t}");
        assert!(!t.contains("fn main"), "tool output is left out: {t}");
        assert!(!t.contains("sys"), "{t}");
        assert!(
            t.contains("Recent activity:\n  read_file · src/main.rs"),
            "{t}"
        );
    }

    #[test]
    fn view_shows_only_the_task_of_a_spawn_prompt() {
        let prompt = "You are a browser helper agent.\n\n## Parent Context\n[User]: long\n\n## Your Task\nOpen https://example.com";
        let msgs = vec![Message::user(prompt)];
        let t = view_lines(None, "c3", &msgs, &[]).join("\n");
        assert!(t.contains("> Open https://example.com"), "{t}");
        assert!(t.contains("parent context hidden"), "{t}");
        assert!(!t.contains("[User]: long"), "{t}");
    }

    #[test]
    fn tool_calls_read_as_a_short_line() {
        let s = tool_call_summary(
            "browser",
            &serde_json::json!({"action": "navigate", "url": "https://example.com"}),
        );
        assert_eq!(s, "browser navigate · https://example.com");
        assert_eq!(
            tool_call_summary("browser", &serde_json::json!({"action": "snapshot"})),
            "browser snapshot"
        );
    }

    #[test]
    fn hidden_tools_fold_into_a_count() {
        let mut call = Message::assistant("Looking.");
        call.tool_calls = Some(vec![dcode_ai_common::message::MessageToolCall {
            id: "t1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "a.rs"}),
        }]);
        let t = view_lines_with(None, "c4", &[call], &[], true).join("\n");
        assert!(t.contains("1 tool call (t shows them)"), "{t}");
        assert!(!t.contains("read_file"), "{t}");
    }

    #[test]
    fn view_of_an_unsaved_agent_says_so() {
        let t = view_lines(None, "c2", &[], &[]).join("\n");
        assert!(t.contains("nothing saved yet"), "{t}");
    }

    #[test]
    fn view_refreshes_on_new_activity_and_saved_messages() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("c1.json");
        let mut g = state();
        g.subagents.push(SubagentRow {
            id: "c1".into(),
            task: "t".into(),
            running: true,
            ..Default::default()
        });
        open_view(
            &mut g,
            SubagentView::new("c1".into(), file.clone(), Vec::new(), Vec::new(), None),
        );
        assert!(g.info_modal_lines.join("\n").contains("nothing saved yet"));

        // New activity shows without reopening.
        g.subagents[0].log.push("read_file · a.rs".into());
        tick_view(&mut g);
        assert!(g.info_modal_lines.join("\n").contains("read_file · a.rs"));

        // The saved conversation is re-read once it changes on disk.
        let mut state = dcode_ai_common::session::SessionState {
            meta: serde_json::from_value(serde_json::json!({
                "id": "c1", "created_at": "2026-12-09T00:00:00Z",
                "updated_at": "2026-12-09T00:00:00Z", "workspace": "/tmp",
                "model": "m", "status": "running", "pid": null, "socket_path": null
            }))
            .unwrap(),
            messages: vec![Message::assistant("halfway there")],
            total_input_tokens: 0,
            total_output_tokens: 0,
            estimated_cost_usd: 0.0,
        };
        std::fs::write(&file, serde_json::to_string(&state).unwrap()).unwrap();
        g.subagent_view.as_mut().unwrap().checked -= VIEW_REFRESH;
        tick_view(&mut g);
        assert!(g.info_modal_lines.join("\n").contains("● halfway there"));
        state.messages.clear();

        // Closed: forgotten.
        g.close_info_modal();
        tick_view(&mut g);
        assert!(g.subagent_view.is_none());
    }

    #[test]
    fn m_opens_the_merge_prompt_only_with_changes() {
        let mut g = state();
        open_view(
            &mut g,
            SubagentView::new("c1".into(), "/nope".into(), Vec::new(), Vec::new(), None),
        );
        assert!(!merge_prompt(&mut g));
        let merge = MergeTarget {
            worktree: "/wt".into(),
            base_branch: "main".into(),
            task: "t".into(),
            files: vec!["M a.rs".into()],
            insertions: 3,
            deletions: 1,
        };
        open_view(
            &mut g,
            SubagentView::new(
                "c1".into(),
                "/nope".into(),
                Vec::new(),
                vec!["  a.rs | 4 +++-".into()],
                Some(merge),
            ),
        );
        assert!(
            g.info_modal_lines
                .join("\n")
                .contains("Changes:\n  a.rs | 4 +++-")
        );
        assert!(merge_prompt(&mut g));
        assert!(!g.info_modal_open);
        assert_eq!(g.choice_prompts.len(), 1);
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
