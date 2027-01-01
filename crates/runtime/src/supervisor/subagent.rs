//! Sub-agent spawning and cross-session summarization: child session lifecycle,
//! parent context inheritance, and compaction fallback summaries.

use crate::context_manager::ContextManager;
use crate::session_store::SessionStore;
use dcode_ai_common::config::DcodeAiConfig;
use dcode_ai_common::event::{AgentEvent, EndReason};
use dcode_ai_core::approval::ApprovalHandler;
use dcode_ai_core::hooks::{HookEventKind, HookRunner};
use dcode_ai_core::tools::spawn_subagent::SpawnRequest;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

use super::{AutoDenyHandler, Supervisor, SupervisorConfig, spawn_event_fanout};

/// How a sub-agent works with its siblings.
const SWARM_NOTE: &str = "Other agents may be working in parallel with you. Before starting, \
`swarm_read` the shared board; `swarm_post` a `claim` for your piece, `finding`s others need, \
and `done` when finished. Posts from other agents arrive as messages at your next step — don't \
redo work someone has claimed.";

/// The short form of a session id shown on the swarm board.
pub(crate) fn short_id(id: &str) -> String {
    // As the dashboard shows it: the last 8 characters of the longest
    // part with digits (`session-1791887456044093-0` → `56044093`).
    let seg = id
        .split('-')
        .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
        .max_by_key(|s| s.len())
        .unwrap_or(id);
    let n = seg.chars().count();
    seg.chars().skip(n.saturating_sub(8)).collect()
}

pub fn truncate_child_detail(s: &str, max_chars: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max_chars {
        t.to_string()
    } else {
        format!(
            "{}…",
            t.chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
        )
    }
}

pub fn summarize_child_error_message(s: &str, max_chars: usize) -> String {
    let one_line = s
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("unknown child error");
    truncate_child_detail(one_line, max_chars)
}

pub fn tool_input_one_line(input: &serde_json::Value) -> String {
    if let Some(s) = input.as_str() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
            return tool_input_one_line(&v);
        }
        return truncate_child_detail(s, 120);
    }
    if let Some(cmd) = input.get("command").and_then(|v| v.as_str()) {
        return truncate_child_detail(cmd, 120);
    }
    if let Some(p) = input
        .get("path")
        .or_else(|| input.get("file_path"))
        .and_then(|v| v.as_str())
    {
        return truncate_child_detail(p, 120);
    }
    let s = serde_json::to_string(input).unwrap_or_default();
    truncate_child_detail(&s, 120)
}

/// Maps a child session event to a parent-visible activity line (sidebar + transcript).
pub fn map_child_event_for_parent_broadcast(
    child_session_id: &str,
    event: &AgentEvent,
) -> Option<AgentEvent> {
    match event {
        AgentEvent::ToolCallStarted { tool, input, .. } => Some(AgentEvent::ChildSessionActivity {
            child_session_id: child_session_id.to_string(),
            phase: tool.clone(),
            detail: tool_input_one_line(input),
        }),
        AgentEvent::Checkpoint { phase, detail, .. } => Some(AgentEvent::ChildSessionActivity {
            child_session_id: child_session_id.to_string(),
            phase: phase.clone(),
            detail: truncate_child_detail(detail, 120),
        }),
        AgentEvent::ChildSessionSpawned { task, .. } => Some(AgentEvent::ChildSessionActivity {
            child_session_id: child_session_id.to_string(),
            phase: "nested_subagent".to_string(),
            detail: truncate_child_detail(task, 120),
        }),
        AgentEvent::Error { message } => Some(AgentEvent::ChildSessionActivity {
            child_session_id: child_session_id.to_string(),
            phase: "error".to_string(),
            detail: truncate_child_detail(message, 160),
        }),
        AgentEvent::CostUpdated {
            input_tokens,
            output_tokens,
            ..
        } => Some(AgentEvent::ChildSessionUsage {
            child_session_id: child_session_id.to_string(),
            input_tokens: *input_tokens,
            output_tokens: *output_tokens,
        }),
        _ => None,
    }
}

