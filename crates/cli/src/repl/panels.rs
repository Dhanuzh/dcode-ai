//! Commands that open a popup or a view, or only read: `/models`, `/status`,
//! `/sessions`, `/config`, … They work from a [`Panels`] copy of the session
//! instead of the session itself, so they also open while a turn is going
//! (the turn holds the session).

use super::cmd_session::{DatedEntry, nest_children, spawn_session_text_loader};
use super::*;

/// One `/run-bg` job.
struct JobView {
    id: u32,
    cmd: String,
    output: Arc<Mutex<String>>,
    done: Arc<std::sync::atomic::AtomicBool>,
}

/// What the popups show, copied before each command runs.
pub(super) struct Panels {
    config: dcode_ai_common::config::DcodeAiConfig,
    model: String,
    snapshot: dcode_ai_common::session::SessionSnapshot,
    permission_mode: PermissionMode,
    permission_rules: Vec<(String, String, String)>,
    agent_profile: AgentProfile,
    workspace: std::path::PathBuf,
    memory_path: std::path::PathBuf,
    context: ContextBreakdown,
    message_count: usize,
    usage: (u64, u64, u64, u64, f64),
    cold: (u64, u64),
    agent_jobs: dcode_ai_core::tools::background_exec::BackgroundJobs,
    background_jobs: Vec<JobView>,
    goal: dcode_ai_runtime::goal::GoalCell,
    mcp_rows: Vec<crate::tui::mcp_panel::McpRow>,
    pub(super) step_change: dcode_ai_core::agent::StepChangeSlot,
    /// Commands for the session itself, run once it is free.
    pub(super) cmd_tx: Option<tokio::sync::mpsc::UnboundedSender<TuiCmd>>,
}

impl Repl {
    /// The copy the popups work from.
    pub(super) fn panels(&self) -> Panels {
        let rt = &self.runtime;
        Panels {
            config: rt.config().clone(),
            model: rt.model().to_string(),
            snapshot: rt.snapshot(),
            permission_mode: rt.permission_mode(),
            permission_rules: rt.permission_rules(),
            agent_profile: self.agent_profile,
            workspace: rt.workspace_root().to_path_buf(),
            memory_path: rt.memory_store_path(),
            context: rt.context_breakdown(),
            message_count: rt.messages().len(),
            usage: rt.usage_breakdown(),
            cold: rt.cold_requests(),
            agent_jobs: rt.background_jobs(),
            background_jobs: self
                .background_jobs
                .iter()
                .map(|j| JobView {
                    id: j.id,
                    cmd: j.cmd.clone(),
                    output: Arc::clone(&j.output),
                    done: Arc::clone(&j.done),
                })
                .collect(),
            goal: rt.goal_cell(),
            mcp_rows: self.mcp_rows(),
            step_change: rt.step_change(),
            cmd_tx: self.self_cmd_tx.clone(),
        }
    }
}

