use crate::context_manager::{ContextManager, ContextManagerConfig, ContextStats};
use crate::ipc::{IpcHandle, IpcServer};
use crate::last_session::LastSessionStore;
use crate::memory_store::{MemoryNote, MemoryStore};
use crate::model_limits_api;
use crate::pty::PtyManager;
use crate::session_store::SessionStore;
use dcode_ai_common::config::DcodeAiConfig;
use dcode_ai_common::event::{
    AgentCommand, AgentEvent, EndReason, EventEnvelope, QuestionSelection,
};
use dcode_ai_common::message::{Message, MessageContent, Role};
use dcode_ai_common::session::{
    OrchestrationContext, SessionMeta, SessionSnapshot, SessionState, SessionStatus,
};
use dcode_ai_core::agent::AgentLoop;
use dcode_ai_core::approval::{ApprovalHandler, ApprovalPolicy, ApprovalVerdict};
use dcode_ai_core::harness::build_system_prompt;
use dcode_ai_core::hooks::{HookEventKind, HookRunner};
use dcode_ai_core::provider::ProviderError;
use dcode_ai_core::provider::factory::build_provider;
use dcode_ai_core::tools::AskQuestionTool;
use dcode_ai_core::tools::InvokeSkillTool;
use dcode_ai_core::tools::ToolRegistry;
use dcode_ai_core::tools::mcp::{LateServers, McpConnectionManager, load_mcp_tools_tolerant};
use dcode_ai_core::tools::spawn_subagent::{SpawnRequest, SpawnSubagentTool};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

pub mod session;
pub use self::session::*;
pub mod subagent;
pub use self::subagent::*;

pub type ApprovalPendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalVerdict>>>>;
pub type QuestionPendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<QuestionSelection>>>>;
pub(crate) type EventFanoutCallback = Box<dyn Fn(&EventEnvelope) + Send>;

/// Reusable runtime supervisor that owns session lifecycle, IPC, event fanout,
/// and command handling.
pub struct Supervisor {
    pub session_id: String,
    pub session_name: Option<String>,
    pub workspace_root: PathBuf,
    pub model: String,
    pub created_at: jiff::Timestamp,
    status: SessionStatus,
    pid: Option<u32>,
    socket_path: Option<PathBuf>,
    agent: AgentLoop,
    session_store: SessionStore,
    ipc_handle: Option<IpcHandle>,
    event_rx: Option<mpsc::Receiver<AgentEvent>>,
    approval_pending: Option<ApprovalPendingMap>,
    question_pending: Option<QuestionPendingMap>,
    spawn_rx: Option<mpsc::Receiver<SpawnRequest>>,
    /// Starts sidekicks (`start_helper`); `None` in safe mode.
    helper_spawn_tx: Option<mpsc::Sender<SpawnRequest>>,
    /// The session's `run_workflow` runs (`/workflows`).
    workflow_runs: dcode_ai_core::tools::workflow_runs::WorkflowRuns,
    worktree_path: Option<PathBuf>,
    branch: Option<String>,
    base_branch: Option<String>,
    parent_session_id: Option<String>,
    child_session_ids: Vec<String>,
    inherited_summary: Option<String>,
    spawn_reason: Option<String>,
    session_summary: Option<String>,
    orchestration: Option<OrchestrationContext>,
    config: DcodeAiConfig,
    hooks: Option<HookRunner>,
    context_manager: ContextManager,
    /// Failed or ineffective compactions in a row (shared with the agent's
    /// mid-turn compactor); at 3 automatic compaction stops.
    compaction_failures: Arc<std::sync::atomic::AtomicU32>,
    /// Old tool output was cleared since the last compaction.
    pruned_since_compaction: Arc<std::sync::atomic::AtomicBool>,
    /// Loaded from disk: never deleted as an empty session on exit.
    resumed: bool,
    interactive_handle: crate::interactive_exec::InteractiveExecHandle,
    preview_handle: crate::preview_tool::PreviewHandle,
    /// The agent's `run_background` jobs (for `/tasks`; stopped on finish).
    background_jobs: dcode_ai_core::tools::background_exec::BackgroundJobs,
    mcp_manager: Arc<McpConnectionManager>,
    /// MCP servers still connecting after startup; their tools are added at
    /// the start of the next turn once ready.
    /// Until when the first turn waits for `agent.late_mcp` (startup doesn't:
    /// the screen comes up at once, servers keep connecting meanwhile).
    mcp_wait_until: Option<tokio::time::Instant>,
    /// The session's `/goal`, shared with the `update_goal` tool.
    goal: crate::goal::GoalCell,
    background_default: Arc<std::sync::atomic::AtomicBool>,
    /// The session's cost budget (`/budget`), shared with its agent.
    cost_budget: dcode_ai_core::agent::CostBudget,
    /// `/context window …` for this session (over the config).
    window_override: Option<dcode_ai_common::config::WindowSetting>,
    /// Tools that became available late (behind `tool_search`), to mention
    /// with the next prompt.
    late_tools_note: Option<String>,
    /// Where `context_archive` reads compacted history.
    archive_dir: dcode_ai_core::tools::context_archive::ArchiveDir,
    /// A Stop hook blocked the end of the last turn: why (one more turn).
    stop_hook_block: Option<String>,
    /// Inside a turn a Stop hook asked for (`stop_hook_active`).
    stop_hook_active: bool,
    /// The last turn's prompt-cache hit rate (%), to spot a cache break.
    last_cache_hit: Option<u8>,
    /// Background sub-agents, so the user can stop one from the TUI.
    background_agents: dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
    /// Keep-warm refreshes sent since the last turn.
    warms_this_idle: u32,
    /// A resumed conversation: warm its cache once, right away, so the
    /// first turn doesn't pay full price (or wait) for the whole history.
    warm_on_start: bool,
    /// The provider can't keep the cache warm (not the Anthropic API).
    keep_warm_unsupported: bool,
}

/// How long after session start the first turn waits for MCP servers
/// before going on without the slow ones (they keep connecting in the
/// background). Startup itself doesn't wait — it used to, for up to this
/// long, before the first frame.
const MCP_STARTUP_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// One line telling the model about tools that arrived late: they're
/// behind `tool_search`, grouped by server.
fn late_tools_note(names: &[String]) -> String {
    let mut servers: Vec<String> = names
        .iter()
        .filter_map(|n| {
            n.strip_prefix("mcp__")?
                .split("__")
                .next()
                .map(str::to_string)
        })
        .collect();
    servers.dedup();
    format!(
        "(Note from dcode-ai: more tools are available now from {} — load them with tool_search: {}.)",
        servers.join(", "),
        names.join(", ")
    )
}

