//! Slash commands for TUI menu and Reedline completion (single source of truth).

pub const SLASH_COMMANDS: &[&str] = &[
    "/help",
    "/keymaps",
    "/keymap",
    "/status",
    "/context",
    "/session-name",
    "/rename",
    "/usage",
    "/delete",
    "/fork",
    "/side",
    "/back",
    "/btw",
    "/office",
    "/timeline",
    "/auto",
    "/workflows",
    "/sidekick",
    "/diagram",
    "/talk",
    "/standup",
    "/slack",
    "/teams",
    "/detach",
    "/files",
    "/watch",
    "/invite",
    "/chat",
    "/todo",
    "/board",
    "/people",
    "/kick",
    "/call",
    "/mute",
    "/hangup",
    "/handoff",
    "/sounds",
    "/speak",
    "/approve",
    "/agent",
    "/plan",
    "/grill",
    "/goals",
    "/review",
    "/fix",
    "/test",
    "/skills",
    "/memory",
    "/compact",
    "/compact --preview",
    "/models",
    "/mcp",
    "/agents",
    "/logs",
    "/attach",
    "/image",
    "/config",
    "/connect",
    "/doctor",
    "/provider",
    "/login",
    "/logout",
    "/auth",
    "/editor",
    "/set-editor",
    "/settings",
    "/theme",
    "/personality",
    "/statusline",
    "/title",
    "/raw",
    "/mention",
    "/hooks",
    "/permissions",
    "/permission-bypass",
    "/sessions",
    "/resume",
    "/bashes",
    "/tasks",
    "/output-style",
    "/release-notes",
    "/vim",
    "/trust",
    "/terminal-setup",
    "/project-config",
    "/browser",
    "/app",
    "/schedule",
    "/fleet",
    "/tour",
    "/replay",
    "/record",
    "/video",
    "/second-opinion",
    "/add-dir",
    "/todos",
    "/sessions-clean",
    "/init",
    "/ide",
    "/import",
    "/feedback",
    "/bugreport",
    "/budget",
    "/pin",
    "/recap",
    "/pins",
    "/unpin",
    "/new",
    "/export",
    "/share",
    "/thinking",
    "/stop",
    "/run-bg",
    "/ps",
    "/input",
    "/exit",
    "/quit",
    "/q",
    "/clear",
    "/clear --keep-context",
    "/undo",
    "/rewind",
    "/checkpoint",
    "/move",
    "/plugins",
    "/setup",
    "/update",
    "/restart",
    "/goal",
    "/reload",
    "/verify",
    "/security-review",
    "/pr-comments",
    "/redo",
    "/diff",
    "/copy",
    "/transcript",
    "/dashboard",
    "/split",
    "/term",
    "/queue",
    "/cost",
    "/stats",
    "/insights",
    "/loop",
    "/bestof",
    "/dive",
    "/focus",
    "/brief",
    "/color",
    "/motion",
    "/subtask",
    "/advisor",
    "/autofix-pr",
    "/auto-mode-setup",
    "/team-onboarding",
    "/skill-doctor",
    "/auto-answer",
    "/retry",
    "/run",
    "/web",
    "/commit",
    "/map",
    "/history",
    "/cd",
    "/effort",
    "/project",
    "/project add",
    "/project list",
    "/project switch",
];

