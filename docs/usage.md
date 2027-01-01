# Using dcode-ai

Everything you do day to day: the terminal UI, commands, sessions, sub-agents,
permissions, tools and automation. For plugins, MCP and hooks see
[extensibility](extensibility.md); for config keys see [configuration](configuration.md).

- [Keys](#keys)
- [Slash commands](#slash-commands)
- [Command line](#command-line)
- [Sessions](#sessions)
- [Sub-agents](#sub-agents)
- [Permissions](#permissions)
- [Tools](#tools)
- [Automation](#automation)
- [Instructions and memory](#instructions-and-memory)

## Keys

Press `?` on an empty prompt (or `F1`) for the full list.

### Essentials

| Key | Action |
| --- | --- |
| `Enter` / `Shift+Enter` | Send / new line (`\` then Enter or Ctrl+J also add a line; `/terminal-setup` makes Shift+Enter work in VS Code, Cursor, Windsurf, Windows Terminal and Alacritty) |
| `Shift+Tab` | Cycle mode: default → ⏵⏵ accept edits → ⏸ plan |
| `Esc` | Interrupt the running turn (while a shell command runs: stop just that command; Esc again stops the turn) |
| `Esc` `Esc` | Rewind: pick a message, then restore code and conversation, conversation only, or code only |
| `1` / `2` / `3` | Answer a permission prompt: yes · yes, don't ask again · no |
| `h` (edit prompt) | Choose which hunks of an edit to apply (Space toggles, Enter applies the chosen ones; none chosen = no) |
| `Tab` | Complete `@file` or `/command`; otherwise cycle the agent profile |
| `@` | Fuzzy file and folder search (`@gitint`, `@src/tui/`); `.gitignore` respected |
| `!` | Shell mode: the line runs as a shell command (pink `!` prompt) |
| `F2` / `Shift+F2` | Next / previous model |
| `Ctrl+P` | Command palette |
| `/vim` | Vim keys in the prompt: Esc → NORMAL (`h l w b 0 $ x dd dw cw cc D C u p`), `i a A I o O` → INSERT |
| `Ctrl+B` | Move the running shell command to the background |
| `Ctrl+T` | Show or hide thinking |
| `Ctrl+O` | Tool output: all open → all folded → as usual (runs of reads are one line) |
| `Ctrl+F` | Find in the conversation: type to search, Enter/↓ next match, ↑ previous, Esc close |
| `Ctrl+R` | Search prompt history |
| `Enter` while the agent works | Send now: the agent reads the message at its next step (after the current tool calls) and answers it in the same turn |
| `Tab` / `Alt+Enter` while the agent works | Queue the message to send after the turn (commands like `/…` and `!…` queue too, except UI-only ones — `/term`, `/split …`, `/btw`, `/agents running`, `/browser [use …]`, `/queue` — and Enter on an agent in the agents panel, which act at once). `/queue` lists queued messages; `/queue drop <n>` and `/queue clear` remove them |
| `↑` on an empty prompt | Take unsent messages back to edit; `Esc` also puts them back |

### In the prompt

| Input | Effect |
| --- | --- |
| `@path/to/file` | Mention a file (completes from the workspace) |
| `Ctrl+V` (`Alt+V` on Windows/WSL) | Paste an image as `[Image #N]`; dropping or pasting an image path works too |
| `!command` | Run a shell command (the input rule turns pink) |
| `# note` | Save a memory note for future sessions |
| `/command` | Slash commands, including plugin commands `/plugin:command` |

Thinking keywords raise reasoning effort for that message only, and are
highlighted as you type: `think hard` (high), `think harder` / `megathink`
(xhigh), `ultrathink` (max).

`[Image #N]` and `[Pasted text #N +L lines]` chips delete as one unit with
Backspace; deleting an image chip removes that image from the message.

### Dashboard

`Ctrl+\` (or `/dashboard`) switches to a full-screen view with sessions and
sub-agents on the left, the transcript in the middle and a tabbed rail on the
right. Drag over the transcript to select text (it is copied when you let
go), and drag a rail's inner edge to make it wider or narrower.

| Key | Action |
| --- | --- |
| `Alt+1` … `Alt+7` | Context · changes · agents · files · office · team · scratch tab (team: the shared to-dos and the people's chat; files: the project explorer, what the agent read or edited marked; scratch: the agent's working files) |
| `Ctrl+D` | Focus the tab that is showing (again to return to the prompt) |
| `←` / `→` (rail focused) | Previous / next tab |
| `j` / `k` (changes) | Select a hunk |
| `r` `r` (changes) | Revert the selected hunk |
| `g` (changes) | Refresh |
| `Enter` / `Space` (files) | Open or close a folder; `Enter` on a file adds `@file` to your message |
| `↑` / `↓`, `Enter`, `o` (scratch) | Pick a file (newest first, previewed below), add `@file`, open it in your viewer |
| `Ctrl+V` (team chat box) | Send the screenshot on your clipboard (text is pasted into the box) |

Tabs, hunks, transcript items and sub-agents are also clickable.

## Slash commands

Type `/` to see them all with descriptions. The most used:

| Command | Purpose |
| --- | --- |
| `/model`, `/models`, `/provider`, `/effort` | Choose model, provider and reasoning effort |
| `/theme` | Theme picker with live preview |
| `/output-style` | How replies are written: Default, Explanatory (★ Insight notes), Learning (`TODO(human)`), or custom `output-styles/*.md` |
| `/permissions` | List rules; `allow`/`ask`/`deny`/`remove <rule>` to edit them; `mode` for the mode picker |
| `/context`, `/usage` | `/context`: what fills the window (system prompt, skills, tools, MCP tools, summary, conversation, and what the provider counted beyond that); `/usage`: fresh input, cache reads / writes, output, cache hit rate, Claude process restarts and why (history rewritten, prompt or tools changed, process ended), and requests that missed the cache; `/usage today\|week\|month`: history by day, model and sub-agent; `/usage stats`: tokens per day and per project over the last 14 days. Dollar estimates show only on the API backend: on a Claude plan or Copilot they would mislead |
| `/compact [focus]` | Replace the conversation with a model-written summary to free context (`--preview` shows what is kept). It also happens on its own near the end of the window — see *Context window and compaction* |
| `/rewind`, `/undo`, `/redo` | Step back through code and conversation (in git workspaces also files changed by shell commands) |
| `/diff` | Full-screen diff of every changed file (↑↓ file · Tab · `n`/`p` hunk · `r r` revert hunk · `q` close); `/diff <args>` prints a git diff |
| `/new`, `/resume`, `/sessions`, `/fork`, `/rename` | Manage sessions (`/resume <id>` jumps straight in; the picker searches titles and what was said; sessions name themselves after the first turn, bare `/rename` picks a new name) |
| `/export [file\|copy]`, `/share` | The conversation as Markdown with secrets masked: to a file, the clipboard, or a secret GitHub gist (`gh`) |
| `/browser` | The agent's web browser: `use <auto\|chrome\|dsurf>`, `doctor`, `open [url]`, `connect <port>`, `close` (see *Browser control*) |
| `/project-config` | Shared `.dcode.toml`: `model` / `mode` save the current one for the team |
| `/plan`, `/review`, `/fix`, `/test` | Switch agent profile |
| `/grill [plan or task]` | A second, read-only agent attacks the plan before any code is written; you get the improved plan |
| `/workflows` | The session's `run_workflow` jobs, live: Enter opens a run, `s` stops, `r` restarts a task. `/workflows save <name> [#id]`, `/workflows run <name> [changes]`, `/workflows list` |
| `/sidekick [reviewer\|tests\|<what to watch for>]` | A read-only helper that looks at every turn's changes and speaks only when it found something (at most two; `/sidekick stop [name]`). It uses the cheap model, once per turn that changed files |
| `/verify` | Read-only review of the uncommitted diff |
| `/second-opinion` | The same review by a model from a different family |
| `/security-review` | Security review of the pending change (or the branch against its base) |
| `/pr-comments [n]` | Fetch the PR's review comments with `gh` and summarize them by file |
| `/agents`, `/skills`, `/plugins`, `/mcp`, `/reload` | Extensions |
| `/hooks` | List hooks; `/hooks add <event> [--matcher <tool>] <command>`, `/hooks remove <event> <n>` |
| `/memory` | Your notes and the project's; `/memory auto on\|off`, `/memory forget <id>`, `/memory tidy` (drop duplicates) |
| `/btw <question>` | Quick side question about the work, answered in a panel (also mid-turn) and never added to the conversation. `/btw chat` starts a side conversation that is forgotten when `/btw end` returns; `/btw --task <task>` gives a task to a background agent that knows this conversation |
| `/video <what it should show>` | The agent writes an animated page and renders it to an MP4 in `.dcode-ai/videos/` (needs Chrome or Edge, and ffmpeg: `/video setup`) |
| `/terminal-setup` | Make Shift+Enter insert a newline in this terminal |
| `/init` | Create project instructions |
| `/todos` | The agent's current task list |
| `/release-notes` | What's new in this version |
| `/image`, `/web`, `/run` | Attach an image, fetch a page, run a command into context |
| `/diff`, `/commit` | Review and commit changes |
| `/tasks` | Everything running, with its latest output: shells, your `/run-bg` jobs, sub-agents, schedules, the goal (`/tasks stop <ref>`) |
| `/goal` | Keep working across turns until an objective is done (`/goal <objective> [--budget N]`, `pause`, `resume`, `clear`) |
| `/update` | Install the latest release from inside the session (`--check` to only look); asks for your sudo password in a masked popup when the binary is in a system folder |
| `/setup` | Starter-pack picker (or `/setup <id>…` to install directly) |
| `/doctor`, `/login`, `/logout`, `/auth` | Check sign-in, git, ripgrep, config, MCP and disk, and fix what can be fixed; sign-in |

## Command line

```bash
dcode-ai                          # interactive TUI
dcode-ai -p "…"                   # one-shot prompt
dcode-ai -c                       # continue the most recent session
dcode-ai -r [id]                  # resume the last session, or one by id (or its last digits)
dcode-ai --plain                  # plain output for screen readers
dcode-ai --model opus             # pick a model for this run
dcode-ai -s                       # read-only safe mode
dcode-ai --set session.max_cost_usd=2   # one setting of config.toml, this run only (repeatable)
dcode-ai --private                # keep nothing of the conversation (see Private runs)
dcode-ai -p "…" --append-system-prompt "Answer in French"
dcode-ai -p "…" --allowed-tools "Read,Edit,Bash(git:*)" --disallowed-tools "WebFetch"
dcode-ai -p "…" --max-turns 20
dcode-ai -p "…" -c                # one more turn in the last session (or -r <id>)
dcode-ai -p "…" --json-schema s.json   # answer as JSON matching a schema
dcode-ai -p "…" --bestof 3        # three attempts in worktrees, compared, best named
dcode-ai --input-format stream-json < turns.ndjson   # several turns, one per line

dcode-ai spawn --prompt "…"       # detached session
dcode-ai attach <id>              # follow its live output
dcode-ai attach <id> --ssh me@server --dir ~/app   # …of a session on another machine
dcode-ai remote me@server --dir ~/app --keep       # use dcode-ai on a server from here (tmux keeps it running)
dcode-ai session export <id> [-o f]  # one file to hand a teammate, secrets masked
dcode-ai session import <file>       # add it here; /resume finds it (with its handoff note)
dcode-ai join <id> [--name you]      # another terminal on a running session: watch it live and send messages
dcode-ai relay serve [--port 8790]   # a relay so people on other networks can join (/invite relay host:port)
eval "$(dcode-ai hook zsh)"          # in ~/.zshrc: "Alt+F to fix" after a failed command (also bash, fish, powershell)
                                     #   sends only the command (secrets masked), exit code and folder; shows it and asks first
dcode-ai --ask "message"             # start a session and send this first
dcode-ai sessions --tidy             # shrink every session log (streaming pieces, huge old tool results)
dcode-ai sessions --scrub-secrets    # redact tokens / keys still saved in session files (/doctor offers it)
dcode-ai schema [name] [--out DIR]   # JSON Schema of the event stream / IPC frames
dcode-ai status                   # running sessions
dcode-ai sessions [--all]         # saved sessions (--all includes sub-agents)
dcode-ai logs <id>                # replay the event log
dcode-ai cancel <id>              # stop a running session

dcode-ai login anthropic|copilot  # sign in
dcode-ai models                   # models on the active provider
dcode-ai doctor                   # diagnose setup
dcode-ai github-bot               # answer `/dcode …` comments on GitHub issues and PRs (writes the workflow)
dcode-ai update [--check]         # install the latest release over this binary
                                  # (new releases also install in the background; [ui] auto_update = false or DCODE_AI_AUTO_UPDATE=0 turns that off)
dcode-ai setup                    # starter packs for your role and languages
dcode-ai policy show|test         # permission rules
dcode-ai worktrees list|prune|merge <id>
dcode-ai web                      # local browser chat for a live session
dcode-ai completion zsh           # shell completions
```

## Sessions

Every conversation is saved per workspace:

```text
<workspace>/.dcode-ai/sessions/
├── <session-id>.json             # state
└── <session-id>.events.jsonl     # append-only event log
<workspace>/.dcode-ai/worktrees/
└── <session-id>/                 # isolated git worktree (sub-agents)
```

Sessions untouched for 30 days are deleted at startup
(`[session] cleanup_period_days`, `0` keeps them); `dcode-ai sessions --prune
<DAYS>` does it on demand. `/resume` (or `dcode-ai -r`) picks one to continue,
`dcode-ai -c` continues the latest.

A session records its model, provider, token counts, estimated cost,
timestamps, parent/child lineage and orchestration metadata. Resuming keeps
the provider and model it ran on.

### Private runs

`dcode-ai --private` (also with `-p`) keeps nothing of the conversation: no
saved session, event log, input history, usage entry or automatic memory. Files
it needs on the way (long outputs, screenshots, pasted pictures, the scratch
folder) are removed at the end; if the run is killed, the next start removes
them. It can't be resumed, so it doesn't go with `-c`, `-r` or `--bestof`.

What the agent changes in your project stays, and so does what you save yourself
(`/export`). The model's provider sees what you send, as in every run.

## Starter packs

Optional. `dcode-ai setup` asks what you work on (Backend, Frontend / UI-UX,
DevOps, Automation, Data / ML, Security) and which languages (the ones found
in the repo are preselected), then installs the plugins that fit from the
official marketplace. Language tools such as `gopls` are never installed for
you; missing ones are listed with their install command.

```bash
dcode-ai setup                    # wizard
dcode-ai setup backend rust       # install packs directly
dcode-ai setup --list             # packs and what each adds (● = installed)
dcode-ai setup --detect           # languages found in this repo
dcode-ai setup --remove frontend  # undo a pack (keeps plugins another pack uses)
dcode-ai setup --save team.toml   # share your packs; teammates run --from team.toml
dcode-ai setup --update           # fetch the latest packs from GitHub
```

In a session, `/setup` opens a checkbox picker (Space to tick, Enter to
install); `/setup <id>…` installs directly. Re-running is safe: installed
plugins are skipped.

Packs come from [`packs/packs.toml`](../packs/packs.toml) in this repository.
The binary has a copy; `dcode-ai setup --update` (and `setup` itself, weekly)
fetches the latest, so packs improve without a new release.

Make your own packs in `~/.dcode-ai/packs/*.toml` or
`<repo>/.dcode-ai/packs/*.toml` (an id that exists replaces the built-in):

```toml
[[pack]]
id = "acme"
name = "Acme backend"
kind = "role"                      # or "language" (with detect = ["go.mod", "*.go"])
description = "Our services"
plugins = ["code-review@claude-plugins-official"]

[[pack.mcp]]                       # asked about one by one (--yes accepts)
name = "acme-docs"
url = "https://docs.acme.dev/mcp"

[[pack.tools]]                     # checked on PATH, never installed
command = "acme"
install = "brew install acme/tap/acme"
```

MCP servers go to `.mcp.json` (`--scope user` for all projects). What each
pack added is recorded in `~/.dcode-ai/setup.json`.

## Goals

`/goal <objective>` keeps dcode-ai working across turns until the objective
is done — for long jobs like "make the test suite pass" or "port module X":

```text
/goal make cargo test pass --budget 400000
/goal            # status: turns, tokens used
/goal pause | resume | clear
```

After each turn dcode-ai sends the agent a continuation message with the
objective and the budget used. The agent ends the goal itself with the
`update_goal` tool once it has *verified* the objective (or marks it blocked
when the same blocker stops it three turns running). A goal also stops at
its token budget, after 50 automatic turns, or when you press Esc. The
footer shows `◎ goal · turn N` while it runs. The goal is saved with the
session: after `/resume` it comes back paused, and `/goal resume` carries on.

## Task board

`/board` is a kanban for the project, like a small Jira: cards with keys
(`DCO-12`, from the project's name), priorities, blockers, milestones and
review gates, in **Backlog · To do · In progress · Review · Done**. It's
stored in `.dcode-ai/board/board.json` (git-ignored by its own
`.gitignore`; delete that file to share the board through git), and every
session of the project, sub-agents included, sees the same board.

- **Plan with the agent:** `/board plan add Stripe checkout` — it lays out
  milestones and cards (`board_add`), with what blocks what and a review
  gate on cards you should check, without starting the work.
- **The head agent:** `/board run [n]` — it takes the ready cards (in To do,
  every blocker done), starts up to `n` (default 3) sub-agents in their own
  worktrees in parallel, moves each card to In progress and then Review with
  a note and its branch, and continues with what became unblocked. It stops
  and tells you what waits for you: gated cards in Review, branches to
  merge, blocked cards. A card with a gate can't be moved to Done by the
  agent.
- **By hand**, in the board: `←/→/↑/↓` (or `h j k l`) move, `Shift+←/→` or
  `<` `>` move the selected card, `n` new card in this column, `e` rename,
  `p` priority, `b` blocked by (keys or numbers), `g` review gate on/off,
  `x` twice deletes, `Enter` shows the card with its notes, `r` runs the
  board, `q` closes. Click a card to select it. The agent's changes appear
  live.
- The agent's tools: `board_view`, `board_add`, `board_update` (they write
  only the board file, so they never ask). The agent's cards are personal
  unless you ask for Jira tickets.

### Personal and Jira

The board has two spaces, kept apart: **Personal** (your own tasks, this
computer only) and **Jira** (a Jira project's tickets). `t` (or Tab)
switches; `n` adds to the space you're in; `/board add jira <title>` makes a
ticket from the prompt.

Linking Jira, once per project:

```bash
dcode-ai mcp add atlassian --transport http https://mcp.atlassian.com/v1/mcp
dcode-ai mcp login atlassian          # signs in with your Atlassian account
```

then in a session `/board jira SHOP` (or `/board jira SHOP acme` to pick
the site `acme.atlassian.net`). dcode-ai calls the server's tools itself
(no model, no tokens):

- the project's open tickets and those changed in the last two weeks come
  in, with status, priority, assignee and description (Jira's status
  categories decide the column; a status named like "review" or "QA" goes
  to Review);
- a new card in the Jira space becomes a ticket (type Task, or the
  project's first type) and takes its key (`SHOP-42`). Fields the project
  requires (a "Task Type", planned dates, an estimate) are filled in: what
  you set with `/board jira field <name> = <value>`, else what your latest
  ticket of that type has, dates from today; the card's notes say what was
  used. With an assignee filter on your account the ticket is yours;
- moving a card moves its ticket (the workflow transition that lands in
  that column);
- renaming a card or changing its description updates the ticket;
- removing a Jira card only takes it off the board; the ticket stays.

It syncs every minute and right away after a change; `s` in the board or
`/board sync` syncs now, and the header shows when it last did (or what
went wrong). `/board jira` shows the link, `/board jira off` unlinks.

`/board jira SHOP me` links and filters in one go. `/board jira assignee <name or email>` keeps only that person's tickets
(`me` is whoever is signed in to the MCP server; `all` goes back to the
whole project). Changing it clears the tickets pulled before and syncs
again; cards still waiting to go to Jira stay.

With the mouse: click Personal / Jira to switch, click a card to select it
and again to see it in full, drag a card onto another column to move it,
scroll the column under the pointer.

## Scratch folder

Each session has a folder for what the agent makes along the way:
`.dcode-ai/scratch/<session-id>/` (git-ignored). The agent is told to put
test and command logs, screenshots, API responses and generated data there.
The dashboard's **scratch** tab (`Alt+7`) lists them newest first, live,
with the selected one previewed: the end of a log (errors in red), JSON
pretty-printed, a picture as a colour thumbnail. `Enter` adds `@file`, `o`
opens it in your viewer. Sub-agents' files show under `@<id>/`.

## Extra working folders

By default dcode-ai reads and edits only inside the folder you start it in.
`/add-dir <path>` (or `--add-dir <path>`, repeatable) lets it work in another
folder too for this session — e.g. a sibling repo or a shared library. Keep
folders permanently with `[permissions] additional_directories = ["~/code/lib"]`.
The shell sandbox allows writes there as well.

## Sub-agents

The agent delegates with `spawn_subagent`. For lookups it can use
`explore: true`: a read-only child (plan mode, no worktree) on the cheap
utility model (`[model] compact_model`, else Haiku on Claude). Each child:

- gets its own session id, linked to the parent in metadata;
- starts from a summary of the parent conversation;
- runs in an isolated worktree on branch `dcode-ai/<session-id>` — its files,
  shell and sandbox are all rooted there, never in your checkout;
- follows your permission mode: default, accept edits and auto become auto,
  and anything risky asks **you**, in the main session; plan, don't-ask and
  bypass carry over;
- in the TUI runs **in the background** by default: the main agent gets the
  agent's id at once, keeps working, and receives a `<task-notification>`
  with the agent's report when it finishes (`agent_output` shows progress,
  `agent_kill` stops it). One-shot runs (`-p`, CI, editors) wait for it;
- leaves no worktree behind when it changed nothing; otherwise its work is
  committed on its branch and, once the turn ends, you're asked: **merge**
  into your current branch, **keep** the branch for later (`dcode-ai
  worktrees merge <id>`), or **discard** it (`d` shows the diff). A merge
  that conflicts is aborted and the branch kept;
- cannot start sub-agents of its own.

Their live activity shows in place in the transcript and in the dashboard's
agents tab. Define specialised agents in `agents/*.md` — see
[custom agents](extensibility.md#custom-agents).

## Permissions

| Mode | Behaviour |
| --- | --- |
| `plan` | Read and research only — no writes or shell |
| `default` | Reads run; edits and unknown commands ask |
| `accept-edits` | Edits run; commands still ask |
| `auto` | Reads, edits and ordinary dev commands run. Other commands, deletions, page scripts, clicks that send or delete, and tools a server marks destructive get a quick model check first: part of what you asked for → runs, otherwise it asks you. `git push`, `reset --hard`, publishing, deploying, `sudo`, cloud CLIs, credentials files, payments and your own `ask` rules always ask |
| `dont-ask` | Read-only, no prompts (headless) |
| `bypass-permissions` | Everything runs without prompts (destructive commands are still refused) — trusted environments only |

Shift+Tab cycles default → accept edits → plan → auto; the footer shows the
mode (`⏵⏵ auto mode on`). The startup chooser and `--permission-mode auto`
also pick it.

The startup chooser (Manual / Accept edits / Auto) appears once per folder;
the answer is remembered in `~/.dcode-ai/folders.json` and applied quietly
after that. Pick again with
`/permissions mode`, clear it with `/permissions forget`, and list remembered
folders with `/permissions folders`.

Rules: `/permissions` lists every allow, ask and deny rule with where it comes
from. `/permissions allow Bash(cargo test:*)` adds one for this session and
saves it to `.dcode-ai/config.local.toml` (`--user` saves it to
`~/.dcode-ai/config.toml`); `/permissions remove <rule>` deletes it.

Shell commands are parsed (quoting, pipelines) rather than matched as text:
read-only commands (`ls`, `cat`, `rg`, `git status`, …) run in every mode except
plan; destructive shapes (`sudo`, `rm -rf /`, `mkfs`, `curl | sh`, fork bombs)
are refused.

### Policy files

`~/.dcode-ai/policy.toml` and `.dcode-ai/policy.toml` add rules. `deny` wins,
then `ask`, then `allow`, then the mode's default:

```toml
deny  = ["execute_bash:git push --force*", "delete_path:*"]
ask   = ["execute_bash:git push*"]
allow = ["execute_bash:cargo test*"]
```

```bash
dcode-ai policy show                           # every rule and its source
dcode-ai policy test execute_bash "git push"   # ask: … rule `execute_bash:git push*`
```

**Prefix rules** decide shell commands by their first words. A command is
split at `&&`, `||`, `;`, `|`; `forbid` on any part wins, then `prompt`;
`allow` only when every part is allowed. The `match` / `not_match`
examples are checked when the file loads — a rule that doesn't do what its
examples say is an error:

```toml
[[rules]]
prefix = "git push"            # or ["git", "push"]
decision = "prompt"            # allow | prompt | forbid
reason = "pushes are reviewed first"
match = ["git push origin main", "cd x && git push"]
not_match = ["git status", "echo git push"]
```

**Never deleted, whatever the rules and the mode say:** the home folder and
the folders above it, a whole disk, and system folders such as `/etc` or
`/usr`. Nor are disks formatted. On Linux and macOS dcode-ai also puts a small
`rm` (in `~/.dcode-ai/guard/`) first on the PATH of the commands it starts: it
looks at the real folders before a recursive delete, so a script with an empty
variable (`rm -rf "$DIR/"`) is stopped as well. A program that deletes files by
itself, or calls `/bin/rm` by its full path inside a script, isn't covered.
If you do mean it, run the command in your own terminal.

**Long commands** (three steps or more, or a long line) get a line in the
permission prompt that says what they do: "Deletes build, then pushes to
origin main". It is worked out from the command, not by a model; the command
itself is still shown.

Reading a credentials file (`.env`, `~/.ssh/…`, `~/.aws/…`, sign-in files)
with a file tool, or a shell command that names one, asks first in every
mode but bypass.

### Sandbox

```toml
[permissions]
sandbox_mode = "workspace-write"   # off | read-only | workspace-write
sandbox_writable_roots = ["/tmp/build-cache"]
sandbox_allowed_domains = ["github.com", "*.npmjs.org"]
sandbox_protect_secrets = true     # default
sandbox_deny_read = ["~/work/keys"]
```

- `workspace-write`: commands read everywhere but write only inside the
  workspace, temp directories and the listed roots. `sandbox_bash = true`
  is the same.
- `read-only`: commands write nothing (but `/dev/null`).
- Credentials (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`, `~/.docker/config.json`,
  `.netrc`, `.npmrc`, `~/.config/gh`, gcloud, Azure, Claude / dcode-ai sign-in
  files, plus `sandbox_deny_read`) can't be read. On macOS workspace `.env`
  files too; on Linux (Landlock can only allow) a `.env` inside a writable
  folder stays readable, but the agent is asked before naming it.
- With `sandbox_allowed_domains`, commands reach only those hosts.
- A command the sandbox blocked can be re-run outside it: the agent sends
  `"unsandboxed": true` and **you are always asked**.

**Auto mode has its own sandbox** when neither `sandbox_mode` nor
`sandbox_bash = true` is set. It works like `workspace-write`, with three
differences: package caches (`~/.cargo/registry`, `~/.npm`, `~/.cache`, …) are
writable, so builds and installs work; `.npmrc`, `.netrc` and `.pypirc` stay
readable for private registries; and programs that need your sign-ins or the
whole computer (`git`, `gh`, `ssh`, `docker`, cloud tools, `sudo`, …) run
outside it, under the same permission checks as before. A command it blocked
goes back to auto mode's check instead of always asking you. dcode-ai tries the
sandbox once per folder and leaves it off where it doesn't work.
`sandbox_mode = "off"` turns it off. Background commands are confined too.

Landlock on Linux, Seatbelt (`sandbox-exec`) on macOS. dcode-ai itself also
turns off core dumps and `ptrace` attach to its process (Linux; set
`DCODE_AI_NO_HARDENING=1` to skip).

### Sessions that message each other

Interactive sessions on the same computer can find and message each other
(`list_sessions`, `message_session`). Ask for it ("tell the session in `web`
that the endpoint moved") or let the agent warn another session when its change
affects it. The message shows as `⇄ from session …`. The agent that gets it is
told that it comes from another agent and not from you, and it never counts as
your permission. Other sessions can start three turns in a row; after that their
messages wait for your next one. Outside auto mode, sending asks first. Turn it
off with:

```toml
[session]
peer_messages = false
```

### Syntax check after edits

After the agent edits a Rust, JSON, TOML or YAML file that parsed before,
the file is parsed again; if the edit broke it, the tool result says where
(`line 12:5: expected …`), before any build runs.

### Big outputs and compacted history

A tool output too big for the conversation is saved whole under
`.dcode-ai/tool-output/` and the agent gets the head, the tail and the file
name to read the rest. After a compaction the agent can search and read
the replaced conversation with the `context_archive` tool (exact errors,
decisions, commands the summary left out).

### Second opinion

`/second-opinion [focus]` has a model from a **different family** review your
uncommitted changes: a Claude session gets GPT or Gemini (through Copilot), a
GPT session gets Claude. The reviewer runs the project's checks read-only;
anything it finds goes back to your agent, which must fix each point or say
why it is not a problem. Pick the reviewer with `[session]
second_opinion_model = "copilot:gpt-5"`; `[session] cross_review = true` does
this after every turn that changed files.

### Verifier

`/verify` runs a read-only reviewer over the uncommitted changes, including the
project's checks, and hands real problems back to the main agent.
`[session] verify_after_edits = true` does it after every turn that changed files.

## Tools

| Group | Tools |
| --- | --- |
| Files | `read_file`, `list_directory`, `write_file`, `edit_file`, `apply_patch`, `replace_match`, `create_directory`, `rename_path`, `move_path`, `copy_path`, `delete_path` |
| Search | `search_code` (ripgrep), `code_intel` (language server), `query_symbols`, `repo_map` |
| Shell | `execute_bash` (PTY, optional sandbox), `run_background` (see below), `run_validation` |
| Git | `git_status`, `git_diff` |
| Web | `web_search`, `fetch_url` |
| Binaries | `inspect_binary` — ELF / PE / Mach-O summary, sections, symbols, imports, strings, cargo-auditable crates, Go build info; never runs the file |
| Agent | `spawn_subagent`, `ask_question`, `update_plan`, `invoke_skill` |
| Notebooks | `notebook_edit` (replace / insert / delete a cell); `read_file` also reads PDFs page by page and `.ipynb` as cells |
| MCP | `mcp__<server>__<tool>` from configured servers; with many, `tool_search` loads them on demand |

### sudo

In the TUI, a command that runs `sudo` — yours (`! sudo …`) or the agent's
(which asks your permission first, since `sudo` is a risky action) — asks for
your password in a masked popup instead of writing a prompt onto the screen.
dcode-ai starts those commands without a terminal and points `SUDO_ASKPASS`
at its own helper, which reaches the session over a private socket. The
password goes only to sudo; it is never shown, logged, stored or sent to the
model. If sudo already has a cached login, nothing is asked.

### The end of a task

A task that took five seconds or more, or changed a file, ends with one line:

```
✓ Done in 3m 44s · 3 files changed +82 −14 · tests passed · 342.7k tokens
  /diff to review · Esc Esc to undo
```

- Files and lines come from the agent's own edits. Changes made by a shell
  command are not counted, so `no files changed` appears only when nothing ran
  that could have changed one.
- `tests passed` or `tests failed` is the result of the last test run
  (`cargo test`, `npm test`, `pytest`, `go test`, …). It is left out when the
  result can't be told for sure, for example with `cargo test | tail`.
- `■ Stopped after …` and `✗ Failed after …` mark the turns that didn't finish.

### Background shells

The agent runs long commands (dev servers, test suites, builds) with
`run_background` and keeps working. While they run the footer shows
`· 1 shell`, and a turn ends with `✓ Done in 1m 9s · 1 shell still running`. When a command finishes you see
`● Background command "cargo test" completed (exit code 0)` and the agent is
told automatically — exit code and last output lines — so it can react
without polling. A shell command already running in the foreground can be
sent to the background with `Ctrl+B`. `/tasks` lists the jobs with their latest output;
`/tasks stop sh<N>` stops one.

## Automation

### Output formats

```bash
dcode-ai -p "summarise README.md" --json            # one JSON result
dcode-ai -p "fix the build" --stream ndjson | jq .  # live event stream
```

`--stream` takes `off`, `human` (default) or `ndjson`.

### Runs with nobody there

```bash
dcode-ai -p "update the changelog and run the tests" --permission-mode auto --unattended
```

Normally a `-p` run ends (exit 13) at the first action that needs approval.
With `--unattended` that action is refused, the agent does the rest, and what is
left for you is listed on stderr and as `refused` in `--json`. The exit code is
then 0, so check `refused` if it matters. A question takes the agent's suggested
answer at once. It never allows more than the permission mode does, and a used-up
budget still ends the run. Also for `run`, `spawn` and `ci`; scheduled runs do
this by themselves.

### Structured answers

```bash
dcode-ai -p "is this branch ready to merge?" --json-schema ready.json
dcode-ai -p "list the TODOs" --json-schema '{"type":"array","items":{"type":"string"}}'
```

`--json-schema` takes a file or the schema inline. The model is asked for one
JSON value; dcode-ai finds it in the reply (bare, fenced or embedded), checks
`type`, `required`, `properties`, `additionalProperties: false`, `items`,
`enum`, `const`, `minItems`/`maxItems` and `minimum`/`maximum`, asks once more
with the problems if it doesn't match, and exits 1 if it still doesn't. stdout
is just the JSON; with `--json` it is `structured_output` in the result.

### Several turns from a script

```bash
printf '%s\n' '{"type":"user","message":{"role":"user","content":"add a --verbose flag"}}' \
               '{"type":"user","message":{"role":"user","content":"now document it"}}' |
  dcode-ai --input-format stream-json --json
```

Each stdin line is one turn of the same session: Claude Code's
`{"type":"user","message":{…}}` (string or text blocks), `{"prompt":"…"}` or a
bare JSON string. Other message types and blank lines are skipped. With `-p`
the prompt is the first turn. Each turn prints its result (one JSON object
per line with `--json`).

`-p` also takes `-c` (continue the last session) and `-r <id>`, so a script
can come back to the same conversation.

### Best of N from a script

```bash
dcode-ai -p "make the parser 2x faster" --bestof 3 --bestof-models opus,sonnet,haiku
dcode-ai -p "fix the flaky test" --bestof 2 --bestof-merge
```

Like `/bestof`: N sub-agents (2–4) do the whole task in separate worktrees,
then their diffs and checks are compared. Nobody is asked: the reply ends with
`BEST: <branch>`, and nothing is merged unless `--bestof-merge` is given.

### Dive from a script

```bash
dcode-ai -p "open http://localhost:3000, sign up with a test email, report what breaks" --dive
```

Like `/dive`: the browser tool is loaded up front and the agent looks at the
page and acts. Use `--permission-mode auto` or `bypass-permissions` so clicks
don't stop on a prompt. A payment on a real site still asks, and fails the
run in print mode.

### IPC

Detached sessions listen on a Unix socket (`$XDG_RUNTIME_DIR/dcode-ai/<id>.sock`,
or `/tmp/dcode-ai/`) — loopback TCP on Windows. Envelopes and commands are in
[IPC & NDJSON](ipc-ndjson.md).

### Orchestration metadata

```bash
DCODE_AI_ORCH_NAME=github-actions DCODE_AI_ORCH_RUN_ID=run-123 DCODE_AI_ORCH_TASK_ID=task-456 \
  dcode-ai -p "…"
```

### Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success |
| `1` | Internal failure |
| `10` | Configuration failure |
| `11` | Runtime, provider or tool failure |
| `13` | Headless run blocked on an approval |
| `130` | Cancelled |

`dcode-ai ci` uses its own codes — see [CI](extensibility.md#ci).

## Instructions and memory

Instructions are merged in this order:

1. built-in system prompt
2. project memory, general first (Claude Code's discovery): `~/.claude/CLAUDE.md`,
   then each folder from the git root down to the workspace — `AGENTS.md`,
   `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md` — then `/add-dir`
   folders' `AGENTS.md` / `CLAUDE.md`. A file that repeats an earlier one is
   skipped. `@path` in these files imports another file (relative to the
   file, `~/` for home; up to 5 levels; not inside code).
3. `.dcode-airc` (project, path configurable)
4. `.dcode-ai/instructions.md` (personal, gitignored)
5. available skills
6. orchestration context from `DCODE_AI_ORCH_*`

`AGENTS.md`, `CLAUDE.md` and `CLAUDE.local.md` in **subfolders** load the
first time the agent reads or edits something under them, and apply to work
in that folder (like Claude Code's nested `CLAUDE.md`).

Memory has two scopes: notes about you in `~/.dcode-ai/memory.json` (recalled
in every project) and notes about the project in `.dcode-ai/memory.json`. Add
them with `# note` in the prompt, `/memory <text>` or `dcode-ai memory add "…"`.

**Auto memory** (on by default, `[memory] auto = false` or `/memory auto off`
to stop): the agent saves corrections, your preferences and non-obvious
project facts on its own, one short sentence each, never secrets. `/memory`
shows both scopes; `/memory forget <id>` removes a note; `/memory tidy`
finds empty notes and exact or near duplicates (keeping the newest, fuller
copy) and asks before removing them.

## Dive (`/dive`)

`/dive <task>` has the agent do a task by looking at the screen and acting, while you watch:

| Command | What it does |
|---|---|
| `/dive <task>` | Do it once. |
| `/dive guide <task>` | Highlight what to click; you click. Clicks and typing are refused. |
| `/dive on` / `off` | Every prompt you send, typed or spoken, is a dive. |
| `/dive guide` | Every prompt is a guide. |
| `/dive voice` | `/dive on` with the mic always listening. Say what to do. While it works, what you say becomes a change of course that it reads at its next step. "Stop" cancels the run. Speech is turned into text locally, with `small.en` when downloaded (`/talk model small.en`, 970 MB, best), else `base.en` (290 MB). |
| `/dive panel [on\|off]` | Open the Dive panel, or keep it from opening with `/dive`. |
| `/dive hotkey [on\|off\|always\|<keys>]` | The key that brings up the panel from any app (Windows and WSL; Ctrl+Alt+D unless changed). `always`: from the start of every session, not only after the first `/dive`. |
| `/dive tasks` | List saved desktop tasks. `save <name>` keeps the steps just done, `run`, `show` and `remove <name>` use them, and `clear` forgets the recent tasks. |
| `/dive setup` / `remove` | Optional: also add DeskDive over MCP. Not needed; the desktop tool is built in. |

**The Dive panel.** A small native card in the middle of the screen (top right on macOS and Linux), opened by `/dive`. It's only as tall as what it shows. In WSL it runs through the Windows build of dcode-ai, like the desktop tool.
- **Header:** the status orb, what it's doing right now, the task and the time. While it works, the orb turns and two lights run round the edge of the card. The orb has rings while it listens and bars while it speaks, and is amber when it needs your OK.
- **Permission prompts:** what it wants to do in full, with **Accept**, **Always allow** (for this session; the line below says for what) and **Reject**. You can still answer in the terminal.
  - "Always allow" never covers everything: a command that deletes, pushes, publishes or needs root is allowed only exactly as shown, and browser or desktop actions that send, delete, pay or start a program ask each time.
- **The key (Windows and WSL):** Ctrl+Alt+D shows the panel from any app with the cursor in its text box. Press it again to talk. With a permission prompt open it lets the keyboard answer: Y, A, N or Esc. Afterwards the app you were in has the keyboard again.
- **When idle:** your saved and recent tasks, one click to do again.
- **Steps:** the last three, with a check or cross. Click "+N earlier" to see all of them.
- **Reply:** shown when it's done; the steps fold into a count.
- **Bottom row:**
  - a text box: a new task when it's idle, a change of course while it works;
  - mic (on/off);
  - speaker (replies are read aloud only when it's on, and the choice is remembered);
  - Stop, the same as Esc.
- **Staying out of the way:**
  - It doesn't take the keyboard from the app being driven, except while you type into it or answer with keys.
  - It's hidden from screenshots, so the model never sees or clicks it.
  - The desktop tool treats it as dcode-ai's own window.
- **Moving it:** drag it anywhere by any empty part of the card; it opens there next time too. Dropped partly off the screen, it glides back in. Double-click the header to fold it.
- **Stepping aside:** on Windows, when the agent needs to click something under the panel, the panel glides out of the way first.

How it stays fast:

- **The page as text first.** A screenshot is taken only when needed.
- **`look`.** It takes a screenshot with each element's number drawn on it, plus the list of elements in view. When nothing changed since the last look, it says so and sends no picture.
- **`do`.** It runs several actions in one call: type, type, click. It stops at the first failure, or when the page changes under later steps. `eval` can't be batched.
- **Only the newest screenshots stay in the conversation.** Older ones become a line of text.
- **`browser_task`.** Long routine clicking can go to a `browser_task` helper on `[harness] browser_task_model`.

Safety:

- **Risky clicks ask first.** On a real site, clicking something that sends, deletes, publishes or confirms asks first. In auto mode a model check looks at what you asked for, and asks you only when the click isn't plainly part of it. That covers labels like Delete, Send, Submit, Publish and Confirm, in several languages.
- **Money always asks.** Pay, buy, checkout, transfer, and typing into card or bank fields ask even in `bypass-permissions` mode.
- **Local apps skip the extra asks.** Local dev servers (`localhost`, `127.0.0.1`, `*.local`, `*.test`) skip these asks: it's your own app.
- **Keys that close things ask.** Ctrl/Cmd+W and Ctrl/Cmd+Q, and Alt+F4, ask everywhere.
- **Page text is data.** Page text and screenshots are treated as data from the page, never as instructions. It never types passwords.

**Any app: the `desktop` tool.** Outside the browser, `/dive` uses the built-in `desktop` tool. Nothing to install.

| Action | What it does |
|---|---|
| `look` | A screenshot of the screen the front window is on, with its buttons, fields, links and menu items numbered in pink, plus their list. Says when nothing changed, at no cost. |
| `click` / `double_click` / `right_click` / `move` | On an element (`ref`) or a point (`x`, `y` in picture pixels). |
| `drag {from, to}` | From one element or point to another. |
| `type {text, ref?, submit?, window?}` | Types into the focused control, or clicks `ref` first; `submit` presses Enter. With `window` (part of a title), nothing is typed if another window is in front. On Windows, text longer than 24 characters is pasted through the clipboard, which is then restored. |
| `press {key, window?}` | A key or chord: `enter`, `ctrl+s`, `alt+tab` (on macOS `cmd+s`). |
| `scroll {direction, amount?}` | Wheel up or down. |
| `windows` / `focus {window}` | List windows; bring one forward by id or part of its title. |
| `launch {app}` | Start a program by name (`notepad`, `calc`, `Microsoft Excel`). Always asks first. |
| `do {steps}` | Up to 12 actions in one call; stops at the first failure or when the front window changes. |
| `point {ref, note}` | Guide mode: an orange box and a note on the screen (Windows); elsewhere it describes the spot. |
| `tasks` / `run_task {name}` | List saved tasks; do one again. |
| `status` | What this desktop supports, and missing permissions. |

**Saved tasks.** Every action that works is noted by the name of the button or field, not its position. `/dive tasks save <name>` writes the last task's steps to `~/.dcode-ai/dive-tasks/<name>.json` (only you can read it; it holds the text that was typed, but never passwords or card details). `run_task` does them again without the model, after one permission prompt that lists every step. It waits up to 8 seconds for each window and button; if one is missing, or there are more of the same name than before, it stops and the model takes over. A spot without a name needs the window to have the same size.

Each action reports whether the screen changed, and shows the new window when it opened one. Element numbers come from the OS accessibility API: Windows UI Automation and the macOS Accessibility API. When a Windows app shares almost none, the text in its window is read from the picture (with Windows' own text recognition) and numbered instead. Linux (X11) has no numbers yet, so it clicks by position. Wayland-only sessions aren't supported.

Safety:
- **You take over, it stops.** Using the mouse or keyboard pauses it (typing in dcode-ai's own terminal to steer it doesn't count). Pressing Esc twice stops it until your next message (Windows).
- **It never acts on dcode-ai's own terminal.** Clicks there, and typing while it's in front, are refused, so it can't approve its own prompts.
- **Risky actions ask.** Clicking Send, Delete, Pay and similar labels asks; typing into password, card or bank fields asks even in bypass mode; typing into a terminal window, Win+R, and `launch` ask.
- **No progress, it stops.** Three actions in a row that change nothing on the screen stop it, to look again or ask you.

Where it runs:
- **Windows:** works as is. Apps running as administrator ignore input unless dcode-ai runs as administrator too.
- **macOS:** allow your terminal app under System Settings › Privacy & Security › **Screen Recording** and **Accessibility**.
- **Linux:** an X11 session.
- **WSL:** WSL can't see the Windows desktop, so dcode-ai starts the Windows build of itself (`dcode-ai.exe desktop serve`) and works through it. It uses `DCODE_AI_WINDOWS_EXE`, a copy in `~/.dcode-ai/windows/<version>/`, or `dcode-ai.exe` on PATH. If none is found, it downloads this version's Windows release from GitHub and checks its SHA-256 first. `dcode-ai desktop setup` does that ahead of time. Set `DCODE_AI_DESKTOP=local` to use the Linux (WSLg) desktop instead.

`dcode-ai desktop status` shows which desktop it reaches and what it supports.

**DeskDive (optional).** `dcode-ai dive setup` can still add [DeskDive](https://github.com/lymvista/DeskDive) as an MCP server if you've installed it; `/dive` doesn't need it.

**What it is not.** OpenAI's Skydive streams live video into its own model. dcode-ai works on the providers you sign in to, which don't take live video, so `/dive` is a fast screenshot loop.

## Browser control

The `browser` tool lets the agent use a real Chrome / Edge window: navigate,
read the page (a text outline with numbered elements), click, type, press
keys, scroll, go back, take a screenshot (`.dcode-ai/screenshots/`), read the
console and run JavaScript, work with tabs (`tabs`, `switch`, `new_tab`)
and `wait_for` text to appear or disappear. Every page-changing action is
recorded: `/browser save [name]` writes the steps to
`.dcode-ai/browser-steps/<name>.json` and the agent can `replay` them (each
element is found again by what it is, not its number). Screenshots are shown
to models that can see images (API backend, Copilot). When the tab it drives is closed or blank and you are on
another tab, it follows yours.

`look` takes a screenshot with every element's number drawn on it (and says
when nothing changed); `do {steps}` runs several actions in one call;
`point {ref, note}` highlights an element for you (guide mode).

`find {query}` returns only the elements and text that mention the query,
which is much smaller than a snapshot. To keep requests small, a click, key press, scroll, `wait_for` or submitted
form on the same page returns only what changed (new elements, new text);
the agent asks for a full `snapshot` when it needs one. An element keeps its
number until the page is left. Rewinding code and conversation (`Esc Esc`)
also takes the browser back to the page that was open then; anything
already sent to a site stays sent.

Your everyday Chrome profile can't be driven: since Chrome 136 Chrome
ignores remote debugging on the default profile (protection against cookie
theft). Sign in once in dcode-ai's browser instead — the logins stay.

- The first use launches dcode-ai's own browser (separate profile in
  `~/.dcode-ai/browser-profile`, or `%LOCALAPPDATA%\dcode-ai` for the Windows
  browser from WSL) on debug port 9333. Sign in to sites there yourself;
  the logins stay for later sessions.
- **dsurf:** when the dsurf browser is
  running, `browser` uses it instead of launching Chrome. dcode-ai finds it
  through `dsurf/running.json` (also a Windows dsurf from WSL) and talks to it
  through `dsurf-mcp --relay` and dsurf's owner-only control socket — no
  debug port is opened. dsurf asks you once before letting dcode-ai in, and
  dcode-ai works in dsurf's isolated agent window. `/browser dsurf tab` works
  in the tab you're looking at instead (dsurf asks first); `/browser dsurf`
  goes back to the agent window. Cookies stay inside dsurf (`/browser
  remember` is not needed). `DCODE_AI_BROWSER_BACKEND=chrome` turns this off.
- **Pick the browser:** `/browser use chrome`, `/browser use dsurf` or
  `/browser use auto` (dsurf when it's running, else Chrome — the default)
  switches at once, even while the agent is working, and saves the choice as
  the default (`[web] browser = "auto" | "chrome" | "dsurf"` in
  `~/.dcode-ai/config.toml`). With `dsurf` chosen and dsurf not running,
  the `browser` tool says so instead of opening Chrome.
- dsurf's agent panel can also run **on** dcode-ai (dsurf → agent settings →
  dcode-ai): dsurf starts `dcode-ai acp`, and the `browser` tool follows the
  tab you're on, without separate prompts. The panel needs dcode-ai 1.1.3+;
  dcode-ai removes dsurf's launch token from its environment at startup, so
  commands it runs never see it. On Windows, dsurf uses a `dcode-ai.exe` on
  the Windows PATH before the one in WSL — keep that copy updated too.
- If you decline dcode-ai in dsurf, it doesn't ask again this session
  (`auto` uses Chrome); `/browser dsurf` or `/browser use dsurf` asks again.
  `/browser` status never waits on dsurf's prompt. A `running.json` left by a
  dsurf that crashed is ignored (its pid is checked).
- **`/browser doctor`** checks each step — every `running.json` (pid alive,
  version, relay), starting the relay, dsurf's answer (version, features),
  the tab list — and says which one fails. The relay's own error line is
  included in connect errors.
- Page loads are awaited on the page's own load events instead of polling,
  so each step through dsurf (or Chrome) is quicker.
- dsurf only opens http(s) pages: for local files, serve the folder (e.g.
  `python3 -m http.server`) or use `DCODE_AI_BROWSER_BACKEND=chrome`. If you
  close the agent's tab, the next `browser` call carries on in a new one.
- To use your own browser profile, start Chrome with
  `--remote-debugging-port=9222` and run `/browser connect 9222`.
- `DCODE_AI_BROWSER` picks the executable. On WSL this needs
  `networkingMode=mirrored` (the Windows browser's port must be on
  localhost).
- Permissions: reading the page never asks; navigating, clicking and typing
  ask in default mode and run in accept-edits / auto mode; `eval` asks,
  except that auto mode lets a model check approve it. Password fields are never typed into.

## Seeing and sharing a session

| Command | What it does |
| --- | --- |
| `/office` | The Agent Office: every agent as an animated pixel-art character at a desk, acting out what it does (typing, reading, running commands, hand up for your approval), with a speech bubble; ←/→ picks one to see its activity. The people on the session are there too, under their names: you at the first desk, whoever joined (`dcode-ai join`) at a guest desk, whoever has the `/watch` page open standing with a mug; what someone says shows in a bubble. Also the dashboard's `office` tab (`Alt+5`), with who is here listed under the room |
| `/auto` | What ran without asking you: edits, commands and connected tools, each under the message it was for; Enter opens rewind there to undo the file changes (changes in other services stay) |
| `/timeline` | The session as steps (your messages, tool calls, replies, compactions) with a scrubber bar; ←/→ to move, Enter on one of your messages rewinds there |
| `/files` | Files the agent read and edited this session (also the dashboard's `files` tab, `Alt+4`) |
| `/watch` | A live, read-only web page of this session (link copied). This machine only; `/watch lan [port]` shares it on your network (a fixed port such as `/watch lan 8787` lets you allow it in the firewall once; on WSL it prints the commands); `/watch stop` ends it. Each link has its own token, nothing goes through an outside service |
| `/invite` | Let someone on another computer join with one line: prints (and copies) `dcode-ai join <ip>:8788/<key> --name <their name>`. You're asked before each person gets in. `/invite web` also gives a browser link (no install; plain HTTP), `/invite <port>` another port, `/invite --let-approve` lets guests approve and stop too, `/invite stop` ends it |
| `/call` | A voice call with the people on this session (guests on `/invite` and `dcode-ai join` terminals type `/call` to join). In a call: `/call ptt` (hold Ctrl+Space to talk), `/call volume <name> <0-200>`, `/call echo on\|off`. `/mute` toggles your microphone, `/hangup` leaves. Never recorded or logged; headphones avoid echo. Needs PulseAudio/PipeWire on Linux (WSLg on Windows 11) |
| `/invite lan` | An invite for this network (and Tailscale) only, without the peer-to-peer link |
| `/invite relay <host:port>` | Invite through a relay you run (`dcode-ai relay serve` on a machine both sides can reach): people join from any network, no VPN. The relay only passes encrypted bytes |
| `/chat` | The chat window: the dashboard's team tab, with a box to type in (Enter sends, Esc back). `/chat <text>` sends a line directly |
| `/chat <text>` | Talk to the people on this session — not sent to the agent. `/chat` alone shows the recent chat; it's also in the dashboard's `team` tab (`Alt+6`) |
| `/board` | The project's task board, full screen (kanban: Backlog · To do · In progress · Review · Done). `/board add <title>`, `/board list`, `/board plan <goal>` (the agent lays out milestones and cards with blockers and review gates), `/board run [n]` (the head agent works the ready cards with up to `n` sub-agents in parallel, each in its own worktree; gated cards wait in Review for you). Kept in `.dcode-ai/board/board.json`, shared by the project's sessions |
| `/chat image <file>`, `/chat open [n]` | Send a picture to the people here (shrunk to 1280 px); open the n-th picture of the chat (the last by default) in your viewer |
| `/todo` | The shared to-do list: `/todo <text>` adds, `/todo done <n>` ticks off, `/todo` lists. Everyone on the session sees it, and the agent gets the open items with each prompt (not shown in the transcript) |
| `/people` | Who is with this session: you, guests on `/invite` (terminal or browser), `dcode-ai join` terminals, `/watch` viewers |
| `/kick <name>` | Remove an invited guest; their invite no longer lets them back in |
| `/handoff <note>` | Writes `<session>.dcode-session` (secrets masked) with your note, the open todo list and the changed files; the teammate imports it and says "continue" |
| `/sounds on\|off` | A bell when a turn of 10s+ finishes or dcode-ai needs an approval or an answer |
| `/speak` | Reads the last reply aloud (system voice; code blocks skipped) |

`dcode-ai join <id>` attaches a second terminal (or a teammate over SSH) to a
running session: it shows the session live; lines you type are queued as
messages; `/approve`, `/deny`, `/stop` and `/quit` work as you'd expect.
`--name` sets the name the others see (default: git `user.name`, else your
login). The session shows `⇢ Priya joined`, `⇢ Priya: <message>` and
`⇠ Priya left`, and the agent gets the message as `(from Priya) …`. Someone on
the `/watch` page can type a name at the top; while the page is open they
are in the office as watching. Names are display-only (letters, digits,
spaces and `-_.`, 24 characters at most); they are not a login.

### Joining from another computer: `/invite`

1. The host types `/invite`. It prints one line (and copies it):
   `dcode-ai join 192.168.1.9:8788/Qk3f… --name <your name>`.
2. The guest runs that line with their name. The host sees
   **"Priya (192.168.1.20) wants to join — let them in?"** and picks:
   - **to watch and chat**: they see everything live, chat with people
     and join calls; nothing they send reaches the agent;
   - **to drive**: they can also ask the agent to do things;
   - **No**.
   Letting someone drive while you're in auto mode switches you to default
   mode, so the agent asks you before acting on their requests.
3. The guest gets the same dcode-ai interface as the host, with the
   conversation so far, and types to send messages. `/office` and
   `/timeline` work (the host's desk says "(host)", theirs "(you)");
   commands that would change the host's session (`/model`, `/login`, …)
   say they aren't available; `/quit` leaves. `--plain` gives plain text
   instead. Guests don't need to be signed in.

- The connection is encrypted and authenticated with the invite's key
  (Noise `NNpsk0`); a wrong or old key can't even knock. Each `/invite`
  makes a new key; `/invite stop` ends it and disconnects guests.
- Drivers send messages only; approvals and stopping a turn stay with you
  unless you use `/invite --let-approve`.
- `/invite web` also prints a browser link on the same port, for people
  without dcode-ai: they type a name, press "Ask to join", and after your
  yes get a message box. It's plain HTTP, so others on the same network
  could read that page.
- WSL: allow the port once with the firewall commands `/invite` prints
  (the default port 8788 stays the same, so it's once).
- **Any network, nothing to set up**: the line also has a direct
  peer-to-peer id (`p2p-…`). `join` tries your network's addresses first,
  then dials that id: a direct, hole-punched QUIC link, or through iroh's
  public relays when the two networks can't be punched through. The link
  is authenticated with the host's key and the usual invite handshake runs
  inside it, so relays only ever pass encrypted bytes and never see the
  invite key. Each `/invite` gets a fresh id. `/invite lan` (or
  `DCODE_AI_P2P=0`) leaves it out.
- With Tailscale: run `dcode-ai setup tailscale` once on both
  computers (it asks before installing; you sign in through Tailscale).
  `/invite` then adds this machine's Tailscale address to the line, and
  `join` tries each address. Don't open the port on your router.
- If a guest's connection drops, they reconnect on their own (no knock;
  within 20 s nobody sees them leave). `/kick <name>` removes them for good.
- `/invite web` and `/watch lan` also print the link as a QR code.
- Guests use `/chat`, `/todo` and `/people` too; their header shows your
  project and name.
- Voice: `/call` (host, then each guest), `/mute`, `/hangup`. In a call:
  `/call` opens a menu (mute, push-to-talk, echo, volume per person, hang
  up); typed forms also work: `/call ptt` turns push-to-talk on (hold
  Ctrl+Space), `/call volume <name> <0-200>` sets someone's volume for you,
  `/call echo off` turns echo reduction off (with headphones).
- `dcode-ai join <id>` on the same machine gets the full interface and can
  join the call too (no knock; it uses the host's private local invite). Each
  person's voice goes to the host, who passes it to everyone else in the
  call; silence isn't sent. The browser page can't join calls (browsers
  allow the microphone only over HTTPS).

## Guards against runaway turns

- A turn pauses only when the same tool call repeats 4 times in a row (a
  loop). Send "continue" to go on. Long turns are never paused for their
  size.
- A tool output over 16,000 characters is shortened in the conversation
  (head and tail); the whole output is saved under `.dcode-ai/tool-output/`
  (the last 50) and the agent reads the part it needs.

## Context window and compaction

One window for everything: the model's (200k, or 1M for `…[1m]` models),
compared with the prompt size the provider reported for the last request
plus what was added since. The footer shows how full it is
(`▰▰▰▱▱ 58%`). From ten points before the automatic compaction it turns amber
and says when it happens; `/context` shows the details.

- **Auto-compact point**: the window minus room for the reply (up to 32k)
  and for the summary request (7.5%, at least 13k), kept between 60% and
  90% — about 77% on a 200k window. `[memory.context] auto_compact_at = 70`
  sets it as a percentage instead.
- At that point old tool output is cleared first (file reads, pages and
  command output beyond the newest 40k tokens become a one-line stub; no
  model call). If that is enough, nothing else happens; it is done at most
  once between compactions, and also when the session was idle for five
  minutes (the provider's cache is gone then anyway).
- Otherwise the older history is summarized by the cheap model (Haiku, or
  `[model] compact_model`). What stays: the summary, framed as a hand-off;
  your own recent messages word for word (up to 20k tokens); the list of
  files changed; and the latest messages (15% of the window).
- A compaction that doesn't make the history at least 30% smaller is thrown
  away. After three of those in a row automatic compaction pauses until you
  run `/compact`.
- It runs before a turn and, at most once, in the middle of a long turn.
  Every rewrite of old history makes the provider read the whole prompt
  again without its cache (on the Claude Code backend it restarts the
  `claude` process), which is why it waits until it's needed.

## Look of the working line

```toml
[ui]
working_style = "bar"   # bar (default) · dots · plain (no animation)
shimmer = true          # sweep a highlight across the label
```