/// Tells the model which MCP servers failed to load, so it doesn't take
/// one for a server with no tools (and can say why its tools are missing).
fn mcp_failure_note(errors: &[(String, String)]) -> Option<String> {
    if errors.is_empty() {
        return None;
    }
    let list = errors
        .iter()
        .map(|(server, error)| {
            let error: String = error.chars().take(200).collect();
            format!("`{server}` ({error})")
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(format!(
        "(Note from dcode-ai: these MCP servers failed to load, so their tools are not available: \
         {list}. If the user asks for something they provide, say the server isn't connected \
         — `/mcp` shows it, `dcode-ai mcp login <server>` signs in — instead of guessing.)"
    ))
}

/// Register loaded MCP tools, deferring them behind `tool_search` when there
/// are many.
fn register_mcp_tools(
    tools: &mut ToolRegistry,
    loaded: Vec<Box<dyn dcode_ai_core::tools::ToolExecutor>>,
    threshold: usize,
) {
    tracing::info!("loaded {} MCP tool(s)", loaded.len());
    for tool in loaded {
        tools.register(tool);
    }
    let count = tools.count_matching(|name| name.starts_with("mcp__"));
    if threshold > 0 && count > threshold {
        let n = tools.defer_behind_search(|name| name.starts_with("mcp__"));
        tracing::info!("deferred {n} MCP tool(s) behind tool_search");
    }
}

/// Configuration for creating a new supervised session.
pub struct SupervisorConfig {
    pub config: DcodeAiConfig,
    pub workspace_root: PathBuf,
    pub safe_mode: bool,
    pub interactive_approvals: bool,
    pub session_id: Option<String>,
    pub approval_handler: Option<Arc<dyn ApprovalHandler>>,
    pub orchestration_context: Option<OrchestrationContext>,
}

/// A handle returned to callers for interacting with a running supervisor.
/// The supervisor itself runs in a background task; this handle provides
/// the control surface.
pub struct SupervisorHandle {
    pub session_id: String,
    pub workspace_root: PathBuf,
    pub model: String,
    pub socket_path: Option<PathBuf>,
    pub event_log_path: PathBuf,
    event_rx: Option<mpsc::Receiver<AgentEvent>>,
    ipc_handle: Option<IpcHandle>,
    approval_pending: Option<ApprovalPendingMap>,
    question_pending: Option<QuestionPendingMap>,
    spawn_rx: Option<mpsc::Receiver<SpawnRequest>>,
}

impl SupervisorHandle {
    pub fn take_event_rx(&mut self) -> Option<mpsc::Receiver<AgentEvent>> {
        self.event_rx.take()
    }

    pub fn take_ipc_handle(&mut self) -> Option<IpcHandle> {
        self.ipc_handle.take()
    }

    pub fn take_approval_pending(&mut self) -> Option<ApprovalPendingMap> {
        self.approval_pending.take()
    }

    /// Returns a clone of the approval pending map (shared `Arc` reference)
    /// without taking ownership. Used by `SessionRuntime` to persist the
    /// reference for cancel-denial after the handle is consumed.
    pub fn approval_pending_ref(&self) -> Option<ApprovalPendingMap> {
        self.approval_pending.clone()
    }

    pub fn take_question_pending(&mut self) -> Option<QuestionPendingMap> {
        self.question_pending.take()
    }

    pub fn take_spawn_rx(&mut self) -> Option<mpsc::Receiver<SpawnRequest>> {
        self.spawn_rx.take()
    }
}

/// A keep-warm refresh goes out 4.5 minutes after the last request — before
/// the 5-minute cache entry expires — and not once it surely has.
pub fn keep_warm_window_open(idle: std::time::Duration) -> bool {
    idle >= std::time::Duration::from_secs(270) && idle < std::time::Duration::from_secs(295)
}

/// Idle long enough to compact (`after_secs`), but not so long that the
/// prompt cache has surely expired (two more minutes): compacting a cold
/// context costs as much as the next turn would.
pub fn idle_window_open(idle: std::time::Duration, after_secs: u64) -> bool {
    let after = std::time::Duration::from_secs(after_secs);
    idle >= after && idle < after + std::time::Duration::from_secs(120)
}

impl Supervisor {
    /// Create a new supervised session. This sets up the agent loop, IPC server,
    /// and event channels.
    pub async fn create(cfg: SupervisorConfig) -> Result<Self, ProviderError> {
        let workspace_root = dcode_ai_common::config::simplify_path(
            dcode_ai_common::config::canonicalize_simplified(&cfg.workspace_root).map_err(|e| {
                ProviderError::Configuration(format!("invalid workspace root: {e}"))
            })?,
        );

        let mut config = cfg.config;
        if cfg.safe_mode {
            config.permissions.deny.push("execute_bash".into());
        }
        ensure_private_gitignore(&workspace_root);

        let provider = build_provider(&config)?;
        let mut tools = if cfg.safe_mode {
            ToolRegistry::with_default_readonly_tools(workspace_root.clone(), config.web.clone())
        } else {
            ToolRegistry::with_default_full_tools(workspace_root.clone(), config.web.clone())
        };
        // Cross-session memory: the agent saves durable notes with this tool;
        // resolve_memory_path + the system-prompt section below recall them.
        tools.register(Box::new(
            crate::memory_tool::SaveMemoryTool::new(
                resolve_memory_path(&config, &workspace_root),
                config.memory.max_notes,
            )
            .with_user_path(crate::memory_tool::user_memory_path()),
        ));
        let (event_tx, event_rx) = mpsc::channel(256);

        let (mcp_event_tx, mut mcp_event_rx) = mpsc::unbounded_channel();
        let mcp_manager = Arc::new(McpConnectionManager::new(
            workspace_root.clone(),
            Some(mcp_event_tx),
        ));

        // Forward MCP events to the main event bus
        let etx = event_tx.clone();
        tokio::spawn(async move {
            while let Some(event) = mcp_event_rx.recv().await {
                let _ = etx.send(event).await;
            }
        });

        let mut late_mcp = None;
        let mut mcp_wait_until = None;
        if !config.mcp.servers.is_empty() && (!cfg.safe_mode || config.mcp.expose_in_safe_mode) {
            // Connect in the background: the screen comes up at once. The
            // first turn waits what's left of MCP_STARTUP_WAIT so fast
            // servers are in its tool list; slow ones are added later
            // (each server still has its own startup timeout and reports a
            // failure to the UI).
            late_mcp = Some(LateServers::start(&mcp_manager, &config.mcp.servers));
            mcp_wait_until = Some(tokio::time::Instant::now() + MCP_STARTUP_WAIT);
        }

        // RuntimeBashTool is registered after event_tx is created (below)
        // so it can stream ToolOutputDelta events.

        let goal: crate::goal::GoalCell = Arc::new(std::sync::Mutex::new(None));
        if !cfg.safe_mode {
            tools.register(Box::new(crate::goal::UpdateGoalTool::new(goal.clone())));
        }
        // Compacted history, searchable (its folder is set once the
        // session id is known: `attach_checkpoints`).
        let archive_dir: dcode_ai_core::tools::context_archive::ArchiveDir =
            Arc::new(std::sync::Mutex::new(None));
        tools.register(Box::new(
            dcode_ai_core::tools::context_archive::ContextArchiveTool::new(archive_dir.clone()),
        ));
        // The project's task board (`/board`).
        tools.register(Box::new(crate::board_tool::BoardViewTool::new(
            workspace_root.clone(),
        )));
        if !cfg.safe_mode {
            tools.register(Box::new(crate::board_tool::BoardAddTool::new(
                workspace_root.clone(),
            )));
            tools.register(Box::new(crate::board_tool::BoardUpdateTool::new(
                workspace_root.clone(),
            )));
        }
        let (spawn_tx, spawn_rx) = mpsc::channel::<SpawnRequest>(16);
        let workflow_spawn_tx = spawn_tx.clone();
        let helper_spawn_tx = (!cfg.safe_mode).then(|| spawn_tx.clone());
        let workflow_runs = dcode_ai_core::tools::workflow_runs::WorkflowRuns::default();
        let mode_cell: dcode_ai_core::approval::ModeCell =
            Arc::new(std::sync::RwLock::new(config.permissions.mode));
        let pty = Arc::new(
            PtyManager::from_permissions(&workspace_root, &config.permissions).with_auto(
                config
                    .permissions
                    .sandbox_unset()
                    .then(|| mode_cell.clone()),
            ),
        );
        // Who answers approval prompts: the UI (interactive), or the handler
        // the caller gave (sub-agents: the parent's, through a bridge).
        let (prompt_handler, approval_pending): (
            Option<Arc<dyn ApprovalHandler>>,
            Option<ApprovalPendingMap>,
        ) = match (cfg.interactive_approvals, cfg.approval_handler) {
            (true, Some(handler)) => (Some(handler), None),
            (true, None) => {
                let ipc_handler = IpcApprovalHandler::new();
                let pending = ipc_handler.pending();
                (Some(ipc_handler as Arc<dyn ApprovalHandler>), Some(pending))
            }
            (false, handler) => (handler, None),
        };
        let background_agents: dcode_ai_core::tools::spawn_subagent::BackgroundAgents =
            Default::default();
        let background_default: Arc<std::sync::atomic::AtomicBool> = Default::default();
        let cost_budget = dcode_ai_core::agent::CostBudget::default();
        let messages_mirror: dcode_ai_core::tools::spawn_subagent::MessagesMirror =
            Default::default();
        if !cfg.safe_mode {
            tools.register(Box::new(
                dcode_ai_core::tools::spawn_subagent::AgentOutputTool::new(
                    background_agents.clone(),
                ),
            ));
            tools.register(Box::new(
                dcode_ai_core::tools::spawn_subagent::AgentKillTool::new(background_agents.clone()),
            ));
        }
        if !cfg.safe_mode {
            let agents = dcode_ai_core::agent_defs::discover(
                &workspace_root,
                &dcode_ai_common::plugins::enabled_plugins(),
            )
            .into_iter()
            .map(|d| (d.name, d.description))
            .collect();
            let browser_spawn_tx = spawn_tx.clone();
            tools.register(Box::new(
                dcode_ai_core::tools::spawn_subagent::SendMessageTool::new(
                    spawn_tx.clone(),
                    background_agents.clone(),
                    Some(mode_cell.clone()),
                    background_default.clone(),
                    prompt_handler.clone().filter(|_| cfg.interactive_approvals),
                ),
            ));
            tools.register(Box::new(
                SpawnSubagentTool::new(spawn_tx)
                    .with_mirror(messages_mirror.clone())
                    .with_agents(agents)
                    .with_parent_mode(mode_cell.clone())
                    .with_registry(background_agents.clone())
                    // Off until a UI that delivers completion notifications
                    // turns it on (the TUI); one-shot runs would exit under
                    // a running agent.
                    .with_background_default(background_default.clone())
                    .with_approval(prompt_handler.clone().filter(|_| cfg.interactive_approvals)),
            ));
            tools.register(Box::new(
                dcode_ai_core::tools::spawn_subagent::BrowserTaskTool::new(
                    browser_spawn_tx,
                    Some(mode_cell.clone()),
                    background_agents.clone(),
                    prompt_handler.clone().filter(|_| cfg.interactive_approvals),
                ),
            ));
        }
        // Code Mode, unless the record shows it isn't saving anything.
        let code_mode_off = (config.harness.code_mode && config.harness.code_mode_auto)
            .then(|| {
                crate::usage_log::log_path()
                    .map(|p| crate::usage_log::load(&p))
                    .and_then(|log| crate::usage_log::code_mode_verdict(&log, Timestamp::now()))
            })
            .flatten();
        if let Some(why) = &code_mode_off {
            tracing::info!("{why}");
        }
        if config.harness.code_mode && code_mode_off.is_none() {
            tools.register(Box::new(dcode_ai_core::tools::run_script::RunScriptTool));
        }

        let mut approval = if cfg.interactive_approvals {
            ApprovalPolicy::new(config.permissions.clone())
                .with_mode_cell(mode_cell.clone())
                .with_handler(prompt_handler.clone().expect("interactive handler"))
        } else {
            ApprovalPolicy::new(config.permissions.clone())
                .with_mode_cell(mode_cell.clone())
                .fail_on_ask()
                .with_handler(
                    prompt_handler
                        .clone()
                        .unwrap_or_else(|| Arc::new(AutoDenyHandler) as Arc<dyn ApprovalHandler>),
                )
        };
        if config.session.unattended && !cfg.interactive_approvals {
            approval.set_unattended();
        }
        // Background shells report start/end on the event channel so the UI
        // can show them and the agent is notified when one finishes.
        let background_tool =
            dcode_ai_core::tools::background_exec::BackgroundExecTool::with_events(
                workspace_root.clone(),
                event_tx.clone(),
            )
            .with_shell({
                let pty = pty.clone();
                Arc::new(move |command: String, confined: bool| {
                    let pty = pty.clone();
                    Box::pin(async move {
                        pty.prepare(&command, confined)
                            .await
                            .map(|(cmd, _)| cmd)
                            .map_err(|e| e.to_string())
                    })
                })
            });
        let background_jobs = background_tool.handle();
        if !cfg.safe_mode {
            tools.retain_by_name(|n| n != "run_background");
            tools.register(Box::new(background_tool));
        }
        let mut bash_tool = crate::bash_tool::RuntimeBashTool::with_event_tx(pty, event_tx.clone());
        // Ctrl+B in the interactive session moves a running command to the
        // background; sub-agents keep plain foreground commands.
        if cfg.interactive_approvals && !cfg.safe_mode {
            bash_tool = bash_tool.with_background_jobs(background_jobs.clone());
        }
        tools.register(Box::new(bash_tool));
        // PTY-backed interactive exec (answer prompts like sudo passwords, [y/N]).
        let interactive_tool =
            crate::interactive_exec::InteractiveExecTool::new(workspace_root.clone());
        let interactive_handle = interactive_tool.handle();
        tools.register(Box::new(interactive_tool));
        // Agent-driven dev-server preview (`run_preview`, streams to the web chat UI).
        let preview_tool =
            crate::preview_tool::PreviewTool::new(workspace_root.clone(), event_tx.clone());
        let preview_handle = preview_tool.handle();
        tools.register(Box::new(preview_tool));

        let question_pending = Arc::new(Mutex::new(HashMap::new()));
        tools.register(Box::new(
            AskQuestionTool::new(event_tx.clone(), question_pending.clone())
                .unattended(config.session.unattended && !cfg.interactive_approvals),
        ));
        tools.register(Box::new(InvokeSkillTool::new(
            workspace_root.clone(),
            config.harness.skill_directories.clone(),
        )));
        let session_id = cfg.session_id.unwrap_or_else(generate_session_id);
        // The agent's own session tools: only the interactive session
        // carries out what they ask for between turns.
        if cfg.interactive_approvals && !cfg.safe_mode {
            use crate::session_tools as st;
            tools.register(Box::new(st::MonitorTool::new(background_jobs.clone())));
            if config.session.peer_messages {
                tools.register(Box::new(crate::peers::ListSessionsTool));
                tools.register(Box::new(crate::peers::MessageSessionTool {
                    workspace: workspace_root.clone(),
                }));
            }
            tools.register(Box::new(st::PushNotificationTool::new(event_tx.clone())));
            tools.register(Box::new(st::ScheduleTool::wakeup(event_tx.clone())));
            tools.register(Box::new(st::ScheduleTool::task(event_tx.clone())));
            for enter in [true, false] {
                tools.register(Box::new(st::WorktreeTool::new(
                    event_tx.clone(),
                    workspace_root.clone(),
                    session_id.clone(),
                    enter,
                )));
            }
        }
        // The swarm board this session leads (its sub-agents get their own
        // handles to the same board in `spawn_child_session`).
        if !cfg.safe_mode {
            let board = dcode_ai_common::swarm::board_path(&workspace_root, &session_id);
            tools.register(Box::new(crate::swarm_tool::SwarmPostTool::new(
                board.clone(),
                "lead",
                Some((background_agents.clone(), "lead".into())),
            )));
            tools.register(Box::new(crate::swarm_tool::SwarmReadTool::new(
                board.clone(),
            )));
            tools.register(Box::new(
                dcode_ai_core::tools::run_workflow::RunWorkflowTool::new(
                    workflow_spawn_tx,
                    background_agents.clone(),
                    Some(mode_cell.clone()),
                    prompt_handler.clone().filter(|_| cfg.interactive_approvals),
                    Some(board),
                )
                .with_runs(workflow_runs.clone()),
            ));
            // The lead rarely needs them before it starts a team.
            tools
                .defer_behind_search(|n| matches!(n, "swarm_post" | "swarm_read" | "run_workflow"));
        }
        // Rarely used tools load on demand: fewer schema tokens per request.
        tools.defer_rarely_used();
        let session_store = SessionStore::new(workspace_root.join(&config.session.history_dir));

        // IPC is best-effort: a bind failure (port exhaustion, stale
        // endpoint, permissions) should not prevent the session itself from
        // running — only detached attach/logs/ipc control is lost.
        let ipc_server = IpcServer::new(&session_id);
        let ipc_handle = match ipc_server.start().await {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::warn!("IPC unavailable for {session_id}: {e}");
                None
            }
        };
        let socket_path = ipc_handle
            .as_ref()
            .map(|h| h.socket_path().clone())
            .unwrap_or_else(|| ipc_server.socket_path());

        let _ = event_tx.try_send(AgentEvent::SessionStarted {
            session_id: session_id.clone(),
            workspace: workspace_root.clone(),
            model: config.model.default_model.clone(),
        });

        let created_at = Timestamp::now();
        let hook_runner = {
            let runner =
                HookRunner::new(config.hooks.clone()).with_project_dir(workspace_root.clone());
            runner.has_any().then_some(runner)
        };
        let mut agent = AgentLoop::new(
            provider,
            tools,
            approval,
            config.model.default_model.clone(),
            event_tx.clone(),
            config.session.max_turns_per_run,
            config.session.max_tool_calls_per_turn,
            config.session.checkpoint_interval,
            hook_runner.clone(),
        );
        agent.late_mcp = late_mcp;
        agent.cost_budget = cost_budget.clone();
        agent.cost_budget.set(config.session.max_cost_usd);
        agent.messages_mirror = Some(messages_mirror.clone());
        agent.fallback_models = config.model.fallback_models.clone();
        // `model = "auto"`: route each request to a cheap or strong model.
        if dcode_ai_core::routing::is_auto(&config.model.default_model) {
            let mut r = dcode_ai_core::routing::defaults_for(
                config.provider.default.to_config_key(),
                &config.provider.local.model,
            );
            if !config.model.routing.cheap.trim().is_empty() {
                r.cheap = config.model.routing.cheap.trim().to_string();
            }
            if !config.model.routing.strong.trim().is_empty() {
                r.strong = config.model.routing.strong.trim().to_string();
            }
            // Priced at the model each request went to; the strong model's
            // price is kept alongside to show what routing saved.
            agent.cost_tracker = dcode_ai_core::cost::CostTracker::for_model(r.strong.clone());
            agent.cost_tracker.bill_to = Some(r.strong.clone());
            agent.routing = Some(r);
        }
        let mut system_prompt =
            build_system_prompt(&config, &workspace_root, cfg.orchestration_context.as_ref());
        if let Some(section) = memory_prompt_section(&config, &workspace_root) {
            system_prompt.push_str(&section);
        }
        if !cfg.safe_mode {
            let scratch = dcode_ai_common::scratch::scratch_dir(&workspace_root, &session_id);
            let made = scratch
                .parent()
                .map_or(Ok(()), dcode_ai_common::board::ensure_ignored_dir)
                .and_then(|_| std::fs::create_dir_all(&scratch));
            dcode_ai_common::private_run::remove_later(&scratch);
            if made.is_ok() {
                system_prompt.push_str(&dcode_ai_common::scratch::prompt_section(&scratch));
            }
        }
        agent.set_system_prompt(system_prompt);

        let context_manager =
            Self::make_context_manager(&config, &config.model.default_model, None);
        // Give the agent the same input budget compaction uses, so a long
        // tool-heavy turn trims older tool outputs mid-turn instead of
        // ballooning the prompt (which slows every model call to a crawl).
        agent.set_context_token_limit(context_manager.budget().hard_limit());
        agent.utility_model = utility_model(&config);

        // Refresh the accurate context window from the provider API in the
        // background and persist it for the next launch — never on the startup
        // path (a `/models` lookup can take seconds). Only when auto-detection
        // is enabled and the API-query opt-in is on.
        if config.memory.context.auto_detect_context_window
            && config.memory.context.query_provider_models_api
        {
            let cfg = config.clone();
            let model = config.model.default_model.clone();
            tokio::spawn(async move {
                model_limits_api::refresh_and_persist(cfg, model).await;
            });
        }

        let mut sup = Self {
            session_id,
            session_name: None,
            workspace_root,
            model: config.model.default_model.clone(),
            created_at,
            status: SessionStatus::Running,
            pid: Some(std::process::id()),
            socket_path: Some(socket_path),
            agent,
            session_store,
            ipc_handle,
            event_rx: Some(event_rx),
            approval_pending,
            question_pending: Some(question_pending),
            spawn_rx: Some(spawn_rx),
            helper_spawn_tx,
            workflow_runs,
            worktree_path: None,
            branch: None,
            base_branch: None,
            parent_session_id: None,
            child_session_ids: Vec::new(),
            inherited_summary: None,
            spawn_reason: None,
            session_summary: None,
            orchestration: cfg.orchestration_context,
            config,
            hooks: hook_runner,
            context_manager,
            compaction_failures: Default::default(),
            pruned_since_compaction: Default::default(),
            resumed: false,
            interactive_handle,
            preview_handle,
            background_jobs,
            mcp_manager,
            mcp_wait_until,
            goal,
            background_default,
            cost_budget,
            window_override: None,
            late_tools_note: None,
            archive_dir,
            stop_hook_block: None,
            stop_hook_active: false,
            last_cache_hit: None,
            background_agents: background_agents.clone(),
            warms_this_idle: 0,
            warm_on_start: false,
            keep_warm_unsupported: false,
        };
        sup.attach_checkpoints();
        if let Some(hooks) = sup.hooks.clone() {
            let out = hooks
                .run_outcome(HookEventKind::SessionStart, None, &json!(sup.snapshot()))
                .await;
            // Claude Code: a SessionStart hook's output is context.
            if let Some(ctx) = out.context_text() {
                sup.add_turn_note(format!("SessionStart hook context:\n{ctx}"));
            }
        }
        let files: Vec<String> = ["AGENTS.md", "CLAUDE.md", "CLAUDE.local.md"]
            .iter()
            .filter(|n| sup.workspace_root.join(n).is_file())
            .map(|n| n.to_string())
            .collect();
        if !files.is_empty() {
            sup.fire_hook("instructions_loaded", json!({ "files": files }))
                .await;
        }
        Ok(sup)
    }

    /// `<sessions>/<id>.checkpoints/`: this session's turn checkpoints and
    /// archived history, so undo and rewind survive restarts and resumes.
    fn attach_checkpoints(&mut self) {
        let dir = self
            .session_store
            .sessions_dir()
            .join(format!("{}.checkpoints", self.session_id));
        if let Ok(mut d) = self.archive_dir.lock() {
            *d = Some(dir.clone());
        }
        self.agent.attach_checkpoints(dir);
    }

    /// Resume an existing session by loading its state and creating a fresh
    /// IPC server + agent loop.
    pub async fn resume(
        config: DcodeAiConfig,
        workspace_root: &Path,
        safe_mode: bool,
        interactive_approvals: bool,
        session_id: &str,
        approval_handler: Option<Arc<dyn ApprovalHandler>>,
    ) -> Result<Self, ProviderError> {
        let sessions_dir = workspace_root.join(&config.session.history_dir);
        // Before anything opens its log: drop the streaming pieces older
        // versions wrote (most of a long session's log).
        if let Some((before, after)) = crate::log_tidy::tidy_on_open(&sessions_dir, session_id) {
            tracing::info!("tidied {session_id}'s log: {before} → {after} bytes");
        }
        let store = SessionStore::new(sessions_dir);
        let mut loaded = store
            .load(session_id)
            .await
            .map_err(|e| ProviderError::Other(e.to_string()))?;
        let elsewhere = session::open_elsewhere(&loaded.meta);
        // Resume on the provider the session ran on (its model ids belong
        // there), when that provider is usable.
        let mut config = config;
        if let Some(kind) = loaded.meta.provider
            && kind != config.provider.default
        {
            let mut switched = config.clone();
            switched.set_default_provider(kind);
            switched.apply_model_override(&loaded.meta.model);
            if build_provider(&switched).is_ok() {
                config = switched;
            } else {
                tracing::warn!(
                    "session ran on {kind:?}, which is not available; resuming on {:?}",
                    config.provider.default
                );
            }
        }
        // Self-heal for sessions that were previously overwritten on resume:
        // if the snapshot has no non-system messages, recover user/assistant
        // turns from the persisted event log so model context is restored.
        let non_system_messages = loaded
            .messages
            .iter()
            .filter(|m| m.role != Role::System)
            .count();
        if non_system_messages == 0 {
            let recovered = recover_messages_from_event_log(
                &store
                    .sessions_dir()
                    .join(format!("{session_id}.events.jsonl")),
            )
            .await;
            if !recovered.is_empty() {
                let mut merged: Vec<Message> = loaded
                    .messages
                    .iter()
                    .take_while(|m| m.role == Role::System)
                    .cloned()
                    .collect();
                merged.extend(recovered);
                loaded.messages = merged;
            }
        }

        // Build the runtime under the session's own id (the state is already
        // loaded above; `create()` doesn't write it). An extra throwaway id
        // here used to announce itself on the event stream, so the resumed
        // conversation was logged under that id and the next resume showed
        // only the part before it.
        let mut sup = Self::create(SupervisorConfig {
            config: config.clone(),
            workspace_root: workspace_root.to_path_buf(),
            safe_mode,
            interactive_approvals,
            session_id: Some(loaded.meta.id.clone()),
            approval_handler,
            orchestration_context: None,
        })
        .await?;
        sup.resumed = true;
        if let Some(pid) = elsewhere
            && let Some(tx) = sup.agent.event_sender()
        {
            let _ = tx.try_send(AgentEvent::Notice {
                message: format!(
                    "This session is also open in another terminal (process {pid}). The two don't see each other's messages, and the one that saves last replaces the other's. Close one; to follow it from here, run `dcode-ai join {session_id}` instead."
                ),
            });
        }
        sup.warm_on_start = true;

        sup.session_id = loaded.meta.id.clone();
        sup.session_name = loaded.meta.session_name.clone();
        // A goal comes back paused: the user says when to go on.
        if let Some(saved) = &loaded.meta.goal
            && let Ok(mut cell) = sup.goal.lock()
        {
            *cell = Some(crate::goal::Goal::from_saved(saved));
        }
        sup.workspace_root = loaded.meta.workspace.clone();
        // Keep the session's model only when it belongs to the provider we
        // resumed on; an old session (no recorded provider) may name a model
        // the current provider does not serve.
        if model_fits_provider(&loaded.meta.model, config.provider.default) {
            sup.model = loaded.meta.model.clone();
            sup.agent.model = loaded.meta.model.clone();
        } else {
            tracing::warn!(
                "session model `{}` is not served by {:?}; keeping `{}`",
                loaded.meta.model,
                config.provider.default,
                sup.model
            );
        }
        sup.created_at = loaded.meta.created_at;
        sup.status = loaded.meta.status;
        sup.pid = Some(std::process::id());
        sup.agent.messages = loaded.messages;
        // Sessions saved by 1.0.27 may carry stacked summaries.
        if let Some(merged) = crate::context_manager::merge_stacked_summaries(&sup.agent.messages) {
            sup.agent.compact_messages(merged);
        }
        sup.session_store = store;
        sup.worktree_path = loaded.meta.worktree_path;
        sup.branch = loaded.meta.branch;
        sup.base_branch = loaded.meta.base_branch;
        sup.parent_session_id = loaded.meta.parent_session_id;
        sup.child_session_ids = loaded.meta.child_session_ids;
        sup.inherited_summary = loaded.meta.inherited_summary;
        sup.spawn_reason = loaded.meta.spawn_reason;
        sup.session_summary = loaded.meta.session_summary;
        sup.orchestration = loaded.meta.orchestration;
        sup.context_manager = Self::make_context_manager(&sup.config, &sup.model, None);
        sup.agent
            .set_context_token_limit(sup.context_manager.budget().hard_limit());

        // Undo and rewind pick up where the session left off.
        sup.attach_checkpoints();
        // Keep last-session pointer consistent with the resumed session.
        let _ = sup.update_last_session().await;
        Ok(sup)
    }

    /// Extract a handle for the caller. The handle provides event_rx, ipc_handle,
    /// approval_pending, and spawn_rx for wiring into stream/command tasks.
    pub fn take_handle(&mut self) -> SupervisorHandle {
        SupervisorHandle {
            session_id: self.session_id.clone(),
            workspace_root: self.workspace_root.clone(),
            model: self.model.clone(),
            socket_path: self.socket_path.clone(),
            event_log_path: self.event_log_path(),
            event_rx: self.event_rx.take(),
            ipc_handle: self.ipc_handle.take(),
            approval_pending: self.approval_pending.take(),
            question_pending: self.question_pending.take(),
            spawn_rx: self.spawn_rx.take(),
        }
    }

    /// The session's IPC endpoint, when it has one.
    pub fn socket_path(&self) -> Option<PathBuf> {
        self.socket_path.clone()
    }

    pub fn event_log_path(&self) -> PathBuf {
        self.session_store
            .sessions_dir()
            .join(format!("{}.events.jsonl", self.session_id))
    }

    /// A prompt refused before it reaches the agent still shows in the
    /// transcript (above the error), as it would have on success.
    async fn echo_rejected_prompt(&self, prompt: &str) {
        if let Some(tx) = self.agent.event_sender() {
            let preview = dcode_ai_common::message::Message::user_with_parts(vec![
                dcode_ai_common::message::ContentPart::Text {
                    text: prompt.to_string(),
                },
            ])
            .event_preview();
            let _ = tx
                .send(AgentEvent::MessageReceived {
                    role: "user".into(),
                    content: preview,
                })
                .await;
        }
    }

    /// The session's cost budget, USD (0: none).
    pub fn cost_budget(&self) -> f64 {
        self.cost_budget.get()
    }

    /// `/budget`: changes it for the rest of the session.
    pub fn set_cost_budget(&self, usd: f64) {
        self.cost_budget.set(usd);
    }

    /// Launch sub-agents in the background unless the model asks otherwise.
    pub fn set_background_subagents(&self, on: bool) {
        self.background_default
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// The session's goal (`/goal`).
    pub fn goal_cell(&self) -> crate::goal::GoalCell {
        self.goal.clone()
    }

    /// Input + output tokens this session has used.
    /// `(fresh input, output, cache reads, cache writes, estimated $)` for
    /// the session so far.
    /// Where pruning and compaction happen for this session.
    pub fn context_budget(&self) -> crate::context_manager::ContextBudget {
        self.context_manager.budget()
    }

    /// Requests that missed the provider's cache, and the tokens they wrote.
    pub fn cold_requests(&self) -> (u64, u64) {
        (self.agent.cold_requests, self.agent.cold_tokens)
    }

    pub fn usage_breakdown(&self) -> (u64, u64, u64, u64, f64) {
        let c = &self.agent.cost_tracker;
        (
            c.input_tokens,
            c.output_tokens,
            c.cache_read_tokens,
            c.cache_creation_tokens,
            c.estimated_cost_usd(),
        )
    }

    pub fn tokens_used(&self) -> u64 {
        self.agent.cost_tracker.input_tokens + self.agent.cost_tracker.output_tokens
    }

    /// Every token the model processed: fresh and cached input (reads and
    /// writes) plus output — what a turn really costs.
    pub fn tokens_processed(&self) -> u64 {
        let c = &self.agent.cost_tracker;
        c.input_tokens + c.output_tokens + c.cache_read_tokens + c.cache_creation_tokens
    }

    /// Add tools from MCP servers that finished connecting after startup.
    async fn adopt_ready_mcp(&mut self) {
        // The first turn: give servers still connecting the rest of the
        // startup allowance, so their tools are in its tool list.
        let first = self.mcp_wait_until.take();
        if let Some(until) = first
            && !self.agent.tools.list_sent()
            && let Some(late) = self.agent.late_mcp.as_mut()
        {
            late.wait(None, until).await;
        }
        let errors = if self.agent.tools.list_sent() {
            // The model has seen the tool list: adding tools to it would
            // make the next request a full prompt-cache miss. They go
            // behind `tool_search` instead, announced once.
            let (new, errors) = self.agent.adopt_late_mcp();
            let mut names = std::mem::take(&mut self.agent.arrived_mid_turn);
            names.extend(new);
            if !names.is_empty() {
                tracing::info!("{} late MCP tool(s) behind tool_search", names.len());
                self.add_turn_note(late_tools_note(&names));
            }
            errors
        } else {
            let ready = self
                .agent
                .late_mcp
                .as_mut()
                .map(|l| l.take_ready())
                .unwrap_or_default();
            let (mut loaded, mut errors) = (Vec::new(), Vec::new());
            for (server, result) in ready {
                match result {
                    Ok(tools) => loaded.extend(tools),
                    Err(e) => errors.push((server, e)),
                }
            }
            register_mcp_tools(
                &mut self.agent.tools,
                loaded,
                self.config.mcp.tool_search_threshold,
            );
            errors
        };
        for (server, error) in &errors {
            tracing::warn!("MCP server `{server}` failed: {error}");
        }
        if let Some(note) = mcp_failure_note(&errors) {
            self.add_turn_note(note);
        }
        let waiting = self.agent.late_mcp.as_ref().map(|l| l.waiting());
        match waiting {
            Some(w) if !w.is_empty() && first.is_some() => self.add_turn_note(format!(
                "(Note from dcode-ai: these MCP servers are still connecting: {}. A call of \
                 `mcp__<server>__<tool>`, or a tool_search that names the server, waits for \
                 it, so don't take their tools for missing.)",
                w.join(", ")
            )),
            Some(w) if w.is_empty() => self.agent.late_mcp = None,
            _ => {}
        }
        self.refresh_stale_mcp().await;
    }

    /// Servers that sent `notifications/tools/list_changed`: list their
    /// tools again. Gone tools are dropped; new ones are added (behind
    /// `tool_search` once the model has seen the list, so the cached
    /// prefix stays valid). Unchanged tools stay as they are.
    async fn refresh_stale_mcp(&mut self) {
        for name in self.mcp_manager.take_stale() {
            let Some(server) = self
                .config
                .mcp
                .servers
                .iter()
                .find(|s| s.name == name && s.enabled)
                .cloned()
            else {
                continue;
            };
            let loaded = tokio::time::timeout(
                std::time::Duration::from_secs(20),
                dcode_ai_core::tools::mcp::load_mcp_tools(
                    &self.mcp_manager,
                    std::slice::from_ref(&server),
                ),
            )
            .await;
            let Ok(Ok(loaded)) = loaded else {
                tracing::warn!("MCP server `{name}`: could not list its changed tools");
                continue;
            };
            let prefix = dcode_ai_core::tools::mcp::mcp_tool_prefix(&name);
            let have: std::collections::HashSet<String> = self
                .agent
                .tools
                .names_matching(|n| n.starts_with(&prefix))
                .into_iter()
                .collect();
            let now: std::collections::HashSet<String> =
                loaded.iter().map(|t| t.definition().name).collect();
            let gone: Vec<String> = have.difference(&now).cloned().collect();
            if !gone.is_empty() {
                self.agent
                    .tools
                    .retain_by_name(|n| !gone.iter().any(|g| g == n));
            }
            let mut added = Vec::new();
            for tool in loaded {
                let n = tool.definition().name;
                if !have.contains(&n) {
                    added.push(n);
                    self.agent.tools.register(tool);
                }
            }
            if added.is_empty() && gone.is_empty() {
                continue;
            }
            tracing::info!(
                "MCP server `{name}`: tools changed (+{} −{})",
                added.len(),
                gone.len()
            );
            if self.agent.tools.list_sent() && !added.is_empty() {
                let names = self
                    .agent
                    .tools
                    .defer_late(|n| added.iter().any(|a| a == n));
                if !names.is_empty() {
                    self.add_turn_note(late_tools_note(&names));
                }
            }
            if !gone.is_empty() {
                self.add_turn_note(format!(
                    "(Note from dcode-ai: MCP server `{name}` no longer offers: {}.)",
                    gone.join(", ")
                ));
            }
        }
    }

    /// A note for the model, sent with the next prompt (tools that arrived,
    /// an app the user connected, …).
    pub fn add_turn_note(&mut self, note: String) {
        self.late_tools_note = Some(match self.late_tools_note.take() {
            Some(prev) => format!("{prev}\n{note}"),
            None => note,
        });
    }

    /// Load a deferred tool now; false when it isn't deferred.
    pub fn activate_tool(&mut self, name: &str) -> bool {
        self.agent.tools.activate(name)
    }

    /// The tool list as the provider sees it, hashed (a change to it makes
    /// the next request a prompt-cache miss).
    fn tool_list_fingerprint(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(&self.agent.tools.definitions())
            .unwrap_or_default()
            .hash(&mut h);
        format!("{:x}", h.finish())
    }

    /// After a turn: if it read little from the prompt cache while earlier
    /// turns read a lot, say so — and why, when we can tell — since that turn
    /// was billed at full price.
    async fn note_cache_break(
        &mut self,
        turn: &crate::usage_log::TurnUsage,
        tools_before: &str,
        idle_before: Option<std::time::Duration>,
    ) {
        let input = turn.input + turn.cache_read + turn.cache_write;
        if input == 0 {
            return;
        }
        let hit = (turn.cache_read * 100 / input) as u8;
        let was = self.last_cache_hit.replace(hit);
        let broke =
            was.is_some_and(|w| w >= 70) && hit < 30 && turn.input + turn.cache_write > 20_000;
        if !broke {
            return;
        }
        let why = if self.tool_list_fingerprint() != tools_before {
            "the tool list changed (tools were loaded or connected)"
        } else if self.agent.compacted_this_turn().is_some() {
            "the conversation was compacted (expected)"
        } else if idle_before.is_some_and(|d| d >= std::time::Duration::from_secs(300)) {
            "the cache expired while the session was idle"
        } else {
            "the start of the prompt changed (model, system prompt or settings)"
        };
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::Notice {
                    message: format!(
                        "Prompt cache missed this turn ({hit}% cached, ~{}k at full price): {why}.",
                        (turn.input + turn.cache_write) / 1000
                    ),
                })
                .await;
        }
    }

    pub async fn run_turn(&mut self, prompt: &str) -> Result<String, ProviderError> {
        self.run_turn_with_images(prompt, &[]).await
    }

    /// Like [`run_turn`], but attaches on-disk images (paths relative to workspace) for vision models.
    pub async fn run_turn_with_images(
        &mut self,
        prompt: &str,
        attachments: &[dcode_ai_common::message::ImageAttachment],
    ) -> Result<String, ProviderError> {
        let mut result = self.run_turn_once(prompt, attachments).await;
        // A Stop hook that blocks (exit 2 / `decision: "block"`) sends the
        // agent back to work with its reason — at most 3 times in a row.
        let mut rounds = 0;
        while result.is_ok() && rounds < 3 {
            let Some(reason) = self.stop_hook_block.take() else {
                break;
            };
            rounds += 1;
            self.stop_hook_active = true;
            if let Some(tx) = self.agent.event_sender() {
                let _ = tx
                    .send(AgentEvent::Notice {
                        message: format!("Stop hook: keep going — {reason}"),
                    })
                    .await;
            }
            result = self
                .run_turn_once(
                    &format!("A Stop hook did not let you finish yet: {reason}\nContinue."),
                    &[],
                )
                .await;
        }
        self.stop_hook_active = false;
        self.stop_hook_block = None;
        result
    }

    async fn run_turn_once(
        &mut self,
        prompt: &str,
        attachments: &[dcode_ai_common::message::ImageAttachment],
    ) -> Result<String, ProviderError> {
        self.adopt_ready_mcp().await;
        // A new idle stretch starts after this turn.
        self.warms_this_idle = 0;
        self.warm_on_start = false;
        let with_note;
        let prompt = match self.late_tools_note.take() {
            Some(notes) => {
                with_note = format!(
                    "{prompt}\n\n{}\n{notes}\n</session-note>",
                    dcode_ai_core::agent::TURN_NOTE
                );
                with_note.as_str()
            }
            None => prompt,
        };
        let with_context;
        let prompt = match self.hooks.clone() {
            Some(hooks) if hooks.listens(HookEventKind::UserPromptSubmit) => {
                let out = hooks
                    .run_outcome(
                        HookEventKind::UserPromptSubmit,
                        None,
                        &json!({ "session_id": self.session_id, "prompt": prompt }),
                    )
                    .await;
                if let Some(reason) = out.denial() {
                    self.echo_rejected_prompt(prompt).await;
                    return Err(ProviderError::Configuration(format!(
                        "prompt blocked by UserPromptSubmit hook: {reason}"
                    )));
                }
                match out.context_text() {
                    Some(ctx) => {
                        with_context =
                            format!("{prompt}\n\n<hook-context>\n{ctx}\n</hook-context>");
                        with_context.as_str()
                    }
                    None => prompt,
                }
            }
            _ => prompt,
        };
        let tokens_before = self.tokens_processed();
        let before = self.agent.cost_tracker.clone();
        let tools_before = self.tool_list_fingerprint();
        let idle_before = self.agent.idle_for();
        let started_at = std::time::SystemTime::now();
        let result = self.run_turn_inner(prompt, attachments).await;
        let after = &self.agent.cost_tracker;
        let turn = crate::usage_log::TurnUsage {
            at: Timestamp::now(),
            workspace: self.workspace_root.display().to_string(),
            // Auto routing: the model the turn ended on, not "auto".
            model: if self.agent.routing.is_some() {
                self.agent.current_model()
            } else {
                self.model.clone()
            },
            tokens: self.tokens_processed().saturating_sub(tokens_before),
            input: after.input_tokens.saturating_sub(before.input_tokens),
            output: after.output_tokens.saturating_sub(before.output_tokens),
            cache_read: after
                .cache_read_tokens
                .saturating_sub(before.cache_read_tokens),
            cache_write: after
                .cache_creation_tokens
                .saturating_sub(before.cache_creation_tokens),
            cost_usd: (after.estimated_cost_usd() - before.estimated_cost_usd()).max(0.0),
            session: self.session_id.clone(),
            parent: self.parent_session_id.clone().unwrap_or_default(),
            auto: after.bill_to.is_some(),
            saved_usd: (after.saved_usd() - before.saved_usd()).max(0.0),
            ..Default::default()
        };
        let mut turn = turn;
        let (scripts, calls, inner, out) = std::mem::take(&mut self.agent.script_stats);
        turn.scripts = scripts;
        turn.script_calls = calls;
        turn.script_kept_out = inner.saturating_sub(out) / 4;
        crate::usage_log::record(&turn);
        crate::otlp::export_turn(
            &self.config.telemetry,
            crate::otlp::TurnSpan {
                usage: &turn,
                provider: match self.config.provider.default {
                    dcode_ai_common::config::ProviderKind::Anthropic => "anthropic",
                    dcode_ai_common::config::ProviderKind::Copilot => "github_copilot",
                    dcode_ai_common::config::ProviderKind::Local => "local",
                    dcode_ai_common::config::ProviderKind::Codex => "openai",
                    dcode_ai_common::config::ProviderKind::OpenRouter => "openrouter",
                },
                started: started_at,
                ended: std::time::SystemTime::now(),
                ok: result.is_ok(),
                prompt: self.config.telemetry.include_prompts.then_some(prompt),
            },
        );
        self.note_cache_break(&turn, &tools_before, idle_before)
            .await;
        let status = if result.is_ok() { "completed" } else { "error" };
        if let Some(hooks) = self.hooks.clone() {
            let out = hooks
                .run_outcome(
                    HookEventKind::Stop,
                    None,
                    &json!({
                        "session_id": self.session_id,
                        "status": status,
                        "stop_hook_active": self.stop_hook_active,
                    }),
                )
                .await;
            if result.is_ok() {
                self.stop_hook_block = out.blocked;
            }
        }
        if let Err(e) = &result {
            let text = e.to_string();
            if text.ends_with("run cancelled") {
                self.fire_hook("interrupt", json!({ "by": "user" })).await;
            } else {
                self.fire_hook("stop_failure", json!({ "error": text }))
                    .await;
            }
        }
        result
    }

    async fn run_turn_inner(
        &mut self,
        prompt: &str,
        attachments: &[dcode_ai_common::message::ImageAttachment],
    ) -> Result<String, ProviderError> {
        if self.session_name.is_none()
            && let Some(name) = derive_session_name(prompt)
        {
            self.session_name = Some(name);
        }

        if !attachments.is_empty()
            && !dcode_ai_common::model_caps::model_accepts_native_images(
                self.config.provider.default,
                self.model.as_str(),
            )
        {
            self.echo_rejected_prompt(prompt).await;
            return Err(ProviderError::Configuration(format!(
                "native images are not supported for provider {} with model `{}` (pick a vision-capable model or remove image attachments)",
                self.config.provider.default.display_name(),
                self.model
            )));
        }

        // Check context before running turn,
        // with the new message in it: a big paste counts before it is sent.
        let incoming = prompt.len() / 4 + attachments.len() * 1_500;
        self.maybe_compact_context(incoming).await;

        // Save after every tool step of this turn, not only at its end, so
        // a crash or a closed terminal mid-turn loses nothing.
        let store = self.session_store.clone();
        let mut template = self.current_session_state(Timestamp::now());
        template.messages.clear();
        self.agent.checkpoint = Some(Arc::new(move |messages| {
            let mut state = template.clone();
            state.messages = messages.to_vec();
            state.meta.updated_at = Timestamp::now();
            if let Err(e) = store.save_sync(&state) {
                tracing::warn!("session checkpoint failed: {e}");
            }
        }));

        self.agent.compactor = self.mid_turn_compactor();
        self.agent.keep_warm_during_tools = self.keep_warm_on();

        let mut output = self
            .agent
            .run_turn(prompt, self.workspace_root.as_path(), attachments)
            .await;

        // If a turn still overflows after proactive compaction, force one compaction
        // pass and retry once automatically so the session continues without manual
        // "continue" prompts.
        if let Err(ref err) = output
            && is_context_limit_error(err)
            && self.context_manager.config().enable_auto_summarize
        {
            if let Some(tx) = self.agent.event_sender() {
                let _ = tx
                    .send(AgentEvent::ContextCompaction {
                        phase: "retry".to_string(),
                        message:
                            "Context limit hit during turn. Compacting and retrying automatically."
                                .to_string(),
                        context_tokens: self
                            .context_manager
                            .stats(&self.agent.messages)
                            .estimated_tokens as u64,
                    })
                    .await;
            }
            self.prune_tool_outputs().await;
            if self.perform_auto_summarize().await.is_ok() {
                output = self
                    .agent
                    .run_turn(prompt, self.workspace_root.as_path(), attachments)
                    .await;
            }

            // Some backends (notably the Claude CLI bridge) reject prompts well
            // under the model's nominal window because of system-prompt/tool
            // overhead and token-estimate slack — a single summarize pass that
            // still keeps ~50 recent (possibly huge) messages isn't enough. Fall
            // back to progressively harder trimming until the turn fits or we can
            // no longer shrink the history.
            let mut keep = self.context_manager.config().max_retained_messages;
            let mut guard = 0u32;
            while guard < 4 && matches!(&output, Err(e) if is_context_limit_error(e)) {
                guard += 1;
                keep = (keep / 2).max(3);
                let before = self.agent.messages.len();
                let trimmed = self
                    .context_manager
                    .get_sliding_window(&self.agent.messages, Some(keep));
                self.agent.compact_messages(trimmed);
                if self.agent.messages.len() >= before {
                    break; // already minimal; further retries won't help
                }
                if let Some(tx) = self.agent.event_sender() {
                    let _ = tx
                        .send(AgentEvent::ContextCompaction {
                            phase: "retry".to_string(),
                            message:
                                "Prompt still too large — trimming older context and retrying."
                                    .to_string(),
                            context_tokens: self
                                .context_manager
                                .stats(&self.agent.messages)
                                .estimated_tokens
                                as u64,
                        })
                        .await;
                }
                output = self
                    .agent
                    .run_turn(prompt, self.workspace_root.as_path(), attachments)
                    .await;
            }

            // Final safety net: if trimming message COUNT still isn't enough, a
            // single retained message (e.g. a giant tool output) alone exceeds
            // the budget — truncate oversized message contents until it fits.
            // `truncate_message_contents` leaves messages under the cap untouched,
            // so this only affects the genuinely huge ones.
            let mut cap_chars = 16_000usize;
            let mut guard2 = 0u32;
            while guard2 < 4 && matches!(&output, Err(e) if is_context_limit_error(e)) {
                guard2 += 1;
                cap_chars = (cap_chars / 2).max(1_000);
                let capped = self
                    .context_manager
                    .truncate_message_contents(&self.agent.messages, cap_chars);
                self.agent.compact_messages(capped);
                if let Some(tx) = self.agent.event_sender() {
                    let _ = tx
                        .send(AgentEvent::ContextCompaction {
                            phase: "retry".to_string(),
                            message:
                                "Prompt still too large — truncating large messages and retrying."
                                    .to_string(),
                            context_tokens: self
                                .context_manager
                                .stats(&self.agent.messages)
                                .estimated_tokens
                                as u64,
                        })
                        .await;
                }
                output = self
                    .agent
                    .run_turn(prompt, self.workspace_root.as_path(), attachments)
                    .await;
            }
        }

        let output = output?;

        self.refresh_session_summary();
        self.save().await.map_err(ProviderError::Other)?;
        self.update_last_session()
            .await
            .map_err(ProviderError::Other)?;
        Ok(output)
    }

    /// Get current context statistics with model info.
    pub fn context_stats(&self) -> ContextStats {
        self.context_manager.stats(&self.agent.messages)
    }

    /// The session's context budget: the window to work within (the model's
    /// whole window — 1M for Claude 5.x — unless capped by
    /// `[memory.context] max_window`, a per-model entry, or `/context
    /// window`), compacted early at `compact_at_tokens` so turns stay cheap,
    /// with `turn_headroom_tokens` of room inside a tool loop.
    fn make_context_manager(
        config: &DcodeAiConfig,
        model: &str,
        window_override: Option<&dcode_ai_common::config::WindowSetting>,
    ) -> ContextManager {
        let ctx = &config.memory.context;
        // Startup must not block on the network: the on-disk cached window
        // (from a previous run's background refresh), else the built-in
        // table. The accurate value is refreshed in the background.
        let detected = if ctx.auto_detect_context_window {
            model_limits_api::cached_context_window(config, model)
                .unwrap_or_else(|| crate::model_limits::detect_context_window(model))
        } else {
            crate::model_limits::detect_context_window(model)
        };
        // `/context window full` lifts the cap and the soft point;
        // `/context window <n>` works within n.
        let (cap, soft, headroom) = match window_override {
            Some(w) => (w.cap(), 0, 0),
            None => (
                ctx.window_cap(model),
                ctx.compact_at_tokens,
                ctx.turn_headroom_tokens,
            ),
        };
        let window = crate::model_limits::working_context_window(model, detected, cap);
        crate::model_limits::set_session_window(model, window);
        let context_config = ContextManagerConfig {
            context_window_target: window.max(8_000),
            max_retained_messages: ctx.max_retained_messages,
            auto_summarize_threshold: ctx.auto_summarize_threshold,
            enable_auto_summarize: ctx.enable_auto_summarize,
            max_message_chars_for_summary: 10000,
        };
        let mut manager = ContextManager::new(context_config, model.to_string());
        let budget = crate::context_manager::ContextBudget::new(
            window,
            crate::model_limits::detect_max_output_tokens(model),
            Some(ctx.auto_compact_at).filter(|p| *p > 0),
        )
        .with_soft_limits(soft, headroom);
        tracing::info!(
            "context for {model}: window {window} of {detected}, compacting at {}, up to {} inside a turn",
            budget.compact_at(),
            budget.mid_turn_compact_at()
        );
        crate::context_manager::set_auto_compact_percent(budget.percent(budget.compact_at()));
        manager.set_budget(budget);
        manager
    }

    /// `/context window full|200k|<n>|default` for this session.
    pub fn set_window_override(&mut self, w: Option<dcode_ai_common::config::WindowSetting>) {
        self.window_override = w;
        self.rebuild_context_manager_sync();
    }

    /// Before each turn: at the prune point clear old tool outputs (no
    /// model call); at the compaction point summarize the older history.
    /// Both compare the prompt as the provider measured it (plus what was
    /// added since) with one window (M31).
    async fn maybe_compact_context(&mut self, incoming: usize) {
        // Invariant: at most one summary in the conversation.
        if let Some(merged) = crate::context_manager::merge_stacked_summaries(&self.agent.messages)
        {
            self.agent.compact_messages(merged);
        }
        if !self.auto_compact_enabled() {
            return;
        }
        let budget = self.context_manager.budget();
        let used = self.agent.context_used() as usize + incoming;
        let prune = self.config.memory.context.prune_tool_outputs;
        // The provider's prompt cache is gone after a few idle minutes, so
        // clearing old tool output then costs nothing extra.
        let cache_cold = self
            .agent
            .idle_for()
            .is_some_and(|d| d >= std::time::Duration::from_secs(300));
        if used < budget.compact_at() {
            if prune && cache_cold && used >= budget.prune_at() {
                self.prune_tool_outputs().await;
            }
            return;
        }
        // At the compaction point: clearing old tool output may be enough,
        // once between compactions (each clearing re-sends the prompt).
        if prune
            && !self
                .pruned_since_compaction
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            self.prune_tool_outputs().await;
            if (self.agent.context_used() as usize) + incoming <= budget.prune_at() {
                return;
            }
        }
        let used = self.agent.context_used() as usize + incoming;
        // Nothing old enough to summarize: compacting can't help.
        if self
            .context_manager
            .get_messages_to_summarize(&self.agent.messages)
            .is_empty()
        {
            return;
        }
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::ContextCompaction {
                    phase: "starting".to_string(),
                    message: format!(
                        "Compacting conversation… ({}% of the context window)",
                        budget.percent(used)
                    ),
                    context_tokens: used as u64,
                })
                .await;
        }
        if let Err(e) = self.perform_auto_summarize().await {
            tracing::warn!("compaction failed: {e}");
            self.compaction_failed_notice(&e).await;
        }
    }

    /// Say that an automatic compaction failed (it used to go to the log
    /// only). "Wouldn't free enough room" has its own notice already.
    async fn compaction_failed_notice(&self, error: &str) {
        if error.contains("would not free enough room") || error == "nothing to compact" {
            return;
        }
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::Notice {
                    message: format!(
                        "Automatic compaction failed: {error} — the conversation was kept as it was; /compact tries again"
                    ),
                })
                .await;
        }
    }

    /// The summary model failed, so a plainer extract of the messages was
    /// used instead: say so, once per compaction.
    async fn extract_summary_notice(&self, why: &str) {
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::Notice {
                    message: format!(
                        "The summary model failed ({why}); compacted with a plain extract of the messages instead"
                    ),
                })
                .await;
        }
    }

    /// An idle compaction is worth running now: it's on, the session has
    /// sat idle long enough but the provider's prompt cache is still warm
    /// (past that, compacting saves nothing), the context is big, and there
    /// is older history to summarize.
    pub fn idle_compaction_due(&self) -> bool {
        let c = &self.config.memory.context;
        if !c.idle_compaction || !self.auto_compact_enabled() {
            return false;
        }
        // Keeping the cache warm comes first; compaction once that's over.
        if self.keep_warm_on() && self.warms_this_idle < c.keep_warm_max {
            return false;
        }
        let Some(idle) = self.agent.idle_for() else {
            return false;
        };
        idle_window_open(idle, c.idle_compaction_after_secs)
            && (self.agent.context_used() as usize) >= c.idle_compaction_min_tokens
            && !self
                .context_manager
                .get_messages_to_summarize(&self.agent.messages)
                .is_empty()
    }

    /// Compact while idle (see [`Self::idle_compaction_due`]): summarize the
    /// older history, keep the recent messages. Returns the context size
    /// before and after, or `None` when it wasn't due or didn't work.
    pub async fn idle_compact(&mut self) -> Option<(usize, usize)> {
        if !self.idle_compaction_due() {
            return None;
        }
        let before = self.agent.context_used() as usize;
        if let Some(tx) = self.agent.event_sender() {
            let budget = self.context_manager.budget();
            let _ = tx
                .send(AgentEvent::ContextCompaction {
                    phase: "starting".to_string(),
                    message: format!(
                        "Compacting while idle, before the prompt cache expires… ({}% of the context window)",
                        budget.percent(before)
                    ),
                    context_tokens: before as u64,
                })
                .await;
        }
        if let Err(e) = self.perform_auto_summarize().await {
            tracing::warn!("idle compaction failed: {e}");
            self.compaction_failed_notice(&e).await;
            return None;
        }
        let after = self.agent.context_used() as usize;
        let _ = self.save().await;
        Some((before, after))
    }

    fn keep_warm_on(&self) -> bool {
        self.config.memory.context.keep_warm && !self.keep_warm_unsupported
    }

    /// A keep-warm refresh is due: on, under its limit, the user around, and
    /// the cache about to expire (it lives 5 minutes from the last request).
    pub fn keep_warm_due(&self, user_present: bool) -> bool {
        let c = &self.config.memory.context;
        // Just resumed: warm the history once, right away.
        if self.warm_on_start
            && user_present
            && self.keep_warm_on()
            && (self.agent.context_used() as usize) >= 8_000
        {
            return true;
        }
        user_present
            && self.keep_warm_on()
            && self.warms_this_idle < c.keep_warm_max
            && self.agent.idle_for().is_some_and(keep_warm_window_open)
            // Not worth it for a short conversation.
            && (self.agent.context_used() as usize) >= 8_000
    }

    /// The prompt cache of a long conversation has expired: how many tokens
    /// the next message sends at full price, and about what that costs when
    /// the model has a price.
    pub fn cold_cache(&self) -> Option<(u64, Option<f64>)> {
        const LIFE: std::time::Duration = std::time::Duration::from_secs(300);
        let tokens = self.agent.context_used();
        // `last_cache_hit`: only where the provider reports a cache at all.
        if tokens < 50_000
            || self.last_cache_hit.is_none_or(|h| h == 0)
            || self.agent.idle_for().is_none_or(|d| d < LIFE)
        {
            return None;
        }
        let mut cost = dcode_ai_core::cost::CostTracker::for_model(self.agent.current_model());
        cost.add(tokens, 0);
        Some((tokens, Some(cost.estimated_cost_usd()).filter(|c| *c > 0.0)))
    }

    /// Refresh the prompt cache now. `None` when it didn't happen.
    pub async fn keep_warm(&mut self) -> Option<dcode_ai_core::provider::KeepWarm> {
        let at_start = std::mem::take(&mut self.warm_on_start);
        let before = self.agent.cost_tracker.clone();
        match self.agent.keep_warm(&self.workspace_root.clone()).await {
            Ok(Some(k)) => {
                // The start-up warm-up doesn't use up the pause's warm-ups.
                if !at_start {
                    self.warms_this_idle += 1;
                }
                let after = &self.agent.cost_tracker;
                crate::usage_log::record(&crate::usage_log::TurnUsage {
                    at: Timestamp::now(),
                    workspace: self.workspace_root.display().to_string(),
                    model: format!("{} (keep-warm)", self.model),
                    tokens: k.cache_read + k.cache_write + k.input,
                    input: k.input,
                    cache_read: k.cache_read,
                    cache_write: k.cache_write,
                    cost_usd: (after.estimated_cost_usd() - before.estimated_cost_usd()).max(0.0),
                    session: self.session_id.clone(),
                    ..Default::default()
                });
                Some(k)
            }
            Ok(None) => {
                self.keep_warm_unsupported = true;
                None
            }
            Err(e) => {
                tracing::debug!("keep-warm failed: {e}");
                // Don't retry a failing one every half second.
                self.warms_this_idle = u32::MAX;
                None
            }
        }
    }

    /// Automatic compaction is on and hasn't failed three times in a row.
    fn auto_compact_enabled(&self) -> bool {
        self.context_manager.config().enable_auto_summarize
            && self
                .compaction_failures
                .load(std::sync::atomic::Ordering::Relaxed)
                < dcode_ai_core::agent::MAX_COMPACTION_FAILURES
    }

    /// Clear old tool outputs (keeping the newest 40k tokens of them and
    /// the last few messages). No model call.
    async fn prune_tool_outputs(&mut self) {
        let protect_from = self.agent.messages.len().saturating_sub(6);
        if let Some((pruned, freed)) = crate::context_manager::prune_tool_outputs(
            &self.agent.messages,
            protect_from,
            crate::context_manager::PRUNE_KEEP_TOKENS,
            crate::context_manager::PRUNE_MIN_FREE,
        ) {
            self.pruned_since_compaction
                .store(true, std::sync::atomic::Ordering::Relaxed);
            self.agent.compact_messages(pruned);
            if let Some(tx) = self.agent.event_sender() {
                let _ = tx
                    .send(AgentEvent::ContextCompaction {
                        phase: "completed".to_string(),
                        message: format!("Cleared old tool output (~{}k tokens)", freed / 1000),
                        context_tokens: self.agent.context_used(),
                    })
                    .await;
            }
        }
    }

    /// Perform auto-summarization: generate a summary and apply it to agent messages.
    /// `pre_compact` hooks; `trigger` is `auto` or `manual`.
    pub async fn run_pre_compact_hooks(&self, trigger: &str) {
        self.run_session_hook(
            HookEventKind::PreCompact,
            json!({ "session_id": self.session_id, "trigger": trigger }),
        )
        .await;
    }

    async fn perform_auto_summarize(&mut self) -> Result<(), String> {
        let before = self.agent.context_used();
        let r = self.perform_auto_summarize_inner().await;
        if r.is_ok() {
            let after = self.agent.context_used();
            self.fire_hook(
                "post_compact",
                json!({ "trigger": "auto", "tokens_before": before, "tokens_after": after }),
            )
            .await;
        }
        r
    }

    async fn perform_auto_summarize_inner(&mut self) -> Result<(), String> {
        self.run_pre_compact_hooks("auto").await;
        let messages_to_summarize = self
            .context_manager
            .get_messages_to_summarize(&self.agent.messages);

        if messages_to_summarize.is_empty() {
            // Nothing to summarize — use sliding window compaction
            let compacted = self
                .context_manager
                .get_sliding_window(&self.agent.messages, None);
            if compacted.len() >= self.agent.messages.len() {
                return Err("nothing to compact".into());
            }
            let new_count = self.agent.compact_messages(compacted);
            let new_stats = self.context_manager.stats(&self.agent.messages);

            if let Some(tx) = self.agent.event_sender() {
                let _ = tx
                    .send(AgentEvent::ContextCompaction {
                        phase: "completed".to_string(),
                        message: format!(
                            "Context compacted via sliding window. {} messages → {} messages",
                            new_count + messages_to_summarize.len(),
                            new_count
                        ),
                        context_tokens: new_stats.estimated_tokens as u64,
                    })
                    .await;
            }
            return Ok(());
        };

        // Generate summary prompt
        let summary_prompt = self.context_manager.summary_prompt(&messages_to_summarize);
        let old_count = self.agent.messages.len();

        // Try AI summarization first, fall back to extractive
        let summary_text = match self.summarize_with_ai(&summary_prompt).await {
            Ok(s) if !s.trim().is_empty() => s,
            Ok(_) => {
                tracing::warn!("AI summarization returned empty, using extractive fallback");
                self.extract_summary_notice("it returned nothing").await;
                build_compaction_fallback_summary(&messages_to_summarize)
            }
            Err(e) => {
                tracing::warn!("AI summarization failed ({e}), using extractive fallback");
                self.extract_summary_notice(&e).await;
                build_compaction_fallback_summary(&messages_to_summarize)
            }
        };

        // Apply summary through agent to keep it isolated. A compaction that
        // doesn't free 30% is thrown away (Gemini CLI); three in a row pause
        // automatic compaction (Claude Code's circuit breaker).
        let compacted = self
            .context_manager
            .apply_summary(&self.agent.messages, &summary_text);
        let before = self
            .context_manager
            .stats(&self.agent.messages)
            .estimated_tokens;
        let after = self.context_manager.stats(&compacted).estimated_tokens;
        if !dcode_ai_core::agent::compaction_worked(before, after) {
            let n = self
                .compaction_failures
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1;
            if let Some(tx) = self.agent.event_sender() {
                let _ = tx
                    .send(AgentEvent::ContextCompaction {
                        phase: "completed".to_string(),
                        message: if n >= dcode_ai_core::agent::MAX_COMPACTION_FAILURES {
                            "Compaction couldn't free enough room; auto-compact paused (/compact to try again)".into()
                        } else {
                            "Compaction wouldn't free enough room; kept the conversation as it was".into()
                        },
                        context_tokens: self.agent.context_used(),
                    })
                    .await;
            }
            return Err("compaction would not free enough room".into());
        }
        self.compaction_failures
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.pruned_since_compaction
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let before_used = self.agent.context_used();
        let new_count = self.agent.compact_messages(compacted);
        let new_stats = self.context_manager.stats(&self.agent.messages);
        let _ = before_used;

        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::ContextCompaction {
                    phase: "completed".to_string(),
                    message: format!(
                        "Compacted: {} messages → {} (~{}k tokens: summary, your recent messages, files changed)",
                        old_count,
                        new_count,
                        new_stats.estimated_tokens / 1000
                    ),
                    context_tokens: new_stats.estimated_tokens as u64,
                })
                .await;
        }

        Ok(())
    }

    /// `/compact [focus]` (Claude Code's manual compaction): summarize the
    /// whole conversation with the model, optionally steered by `focus`, and
    /// replace it with that summary. Returns tokens before and after, and the
    /// summary.
    /// Facts the user pinned (`/pin`): kept as a system message at the head
    /// of the history, which every compaction keeps word for word.
    pub fn pins(&self) -> Vec<String> {
        use dcode_ai_common::message::MessageContent;
        self.agent
            .messages
            .iter()
            .find_map(|m| match &m.content {
                MessageContent::Text(t) if m.role == Role::System && t.starts_with(PINS_HEADER) => {
                    Some(
                        t.lines()
                            .skip(1)
                            .filter_map(|l| l.strip_prefix("- "))
                            .map(str::to_string)
                            .collect(),
                    )
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Replaces the pinned facts.
    pub fn set_pins(&mut self, pins: &[String]) {
        use dcode_ai_common::message::{Message, MessageContent};
        let mut messages = self.agent.messages.clone();
        messages.retain(|m| {
            !(m.role == Role::System
                && matches!(&m.content, MessageContent::Text(t) if t.starts_with(PINS_HEADER)))
        });
        if !pins.is_empty() {
            let text = format!(
                "{PINS_HEADER}\n{}",
                pins.iter()
                    .map(|p| format!("- {}", p.replace('\n', " ")))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            let at = ContextManager::leading_system_prefix_len(&messages);
            messages.insert(at, Message::system(text));
        }
        self.agent.messages = messages;
    }

    pub async fn compact_now(
        &mut self,
        focus: Option<&str>,
    ) -> Result<(usize, usize, String), String> {
        use dcode_ai_common::message::Message;
        // Earlier summaries are folded into this one.
        let prefix = ContextManager::leading_system_prefix_len(&self.agent.messages);
        let conversation: Vec<Message> = self.agent.messages[prefix..].to_vec();
        if !conversation.iter().any(|m| m.role != Role::System) {
            return Err("nothing to compact yet".into());
        }
        let before = self
            .context_manager
            .stats(&self.agent.messages)
            .estimated_tokens;
        // A summary of a short conversation is about as long as it: a paid
        // model call that frees nothing.
        let conversation_tokens = self.context_manager.stats(&conversation).estimated_tokens;
        if conversation_tokens < MIN_MANUAL_COMPACT_TOKENS {
            return Err(format!(
                "nothing worth compacting yet (~{conversation_tokens} tokens of conversation)"
            ));
        }
        self.run_pre_compact_hooks("manual").await;
        let mut prompt = self.context_manager.summary_prompt(&conversation);
        if let Some(focus) = focus.map(str::trim).filter(|f| !f.is_empty()) {
            prompt.push_str(&format!(
                "\nThe user asked the summary to focus on: {focus}\nGive that the most detail.\n"
            ));
        }
        // What goes into the summary (shown after, so nothing vanishes
        // unnoticed).
        let dropped = describe_dropped(&conversation);
        let summary = match self.summarize_with_ai(&prompt).await {
            Ok(s) if !s.trim().is_empty() => s,
            Ok(_) => build_compaction_fallback_summary(&conversation),
            Err(e) => {
                tracing::warn!("compaction summary failed ({e}); using extractive summary");
                self.extract_summary_notice(&e).await;
                build_compaction_fallback_summary(&conversation)
            }
        };
        let mut messages: Vec<Message> = self.agent.messages[..prefix].to_vec();
        messages.push(Message::system(format!(
            "{}\n\n{summary}",
            crate::context_manager::SUMMARY_HEADER
        )));
        self.agent.compact_messages(messages);
        self.session_summary = Some(summary.clone());
        let after = self
            .context_manager
            .stats(&self.agent.messages)
            .estimated_tokens;
        self.fire_hook(
            "post_compact",
            json!({ "trigger": "manual", "tokens_before": before, "tokens_after": after }),
        )
        .await;
        // A manual compaction also resets the circuit breaker.
        self.compaction_failures
            .store(0, std::sync::atomic::Ordering::Relaxed);
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::ContextCompaction {
                    phase: "completed".to_string(),
                    message: format!(
                        "Conversation compacted (~{before} → ~{after} tokens) — summarized: {dropped}{}",
                        match self.pins().len() {
                            0 => " · /pin keeps a fact word for word".to_string(),
                            n => format!(" · {n} pinned fact(s) kept as they are"),
                        }
                    ),
                    context_tokens: after as u64,
                })
                .await;
        }
        let _ = self.save().await;
        Ok((before, after, summary))
    }

    /// The agent's mid-turn stages (prune, then compact) with this
    /// session's budget.
    fn mid_turn_compactor(&self) -> Option<dcode_ai_core::agent::Compactor> {
        if !self.context_manager.config().enable_auto_summarize {
            return None;
        }
        let budget = self.context_manager.budget();
        let cm = self.context_manager.clone();
        let cm2 = cm.clone();
        let cm3 = cm.clone();
        let prune: Option<dcode_ai_core::agent::PruneFn> =
            self.config.memory.context.prune_tool_outputs.then(|| {
                Arc::new(
                    |messages: &[dcode_ai_common::message::Message], protect_from| {
                        crate::context_manager::prune_tool_outputs(
                            messages,
                            protect_from,
                            crate::context_manager::PRUNE_KEEP_TOKENS,
                            crate::context_manager::PRUNE_MIN_FREE,
                        )
                    },
                ) as dcode_ai_core::agent::PruneFn
            });
        Some(dcode_ai_core::agent::Compactor {
            // Inside a tool loop: room past the soft point before compacting.
            prune_at: budget.mid_turn_prune_at(),
            compact_at: budget.mid_turn_compact_at(),
            estimate: Arc::new(move |messages| cm3.stats(messages).estimated_tokens),
            prune,
            model: self.summary_model_for(budget.mid_turn_compact_at()),
            prompt: Arc::new(move |messages| {
                let old = cm.get_messages_to_summarize(messages);
                (!old.is_empty()).then(|| cm.summary_prompt(&old))
            }),
            apply: Arc::new(move |messages, summary| {
                if summary.trim().is_empty() {
                    let old = cm2.get_messages_to_summarize(messages);
                    cm2.apply_summary(messages, &build_compaction_fallback_summary(&old))
                } else {
                    cm2.apply_summary(messages, summary)
                }
            }),
            failures: self.compaction_failures.clone(),
            pruned: self.pruned_since_compaction.clone(),
        })
    }

    /// Use AI to generate a summary of the conversation.
    async fn summarize_with_ai(&self, prompt: &str) -> Result<String, String> {
        // ~4 characters a token.
        let summary_model = self.summary_model_for(prompt.len() / 4);
        self.complete_with_model(&summary_model, prompt).await
    }

    /// Summaries go to a cheap model (`[model] compact_model`, else Haiku on
    /// Claude) — unless what's to be summarized (`tokens`) wouldn't fit its
    /// window; then the session's own model writes it.
    fn summary_model_for(&self, tokens: usize) -> String {
        match utility_model(&self.config) {
            Some(m) if tokens <= crate::model_limits::detect_context_window(&m) * 85 / 100 => m,
            _ => self.model.clone(),
        }
    }

    /// One tool-less request to the session's model (e.g. writing an agent
    /// file for `/agents new`). Returns the reply text.
    pub async fn complete_text(&self, prompt: &str) -> Result<String, String> {
        self.complete_with_model(&self.model.clone(), prompt).await
    }

    async fn complete_with_model(&self, model: &str, prompt: &str) -> Result<String, String> {
        let summary_model = model.to_string();
        use dcode_ai_common::message::Message;

        let messages = vec![Message::user(prompt)];

        let mut stream = self
            .agent
            .provider
            .chat(
                &messages,
                &[],
                &summary_model,
                self.workspace_root.as_path(),
            )
            .await
            .map_err(|e| e.to_string())?;

        // Collect the response
        let mut summary = String::new();
        while let Some(chunk) = stream.recv().await {
            match chunk {
                dcode_ai_core::provider::StreamChunk::TextDelta(delta) => {
                    summary.push_str(&delta);
                }
                dcode_ai_core::provider::StreamChunk::Done => break,
                dcode_ai_core::provider::StreamChunk::Error(e)
                | dcode_ai_core::provider::StreamChunk::FatalError(e) => {
                    return Err(e);
                }
                _ => {}
            }
        }

        let summary = summary.trim().to_string();
        if summary.is_empty() {
            return Err("provider returned empty compaction summary".to_string());
        }
        Ok(summary)
    }

    /// The agent's background shell jobs.
    pub fn background_jobs(&self) -> dcode_ai_core::tools::background_exec::BackgroundJobs {
        self.background_jobs.clone()
    }

    pub async fn finish(&mut self, reason: EndReason) {
        self.status = match reason {
            EndReason::Completed | EndReason::UserExit => SessionStatus::Completed,
            EndReason::Error => SessionStatus::Error,
            EndReason::Cancelled => SessionStatus::Cancelled,
        };
        if let Some(tx) = self.agent.event_sender() {
            let _ = tx
                .send(AgentEvent::SessionEnded {
                    reason: reason.clone(),
                })
                .await;
        }
        self.refresh_session_summary();
        if self.config.memory.auto_compact_on_finish {
            let _ = self
                .append_memory_note("session-summary", self.session_summary.clone())
                .await;
        }
        self.run_session_hook(
            HookEventKind::SessionEnd,
            json!({
                "reason": format!("{reason:?}"),
                "session": self.snapshot(),
            }),
        )
        .await;

        // Stop any dev-server preview job so it doesn't linger past the session.
        self.preview_handle.stop();
        self.background_jobs.stop_all();

        // Shutdown MCP servers
        self.mcp_manager.shutdown_all().await;

        if self.should_persist_session() {
            let _ = self.save().await;
            let _ = self.update_last_session().await;
        } else {
            // Session had no meaningful interaction; remove no-op artifacts.
            let _ = self.session_store.delete(&self.session_id).await;
        }
    }

    pub async fn save(&self) -> Result<(), String> {
        if !self.should_persist_session() {
            return Ok(());
        }
        let session = self.current_session_state(Timestamp::now());
        self.session_store
            .save(&session)
            .await
            .map_err(|e| e.to_string())
    }

    /// Mark this session as the last active session for the workspace.
    /// Called after meaningful activity (resume/run_turn/finish) to keep the pointer fresh.
    pub async fn update_last_session(&self) -> Result<(), String> {
        let store = LastSessionStore::new(
            self.workspace_root
                .join(&self.config.session.last_session_file),
        );
        store
            .save(&self.session_id)
            .await
            .map_err(|e| e.to_string())
    }

    fn current_session_state(&self, updated_at: jiff::Timestamp) -> SessionState {
        SessionState {
            meta: SessionMeta {
                id: self.session_id.clone(),
                session_name: self.session_name.clone(),
                created_at: self.created_at,
                updated_at,
                workspace: self.workspace_root.clone(),
                model: self.model.clone(),
                provider: Some(self.config.provider.default),
                status: self.status.clone(),
                pid: self.pid,
                socket_path: self.socket_path.clone(),
                worktree_path: self.worktree_path.clone(),
                branch: self.branch.clone(),
                base_branch: self.base_branch.clone(),
                parent_session_id: self.parent_session_id.clone(),
                child_session_ids: self.child_session_ids.clone(),
                inherited_summary: self.inherited_summary.clone(),
                spawn_reason: self.spawn_reason.clone(),
                session_summary: self.session_summary.clone(),
                orchestration: self.orchestration.clone(),
                goal: self
                    .goal
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(crate::goal::Goal::to_saved)),
            },
            messages: self.agent.messages.clone(),
            total_input_tokens: self.agent.cost_tracker.input_tokens,
            total_output_tokens: self.agent.cost_tracker.output_tokens,
            estimated_cost_usd: self.agent.cost_tracker.estimated_cost_usd(),
        }
    }

    fn should_persist_session(&self) -> bool {
        // A session that was on disk keeps its file, whatever it holds now
        // (a compacted history can be all summary).
        if self.resumed {
            return true;
        }
        // A compaction summary is conversation too.
        if self
            .agent
            .messages
            .iter()
            .any(crate::context_manager::is_summary)
        {
            return true;
        }
        // Ignore seed/system bootstrap content.
        let has_non_system_message = self.agent.messages.iter().any(|m| {
            !matches!(m.role, Role::System)
                && match &m.content {
                    MessageContent::Text(text) => !text.trim().is_empty(),
                    MessageContent::Parts(parts) => !parts.is_empty(),
                }
        });

        has_non_system_message
            || self.agent.cost_tracker.input_tokens > 0
            || self.agent.cost_tracker.output_tokens > 0
            || self
                .session_name
                .as_ref()
                .is_some_and(|name| !name.trim().is_empty())
            || self.parent_session_id.is_some()
            || !self.child_session_ids.is_empty()
            || self.orchestration.is_some()
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.current_session_state(Timestamp::now()).snapshot()
    }

    pub fn compact_summary(&self) -> String {
        build_parent_summary(&self.agent.messages)
    }

    pub fn compaction_preview(&self) -> String {
        build_compaction_preview_summary(&self.context_manager, &self.agent.messages)
    }

    pub fn set_session_summary(&mut self, summary: Option<String>) {
        self.session_summary = summary.filter(|summary| !summary.trim().is_empty());
    }

    pub async fn append_memory_note(
        &self,
        kind: &str,
        content: Option<String>,
    ) -> Result<(), String> {
        let content = content
            .map(|content| content.trim().to_string())
            .filter(|content| !content.is_empty())
            .ok_or_else(|| "memory note content is empty".to_string())?;
        let store = MemoryStore::new(self.memory_store_path());
        let note = MemoryNote {
            id: format!("{}-{}", kind, Timestamp::now().as_millisecond()),
            created_at: Timestamp::now(),
            kind: kind.to_string(),
            title: Some(
                self.session_name
                    .clone()
                    .unwrap_or_else(|| self.session_id.clone()),
            ),
            content,
        };
        store
            .append_note(note, self.config.memory.max_notes)
            .await
            .map(|_| ())
    }

    pub fn memory_store_path(&self) -> PathBuf {
        resolve_memory_path(&self.config, &self.workspace_root)
    }

    /// Fork the current session: keep the full conversation but assign a new
    /// session ID, recording the original as the parent. The original session
    /// file is left untouched; future saves go to the new ID.
    pub fn fork_session(&mut self) -> String {
        let parent = self.session_id.clone();
        self.session_id = generate_session_id();
        self.parent_session_id = Some(parent);
        self.session_name = self.session_name.take().map(|n| format!("{n} (fork)"));
        self.child_session_ids.clear();
        self.attach_checkpoints();
        self.session_id.clone()
    }

    /// Snapshot the conversation messages — used by `/side` to start an
    /// ephemeral aside whose context is thrown away on return.
    pub fn snapshot_messages(&self) -> Vec<Message> {
        self.agent.messages.clone()
    }

    /// Restore messages captured by [`snapshot_messages`], discarding anything
    /// added since (returning from a `/side` aside to the main thread).
    pub fn restore_messages(&mut self, messages: Vec<Message>) {
        self.agent.messages = messages;
        self.agent.invalidate_rewind_positions();
    }

    /// Write a line to an `interactive_exec` session's stdin locally (e.g. the
    /// user typing a password via `/input`). The text never reaches the model.
    pub fn interactive_write(&self, id: u32, text: &str) -> Result<(), String> {
        self.interactive_handle.write_line(id, text)
    }

    /// List active interactive sessions as `(id, running, command)`.
    pub fn interactive_sessions(&self) -> Vec<(u32, bool, String)> {
        self.interactive_handle.sessions()
    }

    /// Reset for a fresh session: new ID, rebuild system prompt, clear lineage and cost.
    pub fn reset_for_new_session(&mut self) {
        self.session_id = generate_session_id();
        self.session_name = None;
        self.agent.messages.clear();
        self.agent.invalidate_rewind_positions();
        let mut system_prompt = build_system_prompt(
            &self.config,
            &self.workspace_root,
            self.orchestration.as_ref(),
        );
        if let Some(section) = memory_prompt_section(&self.config, &self.workspace_root) {
            system_prompt.push_str(&section);
        }
        self.agent.set_system_prompt(system_prompt);
        self.child_session_ids.clear();
        self.parent_session_id = None;
        self.inherited_summary = None;
        self.spawn_reason = None;
        self.session_summary = None;
        self.agent.cost_tracker = Default::default();
        self.status = SessionStatus::Running;
        self.created_at = Timestamp::now();
        self.compaction_failures
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.session_store =
            SessionStore::new(self.workspace_root.join(&self.config.session.history_dir));
        self.attach_checkpoints();
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn session_name(&self) -> Option<&str> {
        self.session_name.as_deref()
    }

    pub fn set_session_name(&mut self, session_name: Option<String>) {
        self.session_name = session_name.and_then(|name| normalize_session_name(&name));
    }

    pub fn undo_last_turn(&mut self) -> Result<Option<String>, String> {
        self.agent.undo_last_turn()
    }

    pub fn redo_last_turn(&mut self) -> Result<Option<String>, String> {
        self.agent.redo_last_turn()
    }

    pub fn status(&self) -> &SessionStatus {
        &self.status
    }

    pub fn agent(&self) -> &AgentLoop {
        &self.agent
    }

    pub fn agent_mut(&mut self) -> &mut AgentLoop {
        &mut self.agent
    }

    /// Apply a new [`DcodeAiConfig`] and rebuild the active LLM provider (in-session provider switch).
    /// `config`'s model, ready for a running turn (see
    /// [`AgentLoop::step_change`]).
    pub fn model_change(
        config: &DcodeAiConfig,
    ) -> Result<dcode_ai_core::agent::ModelChange, ProviderError> {
        let model = config.provider.active_model().to_string();
        Ok(dcode_ai_core::agent::ModelChange {
            provider: build_provider(config)?,
            utility_model: utility_model(config),
            context_token_limit: Self::make_context_manager(config, &model, None)
                .budget()
                .hard_limit(),
            model,
        })
    }

    pub fn apply_dcode_ai_config(&mut self, config: DcodeAiConfig) -> Result<(), ProviderError> {
        let provider = build_provider(&config)?;
        // A pick the last turn no longer got to is older than this one.
        if let Ok(mut change) = self.agent.step_change().lock() {
            change.model = None;
        }
        self.config = config;
        self.model = self.config.provider.active_model().to_string();
        let m = self.model.clone();
        let utility = utility_model(&self.config);
        let agent = self.agent_mut();
        agent.model = m;
        agent.utility_model = utility;
        agent.replace_provider(provider);
        self.rebuild_context_manager_sync();
        Ok(())
    }

    /// Sync `config` and rebuild the system prompt in place (used when config
    /// changes mid-session, e.g. `/personality`). No provider rebuild.
    pub fn refresh_system_prompt(&mut self, config: DcodeAiConfig) {
        self.config = config;
        let system_prompt = build_system_prompt(
            &self.config,
            &self.workspace_root,
            self.orchestration.as_ref(),
        );
        self.agent.replace_system_prompt(system_prompt);
    }

    /// Rebuild the context budget (model switch, `/context window`).
    fn rebuild_context_manager_sync(&mut self) {
        self.context_manager =
            Self::make_context_manager(&self.config, &self.model, self.window_override.as_ref());
        self.agent
            .set_context_token_limit(self.context_manager.budget().hard_limit());
    }

    pub fn request_cancel(&self) {
        self.agent.request_cancel();
    }

    /// This session's background sub-agents (to stop one from the TUI).
    pub fn background_agents(&self) -> dcode_ai_core::tools::spawn_subagent::BackgroundAgents {
        self.background_agents.clone()
    }

    pub fn workflow_runs(&self) -> dcode_ai_core::tools::workflow_runs::WorkflowRuns {
        self.workflow_runs.clone()
    }

    /// Give a read-only helper on the cheap model a look (`/sidekick`): a
    /// new one, or the next message for `resume`. Its report arrives as
    /// `BackgroundAgentFinished`. Returns its id.
    pub fn start_helper(&self, resume: Option<String>, task: String) -> Option<String> {
        let id = resume.clone().unwrap_or_else(generate_session_id);
        let (reply, _) = oneshot::channel();
        let req = SpawnRequest {
            task,
            agent: None,
            focus_files: Vec::new(),
            use_worktree: false,
            explore: true,
            parent_mode: None,
            background: true,
            browser_task: false,
            child_id: resume.is_none().then(|| id.clone()),
            resume,
            fork: false,
            model: None,
            parent_messages: None,
            agents: self.background_agents.clone(),
            // It only reads; anything that would ask is refused.
            approval: None,
            reply,
        };
        self.helper_spawn_tx.as_ref()?.try_send(req).ok()?;
        Some(id)
    }

    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        self.agent.cancel_handle()
    }

    /// Inbox for messages the user sends while a turn runs.
    pub fn steer_handle(&self) -> dcode_ai_core::agent::SteerInbox {
        self.agent.steer_handle()
    }

    pub fn set_worktree_info(
        &mut self,
        worktree_path: PathBuf,
        branch: String,
        base_branch: String,
    ) {
        self.worktree_path = Some(worktree_path);
        self.branch = Some(branch);
        self.base_branch = Some(base_branch);
    }

    pub fn set_parent(
        &mut self,
        parent_id: String,
        summary: Option<String>,
        reason: Option<String>,
    ) {
        self.parent_session_id = Some(parent_id);
        self.inherited_summary = summary;
        if self.session_name.is_none()
            && let Some(ref task) = reason
            && let Some(name) = derive_session_name(task)
        {
            self.session_name = Some(name);
        }
        self.spawn_reason = reason;
    }

    pub fn add_child(&mut self, child_id: String) {
        if !self.child_session_ids.contains(&child_id) {
            self.child_session_ids.push(child_id);
        }
    }

    pub fn event_tx(&self) -> Option<tokio::sync::mpsc::Sender<AgentEvent>> {
        self.agent.event_sender()
    }

    pub fn session_store(&self) -> &SessionStore {
        &self.session_store
    }

    fn refresh_session_summary(&mut self) {
        self.set_session_summary(Some(self.compact_summary()));
    }

    /// Run the hooks for a named event (`post_compact`, `cwd_changed`, …),
    /// with the session id added to the payload. Best effort.
    pub async fn fire_hook(&self, event: &'static str, mut payload: serde_json::Value) {
        let Some(hooks) = &self.hooks else {
            return;
        };
        let kind = HookEventKind::Named(event);
        if !hooks.listens(kind) {
            return;
        }
        if let Some(o) = payload.as_object_mut() {
            o.insert("session_id".into(), json!(self.session_id));
            o.insert("hook_event_name".into(), json!(event));
        }
        hooks.run_best_effort(kind, None, &payload).await;
    }

    async fn run_session_hook(&self, event: HookEventKind, payload: serde_json::Value) {
        if let Some(hooks) = &self.hooks {
            hooks.run_best_effort(event, None, &payload).await;
        }
    }
    /// Re-read MCP servers and hooks from config files and enabled plugins
    /// and apply the difference to this live session: connect new servers
    /// and register their tools, drop removed ones, swap the hooks.
    pub async fn reload_extensions(&mut self) -> Result<String, String> {
        let fresh =
            DcodeAiConfig::load_for_workspace(&self.workspace_root).map_err(|e| e.to_string())?;
        let want: Vec<dcode_ai_common::config::McpServerConfig> = fresh
            .mcp
            .servers
            .iter()
            .filter(|s| s.enabled)
            .cloned()
            .collect();
        let have: Vec<String> = self
            .config
            .mcp
            .servers
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.name.clone())
            .collect();

        let removed: Vec<String> = have
            .iter()
            .filter(|n| !want.iter().any(|w| &w.name == *n))
            .cloned()
            .collect();
        for name in &removed {
            if let Some(late) = self.agent.late_mcp.as_mut() {
                late.forget(name);
            }
            let prefix = dcode_ai_core::tools::mcp::mcp_tool_prefix(name);
            self.agent
                .tools
                .retain_by_name(|tool| !tool.starts_with(&prefix));
            self.mcp_manager.disconnect(name).await;
        }

        let added: Vec<dcode_ai_common::config::McpServerConfig> = want
            .iter()
            .filter(|w| !have.contains(&w.name))
            .cloned()
            .collect();
        let mut failed = Vec::new();
        let mut tool_count = 0;
        if !added.is_empty() {
            let (tools, errors) = tokio::time::timeout(
                std::time::Duration::from_secs(20),
                load_mcp_tools_tolerant(&self.mcp_manager, &added),
            )
            .await
            .unwrap_or_else(|_| {
                (
                    Vec::new(),
                    added
                        .iter()
                        .map(|s| (s.name.clone(), "timed out".to_string()))
                        .collect(),
                )
            });
            tool_count = tools.len();
            for tool in tools {
                self.agent.tools.register(tool);
            }
            if let Some(note) = mcp_failure_note(&errors) {
                self.add_turn_note(note);
            }
            failed = errors;
        }

        self.config.mcp.servers = fresh.mcp.servers;
        self.config.hooks = fresh.hooks;
        let runner = HookRunner::new(self.config.hooks.clone())
            .with_project_dir(self.workspace_root.clone());
        self.hooks = runner.has_any().then_some(runner);
        self.agent.set_hooks(self.hooks.clone());
        self.fire_hook("config_change", json!({ "source": "reload" }))
            .await;

        let mut parts = Vec::new();
        if !added.is_empty() {
            parts.push(format!(
                "+{} MCP server(s), {tool_count} tool(s)",
                added.len() - failed.len()
            ));
        }
        if !removed.is_empty() {
            parts.push(format!("−{} MCP server(s)", removed.len()));
        }
        for (server, error) in &failed {
            parts.push(format!("`{server}` failed: {error}"));
        }
        Ok(if parts.is_empty() {
            "hooks reloaded; MCP servers unchanged".into()
        } else {
            format!("{}; hooks reloaded", parts.join(", "))
        })
    }

    pub fn mcp_manager(&self) -> &Arc<McpConnectionManager> {
        &self.mcp_manager
    }

    /// Tools this session has from MCP server `name`.
    pub fn mcp_tool_count(&self, name: &str) -> usize {
        let prefix = dcode_ai_core::tools::mcp::mcp_tool_prefix(name);
        self.agent
            .tools
            .count_matching(|tool| tool.starts_with(&prefix))
    }

    /// Drop MCP server `name` from this session: its connection and tools.
    pub async fn disconnect_mcp_server(&mut self, name: &str) {
        if let Some(late) = self.agent.late_mcp.as_mut() {
            late.forget(name);
        }
        let prefix = dcode_ai_core::tools::mcp::mcp_tool_prefix(name);
        self.agent
            .tools
            .retain_by_name(|tool| !tool.starts_with(&prefix));
        self.mcp_manager.disconnect(name).await;
    }

    /// Connect MCP server `name` again (after a sign-in, or to retry) and
    /// add its tools to the session. Returns how many tools it has.
    pub async fn reconnect_mcp_server(&mut self, name: &str) -> Result<usize, String> {
        let server = self
            .config
            .mcp
            .servers
            .iter()
            .find(|s| s.name == name)
            .cloned()
            .ok_or_else(|| format!("no MCP server named `{name}`"))?;
        self.disconnect_mcp_server(name).await;
        let (tools, errors) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            load_mcp_tools_tolerant(&self.mcp_manager, std::slice::from_ref(&server)),
        )
        .await
        .unwrap_or_else(|_| (Vec::new(), vec![(name.to_string(), "timed out".into())]));
        if let Some((_, error)) = errors.into_iter().next() {
            return Err(error);
        }
        let count = tools.len();
        register_mcp_tools(
            &mut self.agent.tools,
            tools,
            self.config.mcp.tool_search_threshold,
        );
        Ok(count)
    }
}

