use crate::ipc_pending::{ApprovalPendingMap, QuestionPendingMap};
use dcode_ai_common::config::{DcodeAiConfig, PermissionMode};
use dcode_ai_common::event::{AgentEvent, EndReason, QuestionSelection};
use dcode_ai_common::session::{OrchestrationContext, SessionSnapshot};
use dcode_ai_core::approval::{ApprovalHandler, ApprovalVerdict};
use dcode_ai_core::provider::ProviderError;
use dcode_ai_core::tools::spawn_subagent::SpawnRequest;
use dcode_ai_runtime::ipc::IpcHandle;
use dcode_ai_runtime::supervisor::{Supervisor, SupervisorConfig, SupervisorHandle};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc;

/// Resolve a pending `ask_question` without going through `SessionRuntime` (e.g. TUI side task
/// while `run_turn` is blocked waiting on the same question).
pub fn dispatch_question_answer(
    qp: &Option<QuestionPendingMap>,
    question_id: &str,
    selection: QuestionSelection,
) -> bool {
    let Some(qp) = qp else {
        return false;
    };
    let Ok(mut m) = qp.lock() else {
        return false;
    };
    let Some(tx) = m.remove(question_id) else {
        return false;
    };
    tx.send(selection).is_ok()
}

/// Resolve a pending approval without going through the main command loop.
pub fn dispatch_tool_approval(
    approvals: &Option<ApprovalPendingMap>,
    call_id: &str,
    verdict: ApprovalVerdict,
) -> bool {
    let Some(approvals) = approvals else {
        return false;
    };
    let Ok(mut map) = approvals.lock() else {
        return false;
    };
    let Some(tx) = map.remove(call_id) else {
        return false;
    };
    tx.send(verdict).is_ok()
}

/// Thin CLI wrapper around the runtime `Supervisor`.
/// Keeps the same public API so existing CLI code (repl, main) works unchanged.
pub struct SessionRuntime {
    supervisor: Supervisor,
    handle: Option<SupervisorHandle>,
    question_pending: Option<QuestionPendingMap>,
    config: DcodeAiConfig,
    /// Shared map of pending tool-call approvals. Stored so `request_cancel()`
    /// can deny all pending approvals immediately instead of letting the
    /// approval handler block for up to 300 seconds.
    ipc_approval_pending: Option<ApprovalPendingMap>,
    /// Sub-agents launch in the background by default (the TUI turns it on).
    background_subagents: bool,
    /// Conversation snapshot `/btw` answers from (shared with the TUI).
    btw: Option<crate::tui::btw::BtwHandle>,
}

impl SessionRuntime {
    pub fn take_event_rx(&mut self) -> Option<tokio::sync::mpsc::Receiver<AgentEvent>> {
        self.handle.as_mut()?.take_event_rx()
    }

    pub fn socket_path(&self) -> Option<std::path::PathBuf> {
        self.supervisor.socket_path()
    }

    pub fn event_log_path(&self) -> std::path::PathBuf {
        self.supervisor.event_log_path()
    }

    pub async fn run_turn(&mut self, prompt: &str) -> Result<String, ProviderError> {
        self.snapshot_for_btw(Some(prompt));
        let result = self.supervisor.run_turn(prompt).await;
        self.snapshot_for_btw(None);
        result
    }

    pub async fn run_turn_with_images(
        &mut self,
        prompt: &str,
        attachments: Vec<dcode_ai_common::message::ImageAttachment>,
    ) -> Result<String, ProviderError> {
        self.snapshot_for_btw(Some(prompt));
        let result = self
            .supervisor
            .run_turn_with_images(prompt, &attachments)
            .await;
        self.snapshot_for_btw(None);
        result
    }

    /// Share `/btw`'s snapshot slot with the TUI and fill it now.
    pub fn set_btw_handle(&mut self, handle: crate::tui::btw::BtwHandle) {
        self.btw = Some(handle);
        self.snapshot_for_btw(None);
    }