/// Spawns a background task that consumes spawn requests from the sub-agent tool
/// and runs child sessions. Each child session inherits parent context.
pub fn spawn_subagent_consumer(
    mut spawn_rx: mpsc::Receiver<SpawnRequest>,
    parent_session_id: String,
    workspace_root: PathBuf,
    config: DcodeAiConfig,
    parent_messages: Vec<dcode_ai_common::message::Message>,
    event_tx: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let parent_sessions_dir = workspace_root.join(&config.session.history_dir);
        let parent_summary = build_parent_summary(&parent_messages);

        while let Some(req) = spawn_rx.recv().await {
            let parent_session_id = parent_session_id.clone();
            let workspace_root = workspace_root.clone();
            let config = config.clone();
            let event_tx = event_tx.clone();
            let parent_store = SessionStore::new(parent_sessions_dir.clone());
            // The conversation as it is now, when the request carries it.
            let parent_summary = req
                .parent_messages
                .as_deref()
                .map(build_parent_summary)
                .unwrap_or_else(|| parent_summary.clone());
            let fail = |reply: tokio::sync::oneshot::Sender<
                dcode_ai_core::tools::spawn_subagent::SpawnResponse,
            >,
                        msg: String| {
                let _ = reply.send(dcode_ai_core::tools::spawn_subagent::SpawnResponse {
                    child_session_id: String::new(),
                    status: "error".into(),
                    output: msg,
                    workspace: workspace_root.display().to_string(),
                    branch: None,
                    worktree_path: None,
                });
            };
            // Only this session's own agents can be continued.
            if let Some(id) = &req.resume {
                let known = req
                    .agents
                    .lock()
                    .map(|m| m.contains_key(id))
                    .unwrap_or(false);
                let ours = known
                    || parent_store.load(id).await.ok().is_some_and(|c| {
                        c.meta.parent_session_id.as_deref() == Some(parent_session_id.as_str())
                    });
                if !ours {
                    fail(req.reply, format!("no sub-agent `{id}` in this session"));
                    continue;
                }
            }

            let agent = match req.agent.as_deref() {
                None => None,
                Some(name) => {
                    let defs = dcode_ai_core::agent_defs::discover(
                        &workspace_root,
                        &dcode_ai_common::plugins::enabled_plugins(),
                    );
                    match dcode_ai_core::agent_defs::find(&defs, name) {
                        Some(def) => Some(def.clone()),
                        None => {
                            let names: Vec<_> = defs.iter().map(|d| d.name.as_str()).collect();
                            fail(
                                req.reply,
                                format!(
                                    "unknown agent `{name}`; available: {}",
                                    if names.is_empty() {
                                        "none".to_string()
                                    } else {
                                        names.join(", ")
                                    }
                                ),
                            );
                            continue;
                        }
                    }
                }
            };
            // An agent file's `isolation` and `background` win over the call.
            let use_worktree = match agent.as_ref().and_then(|a| a.worktree) {
                Some(w) if !req.explore => w,
                _ => req.use_worktree,
            };
            let run_background = req.background || agent.as_ref().is_some_and(|a| a.background);
            let agent_name = agent.as_ref().map(|a| a.name.clone());
            let id = req
                .resume
                .clone()
                .or_else(|| req.child_id.clone())
                .unwrap_or_else(super::session::generate_session_id);
            // Every agent is recorded (foreground too), so it can be continued.
            if let Ok(mut agents) = req.agents.lock() {
                let mut rec = dcode_ai_core::tools::spawn_subagent::AgentRecord::new(&req.task);
                rec.agent = agent_name;
                rec.explore = req.explore;
                if let Some(old) = agents.get(&id) {
                    rec.task = old.task.clone();
                }
                agents.insert(id.clone(), rec);
            }
            let child_cfg = ChildSessionConfig {
                parent_session_id: parent_session_id.clone(),
                task: req.task.clone(),
                agent,
                workspace_root: workspace_root.clone(),
                config,
                parent_summary,
                use_worktree,
                focus_files: req.focus_files,
                explore: req.explore,
                parent_mode: req.parent_mode,
                child_id: Some(id.clone()),
                approval: req.approval.clone(),
                browser_task: req.browser_task,
                resume: req.resume.is_some(),
                fork_messages: req
                    .fork
                    .then(|| req.parent_messages.as_deref().map(fork_history))
                    .flatten(),
                model: req.model.clone(),
                registry: Some((req.agents.clone(), id.clone())),
            };
            // Background: answer the tool at once with the agent's id; the
            // result is delivered as a notification when it settles.
            let mut reply = Some(req.reply);
            let background = if run_background {
                if let Some(r) = reply.take() {
                    let _ = r.send(dcode_ai_core::tools::spawn_subagent::SpawnResponse {
                        child_session_id: id.clone(),
                        status: "running".into(),
                        output: req.task.clone(),
                        workspace: workspace_root.display().to_string(),
                        branch: None,
                        worktree_path: None,
                    });
                }
                Some((req.agents.clone(), id.clone(), req.task.clone()))
            } else {
                None
            };
            let registry_for_abort = Some((req.agents.clone(), id.clone()));
            let foreground_registry = (req.agents.clone(), id.clone());

            let handle = tokio::spawn(async move {
                let hook_runner = {
                    let runner = HookRunner::new(child_cfg.config.hooks.clone())
                        .with_project_dir(child_cfg.workspace_root.clone());
                    runner.has_any().then_some(runner)
                };
                if let Some(hooks) = &hook_runner {
                    hooks
                        .run_best_effort(
                            HookEventKind::SubagentStart,
                            None,
                            &json!({
                                "parent_session_id": parent_session_id.clone(),
                                "task": child_cfg.task.clone(),
                                "workspace": child_cfg.workspace_root.clone(),
                            }),
                        )
                        .await;
                }
                if let Some((_, id, task)) = &background {
                    named_hook(
                        &child_cfg.config,
                        "task_created",
                        json!({"session_id": parent_session_id, "task_id": id,
                               "kind": "agent", "task": task}),
                    )
                    .await;
                }
                let hook_cfg = background.as_ref().map(|_| child_cfg.config.clone());
                let result = spawn_child_session(child_cfg, event_tx.clone()).await;
                if let (Some(cfg), Some((_, id, _))) = (&hook_cfg, &background) {
                    let status = match &result {
                        Ok(r) => r.status.clone(),
                        Err(_) => "error".into(),
                    };
                    named_hook(
                        cfg,
                        "task_completed",
                        json!({"session_id": parent_session_id, "task_id": id,
                               "kind": "agent", "status": status}),
                    )
                    .await;
                }
                match result {
                    Ok(res) => {
                        let completion_status = if res.status == "error" {
                            format!("error: {}", summarize_child_error_message(&res.output, 140))
                        } else {
                            res.status.clone()
                        };
                        append_child_to_parent(
                            &parent_store,
                            &parent_session_id,
                            &res.child_session_id,
                        )
                        .await;

                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(AgentEvent::ChildSessionCompleted {
                                    parent_session_id: parent_session_id.clone(),
                                    child_session_id: res.child_session_id.clone(),
                                    status: completion_status,
                                })
                                .await;
                        }
                        if let Some(hooks) = &hook_runner {
                            hooks
                                .run_best_effort(
                                    HookEventKind::SubagentStop,
                                    None,
                                    &json!({
                                        "parent_session_id": parent_session_id.clone(),
                                        "child_session_id": res.child_session_id.clone(),
                                        "status": res.status.clone(),
                                    }),
                                )
                                .await;
                        }
                        let response = dcode_ai_core::tools::spawn_subagent::SpawnResponse {
                            child_session_id: res.child_session_id,
                            status: res.status,
                            output: res.output,
                            workspace: res.workspace,
                            branch: res.branch,
                            worktree_path: res.worktree_path,
                        };
                        deliver(response, reply, background, &foreground_registry, &event_tx).await;
                    }
                    Err(e) => {
                        if let Some(hooks) = &hook_runner {
                            hooks
                                .run_best_effort(
                                    HookEventKind::SubagentStop,
                                    None,
                                    &json!({
                                        "parent_session_id": parent_session_id.clone(),
                                        "status": "error",
                                        "error": e.clone(),
                                    }),
                                )
                                .await;
                        }
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(AgentEvent::Error {
                                    message: format!("Failed to spawn child session: {e}"),
                                })
                                .await;
                        }
                        let response = dcode_ai_core::tools::spawn_subagent::SpawnResponse {
                            child_session_id: String::new(),
                            status: "error".into(),
                            output: e,
                            workspace: workspace_root.display().to_string(),
                            branch: None,
                            worktree_path: None,
                        };
                        deliver(response, reply, background, &foreground_registry, &event_tx).await;
                    }
                }
            });
            if let Some((agents, id)) = registry_for_abort
                && let Ok(mut agents) = agents.lock()
                && let Some(r) = agents.get_mut(&id)
            {
                r.abort = Some(handle.abort_handle());
            }
        }
    })
}