/// Keep dcode-ai's private workspace state out of git while leaving
/// shareable files (`.dcode-ai/commands`, `agents`, `skills`) committable.
/// Written once, only when `.dcode-ai/` has no `.gitignore` yet.
const PRIVATE_GITIGNORE: &str = "\
# dcode-ai private state (generated; edit freely)
sessions/
worktrees/
config.local.toml
mcp.json
memory.json
.last_session
.history
*.log
";

fn ensure_private_gitignore(workspace_root: &Path) {
    let dir = workspace_root.join(".dcode-ai");
    let path = dir.join(".gitignore");
    if path.exists() {
        return;
    }
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(&path, PRIVATE_GITIGNORE);
    }
}

/// Whether `model` plausibly belongs to `provider`: Claude API ids
/// (`claude-opus-5-5`, aliases) are the Anthropic provider's; Copilot ids
/// are dotted or provider-native (`claude-sonnet-5`, `gpt-5-mini`).
fn model_fits_provider(model: &str, provider: dcode_ai_common::config::ProviderKind) -> bool {
    use dcode_ai_common::config::ProviderKind;
    if dcode_ai_core::routing::is_auto(model) {
        return true;
    }
    let m = model.to_ascii_lowercase();
    let claude_api_id = matches!(m.as_str(), "opus" | "sonnet" | "haiku" | "fable")
        || (m.starts_with("claude-")
            && m.rsplit('-')
                .next()
                .is_some_and(|last| last.chars().all(|c| c.is_ascii_digit()))
            && m.matches('-').count() >= 3);
    match provider {
        ProviderKind::Anthropic => m.starts_with("claude") || claude_api_id,
        ProviderKind::Copilot => !claude_api_id,
        // Whatever the server has; Claude API ids are never local.
        ProviderKind::Local => !claude_api_id && !m.starts_with("claude"),
        // OpenAI ids (gpt-…, o-series, codex-…).
        ProviderKind::Codex => !claude_api_id && !m.starts_with("claude") && !m.contains("gemini"),
        // `<vendor>/<model>` ids (and `openrouter/auto`).
        ProviderKind::OpenRouter => m.contains('/'),
    }
}

