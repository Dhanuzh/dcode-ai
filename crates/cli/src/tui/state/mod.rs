use crate::tool_ui;
use crate::tui::app::TuiCmd;
use crate::tui::branch_picker::{branch_picker_enter_command, filtered_branch_indices};
use crate::tui::connect_modal::{
    ConnectAction, build_connect_rows, clamp_selection, provider_at_selection,
    selectable_row_indices,
};
use crate::tui::palette::{
    PaletteRow, filter_palette_rows, palette_command_for_label, palette_selectable_indices,
};
use dcode_ai_common::event::{AgentEvent, BusyState, QuestionSelection};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

mod modals;
pub mod types;
pub use self::types::*;
/// `Background command "…" completed (exit code 0)` and whether it succeeded.
pub(crate) fn job_end_line(
    command: &str,
    status: dcode_ai_common::event::BackgroundJobStatus,
    exit_code: Option<i32>,
) -> (String, bool) {
    use dcode_ai_common::event::BackgroundJobStatus as S;
    let cmd = crate::tui::render_helpers::truncate_chars(command.trim(), 80);
    let code = exit_code
        .map(|c| format!(" (exit code {c})"))
        .unwrap_or_default();
    match status {
        S::Completed => (
            format!("Background command \"{cmd}\" completed{code}"),
            true,
        ),
        S::Failed => (format!("Background command \"{cmd}\" failed{code}"), false),
        S::Stopped => (format!("Background command \"{cmd}\" was stopped"), false),
        S::Running => (format!("Background command \"{cmd}\" is running"), true),
    }
}

/// What the agent is told when a background job ends (Claude Code's
/// `<task-notification>`).
pub(crate) fn job_notification(
    job_id: u32,
    command: &str,
    status: dcode_ai_common::event::BackgroundJobStatus,
    exit_code: Option<i32>,
    output_tail: &str,
) -> String {
    let (line, _) = job_end_line(command, status, exit_code);
    let output = if output_tail.trim().is_empty() {
        "(no output)".to_string()
    } else {
        output_tail.to_string()
    };
    format!(
        "<task-notification>\n<job-id>{job_id}</job-id>\n<summary>{line}</summary>\n\
<output-tail>\n{output}\n</output-tail>\n</task-notification>\n\
This is an automated notification that a background job you started has finished, \
not a message from the user. Use `run_background` action=output with id {job_id} \
for the full output. Continue your work if this changes anything; otherwise reply briefly."
    )
}

/// What the agent is told when a background sub-agent settles.
pub(crate) fn agent_notification(agent_id: &str, task: &str, status: &str, output: &str) -> String {
    let report = if output.trim().is_empty() {
        "(no report)"
    } else {
        output.trim()
    };
    format!(
        "<task-notification>\n<agent-id>{agent_id}</agent-id>\n<summary>Background agent \"{task}\" \
{status}</summary>\n<result>\n{report}\n</result>\n</task-notification>\n\
This is an automated notification that a sub-agent you started in the background has \
finished, not a message from the user. Use its result to continue your work; if nothing \
changes, reply briefly."
    )
}

impl TuiSessionState {
    pub fn new(
        session_id: String,
        model: String,
        agent_profile: String,
        permission_mode: String,
        workspace_root: PathBuf,
        code_line_numbers: bool,
    ) -> Self {
        Self {
            blocks: Vec::new(),
            streaming_assistant: None,
            stream_pacer: None,
            streaming_thinking: None,
            composer: crate::tui::composer::TextArea::default(),
            input_buffer: String::new(),
            cursor_char_idx: 0,
            scroll_lines: 0,
            transcript_follow_tail: true,
            session_id,
            workspace_root,
            workspace_display: String::new(),
            staged_image_attachments: Vec::new(),
            background_shells: std::collections::BTreeMap::new(),
            pending_job_notifications: Vec::new(),
            pending_context: Vec::new(),
            subagents: Vec::new(),
            model,
            agent_profile,
            permission_mode,
            process_title: "idle".to_string(),
            process_detail: String::new(),
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
            context_tokens: 0,
            turn_output_tokens: 0,
            started: Instant::now(),
            tool_started: HashMap::new(),
            file_map: Default::default(),
            timeline: Default::default(),
            timeline_open: false,
            timeline_auto: false,
            attempts: Vec::new(),
            workflow_runs: None,
            workflows_open: false,
            peer_messages: Vec::new(),
            sidekicks: Vec::new(),
            sidekick_notes: Vec::new(),
            diagram_open: false,
            office: Default::default(),
            shell_stopped_at: None,
            team: Default::default(),
            team_live: false,
            explorer: Default::default(),
            event_time: None,
            team_typing: false,
            team_input: String::new(),
            chat_sink: None,
            chat_image_sink: None,
            chat_paste_request: false,
            office_open: false,
            board_open: false,
            scratch: Default::default(),
            board_syncer: None,
            office_selected: 0,
            busy: false,
            current_busy_state: BusyState::Idle,
            busy_state_since: Instant::now(),
            should_exit: false,
            exit_hint: None,
            slash_menu_index: 0,
            command_palette_open: false,
            command_palette_query: String::new(),
            active_approval: None,
            draft_before_prompt: None,
            approval_guard: Default::default(),
            panel_answer: None,
            last_approval_pattern: None,
            approval_option_index: 0,
            approval_hunk_selection: Vec::new(),
            approval_hunk_cursor: 0,
            approval_hunk_mode: false,
            active_question: None,
            answered_questions: HashMap::new(),
            thinking_expanded: false,
            current_branch: String::new(),
            branch_picker_open: false,
            branch_picker_query: String::new(),
            branch_picker_index: 0,
            branch_picker_branches: Vec::new(),
            branch_chip_bounds: None,
            sidebar_open: true,
            sidebar_toggle_bounds: None,
            at_menu_index: 0,
            connect_modal_open: false,
            connect_search: String::new(),
            connect_menu_index: 0,
            connect_modal_scroll: 0,
            connect_modal_ignore_enter_once: false,
            anthropic_oauth_modal_open: false,
            anthropic_oauth_url: String::new(),
            anthropic_oauth_code_verifier: String::new(),
            anthropic_oauth_code_input: String::new(),
            info_modal_open: false,
            info_modal_title: String::new(),
            info_modal_lines: Vec::new(),
            info_modal_scroll: 0,
            info_modal_hscroll: 0,
            info_modal_view_rows: 16,
            info_modal_view_cols: 80,
            model_picker_open: false,
            model_picker_search: String::new(),
            model_picker_index: 0,
            model_picker_entries: Vec::new(),
            model_picker_scroll: 0,
            leader_pending: false,
            split: Default::default(),
            permission_picker_open: false,
            permission_picker_index: 0,
            agent_picker_open: false,
            agent_picker_index: 0,
            question_modal_open: false,
            question_modal_index: 0,
            question_modal_scroll: 0,
            question_checked: Vec::new(),
            question_custom: String::new(),
            palette_index: 0,
            session_picker_open: false,
            session_picker_search: String::new(),
            session_picker_preset: None,
            find_after_resume: None,
            session_picker_index: 0,
            session_picker_entries: Vec::new(),
            session_picker_scroll: 0,
            onboarding_mode: false,
            steer_inbox: None,
            followup_queue: std::collections::VecDeque::new(),
            mcp_server_count: 0,
            code_line_numbers,
            quiet_startup: false,
            vim_enabled: false,
            vim_normal: false,
            vim_pending: None,
            transcript_rev: 0,
            ui_rev: 0,
            paste_store: HashMap::new(),
            paste_counter: 0,
            mouse_capture_on: true,
            notifications_enabled: true,
            push_url: None,
            talk_stop: None,
            talk_ptt: None,
            finished_jobs: Vec::new(),
            palette_sources: Default::default(),
            palette_run: None,
            working_style: "bar".into(),
            shimmer: true,
            sounds: false,
            backtrack_open: false,
            backtrack_index: 0,
            theme_picker_open: false,
            theme_picker_index: 0,
            theme_picker_entries: Vec::new(),
            pinned_notes: Vec::new(),
            pins_modal_open: false,
            pins_modal_index: 0,
            subagent_modal_open: false,
            subagent_modal_index: 0,
            agents_registry: None,
            parked_agents: Vec::new(),
            session_back_stack: Vec::new(),
            parent_session: None,
            switch_confirm: None,
            subagent_view: None,
            resuming_back: false,
            transcript_search_open: false,
            transcript_search_query: String::new(),
            transcript_search_index: 0,
            composer_history_search_open: false,
            composer_history_search_query: String::new(),
            composer_history_search_index: 0,
            composer_history_search_items: Vec::new(),
            tool_block_collapsed: HashMap::new(),
            auto_checked: Default::default(),
            all_tools_collapsed: false,
            all_tools_open: false,
            panel_rows: Vec::new(),
            panel_area: None,
            last_session: None,
            statusline_hidden: Vec::new(),
            current_plan: None,
            key_bindings: Vec::new(),
            mouse_selection: None,
            history_rect: None,
            block_timestamps: Vec::new(),
            last_turn_latency_ms: None,
            turn_started_at: None,
            transcript_zoom_offset: 0,
            context_compacted: false,
            compaction_in_progress: false,
            notification_count: 0,
            suppress_next_user_block: false,
            toast: None,
            collapsed_assistant_blocks: std::collections::HashSet::new(),
            thinking_enabled: false,
            thinking_budget: 0,
            connected_projects: Vec::new(),
            project_picker_open: false,
            project_picker_index: 0,
            flushed_block_count: 0,
            request_clear: false,
            transcript_overlay_open: false,
            view_mode: ViewMode::Inline,
            rail_tab: RailTab::Context,
            rail_focus: false,
            file_view: None,
            user_present: true,
            last_key_at: None,
            diff_review: Default::default(),
            dash_hits: Default::default(),
            rewind_pending: None,
            plan_exit_index: None,
            last_esc_at: None,
            replaying: false,
            statusline_command: None,
            plugin_browser: None,
            mcp_panel: None,
            choice_prompts: Default::default(),
            btw: None,
            btw_tx: None,
            btw_ctx: Default::default(),
            setup_picker: None,
            sudo_prompt: None,
            askpass_reply: None,
            paste_request: None,
            pasting: false,
            goal_label: None,
            loop_label: None,
            focus_view: false,
            session_requests: Vec::new(),
            prompt_color: None,
            prompt_suggestion: None,
            last_sent_images: Vec::new(),
            reload_slash_entries: false,
            slash_values: Vec::new(),
            mcp_prompts: Vec::new(),
            theme_picker_original: None,
            statusline_text: None,
            transcript_overlay_scroll: 0,
            transcript_jump: None,
            transcript_jump_nth: 0,
            transcript_find: None,
            find_hits: None,
            find_current_row: None,
            diff_overlay_open: false,
            diff_overlay_scroll: 0,
            transcript_overlay_raw: false,
            mcp_server_statuses: HashMap::new(),
        }
    }

