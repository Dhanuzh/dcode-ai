//! Transcript + status driven by `AgentEvent`.

use dcode_ai_common::config::ProviderKind;
use dcode_ai_common::event::{BusyState, InteractiveQuestionPayload, QuestionSelection};
use dcode_ai_common::message::ImageAttachment;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

/// An image waiting to be sent. `token` is its `[Image #N]` placeholder in
/// the composer: deleting the token drops the image. `None` = always sent
/// (staged from a path typed in the submitted message).
/// A popup that owns the keyboard. Variants are in priority order: when
/// several are open, the first one listed here takes the keys and is the
/// one drawn. [`TuiSessionState::active_modal`] is the only place that
/// order is written; the key handler and the renderers both follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    /// Sudo password for a running command.
    Sudo,
    /// Full-screen panels you opened (`/setup`, `/mcp`, `/plugins`).
    Setup,
    McpPanel,
    PluginBrowser,
    /// The agent is waiting on a permission: it wins over the pickers
    /// below, so what is on screen is what takes the keys.
    Approval,
    AnthropicOauth,
    CommandPalette,
    VideoTimeline,
    Info,
    ModelPicker,
    Connect,
    ProjectPicker,
    BranchPicker,
    Btw,
    Choice,
    Question,
    PermissionPicker,
    ThemePicker,
    AgentPicker,
    Backtrack,
    PlanExit,
    Rewind,
    SessionPicker,
    Pins,
    SubAgents,
    Find,
    HistorySearch,
}

impl Modal {
    /// Every variant, in priority order (for tests).
    pub const ALL: [Modal; 27] = [
        Modal::Sudo,
        Modal::Setup,
        Modal::McpPanel,
        Modal::PluginBrowser,
        Modal::Approval,
        Modal::AnthropicOauth,
        Modal::CommandPalette,
        Modal::VideoTimeline,
        Modal::Info,
        Modal::ModelPicker,
        Modal::Connect,
        Modal::ProjectPicker,
        Modal::BranchPicker,
        Modal::Btw,
        Modal::Choice,
        Modal::Question,
        Modal::PermissionPicker,
        Modal::ThemePicker,
        Modal::AgentPicker,
        Modal::Backtrack,
        Modal::PlanExit,
        Modal::Rewind,
        Modal::SessionPicker,
        Modal::Pins,
        Modal::SubAgents,
        Modal::Find,
        Modal::HistorySearch,
    ];
}

/// One `Ctrl+F` hit: the block it is in, which hit it is within that block,
/// who said it, and the matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub block: usize,
    pub nth: usize,
    pub who: &'static str,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct StagedImage {
    pub token: Option<String>,
    pub attachment: ImageAttachment,
}

#[derive(Debug, Clone)]
pub enum DisplayBlock {
    User(String),
    Assistant(String),
    ToolRunning {
        name: String,
        call_id: String,
        input: String,
        /// Streamed output so far (bounded tail).
        output: String,
    },
    ApprovalPending(ApprovalRequest),
    ApprovalResolved {
        tool: String,
        approved: bool,
    },
    ToolDone {
        name: String,
        call_id: String,
        /// Display-formatted tool input (same as `ToolRunning::input`).
        input: String,
        ok: bool,
        detail: String,
    },
    /// Model thinking/reasoning content (shown collapsed before assistant reply).
    Thinking(String),
    /// Interactive `ask_question` prompt (options + suggested answer).
    Question(InteractiveQuestionPayload),
    System(String),
    ErrorLine(String),
    /// `● text`: an event outside the conversation, e.g. a background
    /// command finishing. `ok = false` draws the bullet in the error colour.
    Notice {
        text: String,
        ok: bool,
    },
    /// A small picture drawn with half-block characters (every terminal):
    /// each cell is (top colour, bottom colour).
    Picture {
        title: String,
        rows: Vec<Vec<([u8; 3], [u8; 3])>>,
    },
    /// `✓ Done in 1m 9s · 2 files changed +8 −1` after a turn, with a second
    /// line of what to do next.
    TurnSummary {
        text: String,
        end: crate::tui::turn_recap::TurnEnd,
    },
    /// `⏺ 3 agents launched (↓ to manage)` and a tree of their tasks:
    /// sub-agents started together share one block. `(id, task)`.
    AgentsLaunched {
        agents: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    pub call_id: String,
    pub tool: String,
    pub description: String,
    pub input: String,
}

impl ApprovalRequest {
    /// Suggested "always allow" glob for this tool call, derived from the tool
    /// name and parsed input (best-effort: invalid JSON → empty input).
    pub fn allow_pattern(&self) -> String {
        let input_json: serde_json::Value = serde_json::from_str(&self.input).unwrap_or_default();
        dcode_ai_core::approval::suggest_allow_pattern(&self.tool, &input_json)
    }
}

/// One row in the sidebar for a child / sub-agent session.
#[derive(Debug, Clone, Default)]
pub struct SubagentRow {
    pub id: String,
    pub task: String,
    pub phase: String,
    pub detail: String,
    pub running: bool,
    pub skill: Option<String>,
    /// Recent activity lines (`phase · detail`), newest last, bounded.
    pub log: Vec<String>,
    /// When it started / finished, for the agents panel's `20s`.
    pub started: Option<Instant>,
    pub finished: Option<Instant>,
    /// Tokens used so far (input + output).
    pub tokens: u64,
    /// Finished and out of the agents panel (still in Ctrl+G / dashboard).
    pub dismissed: bool,
    /// Where it works (its worktree, or the shared workspace) and its branch.
    pub workspace: Option<std::path::PathBuf>,
    pub branch: Option<String>,
}

impl SubagentRow {
    /// Seconds it has run (until now, or until it finished).
    pub fn elapsed_secs(&self) -> Option<u64> {
        let start = self.started?;
        let end = self.finished.unwrap_or_else(Instant::now);
        Some(end.saturating_duration_since(start).as_secs())
    }