fn is_context_limit_error(err: &ProviderError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("context window")
        || msg.contains("context length")
        || msg.contains("prompt is too long")
        || msg.contains("context exceeds")
        || msg.contains("max tokens")
        || msg.contains("token limit")
        || msg.contains("conversation too long")
}

/// Memory store location: `[memory].file_path`, workspace-relative by default.
pub fn resolve_memory_path(config: &DcodeAiConfig, workspace_root: &Path) -> PathBuf {
    if config.memory.file_path.is_absolute() {
        config.memory.file_path.clone()
    } else {
        workspace_root.join(&config.memory.file_path)
    }
}

/// How many of the newest memory notes are recalled into the system prompt.
const MEMORY_RECALL_LIMIT: usize = 30;
/// Cap per recalled note so one huge note can't blow up the prompt.
const MEMORY_NOTE_CHARS: usize = 300;

/// Render stored memory notes as a system-prompt section — the recall side of
/// the `save_memory` tool (and `/memory` notes). Sync on purpose: it is called
/// from sync session resets and reads one small local JSON file. Returns None
/// when there is nothing to recall so the prompt stays untouched.
fn memory_prompt_section(config: &DcodeAiConfig, workspace_root: &Path) -> Option<String> {
    let read = |path: PathBuf| -> Vec<crate::memory_store::MemoryNote> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<crate::memory_store::MemoryState>(&raw).ok())
            .map(|s| s.notes)
            .unwrap_or_default()
    };
    let user = crate::memory_tool::user_memory_path()
        .map(read)
        .unwrap_or_default();
    let project = read(resolve_memory_path(config, workspace_root));
    render_memory_section(&user, &project, config.memory.auto)
}