    /// Push a `DisplayBlock`, recording the current wall-clock time in
    /// `block_timestamps` so transcript headers can show `HH:MM` labels.
    pub fn push_block(&mut self, block: DisplayBlock) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        use std::time::{SystemTime, UNIX_EPOCH};
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.block_timestamps.push(secs);
        self.blocks.push(block);
    }

    /// The `AgentsLaunched` block a newly started sub-agent joins: the newest
    /// one not yet in the scrollback, with only `spawn_subagent` calls after
    /// it. `None` = start a new block.
    fn open_agents_group(&self) -> Option<usize> {
        let spawn = |name: &str| name == "spawn_subagent";
        for idx in (self.flushed_block_count..self.blocks.len()).rev() {
            match &self.blocks[idx] {
                DisplayBlock::AgentsLaunched { .. } => return Some(idx),
                DisplayBlock::ToolRunning { name, .. } | DisplayBlock::ToolDone { name, .. }
                    if spawn(name) => {}
                DisplayBlock::ApprovalResolved { tool, .. } if spawn(tool) => {}
                DisplayBlock::ApprovalPending(req) if spawn(&req.tool) => {}
                _ => return None,
            }
        }
        None
    }

    /// The run stopped before the model answered: the message is gone
    /// from the conversation, so remove it from the transcript too and put
    /// it back in the prompt (unless something new was typed meanwhile).
    pub fn take_back_prompt(&mut self, text: &str) {
        self.streaming_assistant = None;
        self.streaming_thinking = None;
        if let Some(idx) = self
            .blocks
            .iter()
            .rposition(|b| matches!(b, DisplayBlock::User(_)))
        {
            self.blocks.truncate(idx);
            self.block_timestamps.truncate(idx);
            if idx < self.flushed_block_count {
                // Already in the terminal's scrollback: redraw it without.
                self.flushed_block_count = 0;
                self.request_clear = true;
            }
        }
        let restored = self.input_buffer.trim().is_empty();
        let images = std::mem::take(&mut self.last_sent_images);
        if restored {
            self.set_input_text(text);
            self.staged_image_attachments.extend(images);
        }
        self.push_block(DisplayBlock::System(if restored {
            "Stopped before the reply · your message is back in the prompt".into()
        } else {
            "Stopped before the reply · your message was not sent".into()
        }));
        self.set_busy(false);
        self.set_process("interrupted", "");
        self.set_busy_state(BusyState::Idle);
        self.touch_transcript();
    }

    /// Remove blocks matching `predicate`, keeping `block_timestamps` in sync.
    pub fn retain_blocks<F>(&mut self, mut predicate: F)
    where
        F: FnMut(&DisplayBlock) -> bool,
    {
        let mut idx = 0;
        while idx < self.blocks.len() {
            if predicate(&self.blocks[idx]) {
                idx += 1;
            } else {
                self.blocks.remove(idx);
                if idx < self.block_timestamps.len() {
                    self.block_timestamps.remove(idx);
                }
            }
        }
    }

    /// Returns true if the tool block should render header-only. Bulky reading
    /// tools (file reads, grep, listings) collapse by default so their output
    /// doesn't clutter the transcript, while edits/writes stay expanded so the
    /// diff is visible. An explicit per-block toggle (ctrl+o) or the global
    /// collapse always wins over the type default.
    pub fn is_tool_block_collapsed_for(&self, call_id: &str, name: &str) -> bool {
        if let Some(v) = self.tool_block_collapsed.get(call_id) {
            return *v;
        }
        if self.all_tools_collapsed || self.all_tools_open {
            return self.all_tools_collapsed;
        }
        // Collapse only the *bulky reading* tools (file contents, matches,
        // listings). Edits/diffs, the plan, git status/diff, and command output
        // stay expanded so the useful content is visible.
        matches!(
            name,
            "Read"
                | "read_file"
                | "Grep"
                | "search"
                | "search_code"
                | "Glob"
                | "List"
                | "list_directory"
                | "code_intel"
                | "code_intel_tool"
                | "MemoryRead"
                | "run_script"
        )
    }

    /// Whether a finished step may be drawn as part of a group: folded, or a
    /// connected tool's call nobody opened (their results show by default).
    pub(crate) fn folds_into_group(&self, call_id: &str, name: &str) -> bool {
        self.is_tool_block_collapsed_for(call_id, name)
            || name.starts_with("mcp__")
                && !self.all_tools_open
                && !self.tool_block_collapsed.contains_key(call_id)
    }

    pub fn sync_legacy_from_composer(&mut self) {
        self.input_buffer = self.composer.text().to_string();
        self.cursor_char_idx = self.composer.cursor_char_idx();
    }

    pub fn set_input_text(&mut self, text: impl Into<String>) {
        self.composer.set_text(text.into());
        self.sync_legacy_from_composer();
    }

    pub fn set_input_text_with_cursor(&mut self, text: impl Into<String>, cursor_char_idx: usize) {
        self.composer
            .set_text_with_cursor(text.into(), cursor_char_idx);
        self.sync_legacy_from_composer();
    }

    /// Filtered history matches for the open reverse-search overlay:
    /// most-recent-first, substring of the current query, capped at 64.
    pub fn history_search_matches(&self, history: &[String]) -> Vec<String> {
        let needle = self.composer_history_search_query.to_ascii_lowercase();
        history
            .iter()
            .rev()
            .filter(|entry| needle.is_empty() || entry.to_ascii_lowercase().contains(&needle))
            .take(64)
            .cloned()
            .collect()
    }

    fn close_history_search(&mut self) {
        self.composer_history_search_open = false;
        self.composer_history_search_query.clear();
        self.composer_history_search_index = 0;
    }

    fn close_command_palette(&mut self) {
        self.command_palette_open = false;
        self.command_palette_query.clear();
        self.palette_index = 0;
    }

    /// `#text` in the palette: the lines that contain it.
    fn refresh_palette_text_hits(&mut self) {
        self.palette_sources.text_hits =
            match self.command_palette_query.trim_start().strip_prefix('#') {
                Some(q) => crate::tui::palette::search_text(&self.workspace_root, q),
                None => Vec::new(),
            };
    }

    fn clamp_palette_index(&mut self) {
        let filtered = filter_palette_rows(&self.command_palette_query, &self.palette_sources);
        let selectable = palette_selectable_indices(&filtered);
        self.palette_index = self.palette_index.min(selectable.len().saturating_sub(1));
    }

    /// Block indices of user messages, chronological order.
    pub fn user_block_positions(&self) -> Vec<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match b {
                DisplayBlock::User(_) => Some(i),
                _ => None,
            })
            .collect()
    }

    /// Open the backtrack picker (Esc while idle). No-op when a turn is
    /// running or there is nothing to rewind to.
    pub fn open_backtrack(&mut self) -> bool {
        if self.busy || self.user_block_positions().is_empty() {
            return false;
        }
        self.backtrack_open = true;
        self.backtrack_index = 0;
        true
    }

    pub fn close_backtrack(&mut self) {
        self.backtrack_open = false;
        self.backtrack_index = 0;
    }

    /// A permission prompt or question answers through the composer, so a
    /// half-typed message would be taken as the answer — or wiped by it.
    /// Set it aside when one opens; put it back when none is left.
    pub fn sync_prompt_draft(&mut self) {
        let prompt = self.active_approval.is_some() || self.active_question.is_some();
        match (prompt, self.draft_before_prompt.is_some()) {
            (true, false) => {
                let draft = self.take_input_text();
                self.draft_before_prompt = Some(draft);
                self.approval_guard.reset();
            }
            (false, true) => {
                self.keep_typed_as_draft();
                let draft = self.draft_before_prompt.take().unwrap_or_default();
                if !draft.is_empty() {
                    self.set_input_text(draft);
                }
            }
            _ => {}
        }
    }

    /// Text typed while a permission prompt was open joins the message it
    /// interrupted, which comes back once the prompt is gone.
    pub fn keep_typed_as_draft(&mut self) {
        let typed = self.take_input_text();
        if typed.trim().is_empty() {
            return;
        }
        let draft = self.draft_before_prompt.get_or_insert_default();
        if !draft.is_empty() && !self.approval_guard.continues && !draft.ends_with(' ') {
            draft.push(' ');
        }
        draft.push_str(&typed);
    }

    pub fn clear_input(&mut self) {
        self.composer.clear();
        self.sync_legacy_from_composer();
    }

    pub fn take_input_text(&mut self) -> String {
        let out = self.composer.take_text();
        self.sync_legacy_from_composer();
        out
    }

    pub fn insert_input_char(&mut self, ch: char) {
        self.composer.insert_char(ch);
        self.sync_legacy_from_composer();
    }

    pub fn insert_input_str(&mut self, s: &str) {
        self.composer.insert_str(s);
        self.sync_legacy_from_composer();
    }

    /// Stage an image and put its `[Image #N]` placeholder at the cursor,
    /// like Claude Code. Returns the token.
    pub fn attach_image_inline(
        &mut self,
        attachment: dcode_ai_common::message::ImageAttachment,
    ) -> String {
        self.paste_counter += 1;
        let token = crate::tui::paste::image_token(self.paste_counter);
        let before = self
            .input_buffer
            .chars()
            .nth(self.cursor_char_idx.wrapping_sub(1));
        if before.is_some_and(|c| !c.is_whitespace()) {
            self.insert_input_char(' ');
        }
        self.insert_input_str(&format!("{token} "));
        self.staged_image_attachments.push(StagedImage {
            token: Some(token.clone()),
            attachment,
        });
        token
    }

    /// Images for an outgoing message: those whose placeholder is still in
    /// `text` (or that have none). Clears the staging area.
    pub fn take_images_for_message(
        &mut self,
        text: &str,
    ) -> Vec<dcode_ai_common::message::ImageAttachment> {
        let sent: Vec<StagedImage> = std::mem::take(&mut self.staged_image_attachments)
            .into_iter()
            .filter(|s| s.token.as_deref().is_none_or(|t| text.contains(t)))
            .collect();
        // Kept so a message taken back (Esc before the reply) gets them back.
        self.last_sent_images = sent.clone();
        sent.into_iter().map(|s| s.attachment).collect()
    }

    pub fn move_input_left(&mut self) {
        self.composer.move_left();
        self.sync_legacy_from_composer();
    }

    pub fn move_input_right(&mut self) {
        self.composer.move_right();
        self.sync_legacy_from_composer();
    }

    #[allow(dead_code)]
    pub fn move_input_home(&mut self) {
        self.composer.move_home();
        self.sync_legacy_from_composer();
    }

    #[allow(dead_code)]
    pub fn move_input_end(&mut self) {
        self.composer.move_end();
        self.sync_legacy_from_composer();
    }

    pub fn backspace_input(&mut self) {
        self.composer.backspace();
        self.sync_legacy_from_composer();
    }

    pub fn delete_input(&mut self) {
        self.composer.delete();
        self.sync_legacy_from_composer();
    }

    pub fn move_input_word_backward(&mut self) {
        self.composer.move_word_backward();
        self.sync_legacy_from_composer();
    }

    pub fn move_input_word_forward(&mut self) {
        self.composer.move_word_forward();
        self.sync_legacy_from_composer();
    }

    pub fn delete_input_word_backward(&mut self) {
        self.composer.delete_word_backward();
        self.sync_legacy_from_composer();
    }

    pub fn delete_input_word_forward(&mut self) {
        self.composer.delete_word_forward();
        self.sync_legacy_from_composer();
    }

    pub fn kill_input_to_end(&mut self) {
        self.composer.kill_to_end_of_line();
        self.sync_legacy_from_composer();
    }

    pub fn kill_input_to_start(&mut self) {
        self.composer.kill_to_start_of_line();
        self.sync_legacy_from_composer();
    }

    pub fn yank_input(&mut self) {
        self.composer.yank();
        self.sync_legacy_from_composer();
    }

    /// Whether the agent is working.
    pub fn turn_is_going(&self) -> bool {
        self.busy || self.current_busy_state.is_active()
    }

    pub fn show_toast(&mut self, message: impl Into<String>, kind: ToastKind) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        self.toast = Some(Toast {
            message: message.into(),
            kind,
            expires_at: Instant::now()
                + match kind {
                    ToastKind::Success => std::time::Duration::from_secs(2),
                    ToastKind::Info => std::time::Duration::from_secs(3),
                    ToastKind::Error => std::time::Duration::from_secs(5),
                },
        });
    }

    pub fn undo_input(&mut self) -> bool {
        let ok = self.composer.undo();
        self.sync_legacy_from_composer();
        ok
    }

    pub fn move_input_home_line(&mut self) {
        self.composer.move_home_line();
        self.sync_legacy_from_composer();
    }

    pub fn move_input_end_line(&mut self) {
        self.composer.move_end_line();
        self.sync_legacy_from_composer();
    }

    /// Move cursor up one visual line. Returns false if already on the first line.
    pub fn move_input_up(&mut self, visual_width: usize) -> bool {
        let moved = self.composer.move_up_in_multiline(visual_width);
        if moved {
            self.sync_legacy_from_composer();
        }
        moved
    }

    /// Move cursor down one visual line. Returns false if already on the last line.
    pub fn move_input_down(&mut self, visual_width: usize) -> bool {
        let moved = self.composer.move_down_in_multiline(visual_width);
        if moved {
            self.sync_legacy_from_composer();
        }
        moved
    }

    /// Toggle the most recent tool block (ToolRunning or ToolDone) by call_id.
    /// Returns true if a block was toggled.
    pub fn toggle_last_tool_block(&mut self) -> bool {
        let last = self.blocks.iter().rev().find_map(|b| match b {
            DisplayBlock::ToolRunning { call_id, name, .. } => {
                Some((call_id.clone(), name.clone()))
            }
            DisplayBlock::ToolDone { call_id, name, .. } => Some((call_id.clone(), name.clone())),
            _ => None,
        });
        if let Some((id, name)) = last {
            // Toggle relative to the *effective* default (which is type-aware),
            // so the first ctrl+o always flips what's actually on screen.
            let cur = self.is_tool_block_collapsed_for(&id, &name);
            self.tool_block_collapsed.insert(id, !cur);
            self.transcript_rev = self.transcript_rev.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Step every tool's output through as usual (reads folded) → all open →
    /// all folded, dropping per-block choices so it applies uniformly.
    pub fn toggle_all_tool_blocks(&mut self) {
        (self.all_tools_open, self.all_tools_collapsed) =
            match (self.all_tools_open, self.all_tools_collapsed) {
                (false, false) => (true, false),
                (true, _) => (false, true),
                (false, true) => (false, false),
            };
        self.tool_block_collapsed.clear();
        self.transcript_rev = self.transcript_rev.wrapping_add(1);
    }

    pub fn open_transcript_search(&mut self) {
        self.transcript_search_open = true;
        let n = self.transcript_matches().len();
        if self.transcript_search_index >= n {
            self.transcript_search_index = 0;
        }
    }

    pub fn close_transcript_search(&mut self) {
        self.transcript_search_open = false;
        self.transcript_search_index = 0;
    }

    /// Switch between the inline view and the full-screen dashboard.
    pub fn toggle_view_mode(&mut self) {
        self.view_mode = match self.view_mode {
            ViewMode::Inline => ViewMode::Dashboard,
            ViewMode::Dashboard => ViewMode::Inline,
        };
        if self.view_mode == ViewMode::Inline {
            self.rail_focus = false;
        }
        // Dashboard renders every block; inline only the unflushed tail.
        self.touch_transcript();
    }

    /// Alt+L / Alt+R in the dashboard: hide or show the left (session,
    /// agents) or right (context, changes, …) panel, remembered in
    /// `~/.dcode-ai/tui.json`. Returns whether the panel now shows. Hiding
    /// the right panel while it has focus hands focus to the composer.
    pub fn toggle_dash_panel(&mut self, left: bool) -> bool {
        let shown = if left {
            self.dash_hits.hide_left = !self.dash_hits.hide_left;
            !self.dash_hits.hide_left
        } else {
            self.dash_hits.hide_right = !self.dash_hits.hide_right;
            if self.dash_hits.hide_right {
                self.rail_focus = false;
            }
            !self.dash_hits.hide_right
        };
        let mut p = crate::tui::dash_prefs::load();
        p.hide_left = self.dash_hits.hide_left;
        p.hide_right = self.dash_hits.hide_right;
        crate::tui::dash_prefs::save(&p);
        self.touch_transcript();
        shown
    }

    /// `Ctrl+D` in the dashboard: focus the tab that is showing, or hand
    /// focus back to the composer when it already has it.
    pub fn toggle_changes_focus(&mut self) {
        if self.rail_focus {
            self.rail_focus = false;
        } else {
            self.rail_focus = true;
            if self.rail_tab == RailTab::Changes {
                self.diff_review.refresh(&self.workspace_root);
            }
        }
    }

    /// The team tab shows once people can be here (or have chatted).
    pub fn team_visible(&self) -> bool {
        self.team_live || !self.team.chat.is_empty()
    }

    /// Next/previous right-rail tab, keeping keyboard focus on the rail.
    pub fn cycle_rail_tab(&mut self, step: i32) {
        const TABS: [RailTab; 8] = [
            RailTab::Context,
            RailTab::Changes,
            RailTab::Agents,
            RailTab::Files,
            RailTab::Office,
            RailTab::Team,
            RailTab::Scratch,
            RailTab::Swarm,
        ];
        let tabs: Vec<RailTab> = TABS
            .into_iter()
            .filter(|t| *t != RailTab::Team || self.team_visible())
            .collect();
        let i = tabs.iter().position(|t| *t == self.rail_tab).unwrap_or(0) as i32;
        self.rail_tab = tabs[(i + step).rem_euclid(tabs.len() as i32) as usize];
        if self.rail_tab == RailTab::Changes {
            self.diff_review.refresh(&self.workspace_root);
        }
        self.rail_focus = true;
    }

    /// The dashboard's team tab, ready to type in its chat box.
    pub fn open_team_chat(&mut self) {
        self.team_live = true;
        self.view_mode = crate::tui::state::ViewMode::Dashboard;
        self.select_rail_tab(RailTab::Team);
    }

    pub fn select_rail_tab(&mut self, tab: RailTab) {
        // No team tab before anyone can join.
        let tab = if tab == RailTab::Team && !self.team_visible() {
            RailTab::Context
        } else {
            tab
        };
        self.rail_tab = tab;
        self.team_typing = tab == RailTab::Team;
        if tab == RailTab::Changes {
            self.diff_review.refresh(&self.workspace_root);
        } else {
            // The files and scratch tabs are browsed with the keys right away.
            self.rail_focus = matches!(tab, RailTab::Files | RailTab::Scratch);
        }
    }

    pub fn add_project(&mut self, name: String, path: std::path::PathBuf) {
        if !self.connected_projects.iter().any(|p| p.path == path) {
            self.connected_projects.push(ConnectedProject {
                name,
                path,
                active: false,
            });
        }
    }

    pub fn remove_project(&mut self, index: usize) {
        if index < self.connected_projects.len() {
            let is_active = self.connected_projects[index].active;
            self.connected_projects.remove(index);
            if is_active && !self.connected_projects.is_empty() {
                self.connected_projects[0].active = true;
            }
        }
    }

    pub fn switch_project(&mut self, index: usize) {
        for p in &mut self.connected_projects {
            p.active = false;
        }
        if let Some(p) = self.connected_projects.get_mut(index) {
            p.active = true;
            self.workspace_root = p.path.clone();
            self.workspace_display = p.path.display().to_string();
        }
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        self.busy = busy;
        if busy {
            self.prompt_suggestion = None;
        }
    }

    /// Open the `/btw` panel and send the question to the worker.
    /// The side chat is open as a pane (answers go there, not to a popup).
    pub fn side_pane_open(&self) -> bool {
        self.split
            .panes
            .contains(&crate::tui::split::PaneKind::Side)
    }

    /// A finished side answer joins the side-chat pane's thread.
    pub fn settle_side_answer(&mut self) {
        if !self.side_pane_open() {
            return;
        }
        if let Some(v) = &self.btw
            && v.done
        {
            let answer = match &v.error {
                Some(e) => format!("✗ {e}"),
                None => v.answer.clone(),
            };
            self.split.side.push((v.question.clone(), answer));
            if self.split.side.len() > 50 {
                self.split.side.remove(0);
            }
            self.btw = None;
        }
    }

    /// Enter with a pane focused: a message for that sub-agent, or a side
    /// question. False when the conversation has focus (send as usual).
    pub fn send_to_focused_pane(&mut self, text: &str) -> bool {
        use crate::tui::split::PaneKind;
        let Some(kind) = self.split.focused().cloned() else {
            return false;
        };
        match kind {
            // Keys reach the shell directly; Enter never gets here.
            PaneKind::Terminal => return false,
            PaneKind::Side => {
                self.settle_side_answer();
                self.ask_btw(text);
            }
            PaneKind::Agent(id) => {
                let delivered = !id.is_empty()
                    && self.agents_registry.as_ref().is_some_and(|reg| {
                        reg.lock().is_ok_and(|m| {
                            m.get(&id).is_some_and(|r| {
                                r.status == "running"
                                    && r.steer.as_ref().is_some_and(|inbox| {
                                        inbox.lock().is_ok_and(|mut q| {
                                            q.push(format!("Message from the user: {text}"));
                                            true
                                        })
                                    })
                            })
                        })
                    });
                let msg = if delivered {
                    "Sent — the agent reads it at its next step".to_string()
                } else {
                    "That agent isn't running — /agents to continue it".to_string()
                };
                self.show_toast(
                    msg,
                    if delivered {
                        crate::tui::state::ToastKind::Info
                    } else {
                        crate::tui::state::ToastKind::Error
                    },
                );
                if let Some(row) = self.subagents.iter_mut().find(|r| r.id == id)
                    && delivered
                {
                    row.log.push(format!("you: {text}"));
                }
            }
        }
        self.touch_transcript();
        true
    }

    /// Shows the terminal pane, starting a shell in the workspace when none
    /// is running (or the last one ended).
    pub fn open_terminal(&mut self) -> anyhow::Result<()> {
        if self.split.term.as_ref().is_none_or(|t| t.exited()) {
            let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 40));
            let shell = crate::tui::term_pane::default_shell();
            self.split.term = Some(crate::tui::term_pane::TermSession::spawn(
                &shell,
                &self.workspace_root,
                cols / 2,
                rows.saturating_sub(6),
            )?);
        }
        self.split.show_terminal(false);
        Ok(())
    }

    /// A hidden terminal (Alt+T) whose shell ended: drop it and say so once,
    /// so the next Alt+T starts a fresh shell knowingly.
    pub fn tick_hidden_terminal(&mut self) {
        let hidden = !self
            .split
            .panes
            .contains(&crate::tui::split::PaneKind::Terminal);
        if hidden && self.split.term.as_ref().is_some_and(|t| t.exited()) {
            self.split.term = None;
            self.split.term_from_inline = false;
            self.show_toast(
                "Hidden terminal's shell exited · Alt+T starts a new one",
                ToastKind::Info,
            );
        }
    }

    /// The terminal pane has focus in the dashboard (keys and pastes go to
    /// the shell); with zoom on it fills the screen.
    pub fn terminal_focused(&self) -> bool {
        self.view_mode == ViewMode::Dashboard
            && !self.rail_focus
            && self.split.focused() == Some(&crate::tui::split::PaneKind::Terminal)
            && self.split.term.is_some()
    }

    /// One split-workspace action (Alt keys, the Ctrl+X leader, `/split`).
    /// Returns what to tell the user.
    pub fn split_action(&mut self, action: crate::tui::split::SplitAction) -> String {
        use crate::tui::split::SplitAction as A;
        let agents = self.subagents.clone();
        let msg = match action {
            A::Right | A::Below => {
                if self.view_mode != ViewMode::Dashboard {
                    self.toggle_view_mode();
                }
                self.rail_focus = false;
                if self.split.split(action == A::Below, &agents) {
                    "Split — the message box writes to the focused pane · Alt+O next · Alt+A change · Alt+W close".to_string()
                } else if self.split.panes.len() >= crate::tui::split::MAX_PANES {
                    "At most three panes — Alt+W closes one".to_string()
                } else {
                    "Nothing more to show — the side chat is open; sub-agents get panes when they run".to_string()
                }
            }
            // Alt+T toggles: a shown terminal hides (its shell keeps
            // running), a hidden one comes back as it was.
            A::Term if self.view_mode == ViewMode::Dashboard && self.split.terminal_shown() => {
                self.split.hide_terminal();
                self.dash_hits.zoom = false;
                if self.split.term_from_inline && !self.split.is_split() {
                    self.toggle_view_mode();
                }
                self.split.term_from_inline = false;
                "Terminal hidden — the shell keeps running · Alt+T shows it again".to_string()
            }
            A::Term => {
                let resumed = self.split.term.as_ref().is_some_and(|t| !t.exited());
                if self.view_mode != ViewMode::Dashboard {
                    self.toggle_view_mode();
                    self.split.term_from_inline = true;
                }
                self.rail_focus = false;
                self.dash_hits.zoom = false;
                match self.open_terminal() {
                    Ok(()) if resumed => "Terminal back — Alt+T hides it · Alt+O to the conversation · Alt+W ends it".to_string(),
                    Ok(()) => "Terminal — keys go to the shell · Alt+T hides it · Alt+O to the conversation · Alt+W ends it".to_string(),
                    Err(e) => format!("Couldn't start a shell: {e}"),
                }
            }
            // Alt+W in the terminal, or from the conversation while a
            // terminal exists (shown or hidden): end the shell.
            A::Close
                if (self.split.focus == 0
                    || self.split.focused() == Some(&crate::tui::split::PaneKind::Terminal))
                    && self.split.close_terminal() =>
            {
                self.dash_hits.zoom = false;
                if self.split.term_from_inline
                    && !self.split.is_split()
                    && self.view_mode == ViewMode::Dashboard
                {
                    self.toggle_view_mode();
                }
                self.split.term_from_inline = false;
                "Terminal closed — the shell ended · Alt+T starts a new one".to_string()
            }
            A::Close if self.split.close_focused() => "Pane closed".to_string(),
            A::Close if self.split.is_split() => {
                "The conversation can't be closed — Alt+O to a pane first".to_string()
            }
            A::Close => "No panes open — Alt+\\ splits right, Alt+- below".to_string(),
            A::Next | A::Prev if self.split.is_split() => {
                self.split
                    .move_focus(if action == A::Next { 1 } else { -1 });
                self.rail_focus = false;
                match self.split.focused() {
                    None => "Writing to the conversation".to_string(),
                    Some(crate::tui::split::PaneKind::Side) => {
                        "Writing to the side chat".to_string()
                    }
                    Some(crate::tui::split::PaneKind::Terminal) => {
                        "Typing in the terminal · Alt+O leaves".to_string()
                    }
                    Some(crate::tui::split::PaneKind::Agent(id)) => {
                        format!(
                            "Writing to agent {}",
                            id.chars()
                                .rev()
                                .take(8)
                                .collect::<String>()
                                .chars()
                                .rev()
                                .collect::<String>()
                        )
                    }
                }
            }
            A::Show if self.split.focus > 0 => {
                self.split.cycle_focused(&agents);
                "Pane shows the next agent (or the side chat)".to_string()
            }
            A::Show => "Alt+O to a pane first, then Alt+A changes what it shows".to_string(),
            _ => "No panes open — Alt+\\ splits right, Alt+- below".to_string(),
        };
        self.save_split();
        self.touch_transcript();
        msg
    }

    /// Saves the split layout for next time.
    pub fn save_split(&self) {
        let mut p = crate::tui::dash_prefs::load();
        p.split = self.split.prefs();
        crate::tui::dash_prefs::save(&p);
    }

    pub fn ask_btw(&mut self, question: &str) {
        let question = question.trim().to_string();
        let mut view = crate::tui::btw::BtwView {
            question: question.clone(),
            ..Default::default()
        };
        if question.is_empty() {
            view.error = Some("usage: /btw <question>".into());
            view.done = true;
        } else if let Some(tx) = &self.btw_tx {
            if tx.send(question).is_err() {
                view.error = Some("side questions are unavailable".into());
                view.done = true;
            }
        } else {
            view.error = Some("side questions need the interactive TUI".into());
            view.done = true;
        }
        self.btw = Some(view);
        self.touch_transcript();
    }

    /// The decision prompt to show now: only between turns and when no
    /// approval or question is waiting.
    pub fn active_choice(&self) -> Option<&crate::tui::choice::ChoicePrompt> {
        if self.active_approval.is_some() || self.active_question.is_some() {
            return None;
        }
        // Menus you opened yourself show at once; decisions wait for the
        // agent to finish.
        self.choice_prompts
            .front()
            .filter(|c| !self.busy || c.action.shown_at_once())
    }

    pub fn active_choice_mut(&mut self) -> Option<&mut crate::tui::choice::ChoicePrompt> {
        if self.active_approval.is_some() || self.active_question.is_some() {
            return None;
        }
        let busy = self.busy;
        self.choice_prompts
            .front_mut()
            .filter(|c| !busy || c.action.shown_at_once())
    }

    /// Messages waiting for the agent's next step (sent with Enter).
    pub fn steering_pending(&self) -> Vec<String> {
        self.steer_inbox
            .as_ref()
            .and_then(|inbox| inbox.lock().ok().map(|v| v.clone()))
            .unwrap_or_default()
            .into_iter()
            .filter(|l| !dcode_ai_common::peer_message::is_peer_message(l))
            .collect()
    }

    /// Clear the inbox of the user's messages (returned). Other sessions'
    /// messages stay for the running turn.
    pub fn take_steering(&mut self) -> Vec<String> {
        let Some(Ok(mut inbox)) = self.steer_inbox.as_ref().map(|i| i.lock()) else {
            return Vec::new();
        };
        let (peers, mine) = std::mem::take(&mut *inbox)
            .into_iter()
            .partition(|l| dcode_ai_common::peer_message::is_peer_message(l));
        *inbox = peers;
        mine
    }

    /// The turn is over: other sessions' messages it didn't get to wait for
    /// the next one.
    pub fn keep_unread_peers(&mut self) {
        if let Some(Ok(mut inbox)) = self.steer_inbox.as_ref().map(|i| i.lock()) {
            let (peers, mine): (Vec<String>, Vec<String>) = std::mem::take(&mut *inbox)
                .into_iter()
                .partition(|l| dcode_ai_common::peer_message::is_peer_message(l));
            *inbox = mine;
            self.peer_messages.extend(peers);
        }
    }

    /// Another session's message: the running turn reads it at its next
    /// step, else it waits for the prompt loop.
    pub fn peer_message(&mut self, from: &str, text: &str) {
        let framed = dcode_ai_common::peer_message::for_model(from, text);
        match self.steer_inbox.as_ref().map(|i| i.lock()) {
            Some(Ok(mut inbox)) if self.busy => inbox.push(framed),
            _ => self.peer_messages.push(framed),
        }
    }

    /// A sidekick's look ended: show what it found, and keep it for the
    /// agent's next prompt.
    fn sidekick_report(&mut self, agent_id: &str, status: &str, output: &str) {
        let Some(s) = self
            .sidekicks
            .iter_mut()
            .find(|s| s.agent.as_deref() == Some(agent_id))
        else {
            return;
        };
        let name = s.name.clone();
        if status != "completed" {
            s.busy = false;
            let why = truncate(output.lines().next().unwrap_or(""), 160);
            self.push_block(DisplayBlock::System(format!("◆ {name}: {status} · {why}")));
        } else if let Some(text) = s.heard(output) {
            self.sidekick_notes
                .push(crate::sidekick::note(&name, &text));
            self.push_block(DisplayBlock::System(format!("◆ {name}: {text}")));
        }
    }

    /// Send a message to the running turn. False when no agent reads the
    /// inbox (the caller queues it instead).
    pub fn steer(&mut self, line: String) -> bool {
        match self.steer_inbox.as_ref().map(|inbox| inbox.lock()) {
            Some(Ok(mut inbox)) => {
                crate::dive_panel::steered(&line);
                inbox.push(line);
                true
            }
            _ => false,
        }
    }

    /// Messages typed during a turn and not yet sent.
    pub fn unsent_count(&self) -> usize {
        self.steering_pending().len() + self.followup_queue.len()
    }

    /// Take back every message not yet sent (for editing, or after Esc).
    pub fn take_unsent(&mut self) -> Vec<String> {
        let mut out = self.take_steering();
        out.extend(self.followup_queue.drain(..));
        out
    }

    pub fn set_busy_state(&mut self, new_state: BusyState) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        self.busy = new_state != BusyState::Idle;
        if self.current_busy_state != new_state {
            use std::time::{SystemTime, UNIX_EPOCH};
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            // Record when a busy turn begins (first non-idle state after idle).
            if self.current_busy_state == BusyState::Idle {
                self.turn_started_at = Some(now_ms);
                // Reset the per-turn streaming counter for the new turn.
                self.turn_output_tokens = 0;
                // Finished sub-agents leave the panel under the composer.
                for row in self.subagents.iter_mut().filter(|r| !r.running) {
                    row.dismissed = true;
                }
            }
            // When returning to idle, compute elapsed latency and fire OS notification.
            if new_state == BusyState::Idle {
                self.last_turn_latency_ms = self
                    .turn_started_at
                    .take()
                    .map(|started| now_ms.saturating_sub(started));
                // Fire a desktop notification if the turn took more than 5 seconds.
                if self.last_turn_latency_ms.unwrap_or(0) >= 5_000 {
                    fire_desktop_notification("dcode-ai", "Task complete ✓");
                }
            }
            self.current_busy_state = new_state;
            self.busy_state_since = Instant::now();
        }
    }

    pub fn push_error(&mut self, msg: String) {
        self.push_block(DisplayBlock::ErrorLine(msg));
        self.touch_transcript();
    }

    /// Reveal the streamed reply's finished lines at the pace
    /// [`StreamPacer`](crate::tui::stream_pacing::StreamPacer) picks.
    pub fn tick_stream_pacing(&mut self, now: std::time::Instant) {
        let finished = self
            .streaming_assistant
            .as_deref()
            .map(|s| {
                crate::tui::stream_pacing::finished_lines(
                    &crate::tui::transcript::strip_wrapper_lines(s),
                )
            })
            .unwrap_or(0);
        let pacer = self.stream_pacer.get_or_insert_with(Default::default);
        if pacer.tick(finished, now) {
            self.touch_transcript();
        }
    }

    pub fn touch_transcript(&mut self) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        self.transcript_rev = self.transcript_rev.wrapping_add(1);
    }

    /// Approval/question prompts from replayed history are transcript only.
    /// The live pending channels are not restored on resume, so these must not
    /// keep the input box in approval/answer mode.
    pub fn clear_replayed_interaction_state(&mut self) {
        self.active_approval = None;
        self.approval_option_index = 0;
        self.active_question = None;
        self.close_question_modal();
        // A log that ends mid-turn (closed terminal, crash) must not reopen
        // as "Thinking…" or with tools that look like they are still running.
        self.streaming_thinking = None;
        self.set_busy(false);
        self.set_busy_state(BusyState::Idle);
        for block in &mut self.blocks {
            if let DisplayBlock::ToolRunning {
                name,
                input,
                call_id,
                ..
            } = block
            {
                *block = DisplayBlock::ToolDone {
                    name: std::mem::take(name),
                    call_id: std::mem::take(call_id),
                    input: std::mem::take(input),
                    ok: false,
                    detail: "Interrupted".into(),
                };
            } else if let DisplayBlock::ApprovalPending(req) = block {
                // Asked when the session ended: neither approved nor
                // denied, and not "Waiting for permission…" forever.
                *block = DisplayBlock::ToolDone {
                    name: std::mem::take(&mut req.tool),
                    call_id: std::mem::take(&mut req.call_id),
                    input: std::mem::take(&mut req.input),
                    ok: false,
                    detail: "Not answered — the session ended before you chose".into(),
                };
            }
        }
        self.touch_transcript();
    }

    /// Marks tools still shown as running as stopped (the turn ended without
    /// their result). Returns whether any were.
    pub fn finish_orphan_tools(&mut self) -> bool {
        let mut any = false;
        for block in &mut self.blocks {
            if let DisplayBlock::ToolRunning {
                name,
                input,
                call_id,
                ..
            } = block
            {
                *block = DisplayBlock::ToolDone {
                    name: std::mem::take(name),
                    call_id: std::mem::take(call_id),
                    input: std::mem::take(input),
                    ok: false,
                    detail: "Stopped".into(),
                };
                any = true;
            }
        }
        any
    }

    pub fn clear_active_approval_if_matches(&mut self, call_id: &str) {
        crate::dive_panel::asked(call_id);
        let mut cleared = false;
        if self
            .active_approval
            .as_ref()
            .is_some_and(|req| req.call_id == call_id)
        {
            self.active_approval = None;
            self.approval_option_index = 0;
            cleared = true;
        }
        let before = self.blocks.len();
        self.blocks
            .retain(|b| !matches!(b, DisplayBlock::ApprovalPending(req) if req.call_id == call_id));
        if cleared || self.blocks.len() != before {
            self.touch_transcript();
        }
    }

    pub fn set_agent_profile(&mut self, label: &str) {
        self.agent_profile = label.to_string();
    }

    pub fn set_current_branch(&mut self, branch: &str) {
        self.current_branch = branch.to_string();
    }

    pub fn set_permission_mode(&mut self, mode: &str) {
        self.permission_mode = mode.to_string();
    }

    fn set_process(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        self.process_title = title.into();
        self.process_detail = detail.into();
    }

    fn flush_stream_before_tool(&mut self) {
        if let Some(t) = self.streaming_thinking.take()
            && !t.trim().is_empty()
        {
            self.push_block(DisplayBlock::Thinking(t));
        }
        if let Some(s) = self.streaming_assistant.take()
            && !s.trim().is_empty()
        {
            self.push_block(DisplayBlock::Assistant(s));
        }
    }

    pub fn apply_event(&mut self, e: &AgentEvent) {
        self.ui_rev = self.ui_rev.wrapping_add(1);
        let mut transcript_dirty = false;
        let at = self.event_time.unwrap_or_else(jiff::Timestamp::now);
        self.timeline.apply(e, at);
        self.office.apply(e);
        // A ticked-off item's text, before the list forgets it is open.
        let ticked = match e {
            AgentEvent::TeamTodoDone { id, .. } => self
                .team
                .todos
                .iter()
                .position(|t| t.id == *id && t.done_by.is_none())
                .map(|i| (i + 1, self.team.todos[i].text.clone())),
            _ => None,
        };
        self.team.apply(e);
        crate::dive_panel::on_event(e);
        if let AgentEvent::ToolCallStarted { tool, input, .. } = e {
            self.file_map.touch(tool, input, at);
        }
        match e {
            AgentEvent::SessionStarted {
                session_id,
                model,
                workspace,
            } => {
                if self.session_id != *session_id {
                    // They belong to the conversation that ended.
                    self.sidekicks.clear();
                    self.sidekick_notes.clear();
                }
                self.session_id = session_id.clone();
                self.model = model.clone();
                self.workspace_root = workspace.clone();
                self.workspace_display = workspace.display().to_string();
                if self.connected_projects.is_empty() {
                    let name = workspace
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("workspace")
                        .to_string();
                    self.connected_projects.push(ConnectedProject {
                        name,
                        path: workspace.clone(),
                        active: true,
                    });
                }
                self.set_process("session ready", model.clone());
            }
            AgentEvent::MessageReceived { role, content } => {
                if role == "user" {
                    // A new turn: show what comes next.
                    self.transcript_follow_tail = true;
                    self.streaming_assistant = None;
                    self.streaming_thinking = None;
                    // Skip the user block if this is an auto-generated prompt
                    // (e.g. from ! shell auto-response).
                    if self.suppress_next_user_block {
                        self.suppress_next_user_block = false;
                    } else {
                        self.push_block(DisplayBlock::User(crate::tui::team::strip_todo_block(
                            crate::dive_panel::without_notes(content),
                        )));
                    }
                    self.set_process("queued prompt", truncate(content, 96));
                    self.set_busy_state(BusyState::Thinking);
                    transcript_dirty = true;
                } else if role == "assistant" {
                    self.streaming_assistant = None;
                    if let Some(t) = self.streaming_thinking.take()
                        && !t.trim().is_empty()
                    {
                        self.push_block(DisplayBlock::Thinking(t));
                    }
                    self.push_block(DisplayBlock::Assistant(content.clone()));
                    self.set_process("response ready", truncate(content, 96));
                    self.set_busy_state(BusyState::Idle);
                    transcript_dirty = true;
                }
            }
            AgentEvent::ThinkingDelta { delta } => {
                self.streaming_thinking
                    .get_or_insert_with(String::new)
                    .push_str(delta);
                self.set_process("thinking", "analyzing and planning");
                transcript_dirty = true;
            }
            AgentEvent::TokensStreamed { delta } => {
                self.streaming_assistant
                    .get_or_insert_with(String::new)
                    .push_str(delta);
                // Count output tokens this turn using a rough 4-chars-per-token estimate
                // (updated precisely when CostUpdated arrives; this is just the live counter).
                self.turn_output_tokens = self
                    .turn_output_tokens
                    .saturating_add((delta.len() as u64).saturating_add(3) / 4);
                self.set_process("writing response", truncate(delta, 96));
                self.set_busy_state(BusyState::Streaming);
                transcript_dirty = true;
            }
            AgentEvent::ToolCallStarted {
                call_id,
                tool,
                input,
            } => {
                self.flush_stream_before_tool();
                self.tool_started.insert(call_id.clone(), Instant::now());
                self.push_block(DisplayBlock::ToolRunning {
                    name: tool.clone(),
                    call_id: call_id.clone(),
                    input: tool_ui::format_input_for_display(tool, input),
                    output: String::new(),
                });
                let ui = tool_ui::metadata(tool);
                let preview = tool_ui::preview_from_value(tool, input);
                self.set_process(
                    format!(
                        "running {}",
                        tool_ui::call_label(tool, input).to_ascii_lowercase()
                    ),
                    if preview.is_empty() {
                        ui.family.to_string()
                    } else {
                        truncate(&preview, 96)
                    },
                );
                self.set_busy_state(BusyState::ToolRunning);
                transcript_dirty = true;
            }
            AgentEvent::BackgroundJob {
                job_id,
                command,
                status,
                exit_code,
                output_tail,
            } => {
                self.background_shells
                    .insert(*job_id, (command.clone(), *status));
                if !status.is_running() {
                    self.background_shells.remove(job_id);
                    let (line, ok) = job_end_line(command, *status, *exit_code);
                    self.push_block(DisplayBlock::Notice { text: line, ok });
                    // Stopped by the agent itself: it already knows.
                    if !self.replaying
                        && *status != dcode_ai_common::event::BackgroundJobStatus::Stopped
                    {
                        self.pending_job_notifications.push(job_notification(
                            *job_id,
                            command,
                            *status,
                            *exit_code,
                            output_tail,
                        ));
                    }
                    transcript_dirty = true;
                }
            }
            AgentEvent::ToolOutputDelta { call_id, delta } => {
                // Append incremental output to the running tool block.
                if let Some(DisplayBlock::ToolRunning { output, .. }) =
                    self.blocks.iter_mut().rev().find(|b| {
                        matches!(b, DisplayBlock::ToolRunning { call_id: id, .. } if id == call_id)
                    })
                {
                    if !output.ends_with('\n') && !output.is_empty() {
                        output.push('\n');
                    }
                    output.push_str(delta);
                    const MAX_PREVIEW: usize = 4_000;
                    if output.len() > MAX_PREVIEW {
                        // Find a valid char boundary to avoid panicking on
                        // multi-byte UTF-8 (e.g. em-dash '—' is 3 bytes).
                        let mut start = output.len() - MAX_PREVIEW;
                        while start < output.len() && !output.is_char_boundary(start) {
                            start += 1;
                        }
                        let truncated = output[start..].to_string();
                        *output = format!("…{truncated}");
                    }
                }
                transcript_dirty = true;
            }
            AgentEvent::ToolCallCompleted { call_id, output } => {
                let ok = output.success;
                self.tool_started.remove(call_id);
                self.active_approval = self
                    .active_approval
                    .take()
                    .filter(|req| req.call_id != *call_id);
                self.set_busy_state(BusyState::Thinking);
                let detail = output.text().to_string();
                if let Some(idx) = self.blocks.iter().rposition(
                    |b| {
                        matches!(b, DisplayBlock::ToolRunning { call_id: id, .. } if id == call_id)
                            || matches!(b, DisplayBlock::ApprovalPending(req) if req.call_id == *call_id)
                    },
                ) {
                    let (name, input) = match &self.blocks[idx] {
                        DisplayBlock::ToolRunning { name, input, .. } => {
                            (name.clone(), input.clone())
                        }
                        DisplayBlock::ApprovalPending(req) => (req.tool.clone(), req.input.clone()),
                        _ => ("?".into(), String::new()),
                    };
                    // Goal tracking: remember the latest plan so `/goals` can
                    // recall it after it scrolls out of the transcript.
                    if name == "update_plan" && ok {
                        self.current_plan = Some(detail.clone());
                    }
                    self.blocks[idx] = DisplayBlock::ToolDone {
                        name,
                        call_id: call_id.clone(),
                        input,
                        ok,
                        detail,
                    };
                } else {
                    self.push_block(DisplayBlock::ToolDone {
                        name: "?".into(),
                        call_id: call_id.clone(),
                        input: String::new(),
                        ok,
                        detail,
                    });
                }
                self.set_process(
                    if ok { "tool completed" } else { "tool failed" },
                    truncate(output.text(), 96),
                );
                transcript_dirty = true;
            }
            AgentEvent::ApprovalRequested {
                call_id,
                tool,
                description,
            } => {
                // Idempotency: if we receive duplicate approval events for the same call,
                // keep only one pending prompt row in transcript state.
                self.retain_blocks(
                    |b| !matches!(b, DisplayBlock::ApprovalPending(req) if req.call_id == *call_id),
                );
                let input = self
                    .blocks
                    .iter()
                    .rev()
                    .find_map(|block| match block {
                        DisplayBlock::ToolRunning {
                            call_id: id, input, ..
                        } if id == call_id => Some(input.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "{}".into());
                let req = ApprovalRequest {
                    call_id: call_id.clone(),
                    tool: tool.clone(),
                    description: description.clone(),
                    input,
                };
                self.last_approval_pattern = Some(req.allow_pattern());
                self.active_approval = Some(req.clone());
                crate::dive_panel::ask(&req);
                self.approval_option_index = 0;
                self.set_busy_state(BusyState::ApprovalPending);
                if let Some(idx) = self.blocks.iter().rposition(
                    |b| matches!(b, DisplayBlock::ToolRunning { call_id: id, .. } if id == call_id),
                ) {
                    self.blocks[idx] = DisplayBlock::ApprovalPending(req);
                } else {
                    self.push_block(DisplayBlock::ApprovalPending(req));
                }
                self.set_process("waiting approval", truncate(description, 96));
                transcript_dirty = true;
            }
            AgentEvent::ConversationRewound {
                user_messages_dropped,
            } => {
                // The live TUI truncated when the rewind was picked; only a
                // replayed log needs to apply it.
                if self.replaying {
                    let users = self.user_block_positions();
                    if *user_messages_dropped > 0 && *user_messages_dropped <= users.len() {
                        self.blocks
                            .truncate(users[users.len() - user_messages_dropped]);
                        transcript_dirty = true;
                    }
                }
            }
            AgentEvent::ApprovalResolved { call_id, approved } => {
                let tool = self
                    .active_approval
                    .as_ref()
                    .filter(|req| req.call_id == *call_id)
                    .map(|req| req.tool.clone())
                    .or_else(|| {
                        self.blocks.iter().rev().find_map(|block| match block {
                            DisplayBlock::ApprovalPending(req) if req.call_id == *call_id => {
                                Some(req.tool.clone())
                            }
                            _ => None,
                        })
                    })
                    .unwrap_or_else(|| "tool".into());
                self.active_approval = self
                    .active_approval
                    .take()
                    .filter(|req| req.call_id != *call_id);
                self.approval_option_index = 0;
                // The call keeps its place in the transcript: back to a
                // running tool, so its result lands on the same block.
                if let Some(idx) = self.blocks.iter().rposition(
                    |b| matches!(b, DisplayBlock::ApprovalPending(req) if req.call_id == *call_id),
                ) && let DisplayBlock::ApprovalPending(req) = &self.blocks[idx]
                {
                    self.blocks[idx] = DisplayBlock::ToolRunning {
                        name: req.tool.clone(),
                        call_id: req.call_id.clone(),
                        input: req.input.clone(),
                        output: String::new(),
                    };
                }
                if !*approved {
                    self.push_block(DisplayBlock::ApprovalResolved {
                        tool,
                        approved: false,
                    });
                }
                self.set_process(
                    if *approved {
                        "approval granted"
                    } else {
                        "approval denied"
                    },
                    "",
                );
                transcript_dirty = true;
            }
            AgentEvent::QuestionRequested { question } => {
                self.active_question = Some(question.clone());
                self.attempts = crate::tui::attempts::of_question(self, question);
                // This question decides about those branches; don't ask
                // again for each of them.
                let attempts = &self.attempts;
                self.choice_prompts.retain(|p| {
                    !matches!(&p.action, crate::tui::choice::ChoiceAction::SubagentChanges {
                        child_session_id, ..
                    } if attempts.iter().any(|a| a.branch.ends_with(child_session_id.as_str())))
                });
                // Bring the prompt into view when follow-tail is on (default).
                self.transcript_follow_tail = true;
                self.open_question_modal();
                self.set_process("waiting input", truncate(&question.prompt, 96));
                transcript_dirty = true;
            }
            AgentEvent::QuestionResolved {
                question_id,
                selection,
            } => {
                self.answered_questions
                    .insert(question_id.clone(), selection.clone());
                // The tool's result line under `Question(…)` shows the answer.
                if let Some(q) = self
                    .active_question
                    .take()
                    .filter(|q| q.question_id == *question_id)
                {
                    let answer = crate::tui::transcript::question_answer_label(&q, selection);
                    self.set_process("input received", truncate(&answer, 96));
                }
                self.close_question_modal();
                self.attempts.clear();
                transcript_dirty = true;
            }
            AgentEvent::CostUpdated {
                input_tokens,
                output_tokens,
                estimated_cost_usd,
                context_tokens,
            } => {
                self.input_tokens = *input_tokens;
                self.output_tokens = *output_tokens;
                self.cost_usd = *estimated_cost_usd;
                self.context_tokens = *context_tokens;
            }
            AgentEvent::SessionEnded { .. } => {
                self.set_process("session ended", "");
            }
            AgentEvent::ContextWarning { message } => {
                self.push_block(DisplayBlock::System(format!("⚠ {message}")));
                transcript_dirty = true;
            }
            // Comings and goings are passing notices (the office and
            // /people show who is here), not part of the conversation.
            AgentEvent::PersonJoined { name, role, .. } if role != "owner" => {
                let what = if role == "watch" {
                    "is watching (/watch page)"
                } else {
                    "joined (can send messages)"
                };
                self.show_toast(format!("⇢ {name} {what}"), ToastKind::Info);
            }
            AgentEvent::PersonLeft { name, .. } if !name.is_empty() => {
                self.show_toast(format!("⇠ {name} left"), ToastKind::Info);
            }
            AgentEvent::CallJoined { name, .. } => {
                self.show_toast(format!("📞 {name} joined the call"), ToastKind::Info);
            }
            AgentEvent::CallLeft { name, .. } if !name.is_empty() => {
                self.show_toast(format!("📞 {name} left the call"), ToastKind::Info);
            }
            AgentEvent::PersonChat {
                name, text, image, ..
            } => {
                let line = match image {
                    Some(i) => {
                        let n = self.team.images().len();
                        let caption = if text.is_empty() {
                            String::new()
                        } else {
                            format!(" — {text}")
                        };
                        format!(
                            "💬 {name} sent a picture: {} ({}×{}){caption} · Alt+6 shows it · /chat open {n}",
                            i.name, i.w, i.h
                        )
                    }
                    None => format!("💬 {name}: {text}"),
                };
                self.push_block(DisplayBlock::System(line));
                transcript_dirty = true;
            }
            AgentEvent::TeamTodoAdded { text, by, .. } => {
                let n = self.team.todos.len();
                self.push_block(DisplayBlock::System(format!(
                    "☐ {by} added to-do #{n}: {text}"
                )));
                transcript_dirty = true;
            }
            AgentEvent::TeamTodoDone { by, .. } => {
                if let Some((n, text)) = ticked {
                    self.push_block(DisplayBlock::System(format!(
                        "☑ {by} ticked off #{n}: {text}"
                    )));
                    transcript_dirty = true;
                }
            }
            AgentEvent::PersonSaid { name, text, .. } => {
                self.push_block(DisplayBlock::System(format!("⇢ {name}: {text}")));
                transcript_dirty = true;
            }
            AgentEvent::ContextCompaction {
                phase,
                message,
                context_tokens,
            } => {
                if phase == "completed" {
                    self.context_compacted = true;
                    self.compaction_in_progress = false;
                } else {
                    self.compaction_in_progress = true;
                }
                // Refresh the context gauge immediately so it reflects the
                // post-compaction size instead of staying pinned at the old
                // (pre-compaction) value until the next turn's CostUpdated.
                if *context_tokens > 0 {
                    self.context_tokens = *context_tokens;
                }
                self.push_block(DisplayBlock::System(format!("⟳ {message}")));
                transcript_dirty = true;
            }
            AgentEvent::SubagentChanges {
                child_session_id,
                task,
                branch,
                base_branch,
                worktree_path,
                files,
                insertions,
                deletions,
            } => {
                // A replayed log may name a branch already merged or removed.
                if !self.replaying && worktree_path.exists() {
                    self.choice_prompts.push_back(
                        crate::tui::choice::ChoicePrompt::subagent_changes(
                            child_session_id.clone(),
                            task.clone(),
                            branch.clone(),
                            base_branch.clone(),
                            worktree_path.clone(),
                            files,
                            *insertions,
                            *deletions,
                        ),
                    );
                    transcript_dirty = true;
                }
            }
            AgentEvent::BackgroundAgentFinished {
                agent_id,
                task,
                status,
                output,
            } if self
                .sidekicks
                .iter()
                .any(|s| s.agent.as_deref() == Some(agent_id.as_str())) =>
            {
                self.sidekick_report(agent_id, status, output);
                let _ = task;
                transcript_dirty = true;
            }
            AgentEvent::BackgroundAgentFinished {
                agent_id,
                task,
                status,
                output,
            } => {
                self.push_block(DisplayBlock::System(format!(
                    "● Agent \"{}\" {status} ({agent_id})",
                    truncate(task, 60)
                )));
                self.pending_job_notifications
                    .push(agent_notification(agent_id, task, status, output));
                transcript_dirty = true;
            }
            AgentEvent::Notice { message } => {
                self.push_block(DisplayBlock::System(message.clone()));
                transcript_dirty = true;
            }
            AgentEvent::AutoApproved { call_id, .. } => {
                self.auto_checked.insert(call_id.clone());
                transcript_dirty = true;
            }
            AgentEvent::PromptTakenBack { text } => {
                self.take_back_prompt(text);
                transcript_dirty = true;
            }
            AgentEvent::PushNotification { title, body } => {
                self.push_block(DisplayBlock::Notice {
                    text: format!("🔔 {body}"),
                    ok: true,
                });
                crate::tui::notify::desktop_notify(title, body);
                if let Some(url) = self.push_url.clone()
                    && let Ok(rt) = tokio::runtime::Handle::try_current()
                {
                    let (title, body) = (title.clone(), body.clone());
                    rt.spawn(async move {
                        let _ = dcode_ai_core::http::client()
                            .post(url)
                            .header("Title", title)
                            .body(body)
                            .timeout(std::time::Duration::from_secs(10))
                            .send()
                            .await;
                    });
                }
                transcript_dirty = true;
            }
            AgentEvent::SessionRequest { request } => {
                self.session_requests.push(request.clone());
            }
            AgentEvent::Error { message } => {
                // What was streamed so far stays above the notice, the way
                // it appeared (Claude Code: partial reply, then "Interrupted").
                self.flush_stream_before_tool();
                // The turn is over on any error — clear the busy flag so the
                // status returns to idle instead of staying stuck on "working".
                self.set_busy(false);
                if message.to_ascii_lowercase().contains("run cancelled") {
                    self.push_block(DisplayBlock::System(
                        "Interrupted · tell dcode-ai what to do instead".into(),
                    ));
                    self.set_process("interrupted", "");
                    self.set_busy_state(BusyState::Idle);
                } else {
                    let classified = classify_error(message);
                    self.push_block(DisplayBlock::ErrorLine(classified));
                    self.set_process("error", truncate(message, 96));
                    self.set_busy_state(BusyState::Error);
                }
                transcript_dirty = true;
            }
            AgentEvent::Checkpoint { .. } => {}
            AgentEvent::ChildSessionSpawned {
                child_session_id,
                task,
                workspace,
                branch,
                ..
            } => {
                let task_s = truncate(task, 200);
                let now = Some(std::time::Instant::now());
                if let Some(row) = self
                    .subagents
                    .iter_mut()
                    .find(|r| r.id == *child_session_id)
                {
                    row.task = task_s.clone();
                    row.running = true;
                    row.started = row.started.or(now);
                    row.finished = None;
                    row.dismissed = false;
                    row.workspace = Some(workspace.clone());
                    row.branch = branch.clone();
                } else {
                    self.subagents.push(SubagentRow {
                        id: child_session_id.clone(),
                        task: task_s.clone(),
                        running: true,
                        started: now,
                        workspace: Some(workspace.clone()),
                        branch: branch.clone(),
                        ..Default::default()
                    });
                }
                // Agents started together share one `⏺ N agents launched`
                // block; their live activity is in the agents panel.
                let entry = (child_session_id.clone(), truncate(task, 80));
                match self.open_agents_group() {
                    Some(idx) => {
                        if let DisplayBlock::AgentsLaunched { agents } = &mut self.blocks[idx]
                            && !agents.iter().any(|(id, _)| *id == entry.0)
                        {
                            agents.push(entry);
                        }
                    }
                    None => self.push_block(DisplayBlock::AgentsLaunched {
                        agents: vec![entry],
                    }),
                }
                transcript_dirty = true;
            }
            AgentEvent::ChildSessionActivity {
                child_session_id,
                phase,
                detail,
            } => {
                let d = truncate(detail, 120);
                let skill = (phase == "skill" || phase == "invoke_skill").then(|| detail.clone());
                if let Some(row) = self
                    .subagents
                    .iter_mut()
                    .find(|r| r.id == *child_session_id)
                {
                    row.phase = phase.clone();
                    row.detail = d.clone();
                    row.running = true;
                    row.log.push(format!("{phase} · {d}"));
                    let excess = row.log.len().saturating_sub(SUBAGENT_LOG_LINES);
                    row.log.drain(..excess);
                    if skill.is_some() {
                        row.skill = skill;
                    }
                } else {
                    self.subagents.push(SubagentRow {
                        id: child_session_id.clone(),
                        task: "(sub-agent)".into(),
                        phase: phase.clone(),
                        detail: d.clone(),
                        running: true,
                        skill,
                        log: vec![format!("{phase} · {d}")],
                        started: Some(std::time::Instant::now()),
                        ..Default::default()
                    });
                }
                // No transcript line: the agents panel under the composer
                // shows each agent's latest step (the dashboard keeps the log).
            }
            AgentEvent::ChildSessionUsage {
                child_session_id,
                input_tokens,
                output_tokens,
            } => {
                if let Some(row) = self
                    .subagents
                    .iter_mut()
                    .find(|r| r.id == *child_session_id)
                {
                    row.tokens = input_tokens + output_tokens;
                }
            }
            AgentEvent::ChildSessionCompleted {
                child_session_id,
                status,
                ..
            } => {
                let short = short_session_prefix(child_session_id);
                if let Some(row) = self
                    .subagents
                    .iter_mut()
                    .find(|r| r.id == *child_session_id)
                {
                    row.running = false;
                    row.phase = "done".into();
                    row.detail = status.clone();
                    if row.finished.is_none() {
                        row.finished = Some(std::time::Instant::now());
                    }
                }
                self.push_block(DisplayBlock::System(format!(
                    "Sub-agent {short}… done: {status}"
                )));
                self.finished_jobs
                    .push(format!("Sub-agent {short}… done: {status}"));
                transcript_dirty = true;
            }
            AgentEvent::BusyStateChanged { state } => {
                self.set_busy_state(*state);
                if matches!(state, BusyState::Idle) && self.process_title == "writing response" {
                    self.set_process("idle", "");
                }
                // The turn is over: a tool still shown as running was cut
                // off (Esc, an error, an interrupted talk). Left "running",
                // it kept every later message out of the scrollback, stuck
                // in the small live pane with its top hidden.
                if matches!(state, BusyState::Idle) && self.finish_orphan_tools() {
                    transcript_dirty = true;
                }
            }
            AgentEvent::McpStartupUpdate { server, status } => {
                self.mcp_server_statuses
                    .insert(server.clone(), status.clone());
                let detail = match status {
                    dcode_ai_common::event::McpStartupStatus::Starting => "starting...".to_string(),
                    dcode_ai_common::event::McpStartupStatus::Initializing => {
                        "initializing...".to_string()
                    }
                    dcode_ai_common::event::McpStartupStatus::Ready => "ready".to_string(),
                    dcode_ai_common::event::McpStartupStatus::Failed { message } => {
                        // One line here; `/mcp` shows what the server said.
                        let why = message
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim_start_matches(&format!("MCP server `{server}` "));
                        format!(
                            "didn't start: {} · /mcp shows why and tries again",
                            truncate(why, 90)
                        )
                    }
                };
                // Quiet mode hides routine startup chatter but always surfaces
                // failures so a broken server is never silently swallowed.
                let is_failure = matches!(
                    status,
                    dcode_ai_common::event::McpStartupStatus::Failed { .. }
                );
                if !self.quiet_startup || is_failure {
                    self.push_block(DisplayBlock::System(format!(
                        "MCP server `{server}` {detail}"
                    )));
                    transcript_dirty = true;
                }
            }
            _ => {}
        }
        if transcript_dirty {
            self.touch_transcript();
            if !self.transcript_follow_tail {
                self.notification_count = self.notification_count.saturating_add(1);
            }
        }
    }
}

fn short_session_prefix(id: &str) -> &str {
    if id.len() > 8 { &id[..8] } else { id }
}

fn truncate(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        t.to_string()
    } else {
        format!(
            "{}…",
            t.chars().take(max.saturating_sub(1)).collect::<String>()
        )
    }
}