    /// Refresh what `/btw` answers from; `pending` is a prompt about to run.
    fn snapshot_for_btw(&self, pending: Option<&str>) {
        let Some(handle) = &self.btw else {
            return;
        };
        let mut messages = self.supervisor.snapshot_messages();
        if let Some(p) = pending {
            messages.push(dcode_ai_common::message::Message::user(p));
        }
        if let Ok(mut slot) = handle.lock() {
            *slot = Some(crate::tui::btw::BtwContext {
                config: self.config.clone(),
                model: self.supervisor.model.clone(),
                workspace: self.supervisor.workspace_root.clone(),
                messages,
            });
        }
    }

    pub async fn finish(&mut self, reason: EndReason) {
        self.supervisor.finish(reason).await;
    }

    pub async fn save(&self) -> Result<(), String> {
        self.supervisor.save().await
    }

    pub fn take_ipc_handle(&mut self) -> Option<IpcHandle> {
        self.handle.as_mut()?.take_ipc_handle()
    }

    /// The map the session's approval handler waits on. Asking again (after
    /// `/resume` already moved it out of the handle) returns the same map.
    pub fn take_ipc_approval_pending(&mut self) -> Option<ApprovalPendingMap> {
        if let Some(map) = self.handle.as_mut().and_then(|h| h.take_approval_pending()) {
            self.ipc_approval_pending = Some(map);
        }
        self.ipc_approval_pending.clone()
    }

    /// Pending `ask_question` resolvers (same map the runtime tool waits on).
    pub fn question_pending(&self) -> Option<QuestionPendingMap> {
        self.question_pending.clone()
    }

    /// Submit an answer for the current interactive question (TUI / REPL).
    pub fn submit_question_answer(&self, question_id: &str, selection: QuestionSelection) -> bool {
        dispatch_question_answer(&self.question_pending, question_id, selection)
    }

    /// Accept the model's suggested answer when exactly one question is pending.
    pub fn submit_suggested_answer(&self) -> bool {
        let Some(ref qp) = self.question_pending else {
            return false;
        };
        let Ok(mut m) = qp.lock() else {
            return false;
        };
        let keys: Vec<String> = m.keys().cloned().collect();
        if keys.len() != 1 {
            return false;
        }
        let id = keys[0].clone();
        let Some(tx) = m.remove(&id) else {
            return false;
        };
        tx.send(QuestionSelection::Suggested).is_ok()
    }

    /// The agent's background shell jobs (`run_background`).
    pub fn background_jobs(&self) -> dcode_ai_core::tools::background_exec::BackgroundJobs {
        self.supervisor.background_jobs()
    }

    pub fn session_id(&self) -> &str {
        self.supervisor.session_id()
    }

    pub fn session_name(&self) -> Option<&str> {
        self.supervisor.session_name()
    }

    pub fn model(&self) -> &str {
        &self.supervisor.model
    }

    pub fn workspace_root(&self) -> &std::path::Path {
        &self.supervisor.workspace_root
    }

    pub fn take_spawn_rx(&mut self) -> Option<mpsc::Receiver<SpawnRequest>> {
        self.handle.as_mut()?.take_spawn_rx()
    }

    pub fn messages(&self) -> &[dcode_ai_common::message::Message] {
        &self.supervisor.agent().messages
    }

    /// Estimated context use by part (~4 characters per token), and the
    /// provider's own count for the last request.
    pub fn context_breakdown(&self) -> crate::repl::ContextBreakdown {
        use dcode_ai_common::message::Role;
        let est = |chars: usize| (chars as u64).div_ceil(4);
        let agent = self.supervisor.agent();
        let mut b = crate::repl::ContextBreakdown::default();
        for m in &agent.messages {
            let text = m.content.to_summary_text();
            let n = text.chars().count()
                + m.tool_calls
                    .as_ref()
                    .map(|c| serde_json::to_string(c).map(|s| s.len()).unwrap_or(0))
                    .unwrap_or(0);
            if dcode_ai_runtime::context_manager::is_summary(m) {
                b.summary += est(n);
            } else if m.role == Role::System {
                // The skills list is part of the system prompt.
                let skills = text
                    .find("Available Skills:")
                    .map(|i| {
                        let rest = &text[i..];
                        rest.find("\n\n").unwrap_or(rest.len())
                    })
                    .unwrap_or(0);
                b.skills += est(skills);
                b.system += est(n.saturating_sub(skills));
            } else {
                b.conversation += est(n);
            }
        }
        for d in agent.tools.definitions() {
            let n = est(d.name.len() + d.description.len() + d.parameters.to_string().len());
            if d.name.starts_with("mcp__") {
                b.mcp_tools += n;
            } else {
                b.tools += n;
            }
        }
        b.measured = agent.last_prompt_tokens();
        let budget = self.supervisor.context_budget();
        b.window = budget.window as u64;
        b.compact_at = budget.compact_at() as u64;
        b.prune_at = budget.prune_at() as u64;
        b.turn_at = budget.mid_turn_compact_at() as u64;
        b.full_window =
            dcode_ai_runtime::model_limits::detect_context_window(&self.supervisor.model) as u64;
        b
    }