fn render_memory_section(
    user: &[crate::memory_store::MemoryNote],
    project: &[crate::memory_store::MemoryNote],
    auto: bool,
) -> Option<String> {
    let mut out = String::new();
    let line = |note: &crate::memory_store::MemoryNote| {
        let mut line: String = note
            .content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if line.chars().count() > MEMORY_NOTE_CHARS {
            line = line.chars().take(MEMORY_NOTE_CHARS).collect::<String>() + "…";
        }
        format!("- [{}] {}\n", note.kind, line)
    };
    if !user.is_empty() || !project.is_empty() {
        out.push_str(
            "\n\n## Persistent memory (from past sessions)\n\
             Durable notes saved earlier (newest first). Honor them unless the \
             user says otherwise; update them with `save_memory` when they change.\n",
        );
        if !user.is_empty() {
            out.push_str("\nAbout the user (every project):\n");
            for note in user.iter().rev().take(MEMORY_RECALL_LIMIT / 2) {
                out.push_str(&line(note));
            }
        }
        if !project.is_empty() {
            out.push_str("\nThis project:\n");
            for note in project.iter().rev().take(MEMORY_RECALL_LIMIT) {
                out.push_str(&line(note));
            }
        }
    }
    if auto {
        out.push_str(
            "\n\n## Auto memory\n\
             Without being asked, call `save_memory` when the user corrects you, \
             states a preference or a way they like to work (scope \"user\"), or \
             when you learn a non-obvious fact about this project that a future \
             session would need (scope \"project\"): build or test commands, \
             conventions, decisions and their reasons. Save one short, \
             self-contained sentence; skip anything the code or git history \
             already shows, and never save secrets.\n",
        );
    }
    (!out.is_empty()).then_some(out)
}