/// Fire an OS desktop notification with `title` and `body`.
/// Only active when the `desktop-notify` Cargo feature is enabled; otherwise a
/// no-op so the binary works everywhere without native notification libraries.
fn fire_desktop_notification(title: &str, body: &str) {
    #[cfg(feature = "desktop-notify")]
    {
        let _ = notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .timeout(notify_rust::Timeout::Milliseconds(4000))
            .show();
    }
    // Feature not enabled — silently skip.
    let _ = (title, body);
}

fn classify_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("401") || lower.contains("unauthorized") || lower.contains("invalid api key")
    {
        format!("{raw}\n  → Check your API key with /login or /provider")
    } else if lower.contains("429") || lower.contains("rate limit") || lower.contains("too many") {
        format!("{raw}\n  → Rate limited — wait a moment and /retry")
    } else if lower.contains("timeout") || lower.contains("timed out") {
        format!("{raw}\n  → Connection timed out — check your network and /retry")
    } else if lower.contains("dns") || lower.contains("resolve") || lower.contains("connect") {
        format!("{raw}\n  → Network error — check internet connection")
    } else if lower.contains("500") || lower.contains("502") || lower.contains("503") {
        format!("{raw}\n  → Server error — the provider may be down, try again shortly")
    } else if lower.contains("context") && lower.contains("length") {
        format!("{raw}\n  → Context too long — use /compact to reduce")
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests;