impl Panels {
    pub(super) fn config(&self) -> &dcode_ai_common::config::DcodeAiConfig {
        &self.config
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn snapshot(&self) -> &dcode_ai_common::session::SessionSnapshot {
        &self.snapshot
    }
    fn session_id(&self) -> &str {
        &self.snapshot.id
    }
    fn permission_mode(&self) -> PermissionMode {
        self.permission_mode
    }
    fn permission_rules(&self) -> &[(String, String, String)] {
        &self.permission_rules
    }
    pub(super) fn workspace_root(&self) -> &std::path::Path {
        &self.workspace
    }
    pub(super) fn sessions_dir(&self) -> std::path::PathBuf {
        self.workspace.join(&self.config.session.history_dir)
    }
    fn memory_store_path(&self) -> &std::path::Path {
        &self.memory_path
    }
    fn context_breakdown(&self) -> ContextBreakdown {
        self.context
    }
    fn usage_breakdown(&self) -> (u64, u64, u64, u64, f64) {
        self.usage
    }
    fn cold_requests(&self) -> (u64, u64) {
        self.cold
    }
    fn background_jobs(&self) -> &dcode_ai_core::tools::background_exec::BackgroundJobs {
        &self.agent_jobs
    }
    fn goal_cell(&self) -> &dcode_ai_runtime::goal::GoalCell {
        &self.goal
    }
    pub(super) fn mcp_tool_count(&self, name: &str) -> usize {
        self.mcp_rows
            .iter()
            .find(|r| r.name == name)
            .map_or(0, |r| r.tools)
    }

    /// The running turn goes on with `model` from its next step.
    pub(super) fn change_model(&self, model: &str) -> Result<String, String> {
        let mut config = self.config.clone();
        config.apply_model_override(model);
        let change = dcode_ai_runtime::supervisor::Supervisor::model_change(&config)
            .map_err(|e| e.to_string())?;
        let name = change.model.clone();
        if let Ok(mut slot) = self.step_change.lock() {
            slot.model = Some(change);
        }
        Ok(name)
    }

    /// The running turn goes on in `mode` from its next step.
    pub(super) fn change_mode(&self, mode: PermissionMode) {
        if let Ok(mut slot) = self.step_change.lock() {
            slot.mode = Some(mode);
        }
    }

    /// The mode Shift+Tab goes on from: one picked a moment ago, or the
    /// session's.
    pub(super) fn next_mode(&self) -> PermissionMode {
        let picked = self.step_change.lock().ok().and_then(|s| s.mode);
        next_mode(picked.unwrap_or(self.permission_mode))
    }

    async fn list_session_ids(&self) -> Result<Vec<String>, String> {
        dcode_ai_runtime::session_store::SessionStore::new(self.sessions_dir())
            .list()
            .await
            .map_err(|e| e.to_string())
    }

    /// Runs a command [`crate::tui::mid_turn::is_panel`] accepted.
    pub(super) async fn show(
        &self,
        command: &str,
        rest: &str,
        out: ReplOutput<'_>,
    ) -> anyhow::Result<bool> {
        match command {
            "/help" => {
                let help_lines = vec![
                    "dcode-ai Interactive Mode".into(),
                    String::new(),
                    "INPUT MODES:".into(),
                    "  ! <cmd>     Run shell command (output feeds into context)".into(),
                    "  @path       Inline file mentions".into(),
                    "  / <cmd>     Slash commands".into(),
                    "  \\           Multiline input (end line with \\ to continue)".into(),
                    String::new(),
                    "SLASH COMMANDS:".into(),
                    "  /help              Show this help".into(),
                    "  /keymaps           Show keyboard shortcuts".into(),
                    "  /status            Session status".into(),
                    "  /context           Session context snapshot".into(),
                    "  /session-name      Show/set manual session name".into(),
                    "  /agent [profile]   Show or switch agent profile".into(),
                    "  /plan <task>       Planning-oriented turn".into(),
                    "  /review <task>     Code review turn".into(),
                    "  /fix <task>        Bug-fix turn".into(),
                    "  /test <task>       Validation turn".into(),
                    "  /clear             Clear the screen".into(),
                    "  /compact           Compact session summary".into(),
                    "  /compact --preview Preview preserved compaction context".into(),
                    "  /new               Start a new session".into(),
                    "  /export            Export session to markdown".into(),
                    "  /thinking          Toggle thinking/reasoning visibility".into(),
                    "  /skills            List discovered skills".into(),
                    "  /memory [text]     Show or store memory notes".into(),
                    "  /models            Browse and select models".into(),
                    "  /connect           Connect LLM provider".into(),
                    "  /login             Alias of /connect".into(),
                    "  /logout [target]   Logout provider auth".into(),
                    "  /auth              Show auth/login status".into(),
                    "  /provider [name]   Provider connect/switch".into(),
                    "  /editor [seed]     Open external editor".into(),
                    "  /set-editor <cmd>  Persist editor command".into(),
                    "  /mcp               List MCP servers".into(),
                    "  /sessions          List/switch sessions".into(),
                    "  /sessions-clean    Remove old empty sessions".into(),
                    "  /permissions [m]   Show or set permission mode".into(),
                    "  /config            Show runtime config".into(),
                    "  /doctor            Run config checks".into(),
                    "  /diff              Show recent file changes".into(),
                    "  /usage             Tokens and cost (today|week|month|stats)".into(),
                    "  /exit              Exit repl".into(),
                    String::new(),
                    "KEYBOARD SHORTCUTS:".into(),
                    "  Use /keymaps for the complete keymap list.".into(),
                ];
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("help", help_lines);
                    }
                } else {
                    for l in &help_lines {
                        out.println(l);
                    }
                }
            }
            "/keymaps" => {
                let lines = keymaps_help_lines();
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("keymaps", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/status" => {
                let snapshot = self.snapshot();
                let model = self.model().to_string();
                let provider = self.config().provider.default.display_name();
                let mcp_count = self
                    .config()
                    .mcp
                    .servers
                    .iter()
                    .filter(|s| s.enabled)
                    .count();
                let window =
                    dcode_ai_runtime::model_limits::effective_context_window(&model) as u64;

                // Live token/cost/context come from the TUI state (CostUpdated).
                let (tin, tout, cost, ctx, projects) = if let ReplOutput::Tui(st) = &out {
                    st.lock()
                        .ok()
                        .map(|g| {
                            (
                                g.input_tokens,
                                g.output_tokens,
                                g.cost_usd,
                                g.context_tokens,
                                g.connected_projects.len(),
                            )
                        })
                        .unwrap_or((0, 0, 0.0, 0, 0))
                } else {
                    (0, 0, 0.0, 0, 0)
                };

                let session_line = snapshot
                    .session_name
                    .as_ref()
                    .map(|name| format!("Session:     {} ({})", name, snapshot.id))
                    .unwrap_or_else(|| format!("Session:     {}", snapshot.id));
                let mut lines = vec![
                    session_line,
                    format!("Model:       {model}"),
                    format!("Provider:    {provider}"),
                    format!("Agent:       @{}", self.agent_profile.label()),
                    format!("Permission:  {:?}", self.permission_mode()),
                    format!("Workspace:   {}", self.workspace_root().display()),
                ];
                if window > 0 {
                    let pct = ((ctx.min(window) as f64 / window as f64) * 100.0).round() as u64;
                    let filled = ((pct as usize * 16) / 100).min(16);
                    let bar: String = "█".repeat(filled) + &"░".repeat(16 - filled);
                    lines.push(format!(
                        "Context:     {bar} {pct}%  ({} / {} tokens)",
                        fmt_count(ctx),
                        fmt_count(window)
                    ));
                }
                lines.push(format!(
                    "Tokens:      {} in · {} out",
                    fmt_count(tin),
                    fmt_count(tout)
                ));
                if dcode_ai_common::config::per_token_billing() {
                    lines.push(format!("Cost:        ${cost:.4} (API list prices)"));
                } else {
                    lines.push("Cost:        on your plan (tokens count toward its limits)".into());
                }
                if mcp_count > 0 {
                    lines.push(format!("MCP:         {mcp_count} server(s)"));
                    if let ReplOutput::Tui(st) = &out
                        && let Ok(g) = st.lock()
                    {
                        for (name, status) in &g.mcp_server_statuses {
                            let status_str = match status {
                                dcode_ai_common::event::McpStartupStatus::Starting => "starting",
                                dcode_ai_common::event::McpStartupStatus::Initializing => {
                                    "initializing"
                                }
                                dcode_ai_common::event::McpStartupStatus::Ready => "ready",
                                dcode_ai_common::event::McpStartupStatus::Failed { .. } => "failed",
                            };
                            lines.push(format!("  • {:<10} {}", name, status_str));
                        }
                    }
                }
                if projects > 1 {
                    lines.push(format!("Projects:    {projects} connected"));
                }
                lines.push(format!("Children:    {}", snapshot.child_session_ids.len()));
                lines.push(format!(
                    "Memory:      {}",
                    self.memory_store_path().display()
                ));
                if let Some(summary) = &snapshot.session_summary {
                    lines.push(String::new());
                    lines.push(format!("Summary: {}", summary.replace('\n', " ")));
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("status", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/context" => {
                let lines = context_usage_lines(
                    self.model(),
                    self.context_breakdown(),
                    dcode_ai_runtime::model_limits::effective_context_window(self.model()) as u64,
                    self.message_count,
                );
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("Context usage", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/diff" if matches!(rest.trim(), "" | "open") && matches!(out, ReplOutput::Tui(_)) => {
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.diff_overlay_open = true;
                }
            }
            "/copy" if matches!(rest.trim(), "link" | "url") => {
                // The newest link in the transcript, whole (a long URL that
                // wraps can't be copied cleanly with the mouse).
                if let ReplOutput::Tui(st) = &out {
                    let link = st.lock().ok().and_then(|g| {
                        g.blocks.iter().rev().find_map(|b| {
                            let text = match b {
                                DisplayBlock::Assistant(t)
                                | DisplayBlock::System(t)
                                | DisplayBlock::User(t)
                                | DisplayBlock::ErrorLine(t)
                                | DisplayBlock::Notice { text: t, .. } => t.as_str(),
                                DisplayBlock::ToolDone { detail, .. } => detail.as_str(),
                                _ => return None,
                            };
                            crate::repl_helpers::last_link(text)
                        })
                    });
                    match link {
                        Some(url) => match crate::tui::clipboard::copy_to_clipboard(&url) {
                            Ok(_) => out.println(&format!("[copy] Copied {url}")),
                            Err(e) => out.eprintln(&format!("[copy] {e}")),
                        },
                        None => out.println("[copy] No link in the conversation yet."),
                    }
                } else {
                    out.println("[copy] available in TUI mode");
                }
            }
            "/copy" if rest.trim().starts_with("code") => {
                // The newest code block in a reply (`/copy code 2`: the one
                // before it).
                let back: usize = rest.trim()["code".len()..]
                    .trim()
                    .parse()
                    .unwrap_or(1)
                    .max(1);
                if let ReplOutput::Tui(st) = &out {
                    let block = st.lock().ok().and_then(|g| {
                        g.blocks
                            .iter()
                            .rev()
                            .filter_map(|b| match b {
                                DisplayBlock::Assistant(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .flat_map(|t| crate::tui::markdown::code_blocks(t).into_iter().rev())
                            .nth(back - 1)
                    });
                    match block {
                        Some(code) => match crate::tui::clipboard::copy_to_clipboard(&code) {
                            Ok(_) => out.println(&format!(
                                "[copy] Code block copied ({} lines).",
                                code.lines().count()
                            )),
                            Err(e) => out.eprintln(&format!("[copy] {e}")),
                        },
                        None => out.println("[copy] No code block in the replies yet."),
                    }
                } else {
                    out.println("[copy] available in TUI mode");
                }
            }
            "/copy" => {
                // Copy the last assistant response to the clipboard.
                if let ReplOutput::Tui(st) = &out {
                    let text = st.lock().ok().and_then(|g| {
                        g.blocks.iter().rev().find_map(|b| match b {
                            DisplayBlock::Assistant(t) if !t.trim().is_empty() => Some(t.clone()),
                            _ => None,
                        })
                    });
                    match text {
                        Some(t) => match crate::tui::clipboard::copy_to_clipboard(&t) {
                            Ok(_) => out.println("[copy] Last response copied to clipboard."),
                            Err(e) => out.eprintln(&format!("[copy] {e}")),
                        },
                        None => out.println("[copy] No assistant response to copy yet."),
                    }
                } else {
                    out.println("[copy] available in TUI mode");
                }
            }
            "/dashboard" | "/dash" => {
                if let ReplOutput::Tui(st) = &out {
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    match words.as_slice() {
                        // `/dashboard left off`, `/dashboard right on`: which
                        // side panels show (remembered).
                        [side @ ("left" | "right"), state @ ("on" | "off")] => {
                            let show = *state == "on";
                            let mut p = crate::tui::dash_prefs::load();
                            if *side == "left" {
                                p.hide_left = !show;
                            } else {
                                p.hide_right = !show;
                            }
                            crate::tui::dash_prefs::save(&p);
                            if let Ok(mut g) = st.lock() {
                                g.dash_hits.hide_left = p.hide_left;
                                g.dash_hits.hide_right = p.hide_right;
                                g.touch_transcript();
                            }
                            out.println(&format!(
                                "[dashboard] {side} panel {} — Alt+←/→ resizes, Alt+Z zooms the focused panel",
                                if show { "shown" } else { "hidden" }
                            ));
                        }
                        // `/dashboard left`: toggle (same as Alt+L / Alt+R).
                        [side @ ("left" | "right")] => {
                            let shown = match st.lock() {
                                Ok(mut g) => g.toggle_dash_panel(*side == "left"),
                                Err(_) => return Ok(true),
                            };
                            out.println(&format!(
                                "[dashboard] {side} panel {} — Alt+{} toggles it",
                                if shown { "shown" } else { "hidden" },
                                if *side == "left" { "L" } else { "R" }
                            ));
                        }
                        ["reset"] => {
                            crate::tui::dash_prefs::save(
                                &crate::tui::dash_prefs::DashPrefs::default(),
                            );
                            if let Ok(mut g) = st.lock() {
                                g.split = Default::default();
                                g.dash_hits.left_w = 0;
                                g.dash_hits.right_w = 0;
                                g.dash_hits.hide_left = false;
                                g.dash_hits.hide_right = false;
                                g.dash_hits.zoom = false;
                                g.touch_transcript();
                            }
                            out.println("[dashboard] layout reset");
                        }
                        [] => {
                            if let Ok(mut g) = st.lock() {
                                g.toggle_view_mode();
                            }
                        }
                        _ => out.println("usage: /dashboard [left|right [on|off] · reset] (Alt+L / Alt+R toggle the panels)"),
                    }
                } else {
                    out.println("[dashboard] available in TUI mode");
                }
            }
            "/transcript" => {
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.transcript_overlay_open = true;
                        g.transcript_overlay_scroll = usize::MAX; // open at bottom
                    }
                    out.println("[transcript] full-screen view — q to close");
                } else {
                    out.println("[transcript] available in TUI mode");
                }
            }
            "/usage" if matches!(rest.trim(), "today" | "day" | "week" | "month" | "7" | "30") => {
                let days = match rest.trim() {
                    "today" | "day" => 1,
                    "week" | "7" => 7,
                    _ => 30,
                };
                let history = dcode_ai_runtime::usage_log::log_path()
                    .map(|p| dcode_ai_runtime::usage_log::load(&p))
                    .unwrap_or_default();
                let mut lines = dcode_ai_runtime::usage_log::cost_lines(
                    &history,
                    jiff::ZonedDateTime::now().date(),
                    days,
                );
                let h = &self.config().harness;
                if h.code_mode
                    && h.code_mode_auto
                    && let Some(why) = dcode_ai_runtime::usage_log::code_mode_verdict(
                        &history,
                        jiff::Timestamp::now(),
                    )
                {
                    lines.push(String::new());
                    lines.push(why);
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("usage", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/usage" if rest.trim() == "stats" => {
                let snapshot = self.snapshot();
                let session_line = snapshot
                    .session_name
                    .as_ref()
                    .map(|name| format!("Session:     {} ({})", name, snapshot.id))
                    .unwrap_or_else(|| format!("Session:     {}", snapshot.id));
                let mut lines = vec![
                    session_line,
                    format!("Model:       {}", self.model()),
                    format!("Agent:       @{}", self.agent_profile.label()),
                    format!("Permission:  {:?}", self.permission_mode()),
                    format!("Children:    {}", snapshot.child_session_ids.len()),
                    format!("Memory:      {}", self.memory_store_path().display()),
                    String::new(),
                ];
                // Across sessions and projects, from the local usage log.
                let history = dcode_ai_runtime::usage_log::log_path()
                    .map(|p| dcode_ai_runtime::usage_log::load(&p))
                    .unwrap_or_default();
                lines.extend(dcode_ai_runtime::usage_log::summary_lines(
                    &history,
                    jiff::ZonedDateTime::now().date(),
                    14,
                ));
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("stats", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/usage" => {
                let model = self.model().to_string();
                let window =
                    dcode_ai_runtime::model_limits::effective_context_window(&model) as u64;
                let ctx = match &out {
                    ReplOutput::Tui(st) => st.lock().map(|g| g.context_tokens).unwrap_or(0),
                    _ => 0,
                };
                let (fresh, output, cache_read, cache_write, est) = self.usage_breakdown();
                let mut lines = vec![
                    format!("Model:        {model}"),
                    String::new(),
                    "Where this session's tokens went:".into(),
                    format!("  fresh input   {:>9}  full price", fmt_count(fresh)),
                    format!(
                        "  cache reads   {:>9}  ~10% of input price",
                        fmt_count(cache_read)
                    ),
                    format!(
                        "  cache writes  {:>9}  ~125–200% of input price",
                        fmt_count(cache_write)
                    ),
                    format!("  output        {:>9}  ~5× input price", fmt_count(output)),
                ];
                if dcode_ai_common::config::per_token_billing() {
                    lines.push(format!("  estimated     ${est:.4} at API list prices"));
                } else {
                    lines.push(
                        "  billing       your plan — no per-token bill; these tokens count toward its limits"
                            .into(),
                    );
                }
                if let Some(hit) = (cache_read * 100).checked_div(fresh + cache_read + cache_write)
                {
                    lines.push(format!(
                        "  cache hit     {hit:>8}%  of input came from the cache"
                    ));
                }
                let starts = dcode_ai_core::provider::claude_code::SESSION_STARTS
                    .load(std::sync::atomic::Ordering::Relaxed);
                let one_shots = dcode_ai_core::provider::claude_code::ONE_SHOTS
                    .load(std::sync::atomic::Ordering::Relaxed);
                if starts + one_shots > 0 {
                    lines.push(String::new());
                    lines.push(format!(
                        "Claude Code: {starts} conversation process{} started ({} restart{}), {one_shots} one-off call{}",
                        if starts == 1 { "" } else { "es" },
                        starts.saturating_sub(1),
                        if starts == 2 { "" } else { "s" },
                        if one_shots == 1 { "" } else { "s" },
                    ));
                    lines.push("  every restart re-sends the conversation as cache writes".into());
                    use dcode_ai_core::provider::claude_code as cc;
                    let load = |c: &std::sync::atomic::AtomicU64| {
                        c.load(std::sync::atomic::Ordering::Relaxed)
                    };
                    let reasons = [
                        (
                            load(&cc::RESTART_HISTORY),
                            "history rewritten (compaction, rewind)",
                        ),
                        (
                            load(&cc::RESTART_PROMPT),
                            "system prompt, model or effort changed",
                        ),
                        (load(&cc::RESTART_TOOLS), "a tool's schema changed"),
                        (load(&cc::RESTART_ENDED), "the process ended"),
                    ];
                    for (n, why) in reasons.iter().filter(|(n, _)| *n > 0) {
                        lines.push(format!("    {n:>3} × {why}"));
                    }
                }
                let (cold, cold_tokens) = self.cold_requests();
                if cold > 0 {
                    lines.push(format!(
                        "Cache misses: {cold} request{} re-sent the prompt without the cache ({} tokens written)",
                        if cold == 1 { "" } else { "s" },
                        fmt_count(cold_tokens)
                    ));
                }
                lines.push(String::new());
                if window > 0 {
                    let pct = ((ctx.min(window) as f64 / window as f64) * 100.0).round() as u64;
                    let filled = ((pct as usize * 16) / 100).min(16);
                    let bar: String = "█".repeat(filled) + &"░".repeat(16 - filled);
                    lines.push(format!(
                        "Context:  {bar} {pct}%  ({} / {})",
                        fmt_count(ctx),
                        fmt_count(window)
                    ));
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("usage", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/release-notes" => {
                // `/release-notes 5` or `all`: more versions.
                let n = match rest.trim() {
                    "all" => usize::MAX,
                    r => r.parse().unwrap_or(3),
                };
                let mut lines = release_notes(CHANGELOG, n);
                lines.push(String::new());
                lines.push(format!(
                    "You are on v{} · /release-notes 10 (or all) shows more",
                    env!("CARGO_PKG_VERSION")
                ));
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("Release notes", lines);
                    }
                } else {
                    for l in lines {
                        out.println(&l);
                    }
                }
            }
            "/models" => {
                let catalog =
                    dcode_ai_runtime::model_limits_api::fetch_provider_model_ids(self.config())
                        .await;
                let (provider_models, catalog_error) = match catalog {
                    Ok(models) => (models, None),
                    Err(error) => (Vec::new(), Some(error.to_string())),
                };
                let auth = dcode_ai_common::auth::AuthStore::load().unwrap_or_default();
                let connected = active_provider_connected(self.config(), &auth);
                if let ReplOutput::Tui(st) = &out {
                    let entries = build_model_picker_entries(self.config(), &provider_models);
                    if let Ok(mut g) = st.lock() {
                        // An unavailable live catalog is non-fatal in the picker.
                        // Keep it empty; never substitute a built-in model list.
                        g.open_model_picker(entries);
                    }
                } else {
                    let provider = self.config().provider.default;
                    out.println(&format!(
                        "default_provider={} default_model={} thinking={} budget={}",
                        provider_label(self.config(), provider),
                        self.config().model.default_model,
                        self.config().model.enable_thinking,
                        self.config().model.thinking_budget
                    ));
                    for provider in dcode_ai_common::config::ProviderKind::ALL {
                        out.println(&format!(
                            "  {} -> {} ({})",
                            provider_label(self.config(), provider),
                            self.config().provider.model_for(provider),
                            self.config().provider.base_url_for(provider)
                        ));
                    }
                    if !connected {
                        out.println(
                            "no provider connected for current selection; run /connect or /login",
                        );
                    }
                    if let Some(error) = catalog_error {
                        out.eprintln(&format!("[models] {error}"));
                    } else {
                        out.println(&format!(
                            "active provider models ({}) :",
                            active_surface_label(self.config())
                        ));
                        for model in &provider_models {
                            out.println(&format!("  - {model}"));
                        }
                    }
                    for (alias, target) in &self.config().model.aliases {
                        out.println(&format!("  {alias} -> {target}"));
                    }
                }
            }
            "/config" => {
                let config = self.config();
                let lines = vec![
                    format!("Provider:    {}", config.provider.default.display_name()),
                    format!("Model:       {}", self.model()),
                    format!("Permission:  {:?}", self.permission_mode()),
                    format!("Memory:      {}", self.memory_store_path().display()),
                    format!("Editor:      {}", config.effective_editor_command()),
                    format!(
                        "Thinking:    {} (budget: {})",
                        config.model.enable_thinking, config.model.thinking_budget
                    ),
                    format!("Max tokens:  {}", config.model.max_tokens),
                    String::new(),
                    "Provider endpoints:".into(),
                    format!(
                        "  Claude:      {} ({:?} backend)",
                        config.provider.base_url_for(ProviderKind::Anthropic),
                        config.provider.anthropic.backend
                    ),
                    format!(
                        "  Copilot:     {}",
                        config.provider.base_url_for(ProviderKind::Copilot)
                    ),
                    format!(
                        "  Local:       {}",
                        if config.provider.local.base_url.is_empty() {
                            "Ollama or LM Studio, found automatically"
                        } else {
                            config.provider.local.base_url.as_str()
                        }
                    ),
                ];
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("config", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/settings" => {
                let lines = vec![
                    "Workspace settings (.dcode-ai/config.local.toml):".into(),
                    String::new(),
                    format!(
                        "  Provider:    {}",
                        self.config().provider.default.display_name()
                    ),
                    format!("  Model:       {}", self.model()),
                    format!(
                        "  Editor:      {}",
                        self.config().effective_editor_command()
                    ),
                    format!("  Permission:  {:?}", self.permission_mode()),
                    String::new(),
                    "Commands:".into(),
                    "  /connect           OpenCode-style provider picker".into(),
                    "  /login             Alias of /connect".into(),
                    "  /logout [target]   Logout provider auth".into(),
                    "  /auth              Show auth/login status".into(),
                    "  /context           Session context with recent turns".into(),
                    "  /models            Browse and select models".into(),
                    "  /provider [name]   Provider connect/switch".into(),
                    "  /session-name      Show/set manual session name".into(),
                    "  /editor [seed]     Open external editor".into(),
                    "  /set-editor <cmd>  Persist editor command".into(),
                ];
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("settings", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/sessions" => match self.list_session_ids().await {
                Ok(mut ids) => {
                    ids.sort();
                    if ids.is_empty() {
                        let lines = vec!["No saved sessions.".into()];
                        if let ReplOutput::Tui(st) = &out {
                            if let Ok(mut g) = st.lock() {
                                g.open_info_modal("sessions", lines);
                            }
                        } else {
                            out.println("no saved sessions");
                        }
                    } else if let ReplOutput::Tui(st) = &out {
                        let current = self.session_id().to_string();
                        let store = dcode_ai_runtime::session_store::SessionStore::new(
                            self.workspace_root()
                                .join(&self.config().session.history_dir),
                        );
                        let sessions_dir = self
                            .workspace_root()
                            .join(&self.config().session.history_dir);
                        let now = jiff::Timestamp::now();
                        let mut rows = Vec::new();
                        let (snapshots, _) = store.load_snapshots(ids.clone()).await;
                        // Forks and sub-agent sessions are listed under their
                        // parent (a tree), the parent's position deciding order.
                        let mut children: std::collections::HashMap<String, Vec<DatedEntry>> =
                            Default::default();
                        for snap in snapshots {
                            // The session you are in is not one to resume.
                            if snap.id == current {
                                continue;
                            }
                            let first = session_first_prompt(&sessions_dir, &snap.id);
                            let Some(title) = snap.session_name.clone().or(first.clone()) else {
                                // Never got a message: nothing to resume.
                                continue;
                            };
                            let meta = session_picker_meta(
                                &time_ago(snap.updated_at, now),
                                &snap.model,
                                snap.branch.as_deref(),
                                snap.total_input_tokens + snap.total_output_tokens,
                            );
                            let search_text = format!(
                                "{} {} {}",
                                snap.session_name.clone().unwrap_or_default(),
                                first.unwrap_or_default(),
                                snap.id
                            );
                            let preview = session_event_preview(&sessions_dir, &snap.id, 3)
                                .unwrap_or_default();
                            let entry = SessionPickerEntry {
                                id: snap.id.clone(),
                                label: title,
                                meta,
                                search_text,
                                content: String::new(),
                                preview,
                            };
                            match &snap.parent_session_id {
                                Some(parent) => children
                                    .entry(parent.clone())
                                    .or_default()
                                    .push((Some(snap.updated_at), entry)),
                                None => rows.push((Some(snap.updated_at), entry)),
                            }
                        }
                        // Newest first; each session's forks and sub-agents
                        // right below it, indented.
                        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
                        let mut entries: Vec<SessionPickerEntry> = Vec::new();
                        for (_, parent) in rows {
                            let kids = children.remove(&parent.id).unwrap_or_default();
                            entries.push(parent);
                            entries.extend(nest_children(kids));
                        }
                        // Children whose parent is gone (or is this session)
                        // still show, at the end.
                        for (_, kids) in children {
                            entries.extend(nest_children(kids));
                        }
                        if let Ok(mut g) = st.lock() {
                            if entries.is_empty() {
                                g.push_block(DisplayBlock::System(
                                    "No earlier sessions in this folder to resume.".into(),
                                ));
                                g.touch_transcript();
                            } else {
                                let ids: Vec<String> =
                                    entries.iter().map(|e| e.id.clone()).collect();
                                g.open_session_picker(entries, &current);
                                spawn_session_text_loader(
                                    Arc::clone(st),
                                    sessions_dir.clone(),
                                    ids,
                                );
                            }
                        }
                    } else {
                        let store = dcode_ai_runtime::session_store::SessionStore::new(
                            self.workspace_root()
                                .join(&self.config().session.history_dir),
                        );
                        for id in ids {
                            match store.load_snapshot(&id).await {
                                Ok(snapshot) => {
                                    if let Some(name) = snapshot.session_name {
                                        out.println(&format!("{name}\t{id}"));
                                    } else {
                                        out.println(&id);
                                    }
                                }
                                Err(_) => out.println(&id),
                            }
                        }
                    }
                }
                Err(error) => {
                    out.eprintln(&format!("failed to list sessions: {error}"));
                }
            },
            "/skills" => {
                let skills = SkillCatalog::discover(
                    self.workspace_root(),
                    &self.config().harness.skill_directories,
                )
                .map_err(anyhow::Error::msg)?;
                if skills.is_empty() {
                    let lines = vec!["No skills discovered.".into()];
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("skills", lines);
                        }
                    } else {
                        out.println("no skills discovered");
                    }
                } else {
                    let lines: Vec<String> = skills.iter().map(|s| s.summary_line()).collect();
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("skills", lines);
                        }
                    } else {
                        for l in &lines {
                            out.println(l);
                        }
                    }
                }
            }
            "/agents" if rest.is_empty() => {
                let snapshot = self.snapshot();
                let defs = dcode_ai_core::agent_defs::discover(
                    self.workspace_root(),
                    &dcode_ai_common::plugins::enabled_plugins(),
                );
                let mut lines: Vec<String> = vec!["Agents dcode-ai can delegate to:".into()];
                if defs.is_empty() {
                    lines.push("  none defined — add .dcode-ai/agents/<name>.md".into());
                    lines.push(
                        "  (frontmatter: name, description, tools, model; body = instructions)"
                            .into(),
                    );
                } else {
                    for d in &defs {
                        let tools = d
                            .tools
                            .as_ref()
                            .map(|t| format!(" · tools: {}", t.join(", ")))
                            .unwrap_or_default();
                        let model = d
                            .model
                            .as_deref()
                            .map(|m| format!(" · model: {m}"))
                            .unwrap_or_default();
                        lines.push(format!("  {}{model}{tools}", d.name));
                        if !d.description.is_empty() {
                            lines.push(format!("    {}", d.description));
                        }
                    }
                }
                lines.push(String::new());
                lines.push("Sub-agent sessions:".into());
                if snapshot.child_session_ids.is_empty() {
                    lines.push("  none yet".into());
                } else {
                    lines.extend(
                        snapshot
                            .child_session_ids
                            .iter()
                            .map(|id| format!("  {id}")),
                    );
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("agents", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/office" => {
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.office_open = true;
                } else {
                    out.println("[office] the office needs the full-screen terminal UI");
                }
            }
            "/diagram" => {
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.diagram_open = true;
                } else {
                    out.println("[diagram] the diagram viewer needs the full-screen terminal UI");
                }
            }
            "/timeline" | "/auto" => {
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.timeline_auto = command == "/auto";
                    g.timeline_open = true;
                } else {
                    out.println("[timeline] the timeline needs the full-screen terminal UI");
                }
            }
            "/files" if rest.trim() == "open" && matches!(out, ReplOutput::Tui(_)) => {
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    if g.view_mode != crate::tui::state::ViewMode::Dashboard {
                        g.toggle_view_mode();
                    }
                    g.select_rail_tab(crate::tui::state::RailTab::Files);
                    g.rail_focus = true;
                    g.dash_hits.zoom = true;
                    g.touch_transcript();
                }
            }
            "/files" => {
                let lines: Vec<String> = match &out {
                    ReplOutput::Tui(st) => st
                        .lock()
                        .map(|g| {
                            let map = &g.file_map;
                            let mut lines = vec![
                                format!(
                                    "[files] {} touched · {} edited (dashboard: Ctrl+\\ then Alt+4)",
                                    map.files.len(),
                                    map.edited()
                                ),
                                "[files] · read (2r = twice) · ✎ edited · time = last touched · \"listed\" = the agent listed that folder".into(),
                            ];
                            for (depth, name, touch) in map.tree() {
                                let indent = "  ".repeat(depth + 1);
                                lines.push(match touch {
                                    None => format!("{indent}{name}"),
                                    Some(t) if t.edits > 0 => format!(
                                        "{indent}✎ {name}  {} edit{} · {}",
                                        t.edits,
                                        if t.edits == 1 { "" } else { "s" },
                                        crate::tui::activity::ago(t.last_at)
                                    ),
                                    Some(t) => format!(
                                        "{indent}· {name}  read {}× · {}",
                                        t.reads,
                                        crate::tui::activity::ago(t.last_at)
                                    ),
                                });
                            }
                            lines
                        })
                        .unwrap_or_default(),
                    _ => vec!["[files] needs the terminal UI".into()],
                };
                for l in lines {
                    out.println(&l);
                }
            }
            // Everything running for this session in one list: shells the agent
            // started, your /run-bg jobs, sub-agents, scheduled runs, the goal.
            "/tasks" => {
                use dcode_ai_common::event::BackgroundJobStatus as S;
                let agent_jobs = self.background_jobs();
                let ws = self.workspace_root().to_path_buf();
                let mut lines: Vec<String> = Vec::new();
                let mut running = 0usize;
                let shells = agent_jobs.list();
                if !shells.is_empty() {
                    lines.push("Shells (agent)".into());
                    for job in &shells {
                        let status = match (job.status, job.exit_code) {
                            (S::Running, _) => {
                                running += 1;
                                "running".to_string()
                            }
                            (S::Stopped, _) => "stopped".to_string(),
                            (_, Some(c)) => format!("exited {c}"),
                            (_, None) => "failed".to_string(),
                        };
                        lines.push(format!("  sh{:<4} {status:<10} $ {}", job.id, job.command));
                        lines.extend(latest(&job.output));
                    }
                }
                if !self.background_jobs.is_empty() {
                    lines.push("Jobs (/run-bg)".into());
                    for job in &self.background_jobs {
                        let live = !job.done.load(std::sync::atomic::Ordering::SeqCst);
                        running += live as usize;
                        lines.push(format!(
                            "  job{:<3} {:<10} $ {}",
                            job.id,
                            if live { "running" } else { "done" },
                            job.cmd
                        ));
                        if let Ok(buf) = job.output.lock() {
                            lines.extend(latest(&buf));
                        }
                    }
                }
                if let ReplOutput::Tui(st) = &out
                    && let Ok(g) = st.lock()
                    && !g.subagents.is_empty()
                {
                    lines.push("Sub-agents".into());
                    for a in &g.subagents {
                        running += a.running as usize;
                        let task: String = a.task.chars().take(60).collect();
                        lines.push(format!(
                            "  {:<12} {:<10} {task}",
                            a.id.chars().take(12).collect::<String>(),
                            if a.running { a.phase.as_str() } else { "done" }
                        ));
                    }
                }
                let schedules = dcode_ai_cli::schedule::Schedules::load(&ws);
                if !schedules.items.is_empty() {
                    lines.push("Scheduled".into());
                    for item in &schedules.items {
                        let state = if item.paused {
                            "paused".to_string()
                        } else {
                            item.next_run
                                .map(|t| {
                                    let t = t.to_zoned_datetime(jiff::tz::TimeZone::system());
                                    format!("next {}", t.strftime("%a %H:%M"))
                                })
                                .unwrap_or_else(|| "waiting".into())
                        };
                        let prompt: String = item.prompt.chars().take(50).collect();
                        lines.push(format!(
                            "  #{:<4} {state:<14} {} — {prompt}",
                            item.id, item.when
                        ));
                    }
                }
                if let Ok(g) = self.goal_cell().lock()
                    && let Some(goal) = g.as_ref()
                {
                    let objective: String = goal.objective.chars().take(60).collect();
                    lines.push("Goal".into());
                    lines.push(format!(
                        "  goal   {:<10} {objective} ({} turns)",
                        goal.status.label(),
                        goal.turns
                    ));
                }
                if lines.is_empty() {
                    out.println("[tasks] nothing running — background shells, /run-bg jobs, sub-agents, /schedule runs and /goal show here");
                    return Ok(true);
                }
                lines.insert(0, format!("{running} running"));
                lines.insert(1, String::new());
                lines.push(String::new());
                lines.push("/tasks stop sh<N> · job<N> · #<N> (pause) · goal".into());
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.open_info_modal("tasks", lines);
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/agent" => {
                if let ReplOutput::Tui(st) = &out {
                    let current_idx = AgentProfile::ALL
                        .iter()
                        .position(|p| *p == self.agent_profile)
                        .unwrap_or(0);
                    if let Ok(mut g) = st.lock() {
                        g.open_agent_picker(current_idx);
                    }
                } else {
                    out.println(&format!("Current agent: @{}", self.agent_profile.label()));
                    out.println("Available profiles:");
                    for profile in AgentProfile::ALL {
                        let marker = if profile == self.agent_profile {
                            " *"
                        } else {
                            ""
                        };
                        out.println(&format!("  @{}{}", profile.label(), marker));
                    }
                }
            }
            "/permissions" if rest.is_empty() => {
                let mut lines = vec![format!("Mode: {:?}", self.permission_mode()), String::new()];
                let rules = self.permission_rules();
                for kind in ["allow", "ask", "deny"] {
                    let of: Vec<_> = rules.iter().filter(|r| r.0 == kind).collect();
                    lines.push(format!("{} ({})", kind.to_uppercase(), of.len()));
                    for (_, rule, origin) in of {
                        lines.push(format!("  {rule}    · {origin}"));
                    }
                    lines.push(String::new());
                }
                lines.push(
                            "/permissions allow|ask|deny <rule> [--user|--project] · remove <rule> · mode · folders · forget"
                                .into(),
                        );
                lines.push(
                            "Rules look like `execute_bash:cargo *`, `edit_file`, `Bash(git:*)`; saved to .dcode-ai/config.local.toml (~/.dcode-ai/config.toml with --user, the shared .dcode.toml with --project)."
                                .into(),
                        );
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("Permissions", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/permissions" => {
                if let ReplOutput::Tui(st) = &out {
                    let current_idx = permission_mode_index(self.permission_mode());
                    if let Ok(mut g) = st.lock() {
                        g.open_permission_picker(current_idx);
                    }
                } else {
                    out.println(&format!("permission_mode: {:?}", self.permission_mode()));
                }
            }
            "/login" | "/connect" => {
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_connect_modal();
                    }
                    out.println("[connect] Choose a provider (↑↓ · Enter · type to search · Esc).");
                } else {
                    out.println("Connect an LLM provider (non-TUI):");
                    out.println("  dcode-ai login <anthropic|copilot|codex|openrouter>");
                    out.println("  /provider <anthropic|copilot|codex|openrouter|local>");
                    out.println(
                        "  /model <name>                 — set model after switching provider",
                    );
                    out.println(&format!(
                        "  current: {} → {}",
                        self.config().provider.default.display_name(),
                        self.model()
                    ));
                }
            }
            "/provider" => {
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_connect_modal();
                    }
                    out.println("[provider] connect/login popup opened (↑↓ · Enter · Esc)");
                } else {
                    out.println(&format!(
                        "current default provider: {} (model {})",
                        self.config().provider.default.display_name(),
                        self.model()
                    ));
                    out.println("usage: /provider <anthropic|copilot|google|local>");
                }
            }
            "/theme" => {
                use crate::tui::theme;
                let active = theme::current();
                // The picker offers Claude's six; others stay reachable by
                // name (and the active one is always listed).
                let mut names: Vec<String> = theme::CLAUDE_THEMES
                    .iter()
                    .map(|t| t.name.to_string())
                    .collect();
                if !names.iter().any(|n| n == active.name) {
                    names.push(active.name.to_string());
                }
                if let ReplOutput::Tui(st) = out {
                    let cur_idx = names.iter().position(|n| n == active.name).unwrap_or(0);
                    if let Ok(mut g) = st.lock() {
                        g.open_theme_picker(names, cur_idx);
                    }
                } else {
                    let names: Vec<String> = theme::ALL_THEMES
                        .iter()
                        .map(|t| t.name.to_string())
                        .collect();
                    out.println(&format!("current theme: {}", active.name));
                    out.println(&format!("available: {}", names.join(", ")));
                    out.println("usage: /theme <name>    (persists to workspace config)");
                }
            }
            "/mcp" => {
                // The interactive panel: status, sign-in, reconnect.
                let panel = crate::tui::mcp_panel::McpPanel::new(self.mcp_rows.clone());
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.mcp_panel = Some(Box::new(panel));
                }
            }
            "/memory" => {
                let user_path = dcode_ai_runtime::memory_tool::user_memory_path();
                let project_path = self.memory_store_path().to_path_buf();
                let arg = rest.trim();
                if arg.is_empty() {
                    let mut lines = vec![format!(
                        "Auto memory: {}  (/memory auto on|off)",
                        if self.config().memory.auto {
                            "on"
                        } else {
                            "off"
                        }
                    )];
                    for (title, path) in [
                        ("About you (every project)", user_path.clone()),
                        ("This project", Some(project_path.clone())),
                    ] {
                        lines.push(String::new());
                        let notes = match path {
                            Some(p) => MemoryStore::new(&p)
                                .load()
                                .await
                                .map(|m| m.notes)
                                .unwrap_or_default(),
                            None => Vec::new(),
                        };
                        lines.push(format!("{title} — {} note(s)", notes.len()));
                        for note in notes.iter().rev().take(20) {
                            let text = note
                                .content
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            lines.push(format!(
                                "  {}  [{}] {}",
                                note.id,
                                note.kind,
                                crate::tui::render_helpers::truncate_chars(&text, 140)
                            ));
                        }
                    }
                    lines.push(String::new());
                    lines.push(
                        "/memory <text> saves a note · /memory forget <id> removes one · /memory tidy drops duplicates".into(),
                    );
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("Memory", lines);
                        }
                    } else {
                        for l in &lines {
                            out.println(l);
                        }
                    }
                } else if arg == "tidy" || arg == "tidy apply" {
                    super::cmd_choice::memory_tidy(
                        self.memory_store_path(),
                        &out,
                        arg == "tidy apply",
                    )
                    .await;
                } else if let Some(id) = arg.strip_prefix("forget ").map(str::trim) {
                    let mut removed = false;
                    for path in [user_path, Some(project_path)].into_iter().flatten() {
                        let store = MemoryStore::new(&path);
                        if let Ok(mut m) = store.load().await {
                            let before = m.notes.len();
                            m.notes.retain(|n| n.id != id);
                            if m.notes.len() != before {
                                removed = true;
                                store.save(&m).await.map_err(anyhow::Error::msg)?;
                            }
                        }
                    }
                    out.println(&if removed {
                        format!("[memory] forgot {id}")
                    } else {
                        format!("[memory] no note with id {id}")
                    });
                } else {
                    let now = jiff::Timestamp::now();
                    let note = dcode_ai_runtime::memory_store::MemoryNote {
                        id: format!("note-{}", now.as_millisecond()),
                        created_at: now,
                        kind: "note".into(),
                        title: Some(
                            self.snapshot
                                .session_name
                                .clone()
                                .unwrap_or_else(|| self.snapshot.id.clone()),
                        ),
                        content: arg.to_string(),
                    };
                    MemoryStore::new(self.memory_store_path())
                        .append_note(note, self.config().memory.max_notes)
                        .await
                        .map_err(anyhow::Error::msg)?;
                    out.println("memory note saved");
                }
            }
            "/plugins" => {
                // The interactive browser (Discover · Installed · Marketplaces · Errors).
                if let ReplOutput::Tui(st) = &out {
                    let browser = crate::tui::plugin_browser::PluginBrowser::load();
                    if let Ok(mut g) = st.lock() {
                        g.plugin_browser = Some(Box::new(browser));
                    }
                    // Like Claude Code, start with Anthropic's marketplaces
                    // (each added once; a removed one stays removed).
                    let missing = dcode_ai_core::plugin_installer::marketplaces_dir()
                        .map(|d| dcode_ai_core::plugin_installer::missing_default_markets(&d))
                        .unwrap_or_default();
                    if !missing.is_empty() {
                        spawn_plugin_action(
                            Arc::clone(st),
                            crate::tui::plugin_browser::BrowserAction::AddDefaultMarkets(missing),
                            self.cmd_tx.clone(),
                        );
                    }
                }
            }
            "/doctor" => self.doctor(&out).await,
            "/rename" => {
                let (Some(tx), ReplOutput::Tui(st)) = (&self.cmd_tx, &out) else {
                    return Ok(true);
                };
                let ctx = st
                    .lock()
                    .ok()
                    .and_then(|g| g.btw_ctx.lock().ok().and_then(|c| c.clone()));
                let title = match (rest, ctx) {
                    ("", Some(ctx)) if ctx.messages.len() > 1 => {
                        out.println("[session-name] naming this session…");
                        match crate::tui::btw::suggest_title(ctx).await {
                            Ok(title) => title,
                            Err(e) => {
                                out.eprintln(&format!("[session-name] {e}"));
                                return Ok(true);
                            }
                        }
                    }
                    ("", _) => {
                        out.println("usage: /rename <name> (or `/rename clear`)");
                        return Ok(true);
                    }
                    (name, _) => name.to_string(),
                };
                if let Ok(mut g) = st.lock()
                    && g.turn_is_going()
                {
                    g.show_toast(
                        format!("This session is now \"{title}\""),
                        crate::tui::state::ToastKind::Info,
                    );
                }
                let _ = tx.send(TuiCmd::SessionTitle {
                    session_id: self.snapshot.id.clone(),
                    title,
                    replace: true,
                });
            }
            "/export" => {
                // The session is busy: the side chat's copy of it, which ends
                // with the message the agent is working on.
                let messages = match &out {
                    ReplOutput::Tui(st) => st.lock().ok().and_then(|g| {
                        let ctx = g.btw_ctx.lock().ok()?;
                        ctx.as_ref().map(|c| c.messages.clone())
                    }),
                    _ => None,
                };
                let root = self.workspace_root();
                super::cmd_session::export(
                    &messages.unwrap_or_default(),
                    &self.snapshot,
                    root,
                    command,
                    rest,
                    &out,
                )
                .await;
                out.println("[export] up to your last message: the agent is still working on it");
            }
            _ => {}
        }
        Ok(true)
    }
}

/// Shift+Tab: Default → Accept edits → Plan → Auto → Default.
pub(super) fn next_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Default => PermissionMode::AcceptEdits,
        PermissionMode::AcceptEdits => PermissionMode::Plan,
        PermissionMode::Plan => PermissionMode::Auto,
        _ => PermissionMode::Default,
    }
}

/// The last lines a job printed, set in under it.
fn latest(output: &str) -> Vec<String> {
    let tail = dcode_ai_core::tools::background_exec::output_tail(output);
    let all: Vec<&str> = tail.lines().collect();
    all[all.len().saturating_sub(6)..]
        .iter()
        .map(|l| format!("         {l}"))
        .collect()
}