fn parse_json_values_on_line(line: &str) -> Vec<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let de = serde_json::Deserializer::from_str(trimmed);
    for res in de.into_iter::<Value>() {
        match res {
            Ok(v) => out.push(v),
            Err(_) => break,
        }
    }
    out
}

fn value_to_event(v: Value) -> Option<AgentEvent> {
    if v.get("event").is_some() {
        serde_json::from_value::<EventEnvelope>(v)
            .ok()
            .map(|env| env.event)
    } else {
        serde_json::from_value::<AgentEvent>(v).ok()
    }
}

async fn recover_messages_from_event_log(path: &Path) -> Vec<Message> {
    let Ok(raw) = tokio::fs::read_to_string(path).await else {
        return Vec::new();
    };

    let mut recovered = Vec::new();
    for line in raw.lines() {
        for v in parse_json_values_on_line(line) {
            let Some(event) = value_to_event(v) else {
                continue;
            };
            if let AgentEvent::MessageReceived { role, content } = event {
                match role.as_str() {
                    "user" => recovered.push(Message::user(content)),
                    "assistant" => recovered.push(Message::assistant(content)),
                    _ => {}
                }
            }
        }
    }

    let mut dedup = Vec::new();
    for msg in recovered {
        if dedup.last() != Some(&msg) {
            dedup.push(msg);
        }
    }
    dedup
}

