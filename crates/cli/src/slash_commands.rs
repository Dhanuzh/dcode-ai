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
    "/insights",
    "/loop",
    "/bestof",
    "/dive",
    "/focus",
    "/brief",
    "/color",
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

/// Commands that became part of another one: what to run for the old name.
/// They work when typed, but aren't listed.
pub fn current_name(command: &str, rest: &str) -> Option<(&'static str, String)> {
    let rest = rest.trim();
    Some(match command {
        "/ps" => ("/tasks", String::new()),
        "/bashes" => (
            "/tasks",
            match rest.strip_prefix("kill").map(str::trim) {
                Some(id) => format!("stop sh{id}"),
                None => String::new(),
            },
        ),
        "/cost" => ("/usage", rest.to_string()),
        "/stats" => ("/usage", "stats".into()),
        "/side" if matches!(rest, "end" | "return" | "back") => ("/btw", "end".into()),
        "/side" => ("/btw", "chat".into()),
        "/subtask" => ("/btw", format!("--task {rest}")),
        _ => return None,
    })
}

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
        "/usage" => {
            "tokens, cost and context of this session · today|week|month: history · stats: details and the last 14 days"
        }
        "/delete" => "delete this session and start fresh",
        "/fork" => "fork the conversation into a new session",
        "/back" => "leave a sub-agent's session: back to the session you switched from",
        "/btw" => {
            "aside, without touching the conversation: /btw <question> · chat (a side conversation, /btw end returns) · --task <task> (a background agent does it)"
        }
        "/talk" => {
            "talk to the agent (runs in the background; Esc stops): /talk (into the prompt) · /talk send · /talk loop (hands-free, it answers aloud) · /talk test (check the microphone)"
        }
        "/detach" => {
            "leave this session running in the background (`dcode-ai` in this folder brings it back)"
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
        "/video" => {
            "make a video: /video <what it should show> — the agent writes an animated page and renders it to an MP4 · /video setup (ffmpeg)"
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
        "/tasks" => {
            "everything running, with its latest output: shells, jobs, sub-agents, schedules, goal (/tasks stop <ref>)"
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
        "/recap" => "today in numbers: commits, lines, sessions, tokens, cost",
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
        "/insights" => {
            "what the agent did here: tool calls, failures, slowest tools, cost by model, cache hits (/insights session: this one)"
        }
        "/loop" => {
            "run a prompt again and again: /loop 5m <prompt> (fixed) · /loop <prompt> (it picks when) · /loop stop"
        }
        "/focus" | "/brief" => {
            "show only your prompts and the replies (hide tool calls, thinking, notes) · again to show all"
        }
        "/color" => "colour of the prompt box for this session: /color <name|#rrggbb|off>",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_names_run_the_merged_command() {
        let run = |c, r| current_name(c, r).map(|(c, r)| format!("{c} {r}"));
        assert_eq!(run("/bashes", "kill 3").as_deref(), Some("/tasks stop sh3"));
        assert_eq!(run("/cost", "week").as_deref(), Some("/usage week"));
        assert_eq!(run("/side", "end").as_deref(), Some("/btw end"));
        assert_eq!(run("/side", "").as_deref(), Some("/btw chat"));
        assert_eq!(
            run("/subtask", "fix it").as_deref(),
            Some("/btw --task fix it")
        );
        assert_eq!(run("/usage", ""), None);
        for old in ["/ps", "/bashes", "/cost", "/stats", "/side", "/subtask"] {
            assert!(!SLASH_COMMANDS.contains(&old), "{old} is still listed");
            let (new, _) = current_name(old, "").unwrap();
            assert!(SLASH_COMMANDS.contains(&new));
        }
    }
}