/// Hand a finished child's result to whoever waits for it: the blocked tool
/// call, or — for a background agent — the registry and a notification.
async fn deliver(
    response: dcode_ai_core::tools::spawn_subagent::SpawnResponse,
    reply: Option<
        tokio::sync::oneshot::Sender<dcode_ai_core::tools::spawn_subagent::SpawnResponse>,
    >,
    background: Option<(
        dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
        String,
        String,
    )>,
    record: &(
        dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
        String,
    ),
    event_tx: &Option<tokio::sync::mpsc::Sender<AgentEvent>>,
) {
    let status = if response.status == "completed" {
        "completed".to_string()
    } else {
        "error".to_string()
    };
    let Some((agents, id, task)) = background else {
        // A foreground agent: settle its record (so it can be continued)
        // and answer the waiting call.
        if let Ok(mut map) = record.0.lock()
            && let Some(r) = map.get_mut(&record.1)
            && r.status == "running"
        {
            r.status = status;
            r.output = response.output.clone();
            r.finished = Some(std::time::Instant::now());
            r.abort = None;
            r.steer = None;
        }
        if let Some(r) = reply {
            let _ = r.send(response);
        }
        return;
    };
    if let Ok(mut map) = agents.lock()
        && let Some(r) = map.get_mut(&id)
    {
        // A kill already settled it.
        if r.status != "running" {
            return;
        }
        r.status = status.clone();
        r.output = response.output.clone();
        r.finished = Some(std::time::Instant::now());
        r.abort = None;
        r.steer = None;
    }
    if let Some(tx) = event_tx {
        let _ = tx
            .send(AgentEvent::BackgroundAgentFinished {
                agent_id: id,
                task,
                status,
                output: response.output,
            })
            .await;
    }
}

/// Point the child at an agent's `model:`. Claude aliases (`sonnet`,
/// `opus`, …) only mean something for the Claude provider; elsewhere a full
/// model id is used as given and an alias falls back to the parent's model.
fn apply_agent_model(config: &mut DcodeAiConfig, model: &str) {
    use dcode_ai_common::config::ProviderKind;
    let is_alias = matches!(
        model.to_ascii_lowercase().as_str(),
        "sonnet" | "opus" | "haiku" | "fable"
    );
    match config.provider.default {
        ProviderKind::Anthropic => config.apply_model_override(model),
        _ if !is_alias => config.apply_model_override(model),
        _ => {}
    }
}

/// Append a child session ID to the parent session's metadata on disk.
async fn append_child_to_parent(store: &SessionStore, parent_id: &str, child_id: &str) {
    if let Ok(mut parent) = store.load(parent_id).await
        && !parent
            .meta
            .child_session_ids
            .contains(&child_id.to_string())
    {
        parent.meta.child_session_ids.push(child_id.to_string());
        let _ = store.save(&parent).await;
    }
}

/// Build a concise summary of the parent conversation for context inheritance.
pub fn build_parent_summary(messages: &[dcode_ai_common::message::Message]) -> String {
    use dcode_ai_common::message::Role;

    let mut summary = String::new();
    // The child builds its own system prompt; repeating the parent's would
    // only burn tokens. Tool-call-only assistant turns carry no text.
    let recent: Vec<_> = messages
        .iter()
        .filter(|m| matches!(m.role, Role::User | Role::Assistant))
        .filter(|m| !m.content.event_preview().trim().is_empty())
        .collect();

    let window = if recent.len() > 10 {
        &recent[recent.len() - 10..]
    } else {
        &recent
    };

    for msg in window {
        let role = match msg.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
            Role::System => "System",
            Role::Tool => continue,
        };
        let body = msg.content.event_preview();
        let content = if body.len() > 500 {
            let truncated: String = body.chars().take(500).collect();
            format!("{truncated}...")
        } else {
            body
        };
        summary.push_str(&format!("[{role}]: {content}\n\n"));
    }

    summary
}

pub fn build_compaction_fallback_summary(messages: &[dcode_ai_common::message::Message]) -> String {
    // Semantic compaction: a plain conversation digest loses the concrete state
    // an agent needs to continue (which files it touched, what it ran, what
    // broke). Pull those artifacts out of *all* messages — including tool
    // results, which the conversation digest skips — and pin them above the digest.
    let artifacts = extract_session_artifacts(messages);
    let convo = build_parent_summary(messages);

    let mut out = String::new();
    if !artifacts.is_empty() {
        out.push_str("## Preserved Artifacts\n");
        out.push_str(&artifacts);
        out.push('\n');
    }
    if convo.trim().is_empty() {
        if out.is_empty() {
            out.push_str("Earlier conversation context was compacted due to token limits.");
        }
    } else {
        out.push_str("## Recent Conversation\n");
        out.push_str(&convo);
    }
    out
}

pub fn build_compaction_preview_summary(
    context_manager: &ContextManager,
    messages: &[dcode_ai_common::message::Message],
) -> String {
    if !messages.iter().any(|message| {
        matches!(
            message.role,
            dcode_ai_common::message::Role::User
                | dcode_ai_common::message::Role::Assistant
                | dcode_ai_common::message::Role::Tool
        )
    }) {
        return build_compaction_fallback_summary(&[]);
    }

    let messages_to_summarize = context_manager.get_messages_to_summarize(messages);
    if messages_to_summarize.is_empty() {
        build_compaction_fallback_summary(messages)
    } else {
        build_compaction_fallback_summary(&messages_to_summarize)
    }
}

/// Scan every message (tool results included) for the durable state worth
/// preserving across compaction: files touched, shell commands run, and error
/// lines. Dependency-free heuristics; capped so the summary stays small.
pub fn extract_session_artifacts(messages: &[dcode_ai_common::message::Message]) -> String {
    use std::collections::BTreeSet;

    let mut files: Vec<String> = Vec::new();
    let mut seen_files: BTreeSet<String> = BTreeSet::new();
    let mut commands: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    let mut push_file = |path: &str| {
        let p = path
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';' | ')' | '('));
        if looks_like_path(p) && seen_files.insert(p.to_string()) && files.len() < 20 {
            files.push(p.to_string());
        }
    };

    for msg in messages {
        // Shell commands and edited paths from tool calls.
        if let Some(calls) = &msg.tool_calls {
            for call in calls {
                if matches!(call.name.as_str(), "execute_bash" | "bash")
                    && let Some(cmd) = call.arguments.get("command").and_then(|v| v.as_str())
                    && commands.len() < 10
                {
                    commands.push(cmd.lines().next().unwrap_or(cmd).trim().to_string());
                }
                if let Some(path) = call.arguments.get("path").and_then(|v| v.as_str()) {
                    push_file(path);
                }
            }
        }

        let text = msg.content.to_summary_text();
        for token in text.split(|c: char| c.is_whitespace()) {
            if token.contains('/') {
                push_file(token);
            }
        }
        for line in text.lines() {
            let lower = line.to_ascii_lowercase();
            if (lower.contains("error") || lower.contains("failed") || lower.contains("panic"))
                && errors.len() < 8
            {
                let trimmed = line.trim();
                let clipped: String = trimmed.chars().take(160).collect();
                if !clipped.is_empty() {
                    errors.push(clipped);
                }
            }
        }
    }

    let mut out = String::new();
    if !files.is_empty() {
        out.push_str("Files: ");
        out.push_str(&files.join(", "));
        out.push('\n');
    }
    if !commands.is_empty() {
        out.push_str("Commands run:\n");
        for c in &commands {
            out.push_str(&format!("- {c}\n"));
        }
    }
    if !errors.is_empty() {
        out.push_str("Errors/failures seen:\n");
        for e in &errors {
            out.push_str(&format!("- {e}\n"));
        }
    }
    out
}