/// Spawns the event fanout task: writes events to disk as `EventEnvelope`,
/// broadcasts over IPC, and renders to the provided callback.
pub fn spawn_event_fanout(
    mut event_rx: mpsc::Receiver<AgentEvent>,
    log_path: PathBuf,
    ipc_handle: Option<IpcHandle>,
    on_event: Option<EventFanoutCallback>,
    parent_forward: Option<(String, mpsc::Sender<AgentEvent>)>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (event_tx, _command_rx) = match ipc_handle {
            Some(h) => {
                let (etx, crx) = h.into_parts();
                (Some(etx), Some(crx))
            }
            None => (None, None),
        };

        // The sessions folder may not exist yet in a fresh workspace.
        if let Some(dir) = log_path.parent() {
            let _ = tokio::fs::create_dir_all(dir).await;
        }
        let mut log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .await
            .ok();

        let mut event_id: u64 = 0;
        while let Some(event) = event_rx.recv().await {
            event_id += 1;
            if let Some((ref child_id, ref ptx)) = parent_forward
                && let Some(fwd) = map_child_event_for_parent_broadcast(child_id, &event)
            {
                let _ = ptx.send(fwd).await;
            }
            let live_only = event.is_live_only();
            let envelope = EventEnvelope::new(event_id, event);
            if let Some(ref tx) = event_tx {
                let line = serde_json::to_string(&envelope).unwrap_or_default();
                let _ = tx.send(line);
            }

            if !live_only
                && let Some(file) = log_file.as_mut()
                && let Ok(line) = serde_json::to_string(&envelope)
            {
                let _ = file.write_all(line.as_bytes()).await;
                let _ = file.write_all(b"\n").await;
            }

            if let Some(ref cb) = on_event {
                cb(&envelope);
            }
        }
    })
}

