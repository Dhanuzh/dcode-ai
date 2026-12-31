// `#[async_trait]` puts `#[must_use]` on futures that are already must-use;
// clippy 1.99+ reports that as `double_must_use`.
#![allow(clippy::double_must_use)]
mod acp_server;
mod askpass;
mod ci_cmd;
mod cli_index;
mod headless;
mod mcp_cli;
mod mcp_serve;
mod plugin_cli;
mod policy_cli;
mod remote_cli;
mod repl;
mod repl_helpers;
mod runner;
mod security_findings;
mod self_update;
mod session_share_cli;
mod setup_cli;
mod startup_draft;
mod terminal_setup;
mod web_server;

// Shared with the library target; compiled once there.
use dcode_ai_cli::{
    approval_prompts, file_mentions, image_attach, ipc_pending, oauth_login, prompt, share,
    slash_commands, stream, tool_ui, tui, update_check, watch,
};

use crate::approval_prompts::InteractiveIpcApprovalHandler;
use clap::CommandFactory;
use clap::Parser;
use clap_complete::aot::generate;
use dcode_ai_common::auth::{AuthStore, LoggedProvider};
use dcode_ai_common::config::{DcodeAiConfig, PermissionMode, ProviderKind};
use dcode_ai_common::event::EndReason;
use dcode_ai_common::event::{AgentCommand, EventEnvelope};
use dcode_ai_common::provider_runtime::{anthropic_backend_available, anthropic_signed_in};
use dcode_ai_common::session::{OrchestrationContext, SessionSnapshot, SessionStatus};
use dcode_ai_core::skills::SkillCatalog;
use dcode_ai_runtime::memory_store::{MemoryNote, MemoryStore};
use oauth_login::{LogoutTarget, OAuthProvider};
use repl::Repl;
use runner::{build_resumed_session_runtime, build_session_runtime};
use std::io::{IsTerminal, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use stream::{StreamMode, spawn_stream_task};

// Subcommand handlers, by job.
#[path = "cmd/sessions.rs"]
mod sessions_cmd;
use sessions_cmd::*;
#[path = "cmd/worktrees.rs"]
mod worktrees_cmd;
use worktrees_cmd::*;
#[path = "cmd/info.rs"]
mod info_cmd;
use info_cmd::*;

#[derive(Parser, Debug)]
#[command(
    name = "dcode-ai",
    version,
    about = "Native CLI AI - a Rust-powered coding assistant"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// One-shot prompt mode
    #[arg(short, long)]
    prompt: Option<String>,

    /// Start the interactive session and send this first
    #[arg(long, value_name = "MESSAGE")]
    ask: Option<String>,

    /// Start in read-only safe mode
    #[arg(short, long)]
    safe: bool,

    /// Resume a session: the last one, or the given id (full id or its
    /// last digits, as shown by `dcode-ai sessions`)
    #[arg(short, long, value_name = "SESSION_ID", num_args = 0..=1)]
    resume: Option<Option<String>>,

    /// Continue the most recent session in this workspace
    #[arg(short = 'c', long = "continue")]
    continue_last: bool,

    /// Start a new session instead of resuming the last one
    #[arg(long)]
    no_resume: bool,

    /// Start interactive run mode (Claude-style)
    #[arg(long)]
    run: bool,

    /// Override the default model
    #[arg(long)]
    model: Option<String>,

    /// Enable extended thinking
    #[arg(short = 't', long)]
    enable_thinking: bool,

    /// Token budget for extended thinking (default: `[model] thinking_budget`)
    #[arg(long)]
    thinking_budget: Option<u32>,

    /// Max response tokens (default: `[model] max_tokens` in config)
    #[arg(long)]
    max_tokens: Option<u32>,

    /// Verbose debug logging
    #[arg(short, long)]
    verbose: bool,

    /// Output structured JSON (for CI)
    #[arg(long)]
    json: bool,

    /// Streaming output format
    #[arg(long, value_enum, default_value_t = StreamMode::Human)]
    stream: StreamMode,

    /// Line-oriented REPL instead of full-screen TUI (scripts, CI, or broken approval prompts)
    #[arg(long)]
    no_tui: bool,

    /// Plain output for screen readers and dumb terminals: line-oriented, no
    /// colours, no box drawing (implies --no-tui; also honours NO_COLOR)
    #[arg(long)]
    plain: bool,

    /// Pipe mode: read prompt from stdin, print only the assistant response to stdout, then exit.
    /// Useful for scripting: echo "explain this" | dcode-ai --pipe
    #[arg(long)]
    pipe: bool,

    /// Permission handling mode (default: from config, fallback to `default`)
    #[arg(long, value_enum)]
    permission_mode: Option<CliPermissionMode>,

    /// Print mode: nobody is there to answer. What needs approval is refused
    /// and listed at the end instead of ending the run; questions take the
    /// suggested answer. Never allows more than without it.
    #[arg(long)]
    unattended: bool,

    /// Max turns per run (overrides config)
    #[arg(long)]
    max_turns: Option<u32>,

    /// Extra folder the agent may work in besides this one (repeatable)
    #[arg(long = "add-dir", value_name = "DIR")]
    add_dir: Vec<PathBuf>,

    /// Extra instructions appended to the system prompt for this run
    #[arg(long, value_name = "TEXT")]
    append_system_prompt: Option<String>,

    /// Tools allowed without asking, e.g. "Read,Edit,Bash(git:*)" or
    /// dcode-ai rules like "execute_bash:cargo test*"
    #[arg(long, value_name = "TOOLS", value_delimiter = ',')]
    allowed_tools: Vec<String>,

    /// Tools never allowed, same formats as --allowed-tools
    #[arg(long, value_name = "TOOLS", value_delimiter = ',')]
    disallowed_tools: Vec<String>,

    /// Ask once at startup to approve all tools for this session
    #[arg(long)]
    startup_approve_all: bool,

    /// Disable startup one-time "approve all" prompt for this run
    #[arg(long, conflicts_with = "startup_approve_all")]
    no_startup_approve_all: bool,

    /// Print mode: the final answer must be JSON matching this JSON Schema
    /// (a file, or the schema inline). One retry on a mismatch, then exit 1.
    #[arg(long, value_name = "FILE_OR_JSON")]
    json_schema: Option<String>,

    /// Print mode input: `text` (the -p prompt) or `stream-json` (one JSON
    /// message per stdin line, each a turn of the same session)
    #[arg(long, value_enum, default_value_t = headless::InputFormat::Text)]
    input_format: headless::InputFormat,

    /// Print mode: try the task N ways (2–4) in separate worktrees, compare
    /// them and name the best (`BEST: <branch>`)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(2..=4))]
    bestof: Option<u8>,

    /// With --bestof: a model per attempt, e.g. "opus,sonnet"
    #[arg(
        long,
        value_name = "MODELS",
        value_delimiter = ',',
        requires = "bestof"
    )]
    bestof_models: Vec<String>,

    /// With --bestof: merge the recommended attempt instead of only naming it
    #[arg(long, requires = "bestof")]
    bestof_merge: bool,

    /// Print mode: dive — look at the screen (the browser or any app on
    /// the desktop) and act on it to do the task
    #[arg(long, conflicts_with = "bestof")]
    dive: bool,

    /// Internal session identifier for spawned runs
    #[arg(long, hide = true)]
    session_id: Option<String>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Run one prompt in the foreground (with a live view; `-p` is the short form)
    Run {
        #[arg(long)]
        prompt: String,
        #[arg(long, value_enum, default_value_t = StreamMode::Human)]
        stream: StreamMode,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        safe: bool,
        #[arg(long, value_enum)]
        permission_mode: Option<CliPermissionMode>,
        /// Refuse what needs approval and go on (see `dcode-ai --help`)
        #[arg(long)]
        unattended: bool,
        #[arg(long, hide = true)]
        session_id: Option<String>,
    },
    #[command(hide = true)]
    Serve {
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long, value_enum, default_value_t = StreamMode::Ndjson)]
        stream: StreamMode,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        safe: bool,
        // Serve (IPC-driven) defaults to accept-edits for non-interactive service sessions
        #[arg(long, value_enum, default_value_t = CliPermissionMode::AcceptEdits)]
        permission_mode: CliPermissionMode,
        #[arg(long, hide = true)]
        session_id: Option<String>,
    },
    /// Start a session in the background; follow it with `attach`
    Spawn {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        safe: bool,
        #[arg(long)]
        json: bool,
        #[arg(long, value_enum)]
        permission_mode: Option<CliPermissionMode>,
        /// Refuse what needs approval and go on (see `dcode-ai --help`)
        #[arg(long)]
        unattended: bool,
    },
    /// Local web chat: serves a browser UI for a live agent session on 127.0.0.1
    Web {
        /// Port to bind (0 picks a free port)
        #[arg(long, default_value_t = 8642)]
        port: u16,
        /// Optional prompt to run as the first turn
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        safe: bool,
        // Same default as `serve`: browser sessions are IPC-driven, approvals render in the page
        #[arg(long, value_enum, default_value_t = CliPermissionMode::AcceptEdits)]
        permission_mode: CliPermissionMode,
        #[arg(long, hide = true)]
        session_id: Option<String>,
    },
    /// List saved sessions in this workspace
    Sessions {
        #[arg(long)]
        json: bool,
        /// Filter sessions by status (running, completed, cancelled, failed)
        #[arg(long, value_enum)]
        status: Option<SessionStatusFilter>,
        /// Filter sessions updated in the last N hours
        #[arg(long)]
        since_hours: Option<u32>,
        /// Find sessions by words in their title or in what was said (any order)
        #[arg(long)]
        search: Option<String>,
        /// Limit number of sessions shown
        #[arg(long, default_value = "20")]
        limit: usize,
        /// Include sub-agent sessions (normally shown as a count on their parent)
        #[arg(long)]
        all: bool,
        /// Delete sessions not updated in the last DAYS days, then exit
        #[arg(long, value_name = "DAYS")]
        prune: Option<u32>,
        /// Shrink every session log (drop streaming pieces), then exit
        #[arg(long)]
        tidy: bool,
        /// Redact secrets (tokens, keys) still saved in session files, then
        /// exit
        #[arg(long)]
        scrub_secrets: bool,
    },
    /// Resume a saved session (same as `-r <id>`)
    Resume {
        session_id: String,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        safe: bool,
        #[arg(long, value_enum, default_value_t = StreamMode::Human)]
        stream: StreamMode,
        #[arg(long)]
        no_tui: bool,
        #[arg(long, value_enum)]
        permission_mode: Option<CliPermissionMode>,
    },
    /// Print a session's event log
    Logs {
        session_id: String,
        #[arg(long)]
        follow: bool,
        #[arg(long)]
        json: bool,
    },
    /// Follow a running session's live output
    Attach {
        session_id: String,
        #[arg(long)]
        json: bool,
        /// Watch a session running on another machine: `user@host`
        #[arg(long)]
        ssh: Option<String>,
        /// The session's project folder on that machine (with --ssh)
        #[arg(long)]
        dir: Option<String>,
    },
    /// Join a running session from another terminal: see it live and send
    /// messages (`/approve`, `/deny`, `/stop`, `/quit`). You show up in the
    /// session's office under your name. From another computer, use the
    /// line the host's `/invite` printed: `dcode-ai join <host:port/key>`
    /// Print a shell snippet that offers "Alt+F to fix" after a command
    /// fails (add `eval "$(dcode-ai hook zsh)"` to your shell's rc file)
    Hook {
        /// zsh, bash, fish or powershell
        shell: String,
    },
    /// Run a relay so people on other networks can join (`/invite relay
    /// <this-host>:<port>`). It only pairs connections and passes encrypted
    /// bytes — it can't read anything
    Relay {
        /// `serve`
        action: String,
        #[arg(long, default_value_t = dcode_ai_cli::relay::DEFAULT_PORT)]
        port: u16,
    },
    /// Open dcode-ai on a command that failed (what the Alt+F hook runs)
    Fix {
        /// The command that failed
        #[arg(long)]
        cmd: String,
        /// Its exit code
        #[arg(long, default_value_t = 1)]
        exit: i32,
        /// Send without showing what goes to the model first
        #[arg(long)]
        yes: bool,
    },
    Join {
        /// A session id here, or `host:port/key` from someone's `/invite`
        session_id: String,
        /// Name shown to the others (default: git user.name, else $USER)
        #[arg(long)]
        name: Option<String>,
        /// Plain text instead of the full terminal UI (joining over /invite)
        #[arg(long)]
        plain: bool,
    },
    /// Share a session: export it as one file (secrets masked), or import
    /// one a teammate exported so `/resume` finds it
    Session {
        #[command(subcommand)]
        command: SessionShareCommand,
    },
    /// Run dcode-ai on another machine over SSH and use it from here
    /// (`--keep` runs it in tmux there, so it survives disconnects)
    Remote {
        /// `user@host` (anything `ssh` accepts)
        host: String,
        /// Project folder on that machine
        #[arg(long)]
        dir: Option<String>,
        /// Keep it running in tmux after you disconnect; the same command
        /// attaches to it again
        #[arg(long)]
        keep: bool,
        /// Arguments for dcode-ai there, after `--` (e.g. `-- -r`)
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Show a session's status
    Status {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Stop a running session
    Cancel {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Manage skills: list, add, remove, update
    Skills {
        /// Output as JSON (shorthand for `dcode-ai skills list --json`)
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<SkillsCommand>,
    },
    /// Permission rules: show them, or test what a tool call would do
    Policy {
        #[command(subcommand)]
        command: policy_cli::PolicyCommand,
    },
    /// Serve the Agent Client Protocol over stdio (editors such as Zed)
    Acp,
    /// Run one task non-interactively for CI: JSON result on stdout, GitHub
    /// step summary, exit code 0 ok / 1 failed / 2 budget reached
    Ci(ci_cmd::CiArgs),
    /// Plugins: commands, skills, MCP servers and hooks (Claude Code layout)
    #[command(alias = "plugins")]
    Plugin {
        #[command(subcommand)]
        command: Option<plugin_cli::PluginCommand>,
    },
    /// Starter packs: plugins for your role and languages (optional)
    Setup(setup_cli::SetupArgs),
    /// sudo's askpass helper: asks the running TUI for the password
    #[command(name = "__askpass", hide = true)]
    Askpass { prompt: Option<String> },
    /// Replace this binary with the latest release (checksum-verified)
    Update {
        /// Only say whether a newer version exists
        #[arg(long)]
        check: bool,
        /// Reinstall even when already on the latest version
        #[arg(long)]
        force: bool,
    },
    /// Optional: `dive setup` adds DeskDive (installed separately) as an
    /// MCP server; `dive remove` takes it away again. /dive doesn't need it:
    /// the desktop tool is built in (see `dcode-ai desktop`)
    Dive {
        /// setup or remove
        #[arg(default_value = "setup")]
        action: String,
    },
    /// The built-in desktop tool (/dive on any app): `status` says what
    /// this desktop supports; `setup` (in WSL) fetches the Windows build of
    /// dcode-ai it uses to reach the Windows desktop
    Desktop {
        /// status or setup
        #[arg(default_value = "status")]
        action: String,
    },
    /// MCP servers: list, get, add, remove (`.mcp.json` compatible)
    Mcp {
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<mcp_cli::McpCommand>,
    },
    /// Saved memory notes: list or add
    Memory {
        #[command(subcommand)]
        command: MemoryCommand,
        #[arg(long)]
        json: bool,
    },
    /// List the models of the active provider
    Models {
        #[arg(long)]
        json: bool,
    },
    /// Check sign-in, git, ripgrep, config and sessions
    Doctor {
        #[arg(long)]
        json: bool,
        /// Live-probe each configured provider (network calls; slower)
        #[arg(long)]
        check: bool,
    },
    /// Print the JSON Schema of the event stream / IPC frames (event
    /// envelope, commands, responses)
    Schema {
        /// One schema: event-envelope, agent-command or agent-response
        /// (default: all, as one JSON object)
        name: Option<String>,
        /// Write `<name>.schema.json` files into this folder instead
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Show the merged configuration
    Config {
        #[arg(long)]
        json: bool,
    },
    /// Generate shell completions for bash, zsh, fish, or PowerShell
    Completion {
        /// Shell to generate completions for
        #[arg(value_enum, default_value_t = ClapShell::Bash)]
        shell: ClapShell,
    },
    /// Autonomous research helpers (see `crates/autoresearch`, program `.md` files).
    Autoresearch {
        #[command(subcommand)]
        command: AutoresearchCmd,
    },
    /// Build or show a cached CLI index under ~/.dcode-ai/workspaces/<id>/ (for agents and tooling).
    Index {
        #[command(subcommand)]
        command: IndexCmd,
    },
    /// Inspect and merge dcode-ai git worktrees.
    Worktrees {
        #[command(subcommand)]
        command: WorktreesCmd,
    },
    /// Sign in: no provider opens the picker (Claude, Copilot, Codex, OpenRouter, local model).
    Login {
        #[arg(value_enum)]
        provider: Option<OAuthProvider>,
    },
    /// Logout provider auth tokens.
    Logout {
        #[arg(value_enum, default_value_t = LogoutTarget::All)]
        provider: LogoutTarget,
    },
    /// Show OAuth auth status.
    Auth,
    /// Sessions running in the background (they outlive the terminal):
    /// list, attach, stop.
    Bg {
        #[command(subcommand)]
        command: Option<BgCmd>,
    },
    /// (internal) The background host of a session.
    #[command(name = "__host", hide = true)]
    HostRun {
        #[arg(long)]
        id: String,
        #[arg(long, default_value_t = 100)]
        cols: u16,
        #[arg(long, default_value_t = 30)]
        rows: u16,
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Answer `@dcode-ai` questions about this project in Slack (read-only).
    Slack {
        #[command(subcommand)]
        command: SlackCmd,
    },
    /// Answer `@dcode-ai` questions about this project in Microsoft Teams
    /// (read-only; an outgoing webhook through a tunnel).
    Teams {
        #[command(subcommand)]
        command: SlackCmd,
    },
    /// A session as a terminal recording (asciinema `.cast`; `--gif` with
    /// agg; `--play` plays it here).
    Replay {
        /// Session id (default: the latest).
        session: Option<String>,
        #[arg(long)]
        gif: bool,
        #[arg(long)]
        play: bool,
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
    },
}

#[derive(clap::Subcommand, Debug)]
enum BgCmd {
    /// List the sessions running in the background.
    List,
    /// Show one in this terminal (the newest here when no id is given).
    Attach { id: Option<String> },
    /// Stop one.
    Kill { id: String },
}

#[derive(clap::Subcommand, Debug)]
enum SlackCmd {
    /// Create the Slack app and save its tokens.
    Setup,
    /// Answer mentions in this folder until stopped.
    Serve,
}

#[derive(clap::Subcommand, Debug)]
enum IndexCmd {
    /// Generate `cli-index.json` for the current workspace (canonical path → stable id).
    Build {
        /// Print JSON status (path, workspace_id) instead of a one-line message
        #[arg(long)]
        json: bool,
    },
    /// Print the last generated index (requires `index build` first).
    Show {
        /// Pretty-print full JSON; otherwise print a short summary
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Subcommand, Debug)]
enum WorktreesCmd {
    /// List dcode-ai worktrees under .dcode-ai/worktrees/.
    List {
        /// Output structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Run `git worktree prune` and report remaining dcode-ai worktrees.
    Prune {
        /// Output structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Merge a dcode-ai worktree branch into its base branch.
    Merge {
        /// Session id whose branch is `dcode-ai/<session-id>`.
        session_id: String,
        /// Base branch to merge into (defaults to the listed worktree base).
        #[arg(long)]
        base: Option<String>,
        /// Output structured JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Subcommand, Debug)]
enum AutoresearchCmd {
    /// Run the program's metric shell command once and print the parsed metric.
    Once {
        /// Path to research program markdown (e.g. `research/cli-dx-research.md`)
        program: PathBuf,
        /// Working directory (defaults to current directory)
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum ClapShell {
    Bash,
    Zsh,
    Fish,
    PowerShell,
    Elvish,
}

#[derive(clap::Subcommand, Debug)]
enum MemoryCommand {
    List,
    Add {
        text: String,
        #[arg(long, default_value = "note")]
        kind: String,
    },
}

#[derive(clap::Subcommand, Debug)]
enum SkillsCommand {
    /// List installed skills
    List {
        #[arg(long)]
        json: bool,
    },
    /// Install skills from a GitHub repo or local path
    Add {
        /// Source: owner/repo, GitHub URL, or local path
        source: String,
        /// Install specific skills by name (default: all)
        #[arg(short, long)]
        skill: Vec<String>,
        /// Install to ~/.dcode-ai/skills/ instead of .dcode-ai/skills/
        #[arg(short, long)]
        global: bool,
    },
    /// Remove an installed skill
    Remove {
        /// Skill command name to remove
        name: String,
        /// Remove from ~/.dcode-ai/skills/ instead of .dcode-ai/skills/
        #[arg(short, long)]
        global: bool,
    },
    /// Update installed skills from their source
    Update {
        /// Specific skill to update (default: all)
        name: Option<String>,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum CliPermissionMode {
    Default,
    Plan,
    AcceptEdits,
    DontAsk,
    BypassPermissions,
    Auto,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum SessionStatusFilter {
    Running,
    Completed,
    Cancelled,
    Failed,
}

impl From<CliPermissionMode> for PermissionMode {
    fn from(value: CliPermissionMode) -> Self {
        match value {
            CliPermissionMode::Default => Self::Default,
            CliPermissionMode::Plan => Self::Plan,
            CliPermissionMode::AcceptEdits => Self::AcceptEdits,
            CliPermissionMode::DontAsk => Self::DontAsk,
            CliPermissionMode::BypassPermissions => Self::BypassPermissions,
            CliPermissionMode::Auto => Self::Auto,
        }
    }
}

impl CliPermissionMode {
    fn as_arg(self) -> &'static str {
        match self {
            CliPermissionMode::Default => "default",
            CliPermissionMode::Plan => "plan",
            CliPermissionMode::AcceptEdits => "accept-edits",
            CliPermissionMode::DontAsk => "dont-ask",
            CliPermissionMode::BypassPermissions => "bypass-permissions",
            CliPermissionMode::Auto => "auto",
        }
    }
}

fn main() -> ExitCode {
    // Take dsurf's launch token out of the environment before anything can
    // start a thread or a child process (see `dsurf_link::capture_launch_env`).
    dcode_ai_core::dsurf_link::capture_launch_env();
    // A Code Mode script child (see `run_script::child_main`): nothing else.
    if std::env::args().nth(1).as_deref() == Some(dcode_ai_core::tools::run_script::CHILD_ARG) {
        dcode_ai_core::tools::run_script::child_main();
    }
    dcode_ai_core::tools::run_script::enable_subprocess();
    // Before any thread starts or a token is read.
    dcode_ai_cli::hardening::apply();
    // The Windows side of the WSL desktop bridge: JSON lines on stdio, so
    // nothing else may print. No config, no sign-in.
    if std::env::args().skip(1).take(2).eq(["desktop", "serve"]) {
        return match dcode_ai_core::desktop::serve_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    // The Dive panel window: JSON lines on stdio, so nothing else may print.
    if std::env::args().skip(1).take(2).eq(["dive", "panel"]) {
        return match dcode_ai_cli::dive_panel::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    // Load .env file from the current directory (if present) so that secrets
    // configured via environment variables are available without requiring
    // users to `source` the file manually.
    load_dotenv();
    // Windows: old copies a background update moved aside.
    self_update::tidy_old_binaries();
    dcode_ai_cli::bugreport::install_crash_hook();

    // Run on a thread with an enlarged stack (32 MiB) to avoid stack overflows
    // in debug builds on Windows where the default stack is only 1 MiB.
    let result = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(async {
                    match try_main().await {
                        Ok(()) => ExitCode::SUCCESS,
                        // `dcode-ai … | head` closed the pipe: done, not failed.
                        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
                        Err(error) => {
                            eprintln!("Error: {error}");
                            print_connect_hint_if_missing_provider_auth(&error);
                            classify_exit_code(&error)
                        }
                    }
                })
        })
        .expect("spawn main thread");
    let code = result.join().unwrap_or(ExitCode::FAILURE);
    // `/restart`: the session ended cleanly; come back on the new binary.
    if let Some(session) = self_update::take_restart() {
        let err = self_update::restart_into(session.as_deref());
        let again = session.map_or("dcode-ai".to_string(), |s| format!("dcode-ai --resume {s}"));
        eprintln!("Error: could not restart dcode-ai: {err} — run `{again}`");
        return ExitCode::FAILURE;
    }
    code
}

/// An error from writing our output to a reader that closed early.
fn is_broken_pipe(error: &anyhow::Error) -> bool {
    use std::io::IsTerminal;
    !std::io::stdout().is_terminal()
        && error.chain().any(|e| {
            e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
                || dcode_ai_cli::bugreport::mentions_broken_pipe(&e.to_string())
        })
}

/// "1 session is running here in the background — attach?" (Enter = yes).
#[cfg(unix)]
fn ask_attach(running: &[dcode_ai_cli::host::HostInfo]) -> bool {
    use std::io::Write;
    let h = &running[0];
    print!(
        "{} running here in the background (since {}) — attach? [Y/n] ",
        if running.len() == 1 {
            "A session is".to_string()
        } else {
            format!("{} sessions are", running.len())
        },
        h.started
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%a %H:%M")
    );
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    !matches!(line.trim().to_ascii_lowercase().as_str(), "n" | "no")
}

/// Shows a background session here; exits with its code when it ends.
#[cfg(unix)]
fn finish_attach(id: &str) -> anyhow::Result<()> {
    let ended = dcode_ai_cli::host::attach(id)?;
    if let Some(msg) = dcode_ai_cli::host::farewell(&ended, id) {
        println!("{msg}");
    }
    if let dcode_ai_cli::host::Ended::Exited(code) = ended
        && code != 0
    {
        std::process::exit(code);
    }
    Ok(())
}

fn print_connect_hint_if_missing_provider_auth(error: &anyhow::Error) {
    let mut combined = String::new();
    for (idx, cause) in error.chain().enumerate() {
        if idx > 0 {
            combined.push_str(" | ");
        }
        combined.push_str(&cause.to_string().to_ascii_lowercase());
    }

    let missing_provider_auth =
        combined.contains("not signed in") || combined.contains("missing anthropic api key");

    if missing_provider_auth {
        eprintln!();
        eprintln!("No provider signed in yet. Sign in with one of:");
        eprintln!("  dcode-ai login anthropic   # your Claude account (via Claude Code)");
        eprintln!("  dcode-ai login copilot     # GitHub Copilot");
    }
}

/// Not taken from a folder's `.env`: they decide which servers are trusted.
const CERTIFICATE_VARS: [&str; 4] = [
    "DCODE_AI_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Minimal `.env` file loader.  Reads `KEY=VALUE` lines from `.env` in the
/// current directory (and parent directories up to the filesystem root) and
/// sets them as environment variables — but **never** overwrites variables
/// that are already set in the process environment.
fn load_dotenv() {
    use std::io::{BufRead, BufReader};

    // Walk up from cwd looking for .env
    let mut dir = std::env::current_dir().unwrap_or_default();
    loop {
        let candidate = dir.join(".env");
        if candidate.is_file() {
            let Ok(file) = std::fs::File::open(&candidate) else {
                break;
            };
            let reader = BufReader::new(file);
            for line in reader.lines().map_while(Result::ok) {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((key, value)) = line.split_once('=') {
                    let key = key.trim();
                    let value = value.trim().trim_matches('"').trim_matches('\'');
                    // Whom to trust is the user's to say, not a project's.
                    if CERTIFICATE_VARS.contains(&key) {
                        continue;
                    }
                    // Only set if not already present in the environment.
                    if std::env::var(key).is_err() {
                        // SAFETY: we are in single-threaded init code (before tokio spawns)
                        // and only setting vars that don't already exist.
                        unsafe { std::env::set_var(key, value) };
                    }
                }
            }
            break;
        }
        if !dir.pop() {
            break;
        }
    }
}

/// Path for the rolling tracing log used while the TUI owns the terminal.
fn tracing_log_path() -> std::path::PathBuf {
    let base = dcode_ai_common::config::dcode_ai_home_dir().unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&base);
    base.join("dcode-ai.log")
}

/// Initialize tracing. When the TUI owns the terminal, route logs to a file so
/// they don't corrupt the UI; otherwise log to stderr as before.
fn init_tracing(filter: &str, tui_owns_terminal: bool) {
    if tui_owns_terminal
        && let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(tracing_log_path())
    {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init();
        return;
    }
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

async fn try_main() -> anyhow::Result<()> {
    let mut cli = Cli::parse();
    // `--plain` (or NO_COLOR / TERM=dumb) means a line-oriented, colourless UI.
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
    if cli.plain || dumb {
        cli.no_tui = true;
    }
    if cli.plain || no_color || dumb {
        colored::control::set_override(false);
    }

    let filter = if cli.verbose { "debug" } else { "info" };
    // The interactive TUI owns the terminal; logging to stderr would paint
    // tracing lines over the UI. In that case write logs to a file instead.
    let tui_owns_terminal = matches!(cli.command, None | Some(Command::Resume { .. }))
        && !cli.no_tui
        && stdout().is_terminal()
        && stdin().is_terminal()
        && matches!(cli.stream, StreamMode::Human);
    // On stderr only warnings show unless `-v`: subcommand output stays clean.
    let filter = if tui_owns_terminal || cli.verbose {
        filter
    } else {
        "warn"
    };
    init_tracing(filter, tui_owns_terminal);

    tracing::info!("dcode-ai starting");
    let mut config = DcodeAiConfig::load()?;
    // Before anything makes a request.
    if let Some(ca) = config.network.ca()
        && let Err(e) = dcode_ai_core::http::trust(&ca.path)
    {
        if ca.required {
            anyhow::bail!("certificates from {}: {e}", ca.named_by);
        }
        tracing::warn!("{} ignored: {e}", ca.named_by);
    }
    if cli.unattended {
        if cli.command.is_none()
            && (cli.run
                || !(cli.pipe
                    || cli.prompt.is_some()
                    || cli.input_format == headless::InputFormat::StreamJson))
        {
            anyhow::bail!(
                "--unattended is for runs without you: add -p \"…\" (in a session, use /permissions)"
            );
        }
        config.session.unattended = true;
    }
    // Folder trust: before anything from this folder runs (MCP servers,
    // hooks, the status line), ask once if its own files would run commands.
    if tui_owns_terminal && cli.prompt.is_none() && !cli.pipe {
        let cwd = std::env::current_dir()?;
        if ask_folder_trust(&cwd) {
            config = DcodeAiConfig::load()?;
        }
    }
    // An interactive session runs in a background host, so it outlives this
    // terminal; this process just shows it.
    #[cfg(unix)]
    if tui_owns_terminal
        && cli.prompt.is_none()
        && !cli.pipe
        && config.session.keep_running
        && std::env::var_os(dcode_ai_cli::host::HOSTED_ENV).is_none()
        && std::env::var_os("DCODE_AI_NO_HOST").is_none()
    {
        let cwd = std::env::current_dir()?;
        let args: Vec<String> = std::env::args().skip(1).collect();
        let running = dcode_ai_cli::host::here(&cwd);
        let id = match running.first() {
            Some(h) if args.is_empty() && ask_attach(&running) => h.id.clone(),
            _ => dcode_ai_cli::host::spawn(&cwd, &args)?,
        };
        return finish_attach(&id);
    }
    // Picking a provider can ask `claude` whether it is signed in (a few
    // hundred ms); commands that never call a model skip it.
    if uses_model(cli.command.as_ref()) {
        apply_logged_provider_preference(&mut config);
    }
    let orchestration_context = OrchestrationContext::from_env();
    if let Some(model) = &cli.model {
        config.apply_model_override(model);
    }

    // Only an explicit flag overrides `[model] max_tokens` (the flag's old
    // default of 8192 silently replaced the configured value).
    if let Some(n) = cli.max_tokens {
        config.model.max_tokens = n;
    }
    if cli.enable_thinking {
        config.model.enable_thinking = true;
    }
    if let Some(budget) = cli.thinking_budget {
        config.model.thinking_budget = budget;
    }
    // Extra working folders: `[permissions] additional_directories`, then
    // `--add-dir` (relative to the current directory; `~` expanded).
    for dir in config
        .permissions
        .additional_directories
        .iter()
        .map(|d| expand_home(d))
        .chain(cli.add_dir.iter().cloned())
    {
        if let Err(e) = dcode_ai_common::workspace_scope::add_dir(&dir) {
            eprintln!("warning: --add-dir {}: {e}", dir.display());
        }
    }
    if let Some(text) = cli.append_system_prompt.clone() {
        config.harness.append_system_prompt = Some(text);
    }
    config
        .permissions
        .allow
        .extend(cli_tool_rules(&cli.allowed_tools));
    config
        .permissions
        .deny
        .extend(cli_tool_rules(&cli.disallowed_tools));
    if let Some(max_turns) = cli.max_turns {
        config.session.max_turns_per_run = max_turns;
    }
    if cli.startup_approve_all {
        config.permissions.startup_approve_all = true;
    }
    // The mode was chosen on the command line: no question about it, and no
    // earlier answer for this folder in its place.
    if cli.no_startup_approve_all || cli.permission_mode.is_some() {
        config.permissions.startup_approve_all = false;
    }

    let workspace_root = PathBuf::from(".");
    // Claude Code's `cleanupPeriodDays`: drop old sessions in the background.
    if config.session.cleanup_period_days > 0 {
        let (cfg, ws) = (config.clone(), workspace_root.clone());
        tokio::spawn(async move {
            if let Ok(n) = prune_sessions(&cfg, &ws, cfg.session.cleanup_period_days).await
                && n > 0
            {
                tracing::info!("removed {n} session(s) older than the cleanup period");
            }
        });
    }
    match cli.command {
        Some(Command::Run {
            prompt,
            stream,
            model,
            json,
            safe,
            permission_mode,
            unattended,
            session_id,
        }) => {
            config.session.unattended |= unattended;
            if let Some(model) = model {
                config.apply_model_override(&model);
            }
            if let Some(mode) = permission_mode {
                config.permissions.mode = mode.into();
            }
            run_one_shot(
                config,
                &workspace_root,
                &prompt,
                OneShotOptions {
                    stream,
                    json,
                    safe,
                    session_id,
                    orchestration_context: orchestration_context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        }
        Some(Command::Serve {
            prompt,
            stream,
            model,
            safe,
            permission_mode,
            session_id,
        }) => {
            if let Some(model) = model {
                config.apply_model_override(&model);
            }
            // Serve always uses an explicit default (accept-edits) — not overridable from config
            config.permissions.mode = permission_mode.into();
            run_service_session(
                config,
                &workspace_root,
                prompt,
                stream,
                safe,
                session_id,
                orchestration_context.clone(),
            )
            .await?;
        }
        Some(Command::Web {
            port,
            prompt,
            model,
            safe,
            permission_mode,
            session_id,
        }) => {
            if let Some(model) = model {
                config.apply_model_override(&model);
            }
            config.permissions.mode = permission_mode.into();
            web_server::run_web_server(
                config,
                workspace_root.clone(),
                web_server::WebServerOptions {
                    port,
                    initial_prompt: prompt,
                    safe,
                    session_id,
                    orchestration_context: orchestration_context.clone(),
                },
            )
            .await?;
        }
        Some(Command::Spawn {
            prompt,
            model,
            safe,
            json,
            permission_mode,
            unattended,
        }) => {
            let effective_mode = permission_mode.unwrap_or(CliPermissionMode::AcceptEdits);
            config.permissions.mode = effective_mode.into();
            spawn_run(
                &workspace_root,
                &prompt,
                model
                    .as_deref()
                    .map(|model| config.model.resolve_alias(model)),
                safe,
                effective_mode,
                json,
                unattended || cli.unattended,
            )
            .await?;
        }
        Some(Command::Sessions {
            json,
            status,
            since_hours,
            search,
            limit,
            all,
            prune,
            tidy,
            scrub_secrets,
        }) => {
            if scrub_secrets {
                let dir = workspace_root.join(&config.session.history_dir);
                let r = dcode_ai_runtime::secret_scrub::scrub_dir(&dir, true);
                println!(
                    "Scrubbed {} of {} session file(s) that held a secret (open sessions skipped).",
                    r.dirty, r.files
                );
                return Ok(());
            }
            if tidy {
                let dir = workspace_root.join(&config.session.history_dir);
                let (mut n, mut before, mut after, mut skipped) = (0, 0u64, 0u64, 0);
                for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let Some(id) = name.strip_suffix(".events.jsonl") else {
                        continue;
                    };
                    if dcode_ai_runtime::log_tidy::session_is_open(id) {
                        skipped += 1;
                        continue;
                    }
                    if let Ok((b, a)) = dcode_ai_runtime::log_tidy::tidy_log(&entry.path())
                        && a < b
                    {
                        n += 1;
                        before += b;
                        after += a;
                    }
                }
                let mb = |b: u64| b as f64 / 1_048_576.0;
                println!(
                    "tidied {n} log(s): {:.1} MB → {:.1} MB{}",
                    mb(before),
                    mb(after),
                    if skipped > 0 {
                        format!(" ({skipped} open session(s) left alone)")
                    } else {
                        String::new()
                    }
                );
                return Ok(());
            }
            if let Some(days) = prune {
                let n = prune_sessions(&config, &workspace_root, days).await?;
                println!("deleted {n} session(s) older than {days} day(s)");
                return Ok(());
            }
            list_sessions(
                &config,
                &workspace_root,
                json,
                status,
                since_hours,
                search,
                limit,
                all,
            )
            .await?;
        }
        Some(Command::Resume {
            session_id,
            prompt,
            model,
            safe,
            stream,
            no_tui,
            permission_mode,
        }) => {
            if let Some(model) = model {
                config.apply_model_override(&model);
            }
            if let Some(mode) = permission_mode {
                config.permissions.mode = mode.into();
            }
            resume_session(
                config,
                &workspace_root,
                &session_id,
                prompt,
                safe,
                stream,
                no_tui,
            )
            .await?;
        }
        Some(Command::Logs {
            session_id,
            follow,
            json,
        }) => {
            show_logs(&config, &workspace_root, &session_id, follow, json).await?;
        }
        Some(Command::Attach {
            session_id,
            json,
            ssh: Some(host),
            dir,
        }) => {
            let mut args = vec!["attach".to_string(), session_id];
            if json {
                args.push("--json".into());
            }
            std::process::exit(remote_cli::run(&host, dir.as_deref(), false, &args)?);
        }
        Some(Command::Attach {
            session_id, json, ..
        }) => {
            attach_session(&config, &workspace_root, &session_id, json).await?;
        }
        Some(Command::Relay { action, port }) => {
            if action != "serve" {
                anyhow::bail!(
                    "usage: dcode-ai relay serve [--port {}]",
                    dcode_ai_cli::relay::DEFAULT_PORT
                );
            }
            dcode_ai_cli::relay::serve(port).await?;
        }
        Some(Command::Hook { shell }) => match dcode_ai_cli::shell_hook::snippet(&shell) {
            Some(s) => print!("{s}"),
            None => anyhow::bail!("unknown shell `{shell}` — zsh, bash, fish or powershell"),
        },
        Some(Command::Fix { cmd, exit, yes }) => {
            let prompt = dcode_ai_cli::shell_hook::fix_prompt(&cmd, exit, &workspace_root);
            // Show exactly what goes to the model, and ask.
            if !yes {
                use std::io::{BufRead, IsTerminal, Write};
                let (_, masked) = dcode_ai_cli::shell_hook::mask_command(&cmd);
                println!(
                    "dcode-ai will send this to the model (only this — no output, no environment):"
                );
                println!("────────────────────────────────────────");
                println!("{prompt}");
                println!("────────────────────────────────────────");
                if masked > 0 {
                    println!("{masked} secret(s) in the command were masked.");
                }
                if std::io::stdin().is_terminal() {
                    print!("Send it? [Y/n] ");
                    std::io::stdout().flush()?;
                    let mut answer = String::new();
                    std::io::stdin().lock().read_line(&mut answer)?;
                    if matches!(answer.trim(), "n" | "N" | "no") {
                        println!("Not sent.");
                        return Ok(());
                    }
                }
            }
            let me = std::env::current_exe()?;
            let status = std::process::Command::new(me)
                .arg("--ask")
                .arg(prompt)
                .current_dir(&workspace_root)
                .status()?;
            std::process::exit(status.code().unwrap_or(0));
        }
        Some(Command::Join {
            session_id,
            name,
            plain,
        }) => {
            let name = name.unwrap_or_else(|| dcode_ai_cli::people::my_name(&workspace_root));
            if let Some(invite) = dcode_ai_cli::invite::Invite::parse(&session_id) {
                use std::io::IsTerminal;
                let tui =
                    !plain && std::io::stdout().is_terminal() && std::io::stdin().is_terminal();
                join_invite(&invite, &name, tui.then_some(config.ui.theme.as_deref())).await?;
            } else {
                let id = resolve_session_id(&config, &workspace_root, &session_id).await?;
                // The host's TUI opened a private local invite: the full
                // interface, calls and chat (falls back to the plain join).
                let local = dcode_ai_cli::invite::read_local_join(&id);
                let joined = match local {
                    Some(invite) => {
                        use std::io::IsTerminal;
                        let tui = !plain
                            && std::io::stdout().is_terminal()
                            && std::io::stdin().is_terminal();
                        join_invite(&invite, &name, tui.then_some(config.ui.theme.as_deref()))
                            .await
                            .is_ok()
                    }
                    None => false,
                };
                if !joined {
                    join_session(&config, &workspace_root, &id, &name).await?;
                }
            }
        }
        Some(Command::Session { command }) => {
            let sessions_dir = workspace_root.join(&config.session.history_dir);
            match command {
                SessionShareCommand::Export { session_id, output } => {
                    let out = session_share_cli::export(&sessions_dir, &session_id, output).await?;
                    println!(
                        "Exported to {} (secrets and your home folder masked). Import it with `dcode-ai session import <file>`.",
                        out.display()
                    );
                }
                SessionShareCommand::Import { file } => {
                    let id =
                        session_share_cli::import(&sessions_dir, &workspace_root, &file).await?;
                    println!("Imported as {id}. Open it with `dcode-ai -r {id}` or /resume.");
                }
            }
        }
        Some(Command::Remote {
            host,
            dir,
            keep,
            args,
        }) => {
            std::process::exit(remote_cli::run(&host, dir.as_deref(), keep, &args)?);
        }
        Some(Command::Status { session_id, json }) => {
            show_status(&config, &workspace_root, &session_id, json).await?;
        }
        Some(Command::Cancel { session_id, json }) => {
            cancel_session(&config, &workspace_root, &session_id, json).await?;
        }
        Some(Command::Skills { json, command }) => match command {
            None => {
                list_skills(&config, &workspace_root, json)?;
            }
            Some(SkillsCommand::List { json: j }) => {
                list_skills(&config, &workspace_root, j || json)?;
            }
            Some(SkillsCommand::Add {
                source,
                skill,
                global,
            }) => {
                handle_skills_add(&source, &skill, global, &workspace_root)?;
            }
            Some(SkillsCommand::Remove { name, global }) => {
                handle_skills_remove(&name, global, &workspace_root)?;
            }
            Some(SkillsCommand::Update { name }) => {
                handle_skills_update(name.as_deref(), &workspace_root)?;
            }
        },
        Some(Command::Plugin { command }) => plugin_cli::run(command)?,
        Some(Command::Setup(args)) => setup_cli::run(&workspace_root, args).await?,
        Some(Command::Update { check, force }) => self_update::run(check, force).await?,
        Some(Command::Askpass { prompt }) => std::process::exit(askpass::helper(prompt)),
        Some(Command::Acp) => acp_server::run(config).await?,
        Some(Command::Policy { command }) => policy_cli::run(&config, &workspace_root, command),
        Some(Command::Ci(args)) => {
            let code = ci_cmd::run(config, &workspace_root, args).await?;
            if code != 0 {
                std::process::exit(code as i32);
            }
        }
        Some(Command::Desktop { action }) => {
            use dcode_ai_core::desktop;
            let bridged = desktop::bridge::wanted();
            match action.as_str() {
                "setup" if bridged => {
                    let progress = |m: &str| eprintln!("{m}");
                    if let Err(e) = desktop::bridge::ensure_windows_exe(&progress).await {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
                "setup" => {
                    println!("Nothing to set up: the desktop tool is built into dcode-ai. Status:")
                }
                "status" => {}
                // The early path in main() handles `serve`.
                other => {
                    eprintln!("unknown desktop action `{other}` (status, setup)");
                    std::process::exit(2);
                }
            }
            if bridged {
                println!("{}", desktop::bridge::describe().await);
            }
            let reply = desktop::call(&serde_json::json!({"action": "status"})).await;
            println!("{}", reply.text);
            if !reply.ok {
                std::process::exit(1);
            }
        }
        Some(Command::Dive { action }) => {
            let result = match action.as_str() {
                "setup" => dcode_ai_cli::dive_setup::setup(&workspace_root).await,
                "remove" => dcode_ai_cli::dive_setup::remove(&workspace_root),
                other => Err(format!("unknown dive action `{other}` (setup, remove)")),
            };
            match result {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some(Command::Mcp { json, command }) => match command {
            None => mcp_cli::list(&config, json)?,
            Some(mcp_cli::McpCommand::List { json: j }) => mcp_cli::list(&config, j || json)?,
            Some(mcp_cli::McpCommand::Get { name }) => mcp_cli::get(&config, &name)?,
            Some(mcp_cli::McpCommand::Add {
                name,
                scope,
                transport,
                env,
                header,
                target,
            }) => mcp_cli::add(
                &workspace_root,
                &name,
                &scope,
                &transport,
                &env,
                &header,
                &target,
            )?,
            Some(mcp_cli::McpCommand::Remove { name, scope }) => {
                mcp_cli::remove(&workspace_root, &name, scope.as_deref())?
            }
            Some(mcp_cli::McpCommand::Serve { allow_writes }) => {
                mcp_serve::run(&config, &workspace_root, allow_writes).await?
            }
            Some(mcp_cli::McpCommand::Login { name }) => mcp_cli::login(&config, &name).await?,
            Some(mcp_cli::McpCommand::Logout { name }) => mcp_cli::logout(&config, &name)?,
        },
        Some(Command::Memory { command, json }) => match command {
            MemoryCommand::List => show_memory(&config, &workspace_root, json).await?,
            MemoryCommand::Add { text, kind } => {
                add_memory_note(&config, &workspace_root, &kind, &text, json).await?
            }
        },
        Some(Command::Models { json }) => {
            show_models(&config, json).await?;
        }
        Some(Command::Doctor { json, check }) => {
            show_doctor(&config, &workspace_root, json, check).await?;
        }
        Some(Command::Config { json }) => {
            show_config(&config, &workspace_root, json)?;
        }
        Some(Command::Completion { shell }) => {
            generate_shell_completion(shell);
        }
        Some(Command::Schema { name, out }) => {
            let all = dcode_ai_common::event::schemas();
            let picked: Vec<_> = match &name {
                Some(n) => {
                    let one: Vec<_> = all.into_iter().filter(|(k, _)| k == n).collect();
                    if one.is_empty() {
                        anyhow::bail!(
                            "unknown schema `{n}`: event-envelope, agent-command, agent-response"
                        );
                    }
                    one
                }
                None => all,
            };
            match out {
                Some(dir) => {
                    std::fs::create_dir_all(&dir)?;
                    for (k, v) in &picked {
                        let path = dir.join(format!("{k}.schema.json"));
                        std::fs::write(&path, serde_json::to_string_pretty(v)? + "\n")?;
                        println!("{}", path.display());
                    }
                }
                None if picked.len() == 1 => {
                    println!("{}", serde_json::to_string_pretty(&picked[0].1)?);
                }
                None => {
                    let map: serde_json::Map<String, serde_json::Value> = picked
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), v))
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&map)?);
                }
            }
        }
        Some(Command::Index { command }) => match command {
            IndexCmd::Build { json } => {
                cli_index::run_index_build(&workspace_root, json).await?;
            }
            IndexCmd::Show { json } => {
                cli_index::run_index_show(&workspace_root, json).await?;
            }
        },
        Some(Command::Worktrees { command }) => match command {
            WorktreesCmd::List { json } => {
                list_worktrees(&workspace_root, json)?;
            }
            WorktreesCmd::Prune { json } => {
                prune_worktrees(&workspace_root, json)?;
            }
            WorktreesCmd::Merge {
                session_id,
                base,
                json,
            } => {
                merge_worktree(&workspace_root, &session_id, base.as_deref(), json)?;
            }
        },
        Some(Command::Autoresearch { command }) => match command {
            AutoresearchCmd::Once { program, workspace } => {
                let ws = workspace.unwrap_or_else(|| workspace_root.clone());
                autoresearch_once(program, ws).await?;
            }
        },
        Some(Command::Login {
            provider: Some(provider),
        }) => {
            oauth_login::login(provider).await?;
        }
        Some(Command::Login { provider: None }) => {
            crate::tui::onboarding::run_onboarding(config.clone()).await?;
            println!("Signed in — run `dcode-ai` to start.");
        }
        Some(Command::Logout { provider }) => {
            dcode_ai_common::provider_runtime::forget_claude_signin();
            oauth_login::logout(provider)?;
        }
        Some(Command::Auth) => {
            oauth_login::show_auth_status()?;
        }
        Some(Command::Teams { command }) => match command {
            SlackCmd::Setup => dcode_ai_cli::teams::setup().await?,
            SlackCmd::Serve => {
                let Some(cfg) = dcode_ai_cli::teams::TeamsConfig::load() else {
                    anyhow::bail!("run `dcode-ai teams setup` first");
                };
                let report: dcode_ai_cli::slack::Report =
                    std::sync::Arc::new(|s: String| eprintln!("[teams] {s}"));
                dcode_ai_cli::teams::serve(cfg, workspace_root.clone(), report)
                    .await
                    .map_err(|e| anyhow::anyhow!(e))?;
            }
        },
        Some(Command::HostRun {
            id,
            cols,
            rows,
            args,
        }) => {
            #[cfg(unix)]
            {
                let exe = std::env::current_exe()?;
                let cwd = std::env::current_dir()?;
                let code = tokio::task::spawn_blocking(move || {
                    dcode_ai_cli::host::run(&id, &exe, &args, &cwd, (cols, rows))
                })
                .await??;
                std::process::exit(code);
            }
            #[cfg(not(unix))]
            {
                let _ = (id, cols, rows, args);
                anyhow::bail!("background sessions need Linux or macOS for now");
            }
        }
        Some(Command::Bg { command }) => {
            #[cfg(unix)]
            match command.unwrap_or(BgCmd::List) {
                BgCmd::List => {
                    let all = dcode_ai_cli::host::list();
                    if all.is_empty() {
                        println!("No sessions running in the background.");
                    }
                    for h in all {
                        println!(
                            "{}  {}  since {}{}",
                            h.id,
                            h.cwd.display(),
                            h.started
                                .to_zoned_datetime(jiff::tz::TimeZone::system())
                                .strftime("%a %H:%M"),
                            if h.args.is_empty() {
                                String::new()
                            } else {
                                format!("  ({})", h.args.join(" "))
                            }
                        );
                    }
                }
                BgCmd::Attach { id } => {
                    let cwd = std::env::current_dir()?;
                    let id = match id {
                        Some(id) => id,
                        None => dcode_ai_cli::host::here(&cwd)
                            .first()
                            .or(dcode_ai_cli::host::list().first())
                            .map(|h| h.id.clone())
                            .ok_or_else(|| {
                                anyhow::anyhow!("no sessions running in the background")
                            })?,
                    };
                    return finish_attach(&id);
                }
                BgCmd::Kill { id } => {
                    if dcode_ai_cli::host::kill(&id) {
                        println!("Stopped {id}.");
                    } else {
                        anyhow::bail!("no background session {id}");
                    }
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                println!("Background sessions need Linux or macOS for now.");
            }
        }
        Some(Command::Slack { command }) => match command {
            SlackCmd::Setup => dcode_ai_cli::slack::setup().await?,
            SlackCmd::Serve => {
                let Some(cfg) = dcode_ai_cli::slack::SlackConfig::load() else {
                    anyhow::bail!("run `dcode-ai slack setup` first");
                };
                let report: dcode_ai_cli::slack::Report =
                    std::sync::Arc::new(|s: String| eprintln!("[slack] {s}"));
                dcode_ai_cli::slack::serve(cfg, workspace_root.clone(), report)
                    .await
                    .map_err(|e| anyhow::anyhow!(e))?;
            }
        },
        Some(Command::Replay {
            session,
            gif,
            play,
            speed,
        }) => {
            let sessions = workspace_root.join(&config.session.history_dir);
            let Some(id) = session.or_else(|| dcode_ai_cli::replay::latest_session(&sessions))
            else {
                anyhow::bail!("no sessions in {}", sessions.display());
            };
            let opts = dcode_ai_cli::replay::Options {
                speed,
                title: format!("dcode-ai · {id}"),
                ..Default::default()
            };
            let (cast, gif_path, note) =
                dcode_ai_cli::replay::write(&workspace_root, &sessions, &id, &opts, gif)?;
            if play {
                dcode_ai_cli::replay::play(&cast, 1.0)?;
            }
            println!("recording: {}", cast.display());
            if let Some(g) = gif_path {
                println!("gif: {}", g.display());
            }
            if let Some(n) = note {
                println!("{n}");
            }
        }
        None => {
            // --pipe mode: read prompt from stdin, print response, exit.
            if cli.pipe {
                let prompt = if let Some(p) = cli.prompt.as_deref() {
                    p.to_string()
                } else {
                    use std::io::Read;
                    let mut buf = String::new();
                    stdin()
                        .read_to_string(&mut buf)
                        .map_err(|e| anyhow::anyhow!("stdin: {e}"))?;
                    buf
                };
                if prompt.trim().is_empty() {
                    eprintln!("error: --pipe requires a prompt (via --prompt or stdin)");
                    std::process::exit(1);
                }
                run_one_shot(
                    config,
                    &workspace_root,
                    prompt.trim(),
                    OneShotOptions {
                        stream: StreamMode::Off,
                        json: cli.json,
                        safe: cli.safe,
                        session_id: cli.session_id,
                        orchestration_context: orchestration_context.clone(),
                        ..Default::default()
                    },
                )
                .await?;
                return Ok(());
            }
            let print_prompt = cli.prompt.clone().or_else(|| {
                (cli.input_format == headless::InputFormat::StreamJson).then(String::new)
            });
            if let Some(prompt) = print_prompt.as_deref() {
                if let Some(mode) = cli.permission_mode {
                    config.permissions.mode = mode.into();
                }
                if cli.run {
                    let ipc_approval = InteractiveIpcApprovalHandler::new();
                    let mut runtime = build_session_runtime(
                        config.clone(),
                        &workspace_root,
                        cli.safe,
                        true,
                        cli.session_id,
                        Some(ipc_approval.clone()),
                        orchestration_context.clone(),
                    )
                    .await
                    .map_err(anyhow::Error::msg)?;
                    if let Some(rx) = runtime.take_event_rx() {
                        let ipc_handle = runtime.take_ipc_handle();
                        let approval_pending = runtime.take_ipc_approval_pending();
                        let _stream_task = spawn_stream_task(
                            rx,
                            cli.stream,
                            runtime.event_log_path(),
                            ipc_handle,
                            approval_pending,
                            runtime.question_pending(),
                            None,
                        );
                        let _ = runtime.run_turn(prompt).await;
                        let mut repl = Repl::new(runtime, cli.safe, true);
                        repl.run().await?;
                    }
                } else {
                    // `--json` means one JSON result; output piped to another
                    // program gets just the answer (like `claude -p`). The
                    // live view is for a terminal.
                    let stream = if cli.json
                        || (matches!(cli.stream, StreamMode::Human) && !stdout().is_terminal())
                    {
                        StreamMode::Off
                    } else {
                        cli.stream
                    };
                    let resume = if cli.resume.is_some() || cli.continue_last {
                        Some(match cli.resume.clone().flatten() {
                            Some(id) => resolve_session_id(&config, &workspace_root, &id).await?,
                            None => latest_session_id(&config, &workspace_root).await?,
                        })
                    } else {
                        None
                    };
                    let schema = cli
                        .json_schema
                        .as_deref()
                        .map(headless::load_schema)
                        .transpose()
                        .map_err(anyhow::Error::msg)?;
                    let prompt = match cli.bestof {
                        Some(n) => format!(
                            "{}{prompt}",
                            headless::bestof_headless_prompt(
                                n as usize,
                                &cli.bestof_models,
                                cli.bestof_merge
                            )
                        ),
                        None if cli.dive => {
                            format!("{}{prompt}", dcode_ai_core::dive::DIVE_PROMPT)
                        }
                        None => prompt.to_string(),
                    };
                    run_one_shot(
                        config,
                        &workspace_root,
                        &prompt,
                        OneShotOptions {
                            stream,
                            json: cli.json,
                            safe: cli.safe,
                            session_id: cli.session_id,
                            orchestration_context: orchestration_context.clone(),
                            resume,
                            schema,
                            stream_input: cli.input_format == headless::InputFormat::StreamJson,
                        },
                    )
                    .await?;
                }
            } else {
                // OAuth-first onboarding: if active provider is not authenticated, open connect popup.
                let onboarding_ui = !cli.no_tui && matches!(cli.stream, StreamMode::Human);
                if onboarding_ui && should_open_oauth_onboarding(&config) {
                    config = crate::tui::onboarding::run_onboarding(config).await?;
                }

                if cli.resume.is_some() || cli.continue_last {
                    if let Some(mode) = cli.permission_mode {
                        config.permissions.mode = mode.into();
                    }
                    let session_id = match cli.resume.clone().flatten() {
                        Some(id) => resolve_session_id(&config, &workspace_root, &id).await?,
                        None => latest_session_id(&config, &workspace_root).await?,
                    };
                    resume_session(
                        config,
                        &workspace_root,
                        &session_id,
                        None,
                        cli.safe,
                        cli.stream,
                        cli.no_tui,
                    )
                    .await?;
                } else if cli.no_resume {
                    // Explicitly skip auto-resume; create a fresh session.
                    if cli.run {
                        eprintln!("[run-mode] interactive run profile enabled");
                    }
                    if let Some(mode) = cli.permission_mode {
                        config.permissions.mode = mode.into();
                    }
                    let use_tui = !cli.no_tui
                        && stdout().is_terminal()
                        && stdin().is_terminal()
                        && matches!(cli.stream, StreamMode::Human);
                    let approval_handler: Option<
                        std::sync::Arc<dyn dcode_ai_core::approval::ApprovalHandler>,
                    > = if use_tui {
                        None
                    } else {
                        Some(InteractiveIpcApprovalHandler::new())
                    };
                    if use_tui && cli.ask.is_none() {
                        startup_draft::start();
                    }
                    let built = build_interactive_runtime_or_pick_provider(
                        &mut config,
                        &workspace_root,
                        cli.safe,
                        cli.session_id,
                        approval_handler,
                        orchestration_context.clone(),
                        use_tui,
                    )
                    .await;
                    let draft = startup_draft::take();
                    let mut runtime = built?;
                    if !use_tui && let Some(rx) = runtime.take_event_rx() {
                        let ipc_handle = runtime.take_ipc_handle();
                        let approval_pending = runtime.take_ipc_approval_pending();
                        let _stream_task = spawn_stream_task(
                            rx,
                            cli.stream,
                            runtime.event_log_path(),
                            ipc_handle,
                            approval_pending,
                            runtime.question_pending(),
                            None,
                        );
                    }
                    let mut repl = Repl::new(runtime, cli.safe, cli.run);
                    repl.startup_prompt = cli.ask.clone();
                    repl.startup_draft = draft;
                    if use_tui {
                        repl.run_with_tui().await?;
                    } else {
                        repl.run().await?;
                    }
                } else {
                    if cli.run {
                        eprintln!("[run-mode] interactive run profile enabled");
                    }
                    if let Some(mode) = cli.permission_mode {
                        config.permissions.mode = mode.into();
                    }
                    let use_tui = !cli.no_tui
                        && stdout().is_terminal()
                        && stdin().is_terminal()
                        && matches!(cli.stream, StreamMode::Human);
                    let approval_handler: Option<
                        std::sync::Arc<dyn dcode_ai_core::approval::ApprovalHandler>,
                    > = if use_tui {
                        None
                    } else {
                        Some(InteractiveIpcApprovalHandler::new())
                    };
                    if use_tui && cli.ask.is_none() {
                        startup_draft::start();
                    }
                    let built = build_interactive_runtime_or_pick_provider(
                        &mut config,
                        &workspace_root,
                        cli.safe,
                        cli.session_id,
                        approval_handler,
                        orchestration_context.clone(),
                        use_tui,
                    )
                    .await;
                    let draft = startup_draft::take();
                    let mut runtime = built?;
                    if !use_tui && let Some(rx) = runtime.take_event_rx() {
                        let ipc_handle = runtime.take_ipc_handle();
                        let approval_pending = runtime.take_ipc_approval_pending();
                        let _stream_task = spawn_stream_task(
                            rx,
                            cli.stream,
                            runtime.event_log_path(),
                            ipc_handle,
                            approval_pending,
                            runtime.question_pending(),
                            None,
                        );
                    }
                    let mut repl = Repl::new(runtime, cli.safe, cli.run);
                    repl.startup_prompt = cli.ask.clone();
                    repl.startup_draft = draft;
                    if use_tui {
                        repl.run_with_tui().await?;
                    } else {
                        repl.run().await?;
                    }
                }
            }
        }
    }

    Ok(())
}

/// Build the interactive session runtime. When the configured provider can't
/// be constructed (missing or stale credentials — e.g. an expired gcloud ADC
/// login), fall back to the provider picker instead of exiting so the user can
/// choose any provider, then retry once with the updated config.
#[allow(clippy::too_many_arguments)]
async fn build_interactive_runtime_or_pick_provider(
    config: &mut DcodeAiConfig,
    workspace_root: &Path,
    safe: bool,
    session_id: Option<String>,
    approval_handler: Option<std::sync::Arc<dyn dcode_ai_core::approval::ApprovalHandler>>,
    orchestration_context: Option<OrchestrationContext>,
    onboarding_ui: bool,
) -> anyhow::Result<runner::SessionRuntime> {
    use dcode_ai_core::provider::ProviderError;

    let first = build_session_runtime(
        config.clone(),
        workspace_root,
        safe,
        true,
        session_id.clone(),
        approval_handler.clone(),
        orchestration_context.clone(),
    )
    .await;
    match first {
        Ok(runtime) => Ok(runtime),
        Err(err @ ProviderError::Configuration(_)) if onboarding_ui => {
            // The picker takes the keyboard now.
            startup_draft::stop();
            eprintln!("{err}");
            eprintln!("The configured provider is not ready — pick a provider to continue.");
            *config = crate::tui::onboarding::run_onboarding(config.clone()).await?;
            build_session_runtime(
                config.clone(),
                workspace_root,
                safe,
                true,
                session_id,
                approval_handler,
                orchestration_context,
            )
            .await
            .map_err(anyhow::Error::msg)
        }
        Err(err) => Err(anyhow::Error::msg(err)),
    }
}

#[derive(Default)]
struct OneShotOptions {
    stream: StreamMode,
    json: bool,
    safe: bool,
    session_id: Option<String>,
    orchestration_context: Option<OrchestrationContext>,
    /// Continue this saved session instead of starting one.
    resume: Option<String>,
    /// `--json-schema`: the answer must match it.
    schema: Option<serde_json::Value>,
    /// `--input-format stream-json`: turns come from stdin, one per line.
    stream_input: bool,
}

async fn run_one_shot(
    config: DcodeAiConfig,
    workspace_root: &Path,
    prompt: &str,
    opts: OneShotOptions,
) -> anyhow::Result<()> {
    let OneShotOptions {
        stream,
        json,
        safe,
        session_id,
        orchestration_context,
        resume,
        schema,
        stream_input,
    } = opts;
    let mut runtime = match &resume {
        Some(id) => {
            build_resumed_session_runtime(config.clone(), workspace_root, safe, false, id, None)
                .await
        }
        None => {
            build_session_runtime(
                config.clone(),
                workspace_root,
                safe,
                false,
                session_id,
                None,
                orchestration_context,
            )
            .await
        }
    }
    .map_err(anyhow::Error::msg)?;
    // A dive acts in the browser or on the desktop: load both tools now
    // instead of spending a model round trip on tool_search.
    if prompt.starts_with(dcode_ai_core::dive::DIVE_PROMPT) {
        runtime.activate_tool("browser");
        runtime.activate_tool("desktop");
    }
    let Some(rx) = runtime.take_event_rx() else {
        return Ok(());
    };
    let ipc_handle = runtime.take_ipc_handle();
    let approval_pending = runtime.take_ipc_approval_pending();
    let stream_task = spawn_stream_task(
        rx,
        stream,
        runtime.event_log_path(),
        ipc_handle,
        approval_pending,
        runtime.question_pending(),
        None,
    );
    let spawn_task = runtime.take_spawn_rx().map(|spawn_rx| {
        dcode_ai_runtime::supervisor::spawn_subagent_consumer(
            spawn_rx,
            runtime.session_id().to_string(),
            runtime.workspace_root().to_path_buf(),
            config.clone(),
            runtime.messages().to_vec(),
            None,
        )
    });

    let mut lines = if stream_input {
        use tokio::io::AsyncBufReadExt;
        Some(tokio::io::BufReader::new(tokio::io::stdin()).lines())
    } else {
        None
    };
    let mut first = Some(prompt.to_string()).filter(|p| !p.trim().is_empty());
    let outcome: anyhow::Result<()> = async {
        loop {
            // The next turn: the -p prompt first, then stdin lines.
            let text = if let Some(p) = first.take() {
                p
            } else if let Some(lines) = lines.as_mut() {
                match lines.next_line().await? {
                    None => break,
                    Some(line) => match headless::stream_input_text(&line) {
                        Ok(Some(t)) => t,
                        Ok(None) => continue,
                        Err(e) => anyhow::bail!("--input-format stream-json: {e}"),
                    },
                }
            } else {
                break;
            };
            let asked = match &schema {
                Some(s) => format!("{text}{}", headless::schema_instruction(s)),
                None => text,
            };
            let mut output = runtime
                .run_turn(&asked)
                .await
                .map_err(|e| anyhow::Error::msg(e.to_string()))?;
            let structured_output = match &schema {
                None => None,
                Some(s) => Some(match headless::structured(s, &output) {
                    Ok(v) => v,
                    Err(problem) => {
                        output = runtime
                            .run_turn(&headless::retry_prompt(&problem))
                            .await
                            .map_err(|e| anyhow::Error::msg(e.to_string()))?;
                        headless::structured(s, &output).map_err(|p| {
                            anyhow::anyhow!("the answer did not match --json-schema: {p}")
                        })?
                    }
                }),
            };
            if matches!(stream, StreamMode::Off) {
                if json {
                    print_json(
                        &RunCommandOutput {
                            session: runtime.snapshot(),
                            output,
                            end_reason: "completed",
                            structured_output,
                            refused: runtime.refused(),
                        },
                        false,
                    )?;
                } else if let Some(v) = structured_output {
                    println!("{v}");
                } else {
                    println!("{output}");
                }
            } else if let Some(v) = structured_output {
                println!();
                println!("{v}");
            }
            if lines.is_none() {
                break;
            }
        }
        Ok(())
    }
    .await;
    let refused = runtime.refused();
    if !refused.is_empty() {
        eprintln!("Not done, needs your approval:");
        for r in &refused {
            eprintln!("  - {r}");
        }
    }
    match &outcome {
        Ok(()) => {
            runtime.finish(EndReason::Completed).await;
            if !matches!(stream, StreamMode::Off) {
                println!();
                eprintln!("[session] {}", runtime.session_id());
            }
        }
        Err(_) => runtime.finish(EndReason::Error).await,
    }
    stream_task.abort();
    if let Some(st) = spawn_task {
        st.abort();
    }
    outcome
}

async fn run_service_session(
    config: DcodeAiConfig,
    workspace_root: &Path,
    initial_prompt: Option<String>,
    stream: StreamMode,
    safe: bool,
    session_id: Option<String>,
    orchestration_context: Option<OrchestrationContext>,
) -> anyhow::Result<()> {
    let _ = stream;
    dcode_ai_runtime::service::run_service_session(
        dcode_ai_runtime::service::ServiceSessionRequest {
            config,
            workspace_root: workspace_root.to_path_buf(),
            safe_mode: safe,
            initial_prompt,
            orchestration_context,
            kind: dcode_ai_runtime::service::ServiceSessionKind::New { session_id },
        },
    )
    .await
    .map_err(anyhow::Error::msg)
}

/// `~/x` → `$HOME/x`.
fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => dcode_ai_common::config::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    }
}

/// Permission rules for `--allowed-tools` / `--disallowed-tools`: Claude
/// Code names (`Read`, `Edit`, `Bash(git:*)`), dcode-ai rules
/// (`execute_bash:cargo *`) or bare tool names (`read_file`).
fn cli_tool_rules(items: &[String]) -> Vec<String> {
    items
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .flat_map(|t| {
            let claude = dcode_ai_core::skills::allowed_tool_patterns(&[t.to_string()]);
            if !claude.is_empty() {
                claude
            } else if t.contains(':') {
                vec![t.to_string()]
            } else {
                vec![format!("{t}:*")]
            }
        })
        .collect()
}

async fn autoresearch_once(program: PathBuf, workspace: PathBuf) -> anyhow::Result<()> {
    use dcode_ai_autoresearch::experiment::{ExperimentConfig, ExperimentRunner};
    use dcode_ai_autoresearch::metric_parser::MetricParser;
    use dcode_ai_autoresearch::program::ResearchProgram;

    let prog = ResearchProgram::from_file(&program).map_err(|e| anyhow::anyhow!("{e}"))?;
    let shell_cmd = prog
        .metric_command
        .command
        .trim()
        .trim_matches('`')
        .trim()
        .replace('\n', " ");
    if shell_cmd.is_empty() {
        anyhow::bail!("research program has an empty metric cmd/command");
    }

    println!("workspace: {}", workspace.display());
    println!("program:   {}", program.display());
    println!("metric:    regex {:?}", prog.metric_command.parse_regex);
    println!("running:   sh -c {}", shell_cmd);

    let cfg = ExperimentConfig {
        working_dir: workspace,
        command: "sh".into(),
        args: vec!["-c".into(), shell_cmd.to_string()],
        time_budget_seconds: prog.time_budget_seconds,
        log_file: None,
        memory_limit_gb: prog.max_memory_gb,
        kill_timeout_factor: 2,
    };
    let runner = ExperimentRunner::new(cfg);
    let output = runner
        .run_with_description("dcode-ai autoresearch once".into())
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let parser = MetricParser::new();
    let metric = parser
        .extract_with_regex(&output.output, &prog.metric_command.parse_regex)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "could not parse metric with regex {:?} from output (first 800 chars):\n{}",
                prog.metric_command.parse_regex,
                output.output.chars().take(800).collect::<String>()
            )
        })?;

    println!("\n---");
    println!("metric value: {metric}");
    println!("experiment status: {:?}", output.status);
    println!("---");
    Ok(())
}

fn workspace_memory_store(config: &DcodeAiConfig, workspace_root: &Path) -> MemoryStore {
    if config.memory.file_path.is_absolute() {
        MemoryStore::new(config.memory.file_path.clone())
    } else {
        MemoryStore::new(workspace_root.join(&config.memory.file_path))
    }
}

#[derive(serde::Serialize)]
struct RunCommandOutput {
    session: SessionSnapshot,
    output: String,
    end_reason: &'static str,
    /// `--json-schema`: the answer as checked JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    structured_output: Option<serde_json::Value>,
    /// `--unattended`: what was not done because it needs approval.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    refused: Vec<String>,
}

#[derive(serde::Serialize)]
struct SpawnCommandOutput {
    session_id: String,
    pid: u32,
    status_path: PathBuf,
    event_log_path: PathBuf,
    spawn_log_path: PathBuf,
    socket_path: PathBuf,
    permission_mode: String,
    safe_mode: bool,
}

#[derive(serde::Serialize)]
struct SessionListOutput {
    sessions: Vec<SessionSnapshot>,
    unreadable: Vec<String>,
    /// `--search`: session id → the text around the match, for sessions
    /// found by what they said.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    matches: std::collections::BTreeMap<String, String>,
}

#[derive(serde::Serialize)]
struct CancelCommandOutput {
    session: SessionSnapshot,
    cancelled: bool,
}

#[derive(serde::Serialize)]
struct CommandErrorOutput<'a> {
    error: CommandErrorBody<'a>,
}

#[derive(serde::Serialize)]
struct CommandErrorBody<'a> {
    code: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<&'a str>,
}

#[derive(serde::Serialize)]
struct WorktreeListOutput {
    worktrees: Vec<WorktreeCommandEntry>,
}

#[derive(serde::Serialize)]
struct WorktreePruneOutput {
    pruned: bool,
    worktrees: Vec<WorktreeCommandEntry>,
}

#[derive(serde::Serialize)]
struct WorktreeMergeOutput {
    session_id: String,
    branch_name: String,
    base_branch: String,
    merged: bool,
}

#[derive(serde::Serialize)]
struct WorktreeCommandEntry {
    session_id: String,
    branch_name: String,
    base_branch: String,
    worktree_path: PathBuf,
    changed_files: usize,
    ahead: usize,
    behind: usize,
}

#[derive(serde::Serialize)]
struct SkillOutput {
    name: String,
    command: String,
    description: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
    context: String,
    source: String,
    directory: PathBuf,
}

#[derive(serde::Serialize)]
struct ModelCatalogOutput {
    default_provider: String,
    default_model: String,
    source: &'static str,
    active_provider_models: Vec<String>,
    provider_models: Vec<ProviderModelOutput>,
    aliases: std::collections::BTreeMap<String, String>,
    thinking_enabled: bool,
    thinking_budget: u32,
}

#[derive(serde::Serialize)]
struct DoctorOutput {
    binary_name: String,
    binary_version: String,
    binary_path: Option<PathBuf>,
    platform: String,
    runtime_socket_dir: PathBuf,
    checksum_tool: Option<String>,
    provider: String,
    default_model: String,
    providers: Vec<ProviderDoctorStatus>,
    /// Certificates trusted besides the system's.
    #[serde(skip_serializing_if = "Option::is_none")]
    ca_bundle: Option<String>,
    /// Live probe results; only populated by `doctor --check`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    provider_health: Vec<ProviderHealth>,
    mcp_server_count: usize,
    skill_count: usize,
    memory_path: PathBuf,
}

#[derive(serde::Serialize)]
struct ProviderHealth {
    provider: String,
    status: String,
}

#[derive(serde::Serialize)]
struct ProviderModelOutput {
    provider: String,
    model: String,
    base_url: String,
    selected: bool,
}

#[derive(serde::Serialize)]
struct ProviderDoctorStatus {
    provider: String,
    selected: bool,
    api_key_present: bool,
    api_key_env: String,
    model: String,
    base_url: String,
}

fn print_json<T: serde::Serialize>(value: &T, pretty: bool) -> anyhow::Result<()> {
    let rendered = if pretty {
        serde_json::to_string_pretty(value)?
    } else {
        serde_json::to_string(value)?
    };
    println!("{rendered}");
    Ok(())
}

fn print_command_error_json(
    code: &str,
    message: &str,
    session_id: Option<&str>,
) -> anyhow::Result<()> {
    print_json(
        &CommandErrorOutput {
            error: CommandErrorBody {
                code,
                message,
                session_id,
            },
        },
        false,
    )
}

pub(crate) fn default_provider_ready(config: &DcodeAiConfig) -> bool {
    let provider = config.provider.default;
    if config.provider.api_key_present_for(provider) {
        return true;
    }
    let store = AuthStore::load().unwrap_or_default();
    match provider {
        ProviderKind::Copilot => store.copilot.is_some(),
        ProviderKind::Anthropic => {
            store.anthropic.is_some() || anthropic_signed_in(&config.provider.anthropic)
        }
        // Nothing to sign in to; a missing server is reported when used.
        ProviderKind::Local => true,
        ProviderKind::Codex => dcode_ai_core::provider::codex::signed_in(),
        ProviderKind::OpenRouter => {
            dcode_ai_core::provider::openrouter::api_key(&config.provider.openrouter).is_some()
        }
    }
}

fn should_open_oauth_onboarding(config: &DcodeAiConfig) -> bool {
    if default_provider_ready(config) {
        return false;
    }

    runtime_provider_from_auth(&AuthStore::load().unwrap_or_default()).is_none()
}

#[derive(Debug, clap::Subcommand)]
enum SessionShareCommand {
    /// Write a session to one file, secrets masked
    Export {
        session_id: String,
        /// Output file (default: <session-id>.dcode-session)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Add an exported session to this workspace
    Import { file: PathBuf },
}

/// Whether `command` may call a model (and so needs the provider settled).
fn uses_model(command: Option<&Command>) -> bool {
    !matches!(
        command,
        Some(
            Command::Sessions { .. }
                | Command::Logs { .. }
                | Command::Attach { .. }
                | Command::Bg { .. }
                | Command::Remote { .. }
                | Command::Session { .. }
                | Command::Join { .. }
                | Command::Hook { .. }
                | Command::Relay { .. }
                | Command::Fix { .. }
                | Command::Status { .. }
                | Command::Cancel { .. }
                | Command::Skills { .. }
                | Command::Policy { .. }
                | Command::Plugin { .. }
                | Command::Setup(_)
                | Command::Update { .. }
                | Command::Askpass { .. }
                | Command::Mcp { .. }
                | Command::Dive { .. }
                | Command::Desktop { .. }
                | Command::Memory { .. }
                | Command::Completion { .. }
                | Command::Schema { .. }
                | Command::Index { .. }
                | Command::Worktrees { .. }
                | Command::Logout { .. }
        )
    )
}

fn apply_logged_provider_preference(config: &mut DcodeAiConfig) {
    // An explicit DCODE_AI_DEFAULT_PROVIDER is the strongest signal there is:
    // the user typed it for this invocation. Never let a remembered login
    // silently redirect the run to a different provider.
    if std::env::var("DCODE_AI_DEFAULT_PROVIDER").is_ok_and(|v| !v.trim().is_empty()) {
        return;
    }

    // A credential configured for the default provider wins over login history.
    if config.provider.api_key_present_for(config.provider.default) {
        return;
    }
    // The saved provider is the user's last choice (`/model`, `/provider`
    // save it); keep it whenever it can run. Login history only picks a
    // provider when the saved one is not usable.
    if default_provider_ready(config) {
        return;
    }

    let store = AuthStore::load().unwrap_or_default();
    match store.preferred_provider {
        Some(LoggedProvider::Anthropic)
            if store.anthropic.is_some()
                || anthropic_backend_available(&config.provider.anthropic) =>
        {
            config.set_default_provider(ProviderKind::Anthropic);
        }
        Some(LoggedProvider::Copilot) if store.copilot.is_some() => {
            config.set_default_provider(ProviderKind::Copilot);
        }
        Some(LoggedProvider::Codex) if dcode_ai_core::provider::codex::signed_in() => {
            config.set_default_provider(ProviderKind::Codex);
        }
        Some(LoggedProvider::OpenRouter)
            if store
                .openrouter
                .as_ref()
                .is_some_and(dcode_ai_common::auth::OpenRouterAuth::signed_in) =>
        {
            config.set_default_provider(ProviderKind::OpenRouter);
        }
        _ => {
            if !default_provider_ready(config) && store.copilot.is_some() {
                config.set_default_provider(ProviderKind::Copilot);
            }
        }
    }
}

fn runtime_provider_from_auth(store: &AuthStore) -> Option<ProviderKind> {
    let claude_available = store.anthropic.is_some()
        || dcode_ai_common::provider_runtime::has_claude_cli()
        || dcode_ai_common::provider_runtime::has_ant_cli();
    match store.preferred_provider {
        Some(LoggedProvider::Anthropic) if claude_available => Some(ProviderKind::Anthropic),
        Some(LoggedProvider::Copilot) if store.copilot.is_some() => Some(ProviderKind::Copilot),
        Some(LoggedProvider::Codex)
            if store
                .codex
                .as_ref()
                .is_some_and(dcode_ai_common::auth::CodexAuth::signed_in) =>
        {
            Some(ProviderKind::Codex)
        }
        Some(LoggedProvider::OpenRouter)
            if store
                .openrouter
                .as_ref()
                .is_some_and(dcode_ai_common::auth::OpenRouterAuth::signed_in) =>
        {
            Some(ProviderKind::OpenRouter)
        }
        _ if store.copilot.is_some() => Some(ProviderKind::Copilot),
        _ if store.anthropic.is_some() => Some(ProviderKind::Anthropic),
        _ => None,
    }
}

fn classify_exit_code(error: &anyhow::Error) -> ExitCode {
    const EXIT_CONFIGURATION: u8 = 10;
    const EXIT_RUNTIME: u8 = 11;
    const EXIT_APPROVAL: u8 = 13;
    const EXIT_CANCELLED: u8 = 130;

    let mut combined = String::new();
    for (idx, cause) in error.chain().enumerate() {
        if idx > 0 {
            combined.push_str(" | ");
        }
        combined.push_str(&cause.to_string().to_ascii_lowercase());
    }

    let code = if combined.contains("requires approval in headless mode")
        || combined.contains("requires approval; request was denied")
        || combined.contains("denied by policy")
    {
        EXIT_APPROVAL
    } else if combined.contains("run cancelled") {
        EXIT_CANCELLED
    } else if combined.contains("not signed in")
        || combined.contains("missing anthropic api key")
        || combined.contains("failed to parse config file")
        || combined.contains("unable to determine the home directory")
        || combined.contains("invalid workspace root")
    {
        EXIT_CONFIGURATION
    } else if combined.contains("provider")
        || combined.contains("tool `")
        || combined.contains("empty response")
        || combined.contains("turn budget exceeded")
    {
        EXIT_RUNTIME
    } else {
        1
    };

    ExitCode::from(code)
}

/// Folder trust (`dcode_ai_common::trust`): asked once per folder whose own
/// files would run commands or skip approval. Returns `true` when refused
/// (the config must be loaded again, without them).
fn ask_folder_trust(folder: &std::path::Path) -> bool {
    use dcode_ai_common::{folders, trust};
    use std::io::Write as _;
    if folders::trust_for(folder).is_some() {
        return false;
    }
    let risks = trust::folder_risks(folder);
    if risks.is_empty() {
        return false;
    }
    let mut err = std::io::stderr();
    let _ = writeln!(
        err,
        "\n  This folder's own settings would run commands on your computer:\n"
    );
    for r in risks.iter().take(12) {
        let _ = writeln!(err, "    • {}  ({})", r.what, r.file);
    }
    if risks.len() > 12 {
        let _ = writeln!(err, "    • … and {} more", risks.len() - 12);
    }
    let _ = write!(
        err,
        "\n  Only trust folders whose files you know (a cloned repository can contain these).\n  Trust {}? [y/N] ",
        folder.display()
    );
    let _ = err.flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    let yes = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    if let Err(e) = folders::remember_trust(folder, Some(yes)) {
        tracing::warn!("couldn't save the folder trust answer: {e}");
    }
    if !yes {
        let _ = writeln!(
            err,
            "  Starting without this folder's hooks, MCP servers, status line and permission rules — `/trust on` allows them.\n"
        );
    }
    !yes
}

#[cfg(test)]
mod tests {
    #[test]
    fn cli_tool_rules_accept_claude_and_dcode_names() {
        let rules = cli_tool_rules(&[
            "Read".into(),
            "Bash(git:*)".into(),
            "execute_bash:cargo test*".into(),
            "mcp__many__weather_lookup".into(),
            " ".into(),
        ]);
        assert_eq!(
            rules,
            vec![
                "read_file:*",
                "execute_bash:git*",
                "execute_bash:cargo test*",
                "mcp__many__weather_lookup:*",
            ]
        );
    }

    #[test]
    fn session_ids_resolve_by_suffix() {
        let ids = vec![
            "session-1791887456044093-0".to_string(),
            "session-1791887456099999-0".to_string(),
        ];
        assert_eq!(
            super::pick_session_id(&ids, "56044093").unwrap(),
            "session-1791887456044093-0"
        );
        assert!(super::pick_session_id(&ids, "1791887456").is_err());
        assert!(super::pick_session_id(&ids, "nope").is_err());
    }

    use super::*;

    #[test]
    fn parses_top_level_run_mode() {
        let cli = Cli::try_parse_from(["dcode-ai", "--run"]).expect("should parse run mode");
        assert!(cli.run);
        assert!(cli.command.is_none());
    }

    #[test]
    fn parses_run_subcommand_model_override() {
        let cli = Cli::try_parse_from([
            "dcode-ai",
            "run",
            "--prompt",
            "hello",
            "--model",
            "claude-3-7-sonnet-latest",
        ])
        .expect("should parse run subcommand");

        match cli.command {
            Some(Command::Run { model, .. }) => {
                assert_eq!(model.as_deref(), Some("claude-3-7-sonnet-latest"));
            }
            _ => panic!("expected run subcommand"),
        }
    }

    #[test]
    fn parses_worktrees_merge_base_override() {
        let cli = Cli::try_parse_from([
            "dcode-ai",
            "worktrees",
            "merge",
            "session-123",
            "--base",
            "main",
            "--json",
        ])
        .expect("should parse worktrees merge");

        match cli.command {
            Some(Command::Worktrees {
                command:
                    WorktreesCmd::Merge {
                        session_id,
                        base,
                        json,
                    },
            }) => {
                assert_eq!(session_id, "session-123");
                assert_eq!(base.as_deref(), Some("main"));
                assert!(json);
            }
            _ => panic!("expected worktrees merge subcommand"),
        }
    }
}