    /// A note for the model with the next prompt.
    pub fn add_turn_note(&mut self, note: String) {
        self.supervisor.add_turn_note(note);
    }

    /// Load a deferred tool now (e.g. the browser for a connected app).
    pub fn activate_tool(&mut self, name: &str) -> bool {
        self.supervisor.activate_tool(name)
    }

    /// The session's background sub-agents.
    pub fn workflow_runs(&self) -> dcode_ai_core::tools::workflow_runs::WorkflowRuns {
        self.supervisor.workflow_runs()
    }

    /// See [`dcode_ai_runtime::supervisor::Supervisor::start_helper`].
    pub fn start_helper(&self, resume: Option<String>, task: String) -> Option<String> {
        self.supervisor.start_helper(resume, task)
    }

    pub fn background_agents(&self) -> dcode_ai_core::tools::spawn_subagent::BackgroundAgents {
        self.supervisor.background_agents()
    }

    /// `/context window full|200k|<n>|default` for this session.
    pub fn set_window_override(&mut self, w: Option<dcode_ai_common::config::WindowSetting>) {
        self.supervisor.set_window_override(w);
    }

    /// Where the `user_index_from_end`-th user message (0 = most recent) of
    /// the whole conversation is — in the current history, or, from before
    /// a compaction, in an archived epoch. The message text is verified so a
    /// transcript/history divergence fails loudly instead of rewinding the
    /// wrong spot.
    fn locate_user_message(
        &self,
        user_index_from_end: usize,
        expected_text: &str,
    ) -> Result<RewindPoint, String> {
        use dcode_ai_common::message::{Message, Role};
        let agent = self.supervisor.agent();
        let users = |messages: &[Message], upto: usize| -> Vec<usize> {
            messages[..upto.min(messages.len())]
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m.role, Role::User))
                .map(|(i, _)| i)
                .collect()
        };
        let current = users(&agent.messages, agent.messages.len());
        if user_index_from_end < current.len() {
            let pos = current[current.len() - 1 - user_index_from_end];
            check_rewind_text(&agent.messages[pos], expected_text)?;
            return Ok(RewindPoint {
                epoch: agent.history_epoch(),
                pos,
                archived: None,
            });
        }
        // Older: walk the archived epochs, newest first. Each one's last
        // `kept` messages live on in the next, so only those before count.
        let mut left = user_index_from_end - current.len();
        let mut epoch = agent.history_epoch();
        while epoch > 0 {
            epoch -= 1;
            let Some((messages, kept)) = agent.archived_history(epoch) else {
                break;
            };
            let own = users(&messages, messages.len().saturating_sub(kept));
            if left < own.len() {
                let pos = own[own.len() - 1 - left];
                check_rewind_text(&messages[pos], expected_text)?;
                return Ok(RewindPoint {
                    epoch,
                    pos,
                    archived: Some(messages),
                });
            }
            left -= own.len();
        }
        Err("that message is no longer in the model context (history was compacted)".into())
    }

    /// Rewind to just before the `user_index_from_end`-th user message:
    /// the conversation (drop that message and everything after), the files
    /// edited since (restored from turn snapshots), or both. Works across
    /// compactions: the history from before one is kept on disk. Returns
    /// the number of files restored.
    /// The files a code rewind to before that message would change, as
    /// `relative/path  +3 −10` lines.
    pub fn rewind_preview(
        &self,
        user_index_from_end: usize,
        expected_text: &str,
    ) -> Result<Vec<String>, String> {
        let point = self.locate_user_message(user_index_from_end, expected_text)?;
        let root = self.supervisor.workspace_root.clone();
        Ok(self
            .supervisor
            .agent()
            .rewind_preview_at(point.epoch, point.pos)
            .into_iter()
            .map(|(p, what)| {
                let rel = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
                format!("{rel}  {what}")
            })
            .collect())
    }

    pub fn rewind_to_user_message(
        &mut self,
        user_index_from_end: usize,
        expected_text: &str,
        scope: crate::tui::state::RewindScope,
    ) -> Result<(usize, Option<String>), String> {
        let point = self.locate_user_message(user_index_from_end, expected_text)?;
        let mut restored = 0;
        let mut page = None;
        if scope.code() {
            restored = self
                .supervisor
                .agent_mut()
                .rewind_files_to_at(point.epoch, point.pos)?;
            if point.archived.is_none() {
                // Back to the page that was open then (a form already
                // submitted to a site can't be taken back).
                page = self.supervisor.agent().page_at_message(point.pos);
            }
        }
        if scope.conversation() {
            let agent = self.supervisor.agent_mut();
            match point.archived {
                None => agent.messages.truncate(point.pos),
                Some(mut messages) => {
                    messages.truncate(point.pos);
                    agent.restore_archived_history(point.epoch, messages);
                }
            }
            if let Some(tx) = self.supervisor.agent().event_sender() {
                let _ = tx.try_send(dcode_ai_common::event::AgentEvent::ConversationRewound {
                    user_messages_dropped: user_index_from_end + 1,
                });
            }
        }
        Ok((restored, page))
    }

    pub fn set_model(&mut self, model: impl Into<String>) {
        let model = model.into();
        self.supervisor.model = model.clone();
        self.supervisor.agent_mut().model = model;
        // The side chat answers with the model in use now, not the one
        // from the last turn.
        self.snapshot_for_btw(None);
    }

    pub fn permission_mode(&self) -> PermissionMode {
        self.supervisor.agent().approval.mode()
    }

    pub fn set_permission_mode(&mut self, mode: PermissionMode) {
        if let Ok(mut change) = self.step_change().lock() {
            change.mode = None;
        }
        self.supervisor.agent_mut().approval.set_mode(mode);
    }

    pub fn set_background_subagents(&mut self, on: bool) {
        self.background_subagents = on;
        self.supervisor.set_background_subagents(on);
    }

    pub fn goal_cell(&self) -> dcode_ai_runtime::goal::GoalCell {
        self.supervisor.goal_cell()
    }

    pub fn usage_breakdown(&self) -> (u64, u64, u64, u64, f64) {
        self.supervisor.usage_breakdown()
    }

    pub fn pins(&self) -> Vec<String> {
        self.supervisor.pins()
    }

    pub fn set_pins(&mut self, pins: &[String]) {
        self.supervisor.set_pins(pins);
    }

    pub fn cost_budget(&self) -> f64 {
        self.supervisor.cost_budget()
    }

    pub fn set_cost_budget(&self, usd: f64) {
        self.supervisor.set_cost_budget(usd);
    }

    pub fn cold_requests(&self) -> (u64, u64) {
        self.supervisor.cold_requests()
    }

    pub fn tokens_processed(&self) -> u64 {
        self.supervisor.tokens_processed()
    }

    pub fn tokens_used(&self) -> u64 {
        self.supervisor.tokens_used()
    }

    /// Add or remove a permission rule in the live session.
    pub fn set_permission_rule(&mut self, kind: &str, rule: &str, present: bool) {
        self.supervisor
            .agent_mut()
            .approval
            .set_rule(kind, rule, present);
    }

    /// Live rules: `(kind, rule, origin)`, plus session approvals.
    pub fn permission_rules(&self) -> Vec<(String, String, String)> {
        let approval = &self.supervisor.agent().approval;
        let p = approval.permissions();
        let mut out = Vec::new();
        for (kind, list) in [("allow", &p.allow), ("ask", &p.ask), ("deny", &p.deny)] {
            for r in list {
                out.push((kind.to_string(), r.clone(), "settings".to_string()));
            }
        }
        for (kind, list) in [
            ("allow", &p.policy.allow),
            ("ask", &p.policy.ask),
            ("deny", &p.policy.deny),
        ] {
            for (r, origin) in list {
                out.push((kind.to_string(), r.clone(), origin.clone()));
            }
        }
        for r in &approval.session_allow {
            out.push(("allow".into(), r.clone(), "this session".into()));
        }
        out
    }

    /// Sender into this session's event stream (sub-agent activity).
    pub fn event_sender(
        &self,
    ) -> Option<tokio::sync::mpsc::Sender<dcode_ai_common::event::AgentEvent>> {
        self.supervisor.agent().event_sender()
    }

    /// Run the hooks for a named event (`cwd_changed`, `setup`, …).
    pub async fn fire_hook(&self, event: &'static str, payload: serde_json::Value) {
        self.supervisor.fire_hook(event, payload).await
    }

    /// Re-read MCP servers and hooks (plugins changed) into the live session.
    pub async fn reload_extensions(&mut self) -> Result<String, String> {
        self.supervisor.reload_extensions().await
    }

    /// Session-scoped allow patterns (to restore after a temporary grant).
    pub fn session_allows(&self) -> Vec<String> {
        self.supervisor.agent().approval.session_allow.clone()
    }

    pub fn set_session_allows(&mut self, patterns: Vec<String>) {
        self.supervisor.agent_mut().approval.session_allow = patterns;
    }

    pub fn add_session_allow_pattern(&mut self, pattern: String) {
        self.supervisor
            .agent_mut()
            .approval
            .add_session_allow(pattern);
    }

    pub fn request_cancel(&self) {
        self.supervisor.request_cancel();
        // Also deny all pending approvals so the approval handler doesn't
        // block for up to 300 seconds while the cancel flag goes unchecked.
        if let Some(ref map) = self.ipc_approval_pending
            && let Ok(mut m) = map.lock()
        {
            for (_, tx) in m.drain() {
                let _ = tx.send(ApprovalVerdict::Denied);
            }
        }
    }

    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        self.supervisor.cancel_handle()
    }

    pub fn mcp_tool_count(&self, name: &str) -> usize {
        self.supervisor.mcp_tool_count(name)
    }

    pub async fn disconnect_mcp_server(&mut self, name: &str) {
        self.supervisor.disconnect_mcp_server(name).await
    }

    pub async fn reconnect_mcp_server(&mut self, name: &str) -> Result<usize, String> {
        self.supervisor.reconnect_mcp_server(name).await
    }

    pub fn steer_handle(&self) -> dcode_ai_core::agent::SteerInbox {
        self.supervisor.steer_handle()
    }

    /// See [`dcode_ai_core::agent::AgentLoop::step_change`].
    pub fn step_change(&self) -> dcode_ai_core::agent::StepChangeSlot {
        self.supervisor.agent().step_change()
    }

    /// Point this session's cancel flag and steer inbox at ones the TUI holds.
    pub fn adopt_turn_handles(
        &mut self,
        cancel: Arc<AtomicBool>,
        steer: dcode_ai_core::agent::SteerInbox,
    ) {
        self.supervisor
            .agent_mut()
            .adopt_turn_handles(cancel, steer);
    }

    pub fn event_tx(&self) -> Option<tokio::sync::mpsc::Sender<AgentEvent>> {
        self.supervisor.event_tx()
    }

    pub fn mcp_manager(&self) -> &Arc<dcode_ai_core::tools::mcp::McpConnectionManager> {
        self.supervisor.mcp_manager()
    }

    pub async fn list_session_ids(&self) -> Result<Vec<String>, String> {
        let store = dcode_ai_runtime::session_store::SessionStore::new(
            self.workspace_root().join(&self.config.session.history_dir),
        );
        store.list().await.map_err(|err| err.to_string())
    }

    pub async fn cleanup_empty_sessions(&self) -> Result<Vec<String>, String> {
        let store = dcode_ai_runtime::session_store::SessionStore::new(
            self.workspace_root().join(&self.config.session.history_dir),
        );
        dcode_ai_runtime::supervisor::cleanup_empty_sessions(&store).await
    }

    pub fn config(&self) -> &DcodeAiConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut DcodeAiConfig {
        &mut self.config
    }

    /// Replace merged config and rebuild the provider (fails if API key missing, etc.).
    pub fn apply_dcode_ai_config(&mut self, config: DcodeAiConfig) -> Result<(), ProviderError> {
        self.supervisor.apply_dcode_ai_config(config.clone())?;
        dcode_ai_common::config::set_per_token_billing(config.bills_per_token());
        self.config = config;
        // A provider switch reaches the side chat at once (it kept asking
        // Copilot for the Claude model of the last turn).
        self.snapshot_for_btw(None);
        Ok(())
    }

    /// Sync the current config into the supervisor and rebuild the system prompt
    /// in place (e.g. after `/personality`). No provider rebuild.
    pub fn refresh_system_prompt(&mut self) {
        self.supervisor.refresh_system_prompt(self.config.clone());
    }

    /// What an `--unattended` run refused because it needed approval.
    pub fn refused(&self) -> Vec<String> {
        self.supervisor.agent().approval.refused()
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.supervisor.snapshot()
    }

    /// Swap the tool called `tool.definition().name` for `tool` (e.g. the
    /// editor-backed file tools of an ACP session).
    pub fn replace_tool(&mut self, tool: Box<dyn dcode_ai_core::tools::ToolExecutor>) {
        let name = tool.definition().name;
        let tools = &mut self.supervisor.agent_mut().tools;
        tools.retain_by_name(|n| n != name);
        tools.register(tool);
    }

    /// One tool-less request to the session's model; returns the reply.
    pub async fn complete_text(&self, prompt: &str) -> Result<String, String> {
        self.supervisor.complete_text(prompt).await
    }

    /// `/compact [focus]`: replace the conversation with a model summary.
    pub async fn compact_now(
        &mut self,
        focus: Option<&str>,
    ) -> Result<(usize, usize, String), String> {
        self.supervisor.compact_now(focus).await
    }

    /// Whether a keep-warm refresh is due now.
    pub fn cold_cache(&self) -> Option<(u64, Option<f64>)> {
        self.supervisor.cold_cache()
    }

    pub fn keep_warm_due(&self, user_present: bool) -> bool {
        self.supervisor.keep_warm_due(user_present)
    }

    /// Refresh the prompt cache now.
    pub async fn keep_warm(&mut self) -> Option<dcode_ai_core::provider::KeepWarm> {
        self.supervisor.keep_warm().await
    }

    /// Whether an idle compaction is due now.
    pub fn idle_compaction_due(&self) -> bool {
        self.supervisor.idle_compaction_due()
    }

    /// Compact while idle; context size before and after.
    pub async fn idle_compact(&mut self) -> Option<(usize, usize)> {
        self.supervisor.idle_compact().await
    }

    pub fn compact_summary(&self) -> String {
        self.supervisor.compact_summary()
    }

    pub fn compaction_preview(&self) -> String {
        self.supervisor.compaction_preview()
    }

    pub fn set_session_summary(&mut self, summary: Option<String>) {
        self.supervisor.set_session_summary(summary);
    }

    pub fn set_session_name(&mut self, name: Option<String>) {
        self.supervisor.set_session_name(name);
    }

    pub fn undo_last_turn(&mut self) -> Result<Option<String>, String> {
        self.supervisor.undo_last_turn()
    }

    pub fn redo_last_turn(&mut self) -> Result<Option<String>, String> {
        self.supervisor.redo_last_turn()
    }

    pub async fn append_memory_note(
        &self,
        kind: &str,
        content: Option<String>,
    ) -> Result<(), String> {
        self.supervisor.append_memory_note(kind, content).await
    }

    pub fn memory_store_path(&self) -> std::path::PathBuf {
        self.supervisor.memory_store_path()
    }

    /// Start a fresh session: save the current one, generate a new ID, clear messages.
    pub async fn new_session(&mut self) -> Result<(), String> {
        self.supervisor.finish(EndReason::Completed).await;
        self.supervisor.save().await?;
        self.supervisor.reset_for_new_session();
        Ok(())
    }

    /// Fork the current session: save the original, then continue with the same
    /// conversation under a new session ID. Returns the new ID.
    pub async fn fork_session(&mut self) -> Result<String, String> {
        self.supervisor.save().await?;
        let new_id = self.supervisor.fork_session();
        self.supervisor.save().await?;
        Ok(new_id)
    }

    /// Snapshot conversation messages for an ephemeral `/side` aside.
    pub fn snapshot_messages(&self) -> Vec<dcode_ai_common::message::Message> {
        self.supervisor.snapshot_messages()
    }

    /// Restore messages captured by [`Self::snapshot_messages`], discarding the
    /// aside (returning to the main thread).
    pub fn restore_messages(&mut self, messages: Vec<dcode_ai_common::message::Message>) {
        self.supervisor.restore_messages(messages);
    }

    /// Write a line to an interactive_exec session's stdin (local — the text
    /// never reaches the model). Used by `/input` for e.g. sudo passwords.
    pub fn interactive_write(&self, id: u32, text: &str) -> Result<(), String> {
        self.supervisor.interactive_write(id, text)
    }

    /// List active interactive sessions as `(id, running, command)`.
    pub fn interactive_sessions(&self) -> Vec<(u32, bool, String)> {
        self.supervisor.interactive_sessions()
    }

    /// Save the current session and swap in a resumed one in-process.
    pub async fn resume_in_process(
        &mut self,
        session_id: &str,
        safe_mode: bool,
        interactive_approvals: bool,
        approval_handler: Option<Arc<dyn dcode_ai_core::approval::ApprovalHandler>>,
    ) -> Result<(), ProviderError> {
        // Preserve session-scoped allow patterns (e.g. startup-approve-all `*`)
        // so they survive across session resume boundaries.
        let old_allow = self.supervisor.agent().approval.session_allow.clone();
        let mode = self.permission_mode();

        let _ = self.supervisor.save().await;
        self.supervisor.finish(EndReason::Completed).await;

        let mut new_runtime = build_resumed_session_runtime(
            self.config.clone(),
            &self.supervisor.workspace_root.clone(),
            safe_mode,
            interactive_approvals,
            session_id,
            approval_handler,
        )
        .await?;

        // Carry over session-scoped allow patterns from the old supervisor.
        for pattern in old_allow {
            new_runtime.add_session_allow_pattern(pattern);
        }
        // Keep the permission mode the user chose (the footer shows it):
        // a fresh runtime would start in the config's default and ask again.
        new_runtime.set_permission_mode(mode);
        new_runtime.set_background_subagents(self.background_subagents);

        // Refresh the approval-pending map reference so the new supervisor's
        // pending approvals can be resolved on cancel.
        new_runtime.ipc_approval_pending = new_runtime
            .handle
            .as_mut()
            .and_then(|h| h.take_approval_pending());

        *self = new_runtime;
        Ok(())
    }

    /// Save the current session, then re-root the whole runtime to a different
    /// workspace directory (rebuilds tools/provider/MCP) and start a fresh
    /// session there. Used by `/project` switching.
    pub async fn reroot_in_process(
        &mut self,
        workspace_root: &Path,
        safe_mode: bool,
        interactive_approvals: bool,
        approval_handler: Option<Arc<dyn dcode_ai_core::approval::ApprovalHandler>>,
    ) -> Result<(), ProviderError> {
        // Preserve session-scoped allow patterns across the reroot.
        let old_allow = self.supervisor.agent().approval.session_allow.clone();
        let mode = self.permission_mode();

        let _ = self.supervisor.save().await;
        self.supervisor.finish(EndReason::Completed).await;

        // Re-layer config for the target workspace (global → project
        // `.dcode.toml` → local) so each project picks up its own settings.
        // Fall back to the current config if the new workspace has none.
        let config = DcodeAiConfig::load_for_workspace(workspace_root)
            .unwrap_or_else(|_| self.config.clone());

        let mut new_runtime = build_session_runtime(
            config,
            workspace_root,
            safe_mode,
            interactive_approvals,
            None,
            approval_handler,
            None,
        )
        .await?;

        // Carry over session-scoped allow patterns.
        for pattern in old_allow {
            new_runtime.add_session_allow_pattern(pattern);
        }
        new_runtime.set_permission_mode(mode);
        new_runtime.set_background_subagents(self.background_subagents);

        // Refresh the approval-pending map reference for cancel.
        new_runtime.ipc_approval_pending = new_runtime
            .handle
            .as_mut()
            .and_then(|h| h.take_approval_pending());

        *self = new_runtime;
        Ok(())
    }
}