    /// Finished with an error (or was stopped).
    pub fn failed(&self) -> bool {
        if self.running {
            return false;
        }
        let d = self.detail.to_ascii_lowercase();
        self.phase == "done" && (d.contains("fail") || d.contains("error") || d.contains("stopped"))
    }

    /// Shown in the agents panel under the composer.
    pub fn in_panel(&self) -> bool {
        self.running || !self.dismissed
    }
}

/// A background-agent registry left behind by a session switch.
#[derive(Clone)]
pub struct ParkedAgents {
    /// The session that started these agents.
    pub owner: String,
    pub registry: dcode_ai_core::tools::spawn_subagent::BackgroundAgents,
    /// Agent ids already reported (row marked done / notification queued).
    pub settled: std::collections::HashSet<String>,
    /// Agent ids whose notification was handed to the owner.
    pub notified: std::collections::HashSet<String>,
}

impl std::fmt::Debug for ParkedAgents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParkedAgents")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

/// Activity lines kept per sub-agent.
pub const SUBAGENT_LOG_LINES: usize = 40;

#[derive(Debug, Clone)]
pub struct PinnedNote {
    #[allow(dead_code)]
    pub title: String,
    pub body: String,
}

/// A brief floating notification that auto-dismisses after a timeout.
#[derive(Debug, Clone)]
pub struct Toast {
    #[allow(dead_code)]
    pub message: String,
    #[allow(dead_code)]
    pub kind: ToastKind,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

impl Toast {
    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }
}

pub struct SessionPickerEntry {
    pub id: String,
    /// Session name or first prompt.
    pub label: String,
    /// `3h ago · model · branch · tokens`.
    pub meta: String,
    pub search_text: String,
    /// What was said in the session (loaded after the picker opens), so
    /// search finds "the session where we fixed OAuth".
    #[doc(hidden)]
    pub content: String,
    /// Last few messages as a preview (populated from event log).
    #[allow(dead_code)]
    pub preview: String,
}

impl SessionPickerEntry {
    /// Does `query` (words, any order) match this session? `Some(None)` on
    /// the title or id, `Some(Some(snippet))` inside the conversation.
    pub fn search(&self, query: &str) -> Option<Option<String>> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Some(None);
        }
        let title = self.search_text.to_lowercase();
        if words.iter().all(|w| title.contains(w.as_str())) {
            return Some(None);
        }
        let body = self.content.to_lowercase();
        if !words.iter().all(|w| body.contains(w.as_str())) {
            return None;
        }
        // A snippet around the first word, on char boundaries.
        let at = body.find(words[0].as_str()).unwrap_or(0);
        let chars: Vec<char> = self.content.chars().collect();
        let char_at = body[..at].chars().count().min(chars.len());
        let from = char_at.saturating_sub(30);
        let to = (char_at + 70).min(chars.len());
        let snippet: String = chars[from..to]
            .iter()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Some(Some(format!(
            "{}{snippet}…",
            if from > 0 { "…" } else { "" }
        )))
    }
}

/// Hybrid UI: inline (terminal scrollback, default) or a full-screen
/// dashboard on the alternate screen (`Ctrl+\\` / `/dashboard`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Inline,
    Dashboard,
}

/// Tab shown in the dashboard's right rail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RailTab {
    #[default]
    Context,
    Changes,
    /// Live activity of sub-agents.
    Agents,
    /// Files the agent touched this session.
    Files,
    /// The Agent Office: every agent at its desk.
    Office,
    /// The people's chat and the shared to-do list.
    Team,
    /// What the agent made along the way (`.dcode-ai/scratch/`).
    Scratch,
    /// The swarm board: claims, findings and questions between agents.
    Swarm,
}

/// Something clickable in the dashboard, recorded while drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashTarget {
    Tab(RailTab),
    /// Row in the session rail for `subagents[i]`.
    Subagent(usize),
    /// Row in the changes tab for review item `i`.
    ReviewItem(usize),
    /// Row `i` of the files tab's project explorer.
    ExplorerRow(usize),
    /// Split-workspace pane `i` (focus it).
    Pane(usize),
}

/// Click geometry of the last dashboard frame.
#[derive(Debug, Clone, Default)]
pub struct DashHits {
    /// Transcript area and the transcript line drawn on its first row.
    pub transcript: Option<(ratatui::layout::Rect, usize)>,
    pub targets: Vec<(ratatui::layout::Rect, DashTarget)>,
    /// Rails as last drawn (for dragging their edges).
    pub left_rail: Option<ratatui::layout::Rect>,
    pub right_rail: Option<ratatui::layout::Rect>,
    /// Rail widths the user dragged to; 0 keeps the default.
    pub left_w: u16,
    pub right_w: u16,
    /// The rail edge being dragged: `Some(true)` left, `Some(false)` right.
    pub resizing: Option<bool>,
    /// Side panels switched off (`/dashboard left|right off`).
    pub hide_left: bool,
    pub hide_right: bool,
    /// The focused panel fills the screen (Alt+Z; Esc returns).
    pub zoom: bool,
}