/// Heuristic: does `token` look like a workspace file path worth keeping?
pub fn looks_like_path(token: &str) -> bool {
    if token.len() < 3 || token.len() > 120 {
        return false;
    }
    if token.starts_with("http://") || token.starts_with("https://") {
        return false;
    }
    // Either a path with a separator, or a bare filename with a code-ish extension.
    let has_sep = token.contains('/');
    let has_ext = token.rsplit('.').next().is_some_and(|ext| {
        (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
    });
    has_sep && has_ext
}

/// Configuration for spawning a child session.
pub struct ChildSessionConfig {
    pub parent_session_id: String,
    pub task: String,
    /// Custom agent definition the child runs as.
    pub agent: Option<dcode_ai_core::agent_defs::AgentDef>,
    pub workspace_root: PathBuf,
    pub config: DcodeAiConfig,
    pub parent_summary: String,
    pub use_worktree: bool,
    pub focus_files: Vec<String>,
    /// Read-only research on the cheap utility model (plan mode).
    pub explore: bool,
    /// The parent's permission mode when it spawned the child (falls back to
    /// the configured mode).
    pub parent_mode: Option<dcode_ai_common::config::PermissionMode>,
    /// The child's session id, when the caller needs it up front.
    pub child_id: Option<String>,
    /// The parent's approval handler; the child's prompts reach the user
    /// through it. `None` denies them.
    pub approval: Option<Arc<dyn ApprovalHandler>>,
    /// A `browser_task`: browser and read-only file tools only, a short
    /// report back.
    pub browser_task: bool,
    /// Continue the existing child `child_id` (`send_message`): `task` is
    /// the parent's next message to it.
    pub resume: bool,
    /// A fork: the child starts with this copy of the parent's conversation.
    pub fork_messages: Option<Vec<dcode_ai_common::message::Message>>,
    /// The model the call asked for (`spawn_subagent` `model`).
    pub model: Option<String>,
    /// Where to leave the child's message inbox once it runs (registry, id).
    pub registry: Option<(
        dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
        String,
    )>,
}

/// The parent's conversation as a fork's starting history: system messages
/// dropped (the child has its own), the in-flight tool call that spawned the
/// fork dropped (it has no result yet), provider-specific blocks cleared.
pub fn fork_history(
    messages: &[dcode_ai_common::message::Message],
) -> Vec<dcode_ai_common::message::Message> {
    use dcode_ai_common::message::Role;
    let mut out: Vec<_> = messages
        .iter()
        .filter(|m| m.role != Role::System)
        .cloned()
        .collect();
    while out.last().is_some_and(|m| {
        m.role == Role::Assistant && m.tool_calls.as_ref().is_some_and(|c| !c.is_empty())
    }) {
        out.pop();
    }
    for m in &mut out {
        m.provider_blocks = None;
    }
    out
}

/// A child's approval prompts, shown in the parent session: announced on the
/// parent's event stream and answered through the parent's handler.
struct BridgedApproval {
    parent: Arc<dyn ApprovalHandler>,
    events: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
    task: String,
}

#[async_trait::async_trait]
impl ApprovalHandler for BridgedApproval {
    async fn resolve(
        &self,
        call: &dcode_ai_common::tool::ToolCall,
        description: &str,
    ) -> dcode_ai_core::approval::ApprovalVerdict {
        if let Some(tx) = &self.events {
            let _ = tx
                .send(AgentEvent::ApprovalRequested {
                    call_id: call.id.clone(),
                    tool: call.name.clone(),
                    description: format!(
                        "Sub-agent ({}) wants to run {}",
                        truncate_child_detail(&self.task, 60),
                        call_in_words(call)
                    ),
                })
                .await;
        }
        let verdict = self.parent.resolve(call, description).await;
        // Clear the prompt row in the parent's transcript.
        if let Some(tx) = &self.events {
            let _ = tx
                .send(AgentEvent::ApprovalResolved {
                    call_id: call.id.clone(),
                    approved: !matches!(verdict, dcode_ai_core::approval::ApprovalVerdict::Denied),
                })
                .await;
        }
        verdict
    }
}

/// All of what a child's call would do, for the parent's prompt: the parent
/// has no other record of the call.
fn call_in_words(call: &dcode_ai_common::tool::ToolCall) -> String {
    use dcode_ai_core::mcp_label;
    let text = if let Some(title) = mcp_label::title(&call.name, &call.input) {
        let fields: String = mcp_label::fields(&call.name, &call.input)
            .iter()
            .map(|(k, v)| format!("\n{k} {}", truncate_child_detail(v, 300)))
            .collect();
        format!("{title}{fields}")
    } else if let Some(t) = dcode_ai_core::approval::action_text(&call.name, &call.input) {
        format!("{}: {t}", call.name)
    } else {
        let input = dcode_ai_core::approval::extract_meaningful_text(&call.input);
        let input = if input.is_empty() {
            call.input.to_string()
        } else {
            input
        };
        format!("{}: {input}", call.name)
    };
    truncate_child_detail(&text, 4000)
}

/// The mode a sub-agent runs in, given its parent's. A child can't ask the
/// user, so the interactive modes become auto mode (edits and ordinary
/// commands run, risky ones are denied); plan, don't-ask and bypass carry
/// over unchanged.
pub fn child_permission_mode(
    parent: dcode_ai_common::config::PermissionMode,
) -> dcode_ai_common::config::PermissionMode {
    use dcode_ai_common::config::PermissionMode as M;
    match parent {
        M::Plan => M::Plan,
        M::DontAsk => M::DontAsk,
        M::BypassPermissions => M::BypassPermissions,
        M::Default | M::AcceptEdits | M::Auto => M::Auto,
    }
}

/// An agent file's `permissionMode`, never more permissive than what the
/// parent's mode gives a child.
pub fn cap_mode(
    asked: dcode_ai_common::config::PermissionMode,
    allowed: dcode_ai_common::config::PermissionMode,
) -> dcode_ai_common::config::PermissionMode {
    use dcode_ai_common::config::PermissionMode as M;
    let rank = |m: M| match m {
        M::Plan => 0,
        M::Default | M::DontAsk => 1,
        M::AcceptEdits => 2,
        M::Auto => 3,
        M::BypassPermissions => 4,
    };
    if rank(asked) <= rank(allowed) {
        asked
    } else {
        allowed
    }
}

/// The child's permission mode and model. Explorers only read and take the
/// cheap utility model (Haiku on Claude); an agent definition's own model
/// wins, then the model the call asked for, then `[model] subagent_model`.
fn child_mode_and_model(
    cfg: &ChildSessionConfig,
) -> (dcode_ai_common::config::PermissionMode, Option<String>) {
    let mode = if cfg.explore {
        dcode_ai_common::config::PermissionMode::Plan
    } else {
        let from_parent =
            child_permission_mode(cfg.parent_mode.unwrap_or(cfg.config.permissions.mode));
        match cfg.agent.as_ref().and_then(|a| a.permission_mode) {
            Some(asked) => cap_mode(asked, from_parent),
            None => from_parent,
        }
    };
    let model = cfg
        .agent
        .as_ref()
        .and_then(|a| a.model.clone())
        .or_else(|| cfg.model.clone())
        .or_else(|| {
            if cfg.explore {
                super::utility_model(&cfg.config)
            } else {
                None
            }
        })
        .or_else(|| {
            cfg.browser_task
                .then(|| cfg.config.harness.browser_task_model.clone())
                .flatten()
        })
        .or_else(|| cfg.config.model.subagent_model.clone());
    (mode, model)
}

/// Result of a spawned child session.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChildSessionResult {
    pub child_session_id: String,
    pub status: String,
    pub output: String,
    pub workspace: String,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
}

