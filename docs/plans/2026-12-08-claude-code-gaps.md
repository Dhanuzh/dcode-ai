# Claude Code gaps — 2026-12-08

From reading Claude Code 2.1.337's bundled JavaScript (REA's artifact reader
could not admit the 428 MB Bun executable; its JS is stored as text). Asked
by the user: hooks, the commands in the table, the agent tools. Released as
v1.3.1 with the Windows update/restart fix (`self_update.rs`).

## Hooks
- **Bug:** plugin `hooks.json` dropped `PostToolUseFailure` and
  `PermissionRequest` (dcode-ai calls them `post_tool_failure`,
  `approval_requested`). Map both.
- New events without touching every list: `HookConfig.more`
  (`#[serde(flatten)]` map, snake_case event → commands), read by
  `for_event` and by `HookEventKind`'s new variants. `HOOK_EVENTS` lists them
  all; plugin `hooks.json` maps each Claude name to its key.
- Fired:
  | event | where | payload |
  |---|---|---|
  | `interrupt` | a turn cancelled | `by`: user / system |
  | `stop_failure` | a turn ended in an error | `error` |
  | `post_tool_batch` | after each tool batch | `tools` |
  | `permission_denied` | an approval answered no | `tool`, `call_id` |
  | `post_compact` | after compaction | `trigger`, tokens before/after |
  | `cwd_changed` | `/cd` | `from`, `to` |
  | `file_changed` | files the agent wrote, after a batch | `paths` |
  | `worktree_create` / `worktree_remove` | `worktree.rs` | `path`, `branch` |
  | `pre_model_switch` / `post_model_switch` | model change | `from`, `to` |
  | `config_change` | `/reload`, settings saved | `source` |
  | `instructions_loaded` | session start | `files` |
  | `task_created` / `task_completed` | background job / agent start, end | `id`, `kind`, `status` |
  | `user_prompt_expansion` | a slash command or skill expanded into a prompt | `command` |
  | `setup` | `/init`, `/setup` | `what` |
  | `directory_added` | `/add-dir` | `path` |

## Commands
- `/autofix-pr [n|stop]` — a `/loop` (self-paced) whose prompt checks the
  current branch's PR (`gh pr view/checks`, review comments), fixes failures
  and unresolved comments, pushes, and says `loop done` when it's green and
  answered.
- `/advisor [model|off]` — an `ask_advisor` tool: the agent sends a question
  plus the conversation summary to a stronger model and gets advice (no
  tools). Default the strongest model of the provider.
- `/focus` — toggles hiding tool calls, thinking and system lines in the
  transcript (your prompts and the replies only). `/brief` is the same toggle.
- `/skill-doctor` — each skill's description size in the prompt and how often
  it was used (from the event logs' `invoke_skill` calls); unused ones listed
  with how to turn them off.
- `/auto-mode-setup` — the agent looks at the project (build, test, deploy
  commands, secrets locations) and proposes `[permissions]` allow/deny rules;
  you confirm; written to `.dcode.toml`.
- `/subtask <task>` — a background sub-agent forked with the whole
  conversation; its result comes back as a notification.
- `/team-onboarding` — a guide written from your usage (`/insights` data,
  commands, skills, hooks, agents, MCP) into `docs/dcode-ai-onboarding.md`.
- `/color [name|off]` — the composer border colour for this session.

## Tools
- `monitor` — watch a background job's output until a regex matches, it
  exits, or a timeout; returns the matching lines.
- `schedule_wakeup` — the agent sets the session's `/loop` (interval +
  prompt) or stops it; `schedule_task` adds a `/schedule` entry.
- `push_notification` — the agent pings you (desktop notification and
  `[ui] push_url`).
- `enter_worktree` / `exit_worktree` — the session moves its working folder
  into a new worktree (or back), like `/cd`.

## Order
Hooks → `/focus`, `/color`, `/subtask` → tools → `/advisor` →
`/autofix-pr`, `/auto-mode-setup`, `/team-onboarding` (presets) →
`/skill-doctor`. Tests, clippy (default + lean), suite, README, CHANGELOG,
v1.3.1.

## Result (2026-12-08)
All done; clippy clean (default and lean); the full workspace suite passes
(`script_child` memory test and `host` test are load-sensitive, pass alone).
- **Hooks** `HookConfig.more` + `hook_event_key`; fired from the supervisor
  (instructions_loaded, interrupt, stop_failure, post_compact, config_change),
  agent (permission_denied, post_tool_batch, file_changed), subagent.rs
  (worktree_*, task_*), the CLI (cwd_changed, directory_added, setup,
  model switch, user_prompt_expansion).
- **Tools** `runtime/src/session_tools.rs`; interactive sessions only. They
  send `AgentEvent::SessionRequest` / `PushNotification`; the TUI carries
  them out between turns (`Repl::handle_session_requests`, `TuiCmd::Reroot`
  keeps the conversation and swaps in the new folder's system prompt).
- **`/advisor`** is a prompt section pointing at `spawn_subagent` with
  `explore` + `fork` + `model` (fork now allowed for an explorer on its own
  model) rather than a separate tool.
- **Commands** `cli/src/repl/cmd_more.rs`.