pub struct TuiSessionState {
    /// Inline scrollback view or full-screen dashboard.
    pub view_mode: ViewMode,
    /// Dashboard right rail: context or working-tree changes.
    pub rail_tab: RailTab,
    /// Keys go to the changes tab instead of the composer.
    pub rail_focus: bool,
    /// A file opened from a path in the transcript, shown in the rail
    /// instead of its tab (Esc closes it).
    pub file_view: Option<Box<crate::tui::file_view::FileView>>,
    /// The user is around: the terminal has focus, or a key was pressed in
    /// the last 10 minutes (keep the prompt cache warm only then).
    pub user_present: bool,
    /// When a key was last pressed.
    pub last_key_at: Option<std::time::Instant>,
    pub(crate) diff_review: crate::tui::diff_review::DiffReview,
    pub dash_hits: DashHits,
    /// `/rewind` scope step (after a message was picked).
    pub rewind_pending: Option<RewindPending>,
    /// Plan → build prompt (selected option) after a plan-mode turn.
    pub plan_exit_index: Option<usize>,
    /// Theme active when the picker opened (Esc restores it).
    pub theme_picker_original: Option<String>,
    /// Plugins changed: rebuild the slash-command list.
    pub reload_slash_entries: bool,
    /// Values offered after `/command ` that come from the session (model
    /// names, MCP servers): (command, value, what it is). Set with
    /// `reload_slash_entries`.
    pub slash_values: Vec<(String, String, String)>,
    /// Prompts the MCP servers offer, run as `/server:name`.
    pub mcp_prompts: Vec<dcode_ai_core::tools::mcp::McpPrompt>,
    /// `/plugins` browser, when open.
    pub plugin_browser: Option<Box<crate::tui::plugin_browser::PluginBrowser>>,
    /// `/mcp` panel, when open.
    pub mcp_panel: Option<Box<crate::tui::mcp_panel::McpPanel>>,
    /// Decisions waiting for the agent to be idle (sub-agent merges,
    /// `/memory tidy`); the front one is shown in place of the composer.
    pub choice_prompts: std::collections::VecDeque<crate::tui::choice::ChoicePrompt>,
    /// The `/btw` answer panel, when open.
    pub btw: Option<crate::tui::btw::BtwView>,
    /// Side questions go to this worker (set when the TUI starts).
    pub btw_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    /// Conversation snapshot side questions are answered from.
    pub btw_ctx: crate::tui::btw::BtwHandle,
    /// A clipboard image paste to run off the UI thread; `true` falls back to
    /// clipboard text (image paths) when there is no image.
    pub paste_request: Option<bool>,
    /// A clipboard paste is in progress (footer shows "pasting image…").
    pub pasting: bool,
    /// Footer marker while a `/goal` is active.
    pub goal_label: Option<String>,
    /// Footer text while a `/loop` runs ("↻ loop · next 4m").
    pub loop_label: Option<String>,
    /// `/focus`: hide tool calls, thinking and status lines.
    pub focus_view: bool,
    /// What the agent asked the session to do between turns
    /// (`schedule_wakeup`, `schedule_task`, `enter_worktree`, …).
    pub session_requests: Vec<dcode_ai_common::event::SessionRequest>,
    /// `/color`: the composer border colour for this session.
    pub prompt_color: Option<ratatui::style::Color>,
    /// A guess at the next message, shown dimmed in an empty composer
    /// (Tab takes it).
    pub prompt_suggestion: Option<String>,
    /// Masked sudo password popup (an update install, or a command's sudo).
    pub sudo_prompt: Option<Box<crate::tui::sudo_prompt::SudoPrompt>>,
    /// Where the popup's answer goes when a command's sudo asked (askpass).
    pub askpass_reply:
        Option<tokio::sync::oneshot::Sender<Option<crate::tui::sudo_prompt::Secret>>>,
    /// `/setup` starter-pack picker.
    pub setup_picker: Option<Box<crate::tui::setup_picker::SetupPicker>>,
    /// `[ui] statusline_command` and its latest output line.
    pub statusline_command: Option<String>,
    pub statusline_text: Option<String>,
    /// Replaying a saved event log (resume) rather than live events.
    pub replaying: bool,
    /// First Esc of an Esc-Esc (rewind) gesture.
    pub last_esc_at: Option<Instant>,
    pub blocks: Vec<DisplayBlock>,
    /// In-progress assistant text (shown below committed blocks until finalized).
    pub streaming_assistant: Option<String>,
    /// How many of the streamed reply's finished lines are shown (adaptive
    /// pacing); `None` until the UI loop paces it (then everything shows).
    pub stream_pacer: Option<crate::tui::stream_pacing::StreamPacer>,
    /// In-progress thinking/reasoning tokens from the model.
    pub streaming_thinking: Option<String>,
    /// Composer input engine (Koda-style textarea state object).
    pub composer: crate::tui::composer::TextArea,
    /// Compatibility mirror for existing render/search code paths.
    pub input_buffer: String,
    /// Compatibility mirror for existing render/search code paths.
    pub cursor_char_idx: usize,
    /// Scroll offset in *lines* (flattened transcript).
    pub scroll_lines: usize,
    /// When true, transcript stays pinned to the bottom as new output arrives.
    pub transcript_follow_tail: bool,
    pub session_id: String,
    /// Workspace root for resolving attachment paths and clipboard import.
    pub workspace_root: PathBuf,
    /// Workspace root (from `SessionStarted`), for sidebar context.
    pub workspace_display: String,
    /// The agent's background shells: job id → (command, status).
    pub background_shells:
        std::collections::BTreeMap<u32, (String, dcode_ai_common::event::BackgroundJobStatus)>,
    /// Finished background jobs the agent has not been told about yet;
    /// delivered as an automatic turn when the agent is idle.
    pub pending_job_notifications: Vec<String>,
    /// Images to send on the next user message (TUI only).
    pub staged_image_attachments: Vec<StagedImage>,
    /// The images sent with the latest message, for a take-back.
    pub last_sent_images: Vec<StagedImage>,
    /// Extra context blocks (from `/web` or `/run`) to prepend to the next
    /// outgoing user message and then clear.
    pub pending_context: Vec<String>,
    /// Live view of spawned sub-agents (updated from child activity events).
    pub subagents: Vec<SubagentRow>,
    pub model: String,
    pub agent_profile: String,
    pub permission_mode: String,
    /// Compact current process title for the live status row.
    pub process_title: String,
    /// Optional process detail for the live status row.
    pub process_detail: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    /// Estimated current context-window occupancy (from the latest CostUpdated),
    /// used to render the status-bar ctx gauge.
    pub context_tokens: u64,
    /// Output tokens streamed so far **in the current turn** (reset each time a
    /// new busy turn begins). Shown live in the status bar while the agent is
    /// streaming, so the user can see tokens accumulating in real-time.
    pub turn_output_tokens: u64,
    pub started: Instant,
    /// Start time per in-flight tool call_id, for duration badges on completion.
    pub tool_started: HashMap<String, Instant>,
    /// Files the agent touched (dashboard `files` tab, `/files`).
    pub file_map: crate::tui::activity::FileMap,
    /// The session as steps (`/timeline`).
    pub timeline: crate::tui::activity::Timeline,
    /// `/timeline` is open.
    pub timeline_open: bool,
    /// It shows only what ran without asking (`/auto`).
    pub timeline_auto: bool,
    /// The `/bestof` attempts the question on screen is about.
    pub attempts: Vec<crate::tui::attempts::Attempt>,
    /// The session's `run_workflow` runs, and whether `/workflows` is open.
    pub workflow_runs: Option<dcode_ai_core::tools::workflow_runs::WorkflowRuns>,
    pub workflows_open: bool,
    /// Messages other sessions sent while nothing ran, framed for the model.
    pub peer_messages: Vec<String>,
    /// `/sidekick`: helpers that look at each turn's changes, and what they
    /// found since the last prompt.
    pub sidekicks: Vec<crate::sidekick::Sidekick>,
    pub sidekick_notes: Vec<String>,
    /// `/diagram` / Ctrl+]: the Mermaid diagram viewer.
    pub diagram_open: bool,
    /// The Agent Office (`/office`, dashboard `Alt+5`).
    pub office: crate::tui::office::Office,
    /// Esc stopped the running shell command at this moment (a second Esc
    /// soon after stops the whole turn).
    pub shell_stopped_at: Option<std::time::Instant>,
    /// Chat between people and the shared to-do list.
    pub team: crate::tui::team::Team,
    /// People can be here: `/invite` is open, you joined someone, or you
    /// opened the chat. Until then the team tab stays out of the way.
    pub team_live: bool,
    /// The files tab's project explorer.
    pub explorer: crate::tui::explorer::Explorer,
    /// Typing in the team tab's chat box (keys go there, not the composer).
    /// When the event being applied happened (set while replaying a log, so
    /// the timeline and file map keep real times); None = now.
    pub event_time: Option<jiff::Timestamp>,
    pub team_typing: bool,
    pub team_input: String,
    /// Sends a chat line right away (the host's command loop waits while
    /// the agent works; chat shouldn't).
    pub chat_sink: Option<std::sync::Arc<dyn Fn(String) + Send + Sync>>,
    /// Sends a picture to team chat (host or guest).
    pub chat_image_sink:
        Option<std::sync::Arc<dyn Fn(dcode_ai_common::event::ChatImage) + Send + Sync>>,
    /// Ctrl+V in the team chat box: read the clipboard off the UI thread.
    pub chat_paste_request: bool,
    pub office_open: bool,
    /// `/board`: the task board full screen.
    pub board_open: bool,
    /// Keeps the board's Jira space in step (when the board is linked).
    pub board_syncer: Option<std::sync::Arc<crate::jira_sync::Syncer>>,
    /// The dashboard's scratch tab.
    pub scratch: crate::tui::scratch::Scratch,
    pub office_selected: usize,
    pub busy: bool,
    /// Current busy state (for animated indicator).
    pub current_busy_state: BusyState,
    /// When the current busy state started (for animation frame selection).
    pub busy_state_since: Instant,
    pub should_exit: bool,
    /// "Press Ctrl-C again to exit" in the footer, until the instant.
    pub exit_hint: Option<(Instant, &'static str)>,
    /// Selected row in slash-command popup (↑↓ or click).
    pub slash_menu_index: usize,
    /// Centered command palette opened via Ctrl+P.
    pub command_palette_open: bool,
    /// What the palette searches besides its entries (set when it opens).
    pub(crate) palette_sources: crate::tui::palette::PaletteSources,
    /// A command picked in the palette to run right away.
    pub palette_run: Option<String>,
    /// Filter text for the command palette.
    pub command_palette_query: String,
    /// Approval request currently waiting for a local TUI answer.
    pub active_approval: Option<ApprovalRequest>,
    /// What was in the composer when a permission prompt or question took
    /// it over; put back once it's answered (`sync_prompt_draft`).
    pub draft_before_prompt: Option<String>,
    /// Tells an answer to a permission prompt from a message being typed.
    pub approval_guard: crate::tui::app::approval_guard::ApprovalGuard,
    /// A permission prompt answered with the Dive panel's buttons (its call
    /// id and the answer), until the event loop passes it on.
    pub panel_answer: Option<(String, crate::dive_panel::Choice)>,
    /// Allow-pattern of the most recent approval request (persists after the
    /// request resolves) so `/approve` can re-allow it for the session.
    pub last_approval_pattern: Option<String>,
    /// Selected action in approval popup: 0=approve, 1=always approve, 2=deny.
    pub approval_option_index: usize,
    /// Per-hunk accept/reject selection for the active approval (git add -p style).
    /// `true` = hunk accepted, `false` = rejected. Empty when not in hunk mode.
    pub approval_hunk_selection: Vec<bool>,
    /// Currently focused hunk index (for ↑/↓ navigation in hunk mode).
    pub approval_hunk_cursor: usize,
    /// When true, the approval popup is in hunk-selection mode instead of
    /// the simple approve/deny radio.
    pub approval_hunk_mode: bool,
    /// When set, the composer answers this question (see status hint).
    pub active_question: Option<InteractiveQuestionPayload>,
    /// Resolved answers keyed by `question_id`, used to render selected choice
    /// highlight in transcript question blocks.
    pub answered_questions: HashMap<String, QuestionSelection>,
    /// When true, thinking blocks render in full instead of capping at a
    /// preview; toggled by clicking a thinking header or its "+N more" line.
    pub thinking_expanded: bool,
    /// Current git branch name (updated on branch switch).
    pub current_branch: String,
    /// Branch picker popup state.
    pub branch_picker_open: bool,
    /// Filter text in the branch picker.
    pub branch_picker_query: String,
    /// Selected index in the branch picker list.
    pub branch_picker_index: usize,
    /// List of branches for the picker (refreshed on open).
    pub branch_picker_branches: Vec<String>,
    /// Bounding rect of the branch chip in the status bar (for click hit-testing).
    pub branch_chip_bounds: Option<ratatui::layout::Rect>,
    /// Right sidebar visibility toggle (true = expanded, false = collapsed).
    pub sidebar_open: bool,
    /// Bounding rect of the sidebar toggle chip in the status bar.
    pub sidebar_toggle_bounds: Option<ratatui::layout::Rect>,
    /// Selected row when `@` file completion panel is visible.
    pub at_menu_index: usize,
    /// OpenCode-style "Connect a provider" modal (`/connect`).
    pub connect_modal_open: bool,
    pub connect_search: String,
    /// Index among selectable provider rows (not section headers).
    pub connect_menu_index: usize,
    /// Scroll offset for the connect modal viewport.
    pub connect_modal_scroll: usize,
    /// Guard against immediately consuming the same Enter key that opened the modal.
    pub connect_modal_ignore_enter_once: bool,
    /// Anthropic OAuth code entry modal (URL + pasted authorization code).
    pub anthropic_oauth_modal_open: bool,
    pub anthropic_oauth_url: String,
    pub anthropic_oauth_code_verifier: String,
    pub anthropic_oauth_code_input: String,
    /// Generic info popup (read-only scrollable lines).
    /// `/video timeline edit`: moving lines and zooms with the keys.
    pub video_timeline: Option<crate::tui::video_timeline::VideoTimelineEditor>,
    pub info_modal_open: bool,
    pub info_modal_title: String,
    pub info_modal_lines: Vec<String>,
    pub info_modal_scroll: usize,
    pub info_modal_hscroll: usize,
    pub info_modal_view_rows: usize,
    pub info_modal_view_cols: usize,
    /// Model picker popup (searchable model/provider list).
    pub model_picker_open: bool,
    pub model_picker_search: String,
    pub model_picker_index: usize,
    pub model_picker_entries: Vec<ModelPickerEntry>,
    /// Scroll offset (first visible row) in the model picker viewport.
    pub model_picker_scroll: usize,
    /// Ctrl+X leader key pending (next keypress is dispatched as shortcut).
    pub leader_pending: bool,
    /// Panes beside the conversation in the dashboard (Ctrl+X | / -).
    pub split: crate::tui::split::SplitWorkspace,
    /// Permission mode picker popup.
    pub permission_picker_open: bool,
    pub permission_picker_index: usize,
    /// Agent profile picker popup.
    pub agent_picker_open: bool,
    pub agent_picker_index: usize,
    /// Question modal popup (arrow-key option picker).
    pub question_modal_open: bool,
    pub question_modal_index: usize,
    pub question_modal_scroll: usize,
    /// Ticked options of a multi-select question (by option index).
    pub question_checked: Vec<bool>,
    /// Text typed into the question's "Type something." row.
    pub question_custom: String,
    /// Command palette selection index (separate from slash_menu_index).
    pub palette_index: usize,
    /// Session picker popup (interactive list with resume).
    pub session_picker_open: bool,
    pub session_picker_search: String,
    /// Typed into the `/resume` picker when it next opens (`Ctrl+S` in find).
    pub session_picker_preset: Option<String>,
    /// A session picked by what it said: after resuming, go to that text.
    pub find_after_resume: Option<String>,
    pub session_picker_index: usize,
    pub session_picker_entries: Vec<SessionPickerEntry>,
    /// Scroll offset for the session picker viewport.
    pub session_picker_scroll: usize,
    /// When true, the onboarding gate is active — connect modal is locked open.
    pub onboarding_mode: bool,
    /// Messages sent with Enter while a turn runs: the agent reads them at
    /// its next step. Shared with the agent loop.
    pub steer_inbox: Option<dcode_ai_core::agent::SteerInbox>,
    /// Messages queued with Tab / Alt+Enter while a turn runs: sent as the
    /// next turns, in order.
    pub followup_queue: std::collections::VecDeque<String>,
    /// Number of enabled MCP servers (status bar segment).
    pub mcp_server_count: usize,
    /// Render fenced code blocks with line numbers in assistant markdown.
    pub code_line_numbers: bool,
    /// Suppress transient startup notices (MCP server status, permissions
    /// approval). Seeded from `ui.quiet_startup`; toggled by `/quiet`.
    pub quiet_startup: bool,
    /// `/vim`: vim keys in the prompt; `vim_normal` = NORMAL mode;
    /// `vim_pending` = an operator (`d`, `c`) waiting for its motion.
    pub vim_enabled: bool,
    pub vim_normal: bool,
    pub vim_pending: Option<char>,
    /// Monotonic revision for transcript render caching.
    pub transcript_rev: u64,
    /// Bumped by anything else that changes what's on screen (agent events,
    /// busy, toasts): the UI draws a frame only when this, the transcript or
    /// the size changed, something animates, or its heartbeat is due.
    pub ui_rev: u64,
    /// Maps paste placeholder tokens (e.g. `[Pasted text #1 +5 lines]`) to their real content.
    /// Cleared when the input buffer is submitted or cleared.
    pub paste_store: HashMap<String, String>,
    /// Counter for generating unique paste tokens.
    pub paste_counter: u32,
    /// Runtime mouse-capture state for fullscreen TUI mouse handling.
    /// Kept true for koda-style wheel + drag-select behavior.
    pub mouse_capture_on: bool,
    /// Desktop notifications (OSC 9 + bell) on turn-done/approval while unfocused.
    pub notifications_enabled: bool,
    /// `[ui] push_url`: told when something waits for you while you're away.
    pub push_url: Option<String>,
    /// Set while `/talk` listens; Esc sets it to stop.
    pub talk_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Long jobs that finished (a render, a background sub-agent): a
    /// desktop notification goes out for each when you're not looking.
    pub finished_jobs: Vec<String>,
    /// `/talk ptt`: Enter ends the take and sends it (set: Enter was used).
    pub talk_ptt: Option<bool>,
    /// `[ui] working_style`: `bar`, `dots` or `plain`.
    pub working_style: String,
    /// `[ui] shimmer`.
    pub shimmer: bool,
    /// `[ui] sounds`: bell on long turns and when input is needed.
    pub sounds: bool,
    /// Backtrack picker (Esc while idle): pick a past user message, edit it,
    /// and rewind the conversation to just before it.
    pub backtrack_open: bool,
    /// Selection into the newest-first backtrack list.
    pub backtrack_index: usize,
    /// Theme picker popup state.
    pub theme_picker_open: bool,
    pub theme_picker_index: usize,
    pub theme_picker_entries: Vec<String>,
    /// Pinned notes shown at transcript top.
    pub pinned_notes: Vec<PinnedNote>,
    /// Pins modal popup (`Ctrl+O`).
    pub pins_modal_open: bool,
    pub pins_modal_index: usize,
    /// Sub-agent details modal popup (`Ctrl+G`).
    pub subagent_modal_open: bool,
    pub subagent_modal_index: usize,
    /// The session's background sub-agents, so `x` in the list stops one.
    pub agents_registry: Option<dcode_ai_core::tools::spawn_subagent::BackgroundAgents>,
    /// Registries of sessions switched away from while their background
    /// agents still ran; their results are reported when that session is
    /// current again (`tick_parked_agents`).
    pub parked_agents: Vec<ParkedAgents>,
    /// Sessions switched away from via the agents panel (`r`), newest last;
    /// `/back` returns to the top one.
    pub session_back_stack: Vec<String>,
    /// The current session's parent, when it is a sub-agent's session.
    pub parent_session: Option<String>,
    /// First `r` on a risky switch: (agent id, when); a second `r` inside
    /// the window switches.
    pub switch_confirm: Option<(String, Instant)>,
    /// The sub-agent shown in the info modal (Enter in the agents panel).
    pub subagent_view: Option<crate::tui::subagent_nav::SubagentView>,
    /// The next resume is `/back`: don't remember the session left.
    pub resuming_back: bool,
    /// Transcript search popup (`Ctrl+F`).
    pub transcript_search_open: bool,
    pub transcript_search_query: String,
    /// Selected match index within the current filtered match list.
    pub transcript_search_index: usize,
    /// Composer history search overlay (`Ctrl+R` in fullscreen TUI).
    pub composer_history_search_open: bool,
    pub composer_history_search_query: String,
    pub composer_history_search_index: usize,
    /// The prompt history when `Ctrl+R` opened, for drawing the matches.
    pub composer_history_search_items: Vec<String>,
    /// Per-tool-block collapse override keyed by `call_id`.
    /// `Some(true)` = collapsed, `Some(false)` = expanded, absent = use default.
    pub tool_block_collapsed: HashMap<String, bool>,
    /// Calls auto mode's safety check let run (marked `✓ checked`).
    pub auto_checked: std::collections::HashSet<String>,
    /// Global "collapse all tool blocks" toggle (z key). When true, `ToolDone`/
    /// `ToolRunning` blocks render header only unless overridden in `tool_block_collapsed`.
    pub all_tools_collapsed: bool,
    /// `Ctrl+O` once more: every tool's output open, reads included.
    pub all_tools_open: bool,
    /// The entry each row of the `/` or `@` panel shows, as last drawn.
    pub panel_rows: Vec<usize>,
    pub panel_area: Option<ratatui::layout::Rect>,
    /// The last conversation in this folder (title, `3h ago`), on the start
    /// card.
    pub last_session: Option<(String, String)>,
    /// Status-bar items the user has hidden via `/statusline` (keys: "agent",
    /// "effort", "time", "context", "model"). Populated from config at startup.
    pub statusline_hidden: Vec<String>,
    /// Latest `update_plan` checklist (goal tracking) — the current task plan,
    /// recalled anytime via `/goals`. `None` until the agent sets a plan.
    pub current_plan: Option<String>,
    /// Resolved custom keybindings (default + effective key per action) from
    /// config, applied before key dispatch. Empty = built-in keys only.
    pub key_bindings: Vec<crate::tui::keymap::KeyBinding>,
    /// Active mouse text-selection. `Some` while user is dragging or after
    /// release until input/scroll clears it.
    pub mouse_selection: Option<crate::tui::mouse_select::Selection>,
    /// History panel viewport rect captured each frame, used to translate
    /// raw mouse coordinates → buffer-space rows for selection.
    pub history_rect: Option<(u16, u16, u16, u16)>,
    /// Wall-clock timestamps (Unix seconds) parallel to `blocks`, recorded when
    /// each block is first pushed. Used to render `HH:MM` dim labels in the
    /// transcript header rows.
    pub block_timestamps: Vec<u64>,
    /// Wall-clock timestamp of when the most recent assistant turn completed
    /// (BusyState → Idle transition). Used to compute provider latency.
    pub last_turn_latency_ms: Option<u64>,
    /// Wall-clock time (Unix ms) when the current turn started (first non-idle state).
    pub(crate) turn_started_at: Option<u64>,
    /// User-adjustable transcript column width offset (from default terminal width).
    /// Positive = narrower (zoom in / larger text density), negative = wider margin.
    /// Clamped to [-20, +40] at render time so layout never breaks.
    pub transcript_zoom_offset: i32,
    /// True after the context manager has compacted at least once this session.
    pub context_compacted: bool,
    /// True while context compaction is actively running.
    pub compaction_in_progress: bool,
    /// Notification counter for events that arrived while the user was typing
    /// or scrolled away. Cleared when transcript scrolls to bottom.
    pub notification_count: u16,
    /// When true, the next `MessageReceived { role: "user" }` event will NOT
    /// create a User display block. Used by `!` auto-response to hide the
    /// synthetic prompt from the transcript.
    pub suppress_next_user_block: bool,
    /// Toast notification: a brief floating message that auto-dismisses.
    /// Rendered as an overlay in the bottom-right of the transcript area.
    pub toast: Option<Toast>,
    /// Block indices of collapsed assistant responses (click header to fold).
    pub collapsed_assistant_blocks: std::collections::HashSet<usize>,
    /// Whether extended thinking is currently enabled (for effort badge).
    pub thinking_enabled: bool,
    /// Current thinking budget (for effort level detection).
    pub thinking_budget: u32,
    /// Connected project directories for multi-project switching.
    pub connected_projects: Vec<ConnectedProject>,
    /// Project picker popup state.
    pub project_picker_open: bool,
    pub project_picker_index: usize,
    /// Number of blocks already flushed to terminal scrollback via insert_before.
    pub flushed_block_count: usize,
    /// When set, the draw loop purges the terminal scrollback + screen and
    /// re-flushes the banner (used by `/clear` and Ctrl+L in inline mode).
    pub request_clear: bool,
    /// When set, the main loop enters the full-screen transcript overlay
    /// (expand/collapse, scroll, reflow, raw copy mode).
    pub transcript_overlay_open: bool,
    /// Scroll offset (from top, in lines) for the transcript overlay.
    pub transcript_overlay_scroll: usize,
    /// Open the transcript at this block (a `?` search pick).
    pub transcript_jump: Option<usize>,
    /// Which find match inside the `transcript_jump` block to land on.
    pub transcript_jump_nth: usize,
    /// The find query the transcript overlay highlights (lowercase); set by
    /// a `Ctrl+F` jump, cleared when the overlay closes.
    pub transcript_find: Option<String>,
    /// Where the `Ctrl+F` results were last drawn (dashboard): the rows and
    /// the index of the match on the first one, for clicks.
    pub find_hits: Option<(ratatui::layout::Rect, usize)>,
    /// The transcript row of the picked `Ctrl+F` match (dashboard).
    pub find_current_row: Option<usize>,
    /// Full-screen diff view (changes tab Enter / `/diff`).
    pub diff_overlay_open: bool,
    pub diff_overlay_scroll: usize,
    /// When true, the overlay renders plain unstyled text for copy-friendly
    /// terminal selection.
    pub transcript_overlay_raw: bool,
    /// Live startup status per MCP server.
    pub mcp_server_statuses: HashMap<String, dcode_ai_common::event::McpStartupStatus>,
}

#[derive(Debug, Clone)]
pub struct ConnectedProject {
    pub name: String,
    pub path: std::path::PathBuf,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectPickerKey {
    Cancel,
    Up,
    Down,
    Accept,
    #[allow(dead_code)]
    Add,
    Remove,
}

#[derive(Debug, Clone)]
pub enum ModelPickerAction {
    SwitchProvider(ProviderKind),
    ApplyModel(String),
}

#[derive(Debug, Clone)]
pub struct ModelPickerEntry {
    pub label: String,
    pub detail: String,
    pub action: ModelPickerAction,
    pub is_header: bool,
}

/// A key event for the composer history-search overlay, decoupled from
/// crossterm so the state transitions can be unit-tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySearchKey {
    Cancel,
    Backspace,
    Up,
    Down,
    Accept,
    Char(char),
}

/// A key event for the branch-picker overlay (crossterm-decoupled, testable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchPickerKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    Char(char),
}