pub async fn build_session_runtime(
    config: DcodeAiConfig,
    workspace_root: &Path,
    safe_mode: bool,
    interactive_approvals: bool,
    session_id: Option<String>,
    ipc_approval_handler: Option<Arc<dyn ApprovalHandler>>,
    orchestration_context: Option<OrchestrationContext>,
) -> Result<SessionRuntime, ProviderError> {
    dcode_ai_common::config::set_per_token_billing(config.bills_per_token());
    let approval_handler = ipc_approval_handler;

    let mut supervisor = Supervisor::create(SupervisorConfig {
        config: config.clone(),
        workspace_root: workspace_root.to_path_buf(),
        safe_mode,
        interactive_approvals,
        session_id,
        approval_handler,
        orchestration_context,
    })
    .await?;

    let mut handle = supervisor.take_handle();
    let question_pending = handle.take_question_pending();
    let approval_pending = handle.approval_pending_ref();
    Ok(SessionRuntime {
        supervisor,
        handle: Some(handle),
        question_pending,
        config,
        ipc_approval_pending: approval_pending,
        background_subagents: false,
        btw: None,
    })
}

pub async fn build_resumed_session_runtime(
    config: DcodeAiConfig,
    workspace_root: &Path,
    safe_mode: bool,
    interactive_approvals: bool,
    session_id: &str,
    approval_handler: Option<Arc<dyn ApprovalHandler>>,
) -> Result<SessionRuntime, ProviderError> {
    dcode_ai_common::config::set_per_token_billing(config.bills_per_token());
    let mut supervisor = Supervisor::resume(
        config.clone(),
        workspace_root,
        safe_mode,
        interactive_approvals,
        session_id,
        approval_handler,
    )
    .await?;
    let mut handle = supervisor.take_handle();
    let question_pending = handle.take_question_pending();
    let approval_pending = handle.approval_pending_ref();
    Ok(SessionRuntime {
        supervisor,
        handle: Some(handle),
        question_pending,
        config,
        ipc_approval_pending: approval_pending,
        background_subagents: false,
        btw: None,
    })
}

/// A user message to rewind to: its position in a history epoch, and that
/// epoch's archived messages when it's from before a compaction.
struct RewindPoint {
    epoch: u32,
    pos: usize,
    archived: Option<Vec<dcode_ai_common::message::Message>>,
}

/// The stored message may be an expanded form of what the transcript shows
/// (@file mentions inlined), so either direction of containment counts; a
/// `/command` line (shown as typed, sent expanded) is identified by its
/// position alone.
fn check_rewind_text(
    m: &dcode_ai_common::message::Message,
    expected_text: &str,
) -> Result<(), String> {
    use dcode_ai_common::message::{ContentPart, MessageContent};
    let actual = match &m.content {
        MessageContent::Text(t) => t.clone(),
        MessageContent::Parts(parts) => parts
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let a = actual.trim();
    let e = expected_text.trim();
    if !e.starts_with('/') && a != e && !a.contains(e) && !e.contains(a) {
        return Err("transcript and model history diverged — not rewinding".into());
    }
    Ok(())
}