/// Spawns a task that consumes IPC commands and resolves approvals/cancellation.
pub fn spawn_command_consumer(
    command_rx: mpsc::UnboundedReceiver<AgentCommand>,
    approval_pending: Option<ApprovalPendingMap>,
    question_pending: Option<QuestionPendingMap>,
    cancel_tx: Option<oneshot::Sender<()>>,
) -> tokio::task::JoinHandle<()> {
    spawn_command_consumer_with_store(
        command_rx,
        approval_pending,
        question_pending,
        cancel_tx,
        None,
        None,
        None,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionControlCommand {
    Cancel,
    Shutdown,
}

/// Extended command consumer with optional event fanout, prompt forwarding, and session control.
pub fn spawn_command_consumer_with_store(
    mut command_rx: mpsc::UnboundedReceiver<AgentCommand>,
    approval_pending: Option<ApprovalPendingMap>,
    question_pending: Option<QuestionPendingMap>,
    cancel_tx: Option<oneshot::Sender<()>>,
    event_tx: Option<mpsc::Sender<AgentEvent>>,
    prompt_tx: Option<mpsc::UnboundedSender<String>>,
    control_tx: Option<mpsc::UnboundedSender<SessionControlCommand>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut cancel = cancel_tx;
        // Joined people's names, by their id.
        let mut people: HashMap<String, String> = HashMap::new();
        while let Some(cmd) = command_rx.recv().await {
            match cmd {
                AgentCommand::ApproveToolCall { call_id } => {
                    if let Some(ref p) = approval_pending
                        && let Ok(mut m) = p.lock()
                        && let Some(tx) = m.remove(&call_id)
                    {
                        let _ = tx.send(ApprovalVerdict::Approved);
                    }
                }
                AgentCommand::DenyToolCall { call_id } => {
                    if let Some(ref p) = approval_pending
                        && let Ok(mut m) = p.lock()
                        && let Some(tx) = m.remove(&call_id)
                    {
                        let _ = tx.send(ApprovalVerdict::Denied);
                    }
                }
                AgentCommand::Cancel => {
                    // Deny all pending approvals so the approval handler
                    // doesn't stay blocked for 300 seconds while cancel
                    // was already requested.
                    if let Some(ref p) = approval_pending
                        && let Ok(mut m) = p.lock()
                    {
                        for (_, tx) in m.drain() {
                            let _ = tx.send(ApprovalVerdict::Denied);
                        }
                    }
                    if let Some(tx) = cancel.take() {
                        let _ = tx.send(());
                    }
                    if let Some(ref tx) = control_tx {
                        let _ = tx.send(SessionControlCommand::Cancel);
                    } else if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::SessionEnded {
                                reason: EndReason::Cancelled,
                            })
                            .await;
                    }
                }
                AgentCommand::Shutdown => {
                    if let Some(tx) = cancel.take() {
                        let _ = tx.send(());
                    }
                    if let Some(ref tx) = control_tx {
                        let _ = tx.send(SessionControlCommand::Shutdown);
                    } else if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::SessionEnded {
                                reason: EndReason::UserExit,
                            })
                            .await;
                    }
                    break;
                }
                AgentCommand::SendMessage { content } => {
                    if let Some(ref tx) = prompt_tx {
                        let _ = tx.send(content);
                    } else if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::MessageReceived {
                                role: "user".into(),
                                content,
                            })
                            .await;
                    }
                }
                AgentCommand::AnswerQuestion {
                    question_id,
                    selection,
                } => {
                    if let Some(ref qp) = question_pending
                        && let Ok(mut m) = qp.lock()
                        && let Some(tx) = m.remove(&question_id)
                    {
                        let _ = tx.send(selection);
                    }
                }
                AgentCommand::Hello { person, name } => {
                    let name = clean_person_name(&name);
                    people.insert(person.clone(), name.clone());
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::PersonJoined {
                                person,
                                name,
                                role: "join".into(),
                            })
                            .await;
                    }
                }
                AgentCommand::Heartbeat { person } => {
                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::PersonSeen { person }).await;
                    }
                }
                AgentCommand::Bye { person } => {
                    let name = people.remove(&person).unwrap_or_default();
                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::PersonLeft { person, name }).await;
                    }
                }
                AgentCommand::Chat {
                    person,
                    text,
                    name,
                    image,
                } => {
                    let name = people
                        .get(&person)
                        .cloned()
                        .or_else(|| name.map(|n| clean_person_name(&n)))
                        .unwrap_or_else(|| "someone".into());
                    let text: String = text.trim().chars().take(2000).collect();
                    let image = image.filter(|i| i.is_acceptable()).map(|mut i| {
                        i.name = i.name.chars().take(80).collect();
                        i
                    });
                    if let Some(ref tx) = event_tx
                        && (!text.is_empty() || image.is_some())
                    {
                        let _ = tx
                            .send(AgentEvent::PersonChat {
                                person,
                                name,
                                text,
                                image,
                            })
                            .await;
                    }
                }
                AgentCommand::TodoAdd { person, text, name } => {
                    let by = people
                        .get(&person)
                        .cloned()
                        .or_else(|| name.map(|n| clean_person_name(&n)))
                        .unwrap_or_else(|| "someone".into());
                    let text: String = text.trim().chars().take(500).collect();
                    if let Some(ref tx) = event_tx
                        && !text.is_empty()
                    {
                        let _ = tx
                            .send(AgentEvent::TeamTodoAdded {
                                id: new_todo_id(),
                                text,
                                by,
                            })
                            .await;
                    }
                }
                AgentCommand::TodoDone { person, id, name } => {
                    let by = people
                        .get(&person)
                        .cloned()
                        .or_else(|| name.map(|n| clean_person_name(&n)))
                        .unwrap_or_else(|| "someone".into());
                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::TeamTodoDone { id, by }).await;
                    }
                }
                AgentCommand::PeerMessage { from, text } => {
                    // Only an interactive session shows and answers these.
                    if let Some(ref tx) = prompt_tx {
                        let _ = tx.send(dcode_ai_common::peer_message::wrap_line(&from, &text));
                    }
                }
                AgentCommand::Say {
                    person,
                    content,
                    name,
                } => {
                    let name = people
                        .get(&person)
                        .cloned()
                        .or_else(|| name.map(|n| clean_person_name(&n)))
                        .unwrap_or_else(|| "someone".into());
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::PersonSaid {
                                person,
                                name: name.clone(),
                                text: content.clone(),
                            })
                            .await;
                    }
                    // The agent knows who is asking.
                    let content = format!("(from {name}) {content}");
                    if let Some(ref tx) = prompt_tx {
                        let _ = tx.send(content);
                    } else if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(AgentEvent::MessageReceived {
                                role: "user".into(),
                                content,
                            })
                            .await;
                    }
                }
            }
        }
    })
}

/// A short random id for a shared to-do item.
pub fn new_todo_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let t = Timestamp::now().as_nanosecond() as u64;
    format!(
        "{:08x}",
        (t ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15)) & 0xffff_ffff
    )
}

/// A name someone gives to show in the office: letters, digits, spaces and
/// `-_.`, at most 24 characters; "guest" when nothing is left.
pub fn clean_person_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .take(24)
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.is_empty() {
        "guest".into()
    } else {
        cleaned
    }
}

/// IPC-based approval handler that waits for approve/deny commands from
/// connected clients (e.g. CLI over the session socket).
pub struct IpcApprovalHandler {
    pending: ApprovalPendingMap,
}

impl IpcApprovalHandler {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn pending(&self) -> ApprovalPendingMap {
        self.pending.clone()
    }
}

#[async_trait::async_trait]
impl ApprovalHandler for IpcApprovalHandler {
    // The terminal, `/watch` and the /dive panel all list a batch in full.
    fn shows_description(&self) -> bool {
        true
    }

    async fn resolve(
        &self,
        call: &dcode_ai_common::tool::ToolCall,
        _description: &str,
    ) -> ApprovalVerdict {
        let (tx, rx) = oneshot::channel();
        {
            let mut m = self.pending.lock().unwrap();
            m.insert(call.id.clone(), tx);
        }
        match tokio::time::timeout(std::time::Duration::from_secs(300), rx).await {
            Ok(Ok(verdict)) => verdict,
            _ => {
                let mut m = self.pending.lock().unwrap();
                m.remove(&call.id);
                ApprovalVerdict::Denied
            }
        }
    }
}

/// Auto-deny handler for non-interactive sessions.
struct AutoDenyHandler;

#[async_trait::async_trait]
impl ApprovalHandler for AutoDenyHandler {
    async fn resolve(
        &self,
        _call: &dcode_ai_common::tool::ToolCall,
        _description: &str,
    ) -> ApprovalVerdict {
        ApprovalVerdict::Denied
    }
}

/// Below this much conversation (tokens) `/compact` declines: the summary
/// would be about as long as what it replaces.
const MIN_MANUAL_COMPACT_TOKENS: usize = 4_000;

/// A cheap model for small side questions (auto mode's command check):
/// `[model] compact_model` when set, Haiku on Claude, else the main model.
pub(crate) fn utility_model(config: &DcodeAiConfig) -> Option<String> {
    if let Some(m) = config.model.compact_model.as_deref() {
        return Some(config.model.resolve_alias(m));
    }
    (config.provider.default == dcode_ai_common::config::ProviderKind::Anthropic)
        .then(|| config.model.resolve_alias("haiku"))
}

/// Spawns a background task that consumes spawn requests from the sub-agent tool
/// and runs child sessions. Each child session inherits parent context.
#[cfg(test)]
mod tests;

#[cfg(test)]
mod private_gitignore_tests {
    use super::*;

    #[test]
    fn writes_once_and_keeps_user_edits() {
        let dir = tempfile::tempdir().unwrap();
        ensure_private_gitignore(dir.path());
        let path = dir.path().join(".dcode-ai/.gitignore");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("sessions/") && text.contains("config.local.toml"));
        assert!(!text.contains("commands"));
        std::fs::write(&path, "custom\n").unwrap();
        ensure_private_gitignore(dir.path());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "custom\n");
    }
}

#[cfg(test)]
mod model_fit_tests {
    use super::model_fits_provider;
    use dcode_ai_common::config::ProviderKind::{Anthropic, Copilot};

    #[test]
    fn resume_keeps_only_models_the_provider_serves() {
        assert!(model_fits_provider("claude-opus-5-5", Anthropic));
        assert!(!model_fits_provider("claude-opus-5-5", Copilot));
        assert!(model_fits_provider("claude-sonnet-5", Copilot));
        assert!(model_fits_provider("gpt-5-mini", Copilot));
        assert!(!model_fits_provider("gpt-5-mini", Anthropic));
        assert!(!model_fits_provider("sonnet", Copilot));
    }
}

/// The pinned-facts message's first line.
pub const PINS_HEADER: &str =
    "Pinned facts — the user asked to keep these exactly; treat them as true:";

/// What a compaction folds into its summary, in a line: messages, tool
/// calls by tool, files read or changed.
fn describe_dropped(conversation: &[dcode_ai_common::message::Message]) -> String {
    let users = conversation.iter().filter(|m| m.role == Role::User).count();
    let mut tools: std::collections::BTreeMap<String, usize> = Default::default();
    let mut files: std::collections::BTreeSet<String> = Default::default();
    for m in conversation {
        for c in m.tool_calls.iter().flatten() {
            *tools.entry(c.name.clone()).or_default() += 1;
            let args = match &c.arguments {
                serde_json::Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
                v => v.clone(),
            };
            if let Some(p) = args["path"].as_str().or_else(|| args["file_path"].as_str()) {
                files.insert(p.to_string());
            }
        }
    }
    let mut parts = vec![format!(
        "{} message(s), {users} from you",
        conversation.len()
    )];
    if !tools.is_empty() {
        let mut t: Vec<(String, usize)> = tools.into_iter().collect();
        t.sort_by_key(|x| std::cmp::Reverse(x.1));
        parts.push(format!(
            "tool calls: {}",
            t.iter()
                .take(5)
                .map(|(n, c)| format!("{n} ×{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !files.is_empty() {
        let shown: Vec<&str> = files.iter().take(6).map(String::as_str).collect();
        parts.push(format!(
            "files: {}{}",
            shown.join(", "),
            if files.len() > 6 {
                format!(" +{}", files.len() - 6)
            } else {
                String::new()
            }
        ));
    }
    parts.join(" · ")
}