/// Spawn a child session that inherits parent context and runs to completion.
/// Returns the result of the child run. This is a blocking async call.
pub async fn spawn_child_session(
    cfg: ChildSessionConfig,
    event_tx: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
) -> Result<ChildSessionResult, String> {
    let mut child_config = cfg.config.clone();
    let (mode, routed) = child_mode_and_model(&cfg);
    child_config.permissions.mode = mode;
    if let Some(model) = routed {
        apply_agent_model(&mut child_config, &model);
    }
    if let Some(agent) = &cfg.agent {
        if let Some(n) = agent.max_turns {
            child_config.session.max_turns_per_run = n;
        }
        if let Some(e) = &agent.effort {
            child_config.provider.anthropic.effort = Some(e.clone());
            child_config.provider.copilot.reasoning_effort = Some(e.clone());
        }
    }
    // The child's session record stays with the parent's, even when it works
    // in a worktree.
    child_config.session.history_dir = cfg.workspace_root.join(&cfg.config.session.history_dir);

    // Create the worktree before the session so every tool (files, shell,
    // sandbox) is rooted inside it, not in the parent's checkout.
    let child_id = cfg
        .child_id
        .clone()
        .unwrap_or_else(super::session::generate_session_id);
    let mut worktree = None;
    if cfg.use_worktree && !cfg.resume {
        let wt_mgr = crate::worktree::WorktreeManager::new(&cfg.workspace_root);
        if wt_mgr.is_git_repo() {
            match wt_mgr.create_worktree(&child_id) {
                Ok(info) => {
                    named_hook(
                        &cfg.config,
                        "worktree_create",
                        json!({
                            "session_id": cfg.parent_session_id,
                            "child_session_id": child_id,
                            "path": info.worktree_path,
                            "branch": info.branch_name,
                        }),
                    )
                    .await;
                    worktree = Some(info);
                }
                Err(e) => {
                    tracing::warn!("Failed to create worktree for child session: {e}");
                }
            }
        }
    }
    let root = worktree
        .as_ref()
        .map(|w| w.worktree_path.clone())
        .unwrap_or_else(|| cfg.workspace_root.clone());

    let approval_handler: Arc<dyn ApprovalHandler> = match cfg.approval.clone() {
        Some(parent) => Arc::new(BridgedApproval {
            parent,
            events: event_tx.clone(),
            task: cfg.task.clone(),
        }),
        None => Arc::new(AutoDenyHandler),
    };
    let mut sup = if cfg.resume {
        // Continue where it stopped: its own checkout (worktree) if that
        // still exists, else the parent's.
        let store = SessionStore::new(child_config.session.history_dir.clone());
        let saved = store.load(&child_id).await.map_err(|e| e.to_string())?;
        let own = saved.meta.workspace.clone();
        let root = if own.is_dir() {
            own
        } else {
            cfg.workspace_root.clone()
        };
        let mut sup = Supervisor::resume(
            child_config,
            &root,
            false,
            false,
            &child_id,
            Some(approval_handler),
        )
        .await
        .map_err(|e| e.to_string())?;
        if !sup.workspace_root.is_dir() {
            sup.workspace_root = cfg.workspace_root.clone();
            sup.worktree_path = None;
            sup.branch = None;
            sup.base_branch = None;
        }
        sup
    } else {
        Supervisor::create(SupervisorConfig {
            config: child_config,
            workspace_root: root,
            safe_mode: false,
            interactive_approvals: false,
            session_id: Some(child_id.clone()),
            approval_handler: Some(approval_handler),
            orchestration_context: None,
        })
        .await
        .map_err(|e| e.to_string())?
    };
    // Nobody can answer a prompt here: deny that one call and let the child
    // carry on (and report it) rather than ending its run.
    sup.agent_mut().approval.set_fail_on_ask(false);
    sup.agent_mut().is_subagent = true;
    // Sub-agents don't nest (as in Alter Zero): nothing would receive a
    // child's spawn requests, so a call to it used to wait forever.
    sup.agent_mut().tools.retain_by_name(|name| {
        !matches!(
            name,
            "spawn_subagent"
                | "agent_output"
                | "agent_kill"
                | "update_goal"
                | "browser_task"
                | "send_message"
                | "run_workflow"
        )
    });

    if let Some(allowed) = cfg.agent.as_ref().and_then(|a| a.tools.clone()) {
        sup.agent_mut()
            .tools
            .retain_by_name(|name| allowed.iter().any(|a| a == name));
        // Asked for by name: no search first.
        for name in &allowed {
            sup.agent_mut().tools.activate(name);
        }
    }
    if let Some(denied) = cfg.agent.as_ref().map(|a| a.disallowed_tools.clone())
        && !denied.is_empty()
    {
        sup.agent_mut()
            .tools
            .retain_by_name(|name| !denied.iter().any(|d| d == name));
    }
    // `send_message` reaches it while it runs.
    if let Some((agents, id)) = &cfg.registry
        && let Ok(mut map) = agents.lock()
        && let Some(r) = map.get_mut(id)
    {
        r.steer = Some(sup.steer_handle());
    }
    if let Some(history) = &cfg.fork_messages {
        let msgs = &mut sup.agent_mut().messages;
        let keep = msgs
            .iter()
            .take_while(|m| m.role == dcode_ai_common::message::Role::System)
            .count();
        msgs.truncate(keep);
        msgs.extend(history.iter().cloned());
    }
    // The lead's swarm board, not one of its own: post as this agent and
    // tell its running siblings.
    sup.agent_mut()
        .tools
        .retain_by_name(|name| !matches!(name, "swarm_post" | "swarm_read"));
    {
        let board = dcode_ai_common::swarm::board_path(&cfg.workspace_root, &cfg.parent_session_id);
        let who = cfg
            .agent
            .as_ref()
            .map(|a| format!("{}-{}", a.name, short_id(&child_id)))
            .unwrap_or_else(|| short_id(&child_id));
        let me = cfg
            .registry
            .as_ref()
            .map(|(_, id)| id.clone())
            .unwrap_or_else(|| child_id.clone());
        sup.agent_mut()
            .tools
            .register(Box::new(crate::swarm_tool::SwarmPostTool::new(
                board.clone(),
                who,
                cfg.registry.as_ref().map(|(reg, _)| (reg.clone(), me)),
            )));
        sup.agent_mut()
            .tools
            .register(Box::new(crate::swarm_tool::SwarmReadTool::new(board)));
        // Loaded up front for sub-agents (the lead keeps them deferred).
        sup.agent_mut().tools.activate("swarm_post");
        sup.agent_mut().tools.activate("swarm_read");
    }
    if cfg.browser_task {
        // The browser (loaded, not behind a search) and reading files.
        const KEEP: [&str; 8] = [
            "browser",
            "wait_for_port",
            "tool_search",
            "read_file",
            "list_directory",
            "search",
            "search_code",
            "find_files",
        ];
        sup.agent_mut()
            .tools
            .retain_by_name(|name| KEEP.contains(&name));
        sup.agent_mut().tools.activate("browser");
        sup.agent_mut().tools.activate("wait_for_port");
    }

    if !cfg.resume {
        sup.set_parent(
            cfg.parent_session_id.clone(),
            Some(cfg.parent_summary.clone()),
            Some(cfg.task.clone()),
        );
    }
    if let Some(info) = worktree {
        sup.set_worktree_info(
            info.worktree_path.clone(),
            info.branch_name.clone(),
            info.base_branch.clone(),
        );
    }

    if let Some(ref tx) = event_tx {
        let _ = tx
            .send(AgentEvent::ChildSessionSpawned {
                parent_session_id: cfg.parent_session_id.clone(),
                child_session_id: child_id.clone(),
                task: cfg.task.clone(),
                workspace: sup.workspace_root.clone(),
                branch: sup.branch.clone(),
            })
            .await;
    }

    let role = match &cfg.agent {
        _ if cfg.browser_task => "You are a browser helper agent, spawned by a parent session. \
Do the task below with the browser tool (in the browser, or in the desktop app named), step by \
step, until it's done or clearly can't be. Never type passwords: if a sign-in is needed, say so \
and stop. End with a short report for the parent agent — what you did, the data it asked for \
(exact values), what's on screen now, and the paths of any screenshots you saved. Keep it under \
300 words; don't paste whole pages."
            .to_string(),
        Some(agent) => format!(
            "You are the `{}` agent, spawned by a parent session.\n\n{SWARM_NOTE}\n\n## Agent Instructions\n{}",
            agent.name, agent.prompt
        ),
        None => format!(
            "You are a sub-agent spawned by a parent session to handle a specific task.\n\n{SWARM_NOTE}"
        ),
    };
    let mut context_prompt = if cfg.resume {
        format!(
            "Message from the parent agent (continue from where you left off, then report back):\n\n{}",
            cfg.task
        )
    } else if cfg.fork_messages.is_some() {
        format!(
            "You are now a fork of the agent above: a sub-agent with this whole conversation, \
             started to do one piece of side work. Do only the task below (the parent carries \
             on with everything else), then end with a short report for the parent.\n\n\
             ## Your Task\n{}",
            cfg.task
        )
    } else {
        format!(
            "{role}\n\n\
             ## Parent Context\n{}\n\n\
             ## Your Task\n{}",
            cfg.parent_summary, cfg.task
        )
    };
    // An agent file's `skills`: their instructions, up front.
    if let Some(agent) = cfg
        .agent
        .as_ref()
        .filter(|a| !a.skills.is_empty() && !cfg.resume)
    {
        let all = dcode_ai_core::skills::SkillCatalog::discover(
            &cfg.workspace_root,
            &cfg.config.harness.skill_directories,
        )
        .unwrap_or_default();
        for name in &agent.skills {
            match all.iter().find(|s| &s.name == name) {
                Some(skill) => context_prompt.push_str(&format!(
                    "\n\n## Skill: {}\n{}",
                    skill.name,
                    skill.body.trim()
                )),
                None => tracing::warn!("agent `{}`: skill `{name}` not found", agent.name),
            }
        }
    }

    if !cfg.focus_files.is_empty() {
        context_prompt.push_str("\n\n## Focus Files\n");
        for f in &cfg.focus_files {
            context_prompt.push_str(&format!("- {f}\n"));
        }
    }

    let mut handle = sup.take_handle();
    let event_rx = handle.take_event_rx();
    let log_path = handle.event_log_path.clone();

    let parent_forward = event_tx.clone().map(|tx| (child_id.clone(), tx));
    // Budgets (`[harness] subagent_max_tokens` / `subagent_max_minutes`):
    // past either, the child is cancelled and returns what it has.
    let cancel = sup.cancel_handle();
    let stopped: Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let max_tokens = cfg.config.harness.subagent_max_tokens;
    let on_event: Option<super::EventFanoutCallback> = (max_tokens > 0).then(|| {
        let (cancel, stopped) = (cancel.clone(), stopped.clone());
        Box::new(move |env: &dcode_ai_common::event::EventEnvelope| {
            if let AgentEvent::CostUpdated {
                input_tokens,
                output_tokens,
                ..
            } = &env.event
                && input_tokens + output_tokens > max_tokens
                && !cancel.swap(true, std::sync::atomic::Ordering::SeqCst)
                && let Ok(mut s) = stopped.lock()
            {
                *s = Some(format!("its token budget ({max_tokens} tokens) ran out"));
            }
        }) as super::EventFanoutCallback
    });
    let fanout =
        event_rx.map(|rx| spawn_event_fanout(rx, log_path, None, on_event, parent_forward));
    let minutes = cfg.config.harness.subagent_max_minutes;
    let timer = (minutes > 0).then(|| {
        let (cancel, stopped) = (cancel.clone(), stopped.clone());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(minutes * 60)).await;
            if !cancel.swap(true, std::sync::atomic::Ordering::SeqCst)
                && let Ok(mut s) = stopped.lock()
            {
                *s = Some(format!("its time limit ({minutes} min) ran out"));
            }
        })
    });

    let result = sup.run_turn(&context_prompt).await;
    if let Some(t) = timer {
        t.abort();
    }
    let budget_stop = stopped.lock().ok().and_then(|s| s.clone());

    let (status, output) = match (result, budget_stop) {
        (r, Some(why)) => {
            sup.finish(EndReason::Error).await;
            let got = match r {
                Ok(text) if !text.trim().is_empty() => format!("\n\nWhat it had so far:\n{text}"),
                _ => String::new(),
            };
            (
                "stopped".to_string(),
                format!(
                    "Stopped: {why} (raise [harness] subagent_max_tokens / subagent_max_minutes, 0 = no limit).{got}"
                ),
            )
        }
        (Ok(text), None) => {
            sup.finish(EndReason::Completed).await;
            ("completed".to_string(), text)
        }
        (Err(e), None) => {
            sup.finish(EndReason::Error).await;
            ("error".to_string(), e.to_string())
        }
    };

    if let Some(f) = fanout {
        f.abort();
    }

    let mut branch = sup.branch.clone();
    let mut wt_path = sup.worktree_path.clone().map(|p| p.display().to_string());
    let mut output = output;
    // A worktree the child left untouched is removed with its branch; one
    // with work stays, and the parent is told how to merge it.
    if let (Some(path), Some(base)) = (sup.worktree_path.clone(), sup.base_branch.clone()) {
        let mgr = crate::worktree::WorktreeManager::new(&cfg.workspace_root);
        if mgr.has_work(&path, &base) {
            // Commit it on the sub-agent's branch so nothing is lost and the
            // user can merge it in one step.
            let task_line: String = cfg
                .task
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(60)
                .collect();
            if let Err(e) = mgr.commit_pending(&path, &format!("dcode-ai sub-agent: {task_line}")) {
                tracing::warn!("could not commit sub-agent work: {e}");
            }
            let (files, insertions, deletions) = mgr.branch_summary(&path, &base);
            output.push_str(&format!(
                "\n\n[worktree] The changes are on branch {} ({} file(s), +{insertions} -{deletions}); \
                 the user is asked whether to merge them. Don't merge them yourself.",
                branch.as_deref().unwrap_or("?"),
                files.len(),
            ));
            if let (Some(tx), Some(b)) = (&event_tx, branch.clone()) {
                let _ = tx
                    .send(AgentEvent::SubagentChanges {
                        child_session_id: child_id.clone(),
                        task: cfg.task.clone(),
                        branch: b,
                        base_branch: base.clone(),
                        worktree_path: path.clone(),
                        files,
                        insertions,
                        deletions,
                    })
                    .await;
            }
        } else if mgr.remove_worktree(&child_id, true).is_ok() {
            named_hook(
                &cfg.config,
                "worktree_remove",
                json!({
                    "session_id": cfg.parent_session_id,
                    "child_session_id": child_id,
                    "path": wt_path,
                    "branch": branch,
                }),
            )
            .await;
            wt_path = None;
            branch = None;
        }
    }

    Ok(ChildSessionResult {
        child_session_id: child_id,
        status,
        output,
        workspace: sup.workspace_root.display().to_string(),
        branch,
        worktree_path: wt_path,
    })
}