/// Row layout of a question prompt: the options, then "Type something."
/// (when written answers are allowed), then "Submit" (multi-select).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuestionRows {
    pub custom: Option<usize>,
    pub submit: Option<usize>,
    pub total: usize,
}

impl QuestionRows {
    pub fn of(q: &InteractiveQuestionPayload) -> Self {
        let mut next = q.options.len();
        let custom = q.allow_custom.then(|| {
            next += 1;
            next - 1
        });
        let submit = q.multi_select.then(|| {
            next += 1;
            next - 1
        });
        Self {
            custom,
            submit,
            total: next.max(1),
        }
    }
}

/// A key event for the interactive-question modal (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionModalKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    /// A typed character: text for the "Type something." row, a digit picks
    /// an option, Space ticks one in a multi-select question.
    Char(char),
}

/// A key event for the command palette overlay (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandPaletteKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    Char(char),
}

/// A key event for the read-only info modal (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoModalKey {
    Close,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    Home,
    End,
}

/// A key event for the model picker overlay (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPickerKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    Char(char),
}

/// A key event for the backtrack picker overlay (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BacktrackKey {
    Cancel,
    Up,
    Down,
    Accept,
}

/// Result of accepting a backtrack selection: rewind the conversation to just
/// before this user message and put its text back in the composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacktrackRewind {
    /// 0-based index of the chosen user message counting from the END of the
    /// conversation (0 = most recent). From-end indexing survives history
    /// compaction better than from-start.
    pub user_index_from_end: usize,
    /// Full text of the chosen user message (for verification runtime-side).
    pub text: String,
    pub scope: RewindScope,
}