/// One-line description for a slash command, shown in the popup (Codex-style
/// `/command - description`). Falls back to empty for unknown commands.
pub fn slash_command_description(command: &str) -> &'static str {
    match command {
        "/help" => "show interactive help",
        "/keymaps" => "show keyboard shortcuts",
        "/keymap" => "bind a custom key to a global action",
        "/status" => "session config + token usage",
        "/context" => "session context with recent turns",
        "/session-name" => "show or set the session name",
        "/rename" => "rename the current session",
        "/usage" => "token usage, cost, and context gauge",
        "/delete" => "delete this session and start fresh",
        "/fork" => "fork the conversation into a new session",
        "/side" => "start an ephemeral side conversation (/side end to return)",
        "/back" => "leave a sub-agent's session: back to the session you switched from",
        "/btw" => "ask a quick side question without adding it to the conversation",
        "/talk" => {
            "talk to the agent (runs in the background; Esc stops): /talk (into the prompt) · /talk send · /talk loop (hands-free, it answers aloud) · /talk test (check the microphone)"
        }
        "/detach" => {
            "leave this session running in the background (`dcode-ai` in this folder brings it back)"
        }
        "/teams" => {
            "answer @dcode-ai questions about this project in Microsoft Teams (read-only): /teams on|off · set up with `dcode-ai teams setup`"
        }
        "/slack" => {
            "answer @dcode-ai questions about this project in Slack (read-only): /slack on|off · set up with `dcode-ai slack setup`"
        }
        "/standup" => {
            "turn your day into board cards and Jira comments: /standup voice (talk) · /standup <notes>"
        }
        "/diagram" => "view the Mermaid diagrams from replies drawn full screen (also Ctrl+])",
        "/workflows" => {
            "the session's workflows, live: stop or restart a task; /workflows save <name>, /workflows run <name> [changes]"
        }
        "/sidekick" => {
            "a read-only helper that looks at every turn's changes: /sidekick reviewer | tests | <what to watch for>, /sidekick stop [name]"
        }
        "/grill" => {
            "a second agent attacks the plan before any code is written: /grill, /grill <plan or task>"
        }
        "/auto" => "what ran without asking you, with undo for file changes",
        "/timeline" => {
            "scrub through the session step by step (Enter on your message: rewind there)"
        }
        "/files" => "files the agent read and edited this session (live in the dashboard: Alt+4)",
        "/watch" => {
            "a live read-only web page of this session to share: /watch, /watch lan, /watch stop"
        }
        "/invite" => {
            "let someone on another computer join with one line: /invite, /invite web, /invite relay <host:port>, /invite stop"
        }
        "/chat" => "chat with the people on this session (not sent to the agent): /chat <text>",
        "/todo" => "the shared to-do list the agent sees: /todo, /todo <text>, /todo done <n>",
        "/board" => {
            "the task board (kanban, Personal and Jira): /board, /board add [jira] <title>, /board work <KEY> [worktree], /board plan <goal>, /board run [n], /board jira <PROJECT> [me] [sprint], /board jira view|move|comment|log|get …, /board sync"
        }
        "/people" => "who is with this session: you, invited guests, joined terminals, watchers",
        "/kick" => "remove an invited guest: /kick <name>",
        "/call" => "talk with the people on this session (voice call over /invite)",
        "/mute" => "mute or unmute your microphone in the call",
        "/hangup" => "leave the voice call",
        "/handoff" => "hand this session to a teammate: /handoff <what's done, what's next>",
        "/sounds" => "a bell when a long turn finishes or dcode-ai needs you: /sounds on|off",
        "/speak" => "read the last reply aloud",
        "/terminal-setup" => "make Shift+Enter insert a newline in this terminal",
        "/browser" => {
            "the agent's web browser: status, doctor, use <auto|chrome|dsurf> (saved default), open [url], connect <port>, dsurf [tab], save [name] (recorded steps), close"
        }
        "/record" => {
            "the agent records itself doing something in the browser, then edits and narrates the video (zooms, highlights, privacy blur, voice, captions, chapters, music): /record [--stills] <what to show>"
        }
        "/video" => {
            "narrated videos: list · open [contact|preview|short] · edit <what to change> · preview · render · short (9:16) · script · voice (record your narration) · hear · note/notes/apply (review notes) · translate <language> · status · approve · publish (upload folders) · setup [voice]"
        }
        "/replay" => {
            "this session (or another) as a terminal recording to share: /replay [session-id] [--gif] [--speed N]"
        }
        "/tour" => "a guided tour of this codebase for a newcomer: /tour [area or question]",
        "/fleet" => {
            "split a task into parallel sub-agents (each in its own worktree), merge as they finish: /fleet [n] <task> · /fleet board (what the agents posted)"
        }
        "/schedule" => {
            "run a prompt on a schedule: /schedule add \"weekdays 09:00\" [--auto] <what to do> · list · run|pause|resume|rm <n>"
        }
        "/app" => {
            "drive a desktop app (VS Code, Slack, Teams, Outlook, Postman…): /app open <name|path> [--new], connect <name> <port>, list, close"
        }
        "/project-config" => {
            "shared project settings (.dcode.toml): save the model or mode for the team"
        }
        "/approve" => "allow the most recently requested tool for this session",
        "/agent" => "switch the active agent profile",
        "/plan" => "plan mode (read-only); /plan <task> plans that task",
        "/goals" => "show the agent's current task plan (goal tracking)",
        "/review" => "review current changes for issues",
        "/fix" => "diagnose and fix an issue",
        "/test" => "run tests / validation",
        "/skills" => "browse and use skills",
        "/memory" => "view or edit persistent memory",
        "/compact" => "summarize context to free tokens",
        "/compact --preview" => "preview the compaction summary",
        "/models" => "browse and select a model",
        "/mcp" => "MCP servers: /mcp (panel) · /mcp test <server> · /mcp reconnect <server>",
        "/agents" => {
            "agents dcode-ai can delegate to: /agents · /agents <name> (its file) · /agents new · /agents running (this session's sub-agents)"
        }
        "/logs" => "show session event log",
        "/attach" => "attach a file or image",
        "/image" => "stage an image for the next message",
        "/config" => "show effective configuration",
        "/connect" => "connect an LLM provider",
        "/doctor" => "diagnose setup problems",
        "/provider" => "switch or connect a provider",
        "/login" => "log in to a provider (OAuth)",
        "/logout" => "log out of a provider",
        "/auth" => "show auth/login status",
        "/editor" => "open the external editor",
        "/set-editor" => "set the external editor command",
        "/settings" => "show workspace settings",
        "/theme" => "choose a color theme",
        "/personality" => "set the assistant's communication style",
        "/statusline" => "toggle which items show in the status bar",
        "/title" => "set the terminal window title",
        "/raw" => "raw scrollback view for copy",
        "/mention" => "mention a file with @",
        "/hooks" => "view configured lifecycle hooks",
        "/permissions" => "choose the permission mode",
        "/permission-bypass" => "toggle bypass-permissions mode",
        "/sessions" => "browse and resume saved sessions",
        "/resume" => "resume a conversation (picker, or /resume <id>)",
        "/bashes" => "background shells the agent started (/bashes kill <id>)",
        "/tasks" => {
            "everything running: shells, jobs, sub-agents, schedules, goal (/tasks stop <ref>)"
        }
        "/output-style" => "how replies are written: default, explanatory, learning, custom",
        "/release-notes" => "what's new in this version",
        "/vim" => "toggle vim keys in the prompt (Esc NORMAL, i INSERT)",
        "/trust" => "may this folder's hooks, MCP servers and rules run? (/trust on|off|reset)",
        "/second-opinion" => "a model from another family reviews your uncommitted changes",
        "/add-dir" => "let dcode-ai work in another folder too (/add-dir <path>)",
        "/todos" => "the agent's current task list",
        "/sessions-clean" => "delete empty saved sessions",
        "/init" => "create .dcode.toml + instructions + AGENTS.md",
        "/ide" => "pull editor selection/open files into context",
        "/import" => {
            "bring in Cursor rules, GEMINI.md and Codex / Gemini / Cursor MCP servers: /import shows, /import apply adds · /import chats"
        }
        "/feedback" => {
            "bug report or feature request (prefilled GitHub issue), rate the last reply good/bad (kept locally), security report; /feedback list"
        }
        "/recap" => {
            "today in a card (and a short video): commits, lines, sessions, tokens, streaks and achievements — opens the picture; --inline shows it here"
        }
        "/pin" => "keep a fact word for word through every compaction: /pin <fact>",
        "/pins" => "the pinned facts",
        "/unpin" => "drop a pinned fact: /unpin <n>",
        "/budget" => {
            "a cost budget for this session: /budget <usd> · /budget off — at 80% a heads-up, at 100% it asks before going on"
        }
        "/bugreport" => {
            "one file for a bug report: version, crash, log, config and events (secrets masked)"
        }
        "/new" => "start a new chat",
        "/export" => "save the conversation as Markdown (secrets masked); /export copy copies it",
        "/share" => "share the conversation as a secret GitHub gist (secrets masked)",
        "/thinking" => "toggle extended thinking",
        "/stop" => "cancel the turn / stop a background job",
        "/run-bg" => "run a shell command in the background",
        "/ps" => "list background jobs",
        "/input" => "send a line (e.g. a password) to an interactive session",
        "/exit" | "/quit" | "/q" => "exit dcode-ai",
        "/clear" => "clear the screen and start fresh",
        "/clear --keep-context" => "clear the screen, keep context",
        "/undo" => "undo the last turn",
        "/verify" => "read-only verifier reviews uncommitted changes and runs checks",
        "/security-review" => "security review of pending changes (or the branch vs its base)",
        "/pr-comments" => "fetch the PR's review comments (gh) and summarize what to change",
        "/reload" => "reload MCP servers, hooks and commands from config and plugins",
        "/restart" => "restart dcode-ai (e.g. after an update) and continue this conversation",
        "/plugins" => {
            "list plugins; /plugins install <folder | owner/repo | git URL> · enable|disable <name>"
        }
        "/goal" => {
            "keep working across turns until an objective is done: /goal <objective> [--budget N] · pause · resume · clear"
        }
        "/update" => "install the latest dcode-ai release (/update --check to only look)",
        "/setup" => "starter packs: /setup lists them, /setup <id>… installs (roles, languages)",
        "/rewind" => "restore code and/or conversation to an earlier message (Esc Esc)",
        "/move" => {
            "carry this session to another computer: /move [file] writes it, /move import <file> there, then /resume"
        }
        "/checkpoint" => {
            "named snapshots of the whole working tree: /checkpoint [name] · list · restore <n> · drop <n>"
        }
        "/redo" => "redo the last undone turn",
        "/diff" => "show git diff (incl. untracked)",
        "/copy" => {
            "copy the last response as markdown (/copy code: the newest code block · /copy link: the newest link)"
        }
        "/transcript" => "full-screen transcript (scroll/expand)",
        "/dashboard" => "toggle the full-screen dashboard (Ctrl+\\)",
        "/split" => {
            "panes beside the conversation: /split [right|below|next|show|term|close] (Alt+\\, Alt+-, Alt+O, Alt+A, Alt+W)"
        }
        "/term" | "/terminal" => {
            "a shell in a pane beside the conversation (Alt+T shows / hides it, the shell keeps running) · Alt+O leaves it, Alt+W ends it"
        }
        "/queue" => {
            "messages typed during a turn: list · drop <n> · clear (works while the agent runs)"
        }
        "/cost" => {
            "token cost for this session · /cost today|week|month: history with cache hits and sub-agents"
        }
        "/stats" => "session statistics",
        "/insights" => {
            "what the agent did here: tool calls, failures, slowest tools, cost by model, cache hits (/insights session: this one)"
        }
        "/loop" => {
            "run a prompt again and again: /loop 5m <prompt> (fixed) · /loop <prompt> (it picks when) · /loop stop"
        }
        "/focus" | "/brief" => {
            "show only your prompts and the replies (hide tool calls, thinking, notes) · again to show all"
        }
        "/motion" => "animations on or off (off suits screen readers): /motion [on|off]",
        "/color" => "colour of the prompt box for this session: /color <name|#rrggbb|off>",
        "/subtask" => {
            "a background agent with this conversation does a task while you keep going: /subtask <task>"
        }
        "/advisor" => {
            "let the agent ask a stronger model for advice at hard moments: /advisor <model|off>"
        }
        "/autofix-pr" => {
            "watch this branch's PR: fix failing checks and review comments, push, until green · /autofix-pr [n|stop]"
        }
        "/auto-mode-setup" => {
            "propose permission rules from this project so auto mode asks less; written on yes"
        }
        "/team-onboarding" => {
            "write docs/dcode-ai-onboarding.md for teammates from how dcode-ai is used here"
        }
        "/skill-doctor" => "skills' prompt cost and how often each was used; unused ones listed",
        "/bestof" => {
            "try a task 2–4 ways in separate worktrees, compare, keep one: /bestof [n] [--models a,b] <task>"
        }
        "/dive" => {
            "look at the screen and act, like a person: /dive <task> · guide · on|off · voice · tasks · hotkey"
        }
        "/auto-answer" => "auto-accept the suggested answer",
        "/retry" => "retry the last request",
        "/run" => "run a shell command and add output",
        "/web" => "fetch a URL or search the web into context",
        "/commit" => "stage and commit changes",
        "/map" => "show the workspace file tree",
        "/history" => "search composer history",
        "/cd" => "change the shell directory",
        "/effort" => "set reasoning effort level",
        "/project" | "/project list" | "/project switch" => "switch between connected projects",
        "/project add" => "add a project directory",
        _ => "",
    }
}