/// Run the hooks for a named event from `config`, best effort.
async fn named_hook(config: &DcodeAiConfig, event: &'static str, payload: serde_json::Value) {
    let runner = HookRunner::new(config.hooks.clone());
    let kind = HookEventKind::Named(event);
    if runner.listens(kind) {
        runner.run_best_effort(kind, None, &payload).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_manager::ContextManager;
    use dcode_ai_common::message::{Message, MessageToolCall, Role};

    #[test]
    fn a_fork_gets_the_conversation_without_the_call_in_flight() {
        let call = |id: &str| MessageToolCall {
            id: id.into(),
            name: "spawn_subagent".into(),
            arguments: serde_json::json!({}),
        };
        let mut asked = Message::assistant_with_tool_calls("", vec![call("t1")]);
        asked.provider_blocks = Some(vec![serde_json::json!({"type": "thinking"})]);
        let msgs = vec![
            Message::system("sys"),
            Message::user("fix login"),
            asked,
            Message::tool("t1", "done"),
            Message::assistant_with_tool_calls("forking", vec![call("t2")]),
        ];
        let h = fork_history(&msgs);
        assert_eq!(h.len(), 3, "system and the in-flight call dropped");
        assert_eq!(h[0].role, Role::User);
        assert!(h.iter().all(|m| m.provider_blocks.is_none()));
        assert_eq!(h[2].role, Role::Tool);
    }

    #[test]
    fn an_agent_file_cannot_raise_its_mode_above_the_parents() {
        use dcode_ai_common::config::PermissionMode as M;
        assert_eq!(cap_mode(M::BypassPermissions, M::Auto), M::Auto);
        assert_eq!(cap_mode(M::Plan, M::Auto), M::Plan);
        assert_eq!(cap_mode(M::AcceptEdits, M::Auto), M::AcceptEdits);
        assert_eq!(cap_mode(M::Auto, M::Plan), M::Plan);
    }

    #[test]
    fn compaction_fallback_summary_uses_default_when_empty() {
        let summary = build_compaction_fallback_summary(&[]);
        assert_eq!(
            summary,
            "Earlier conversation context was compacted due to token limits."
        );
    }

    #[test]
    fn compaction_fallback_summary_prefers_message_summary() {
        let summary = build_compaction_fallback_summary(&[
            Message::user("Need to fix context overflow"),
            Message::assistant("Auto-compact before the next model request."),
        ]);
        assert!(summary.contains("Need to fix context overflow"));
        assert!(summary.contains("Auto-compact before the next model request."));
    }

    #[test]
    fn empty_summary_triggers_extractive_fallback() {
        let msgs = vec![
            Message::user("What files are in the project?"),
            Message::assistant("There are 50 Rust source files across 4 crates."),
            Message::user("Run the tests"),
            Message::assistant("All tests passed."),
        ];
        let fallback = build_compaction_fallback_summary(&msgs);
        assert!(
            !fallback.trim().is_empty(),
            "fallback summary must not be empty when messages are provided"
        );
        assert!(
            fallback.contains("files") || fallback.contains("project"),
            "fallback should contain content from messages"
        );
    }

    #[test]
    fn empty_messages_fallback_uses_default_message() {
        let fallback = build_compaction_fallback_summary(&[]);
        assert_eq!(
            fallback,
            "Earlier conversation context was compacted due to token limits."
        );
    }

    #[test]
    fn artifacts_capture_files_commands_and_errors() {
        let messages = vec![
            Message::assistant_with_tool_calls(
                "edit it",
                vec![MessageToolCall {
                    id: "1".into(),
                    name: "edit_file".into(),
                    arguments: json!({"path": "src/main.rs", "old_text": "a", "new_text": "b"}),
                }],
            ),
            Message::assistant_with_tool_calls(
                "run tests",
                vec![MessageToolCall {
                    id: "2".into(),
                    name: "execute_bash".into(),
                    arguments: json!({"command": "cargo test --workspace"}),
                }],
            ),
            Message::tool("2", "error[E0599]: no method named `foo`"),
        ];

        let artifacts = extract_session_artifacts(&messages);
        assert!(artifacts.contains("src/main.rs"), "files: {artifacts}");
        assert!(
            artifacts.contains("cargo test --workspace"),
            "commands: {artifacts}"
        );
        assert!(artifacts.contains("error[E0599]"), "errors: {artifacts}");

        // And the full fallback nests these under the artifacts header.
        let full = build_compaction_fallback_summary(&messages);
        assert!(full.contains("## Preserved Artifacts"));
    }

    #[test]
    fn compaction_preview_uses_preserved_artifact_summary_without_mutating() {
        let context_manager = ContextManager::with_default_config("MiniMax-M2.5".into());
        let messages = vec![
            Message::user("edit src/main.rs"),
            Message {
                role: Role::Assistant,
                content: dcode_ai_common::message::MessageContent::Text("running tests".into()),
                tool_call_id: None,
                tool_calls: Some(vec![MessageToolCall {
                    id: "call-1".into(),
                    name: "execute_bash".into(),
                    arguments: json!({"command": "cargo test -p dcode-ai-runtime"}),
                }]),
                reasoning_content: None,
                provider_blocks: None,
            },
            Message::tool("call-1", "error[E0425]: cannot find value"),
        ];
        let before_count = messages.len();

        let preview = build_compaction_preview_summary(&context_manager, &messages);

        assert_eq!(messages.len(), before_count);
        assert!(preview.contains("## Preserved Artifacts"), "{preview}");
        assert!(preview.contains("src/main.rs"), "{preview}");
        assert!(
            preview.contains("cargo test -p dcode-ai-runtime"),
            "{preview}"
        );
        assert!(preview.contains("error[E0425]"), "{preview}");
    }

    #[test]
    fn compaction_preview_empty_session_uses_default_message() {
        let context_manager = ContextManager::with_default_config("MiniMax-M2.5".into());
        let messages = vec![Message::system("system prompt")];

        assert_eq!(
            build_compaction_preview_summary(&context_manager, &messages),
            "Earlier conversation context was compacted due to token limits."
        );
    }

    #[test]
    fn explorers_read_only_on_the_cheap_model() {
        let mut config = DcodeAiConfig::default();
        config.provider.default = dcode_ai_common::config::ProviderKind::Anthropic;
        config.model.subagent_model = Some("sonnet".into());
        let cfg = |explore| ChildSessionConfig {
            parent_session_id: "p".into(),
            task: "find it".into(),
            agent: None,
            workspace_root: PathBuf::from("/w"),
            config: config.clone(),
            parent_summary: String::new(),
            use_worktree: false,
            focus_files: Vec::new(),
            explore,
            parent_mode: Some(dcode_ai_common::config::PermissionMode::Auto),
            child_id: None,
            approval: None,
            browser_task: false,
            resume: false,
            fork_messages: None,
            model: None,
            registry: None,
        };
        let (mode, model) = child_mode_and_model(&cfg(true));
        assert_eq!(mode, dcode_ai_common::config::PermissionMode::Plan);
        assert!(model.unwrap().contains("haiku"));
        let (mode, model) = child_mode_and_model(&cfg(false));
        assert_eq!(mode, dcode_ai_common::config::PermissionMode::Auto);
        assert_eq!(model.as_deref(), Some("sonnet"));
        // A browser task uses its own model when one is set.
        let mut browser = cfg(false);
        browser.browser_task = true;
        assert_eq!(child_mode_and_model(&browser).1.as_deref(), Some("sonnet"));
        browser.config.harness.browser_task_model = Some("haiku".into());
        assert_eq!(child_mode_and_model(&browser).1.as_deref(), Some("haiku"));
        // The call's own model wins over subagent_model (best of N).
        let mut asked = cfg(false);
        asked.model = Some("opus".into());
        assert_eq!(child_mode_and_model(&asked).1.as_deref(), Some("opus"));
    }

    #[test]
    fn children_follow_the_parent_mode_without_prompts() {
        use dcode_ai_common::config::PermissionMode as M;
        assert_eq!(child_permission_mode(M::Plan), M::Plan);
        assert_eq!(child_permission_mode(M::Default), M::Auto);
        assert_eq!(child_permission_mode(M::AcceptEdits), M::Auto);
        assert_eq!(child_permission_mode(M::Auto), M::Auto);
        assert_eq!(child_permission_mode(M::DontAsk), M::DontAsk);
        assert_eq!(
            child_permission_mode(M::BypassPermissions),
            M::BypassPermissions
        );
    }

    #[test]
    fn looks_like_path_filters_noise() {
        assert!(looks_like_path("src/main.rs"));
        assert!(looks_like_path("crates/core/src/cost.rs"));
        assert!(!looks_like_path("https://example.com/x.html"));
        assert!(!looks_like_path("justtext"));
        assert!(!looks_like_path("a/b")); // no extension
    }
}