/// What `/rewind` restores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewindScope {
    Both,
    Conversation,
    Code,
}

impl RewindScope {
    pub const ALL: [RewindScope; 3] = [Self::Both, Self::Conversation, Self::Code];

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Restore code and conversation",
            Self::Conversation => "Restore conversation",
            Self::Code => "Restore code",
        }
    }

    pub fn code(self) -> bool {
        matches!(self, Self::Both | Self::Code)
    }

    pub fn conversation(self) -> bool {
        matches!(self, Self::Both | Self::Conversation)
    }
}

/// Second step of `/rewind`: the picked message, waiting for a scope.
#[derive(Debug, Clone)]
pub struct RewindPending {
    pub user_index_from_end: usize,
    pub block_idx: usize,
    pub text: String,
    /// Selected row in [`RewindScope::ALL`].
    pub index: usize,
    /// The files a code rewind would change (`None` while it's worked out).
    pub preview: Option<Vec<String>>,
}

/// A key event for the session picker overlay (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPickerKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    Char(char),
}

/// A key event for the pinned-notes modal (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinsModalKey {
    Close,
    Up,
    Down,
    Delete,
    Accept,
    Copy,
}

/// A key event for the connect-provider modal (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectModalKey {
    Cancel,
    Up,
    Down,
    Accept,
    Backspace,
    Char(char),
}

/// Result of applying a key to the question modal. Channel routing of an
/// accepted answer stays in the event loop; this only decides *what* happened.
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionModalOutcome {
    /// Modal stays open (navigation, or a no-op Esc).
    Stay,
    /// Modal closed but the question stays active for inline text answering.
    CloseKeepActive,
    /// An option was chosen; the loop routes it to the right channel.
    Answer {
        question_id: String,
        selection: QuestionSelection,
    },
}
