<div align="center">

<img src="docs/assets/logo.svg" alt="" width="112">

# dcode-ai

### Three agents race on your task. You keep the best diff.

`/bestof 3 fix the flaky test` runs three attempts in parallel git worktrees (on different models if you like), compares their diffs and test results, and merges the one you pick. One open-source Rust binary, on the plan you already pay for.

Sign in with **Claude**, **GitHub Copilot**, **ChatGPT** or **OpenRouter** (hundreds of models), or run a **free local model**. Your Claude Code plugins, `.mcp.json`, skills, commands, agents and hooks work unchanged. Works in your terminal, in [herdr](https://herdr.dev) and in Zed (ACP). New: **`/dive`** looks at the screen and clicks through your app while you watch, type or talk.<br>
No API keys · no Electron · no Node · MIT

[![GitHub stars](https://img.shields.io/github/stars/Dhanuzh/dcode-ai?style=for-the-badge&color=f0c060&labelColor=211d1b)](https://github.com/Dhanuzh/dcode-ai/stargazers)

[![Release](https://img.shields.io/github/v/release/Dhanuzh/dcode-ai?style=for-the-badge&color=d97757&labelColor=211d1b)](https://github.com/Dhanuzh/dcode-ai/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Dhanuzh/dcode-ai/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=211d1b)](https://github.com/Dhanuzh/dcode-ai/actions)
[![Rust](https://img.shields.io/badge/rust-stable-e8e2dc?style=for-the-badge&logo=rust&logoColor=white&labelColor=211d1b)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-7fbf7f?style=for-the-badge&labelColor=211d1b)](#license)

**[Install](#-install)** · **[Quick start](#-quick-start)** · **[Highlights](#-highlights)** · **[Features](#-features)** · **[Work together](#-work-together)** · **[Configuration](#%EF%B8%8F-configuration)** · **[Docs](#-documentation)** · **[Changelog](CHANGELOG.md)**

<br>

<img src="docs/assets/demo.gif" alt="A real dcode-ai session: /bestof 3 asks for a retry with backoff. Three agents work at the same time, then a panel shows the attempts side by side with files, lines, time, tokens and tests, a star on the recommended one, and the picked attempt is merged" width="860">
<br><sub>A real session on Claude Sonnet: 87 seconds from Enter to the comparison, played at 9.5× speed while the agents work.</sub>

</div>

<br>

## ✨ Why dcode-ai

<table>
<tr>
<td width="50%" valign="top">

### 💳 Uses what you already pay for
Your **GitHub Copilot** subscription, your **ChatGPT plan** (`dcode-ai login codex`), **OpenRouter** for Claude, GPT, Gemini, DeepSeek and more with one browser sign-in (`dcode-ai login openrouter`), or **Claude** through Anthropic's Console sign-in. OAuth sign-in only, no API keys to paste. Or **free and offline** with a local model in Ollama or LM Studio (`/provider local`). `model = "auto"` sends quick questions to a cheap model and real work to a strong one.

</td>
<td width="50%" valign="top">

### 🧩 Speaks the Claude Code ecosystem
Plugins, marketplaces, `.mcp.json`, skills, commands, agents and hooks work unchanged, with about 2,700 plugins a keystroke away.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 🚀 Built to spawn work
**`/bestof 3 <task>`** has three agents do the same task in parallel git worktrees (on different models if you like), compares their diffs and checks, and merges the one you pick. **`/fleet`** splits a big task across sub-agents. Plus detached sessions, background agents, `/goal` loops, `/schedule` runs, NDJSON streams, Unix-socket IPC and a CI mode.

</td>
<td width="50%" valign="top">

### ⚡ Fast, careful with credit
One Rust binary: starts in about 5 ms and uses 13 MB at start ([measured](docs/benchmarks.md)). Solved 17 of 20 hard Python exercises on the first try, without seeing the tests ([how, and what it doesn't show](docs/benchmarks.md#20-hard-python-exercises-17-solved-on-the-first-try)). The model's whole context window (1M on Claude 5.x) with early compaction so turns stay cheap, a tool list that never breaks the prompt cache, keep-warm pings and idle compaction so a pause doesn't cost the cache, Code Mode scripts and `browser_task` helpers that keep tool output out of the context, sub-agent budgets, and `/cost today|week` shows where every token went.

</td>
</tr>
</table>

## 📦 Install

<table>
<tr><th>Linux / macOS</th><th>Homebrew</th><th>Windows (PowerShell)</th></tr>
<tr>
<td>

```bash
curl -sSL https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.sh | bash
```

</td>
<td>

```bash
brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
brew install dcode-ai
```

</td>
<td>

```powershell
irm https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.ps1 | iex
```

</td>
</tr>
</table>

Prebuilt for **Linux** (x86_64, arm64), **macOS** (Intel, Apple silicon) and **Windows** (x86_64). Every archive ships a `.sha256` checksum, and the installer verifies it.

**Staying current:** new releases install themselves in the background, like Claude Code (`[ui] auto_update = false` or `DCODE_AI_AUTO_UPDATE=0` turns that off). `/restart` switches to it right away and keeps the conversation; otherwise the next start says which version you came from and what's new since then. Or run `/update` inside a session, or `dcode-ai update` (`--check` only looks). When `/usr/local/bin` needs sudo, the installer offers `~/.local/bin` instead, so updates never need sudo. If you do pick a system folder, `/update` asks for the password in a masked popup.

<details>
<summary><b>Pin a version, install without sudo, or build from source</b></summary>

```bash
# a specific release
curl -sSL https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.sh | DCODE_AI_VERSION=v1.0.28 bash

# user-local, no sudo
curl -sSL https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.sh | DCODE_AI_INSTALL_DIR="$HOME/.local/bin" bash

# from source (Rust 1.91+)
cargo build --release
sudo cp target/release/dcode-ai /usr/local/bin/
# lean: no on-device speech to text (Whisper), no peer-to-peer invites
# (invites still work on your network, over Tailscale and the relay)
cargo build --release --no-default-features
# or pick: --no-default-features --features speech   (or p2p)
```

On Windows, `search_code` uses ripgrep: `winget install BurntSushi.ripgrep.MSVC`.

</details>

## 🏁 Quick start

```bash
cd my-project
dcode-ai
```

The first launch opens a sign-in picker (also `dcode-ai login`): each choice shows whether it's signed in, ready, or what's missing, and the cursor starts on one that works on this machine.

| Provider | Sign in | How it works |
| --- | --- | --- |
| **Claude** | `dcode-ai login anthropic` | Anthropic API through Console sign-in with Anthropic's `ant` CLI, billed to your Console org. Using your Claude plan through your own `claude` is opt-in (`backend = "claude-code"`), and unofficial: see [Is this allowed?](#-is-this-allowed) |
| **GitHub Copilot** | `dcode-ai login copilot` | GitHub device login. `/models` lists everything on your plan (Claude, GPT, Gemini, …). Only your own prompts count as premium requests. |
| **Codex (ChatGPT)** | `dcode-ai login codex` | **Sign in with ChatGPT**: OpenAI models billed to your own ChatGPT plan, through OpenAI's sign-in for open-source apps (preview). dcode-ai registers its own client for you and this machine; `/models` lists what your plan offers. |
| **OpenRouter** | `dcode-ai login openrouter` | Browser sign-in to OpenRouter: one account for Claude, GPT, Gemini, DeepSeek, Kimi and hundreds more, billed to your OpenRouter credits (`:free` models cost nothing). OpenRouter issues a key for dcode-ai; revoke it any time at openrouter.ai/settings/keys. |

Switch any time with `/provider` and `/model` (Claude aliases: `opus`, `sonnet`, `haiku`, `fable`). See [configuration](docs/configuration.md).

```bash
dcode-ai -p "explain the architecture of this project"   # one-shot answer
dcode-ai -p "make the parser faster" --bestof 3          # 3 attempts race in worktrees, best one named
dcode-ai -p "sign up on localhost:3000, report what breaks" --dive   # look at the app and use it
dcode-ai -c                                              # continue the last session
dcode-ai -r                                              # pick a session to resume
dcode-ai login                                           # sign in / switch: Claude, Copilot, ChatGPT, OpenRouter, local
dcode-ai spawn --prompt "refactor the auth module"       # detached; attach later
```

> [!TIP]
> Press `?` on an empty prompt for every shortcut, and type `/` to browse all slash commands.

## ❓ Is this allowed?

What each sign-in does, plainly:

| Provider | Route | Status |
| --- | --- | --- |
| **Claude, `backend = "api"`** (default) | Anthropic's own `ant` CLI signs you in to the Console; dcode-ai calls the Messages API. | Supported by Anthropic for third-party apps. Billed to your Console org. |
| **Claude, `backend = "claude-code"`** (opt-in) | dcode-ai runs your own signed-in `claude` as a model. It never reads or stores your Claude token. | **Unofficial.** Anthropic's terms limit Claude plan sign-in to Claude Code and Claude.ai, and Anthropic may block it. Use it at your own risk. |
| **GitHub Copilot** | GitHub device login; requests say they come from `dcode-ai/<version>`. | **Not an official GitHub integration yet.** GitHub officially supports some third-party tools; dcode-ai is not one of them until GitHub approves it. |
| **Codex (ChatGPT)** | OpenAI's "Sign in with ChatGPT" for open-source apps, with a client registered for you. | Uses OpenAI's published flow for open-source apps (preview). |
| **OpenRouter** | OpenRouter's own OAuth PKCE sign-in for apps; OpenRouter issues a key for dcode-ai, kept in `~/.dcode-ai/auth.json`. | Supported by OpenRouter for third-party apps. Revoke the key at openrouter.ai/settings/keys. |
| **Local** | Ollama or LM Studio on your machine. | Yours. No account. |

dcode-ai never extracts or reuses another product's tokens or OAuth client.

## 🌟 Highlights

<table>
<tr>
<td width="33%" valign="top">

#### ⏪ Rewind anything
`Esc` `Esc` takes code, conversation or both back to any earlier message — even after a compaction or a restart. Sessions save after every step and resume in full.

</td>
<td width="33%" valign="top">

#### 🤖 Agents that spawn agents
Sub-agents work in their own git worktrees and you merge, keep or discard their changes. `/goal` keeps going until the job's done.

</td>
<td width="33%" valign="top">

#### 🛡️ Safe by default
Edits and unfamiliar commands ask first. Commands are parsed, not pattern-matched, and destructive ones are refused. Optional sandbox.

</td>
</tr>
<tr>
<td valign="top">

#### 🖥️ Dashboard
`Ctrl+\` for a full-screen view of the project explorer, diffs with per-hunk revert, sub-agents, the team chat and the office, all mouse friendly.

</td>
<td valign="top">

#### 🛠️ Fix from anywhere
A command fails in any terminal: press `Alt+F` and dcode-ai opens on it, finds out why and fixes it.

</td>
<td valign="top">

#### 🤿 `/dive`: it looks at the screen and acts
`/dive sign up on localhost:3000 and tell me what breaks` opens your app and uses it like a person: it reads the page, takes a screenshot with numbered marks when it needs to see, fills a whole form in one step, and tells you what happened. Type or talk while it works to steer it, and press Esc to stop it.
- **Guide mode:** `/dive guide <task>` highlights what to click and you do the clicking.
- **Every prompt:** `/dive on` makes every prompt a dive, and `/dive voice` runs it hands-free (speech is turned into text locally; `/talk model small.en` hears best).
- **Save a task, run it again:** after a desktop task, click **Save this task** (or `/dive tasks save morning-report`). Next time its steps run by themselves, without a model call for each one, after you approve the list once.
- **The Dive panel:** `/dive` opens a small animated native card in the middle of your screen (top right on macOS and Linux). Answer permission prompts right there: **Accept**, **Always allow** or **Reject**. Drag it anywhere; on Windows it glides aside when the agent needs to click under it. It shows a live status orb, the current step and the reply, and grows only as needed. Type or talk into it **while it works** to change what it's doing ("no, use Chrome"), or press Stop.
  - **Ctrl+Alt+D** brings it up from any app; press it again to talk (Windows and WSL; `/dive hotkey` changes it).
  - It's silent unless you turn on its speaker button.
  - It never takes the keyboard from the app being driven, and it's hidden from the screenshots the model sees.
  - `/dive panel off` keeps it closed.
- **Safety:** clicking Delete, Send or Pay on a real site asks first. Payments ask even in bypass mode. Your own localhost app asks nothing extra.
- **Any app on the desktop, built in:** outside the browser it uses the `desktop` tool: a screenshot with the front window's buttons and fields numbered (Windows UI Automation, macOS Accessibility; on Linux X11 it clicks by position), then clicks, typing and keys. Moving the mouse or typing pauses it, Esc twice stops it, and it never touches dcode-ai's own terminal. Nothing to install: in WSL it drives the Windows desktop through the Windows build of dcode-ai, fetched on first use (`dcode-ai desktop setup`). `dcode-ai desktop status` shows what your desktop supports.

It runs on whichever provider you're signed in to. Unlike OpenAI's Skydive, it's a screenshot loop, not live video, and it says so when nothing changed.

#### 🌐 A real browser — and desktop apps
The agent drives Chrome or Edge — or dsurf; `/browser use chrome|dsurf|auto` picks one, even mid-turn, and saves it as the default — sees screenshots, follows your tabs, and records steps you can replay. `/app open vscode|slack|teams|outlook|…` (or just asking it) lets it drive Electron and WebView2 desktop apps the same way — `--new` opens a separate copy beside your own, `/app connect` attaches to one already running. Long web or app jobs run in a `browser_task` helper.

</td>
</tr>
</table>

<details>
<summary><b>✨ Extras: the Agent Office, live pairing, voice, narrated videos and more</b></summary>

<table>
<tr>
<td width="33%" valign="top">

#### 🏢 Agent Office
Watch your agents work as animated pixel-art people at their desks, typing, reading, running commands, and raising a hand when they need you.

</td>
<td width="33%" valign="top">

#### 👥 Code together
`/invite` prints one line for a teammate to join. They get your live session in the same interface, end-to-end encrypted, with no server to set up.

</td>
<td width="33%" valign="top">

#### 📞 Voice calls
`/call` to talk while the agent works, like a Teams call. Echo reduction, push-to-talk, and a volume per person. Never recorded.

</td>
</tr>
<tr>
<td valign="top">

#### 🎬 Narrated demo videos
`/record <what to show>`: the agent does it in the browser (or on the whole screen), then edits it like a pro screen recorder — zooms, cursor, captions, narration, chapters, a 9:16 short and a how-to guide.

</td>
<td valign="top">

#### 🎙️ Talk to it
`/talk` turns speech into text on your machine. Say "hey dcode" (`/talk wake`), speak any language (`/talk lang`), or hold a hands-free conversation with spoken replies.

</td>
<td valign="top">

#### 📊 Your day, recapped
`/recap` makes a card and a short video of what you and the agent did today — commits, lines, sessions, tokens — with streaks and achievements.

</td>
</tr>
</table>

<p align="center">
<img src="docs/assets/agent-office.png" alt="The Agent Office in a terminal: pixel-art people at desks — you with a notebook, the dcode-ai agent at its laptop with a “done ✓” bubble — and the selected one's details below" width="860">
<br><sub><code>/office</code>: you and every agent at a desk, live. Teammates who join sit there too.</sub>
</p>

</details>

## 📸 Screenshots

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/assets/slash-options.png" alt="Typing /video in dcode-ai drops down its options — list, open, preview, render, render all, edit, short, script — each with what it does">
<br><sub>Every <code>/</code> command shows its options as you type.</sub>
</td>
<td width="50%" valign="top">
<img src="docs/assets/command-palette.png" alt="The Ctrl+P palette searching for 'check': /checkpoint first among commands, with its full description, then your checkpoints">
<br><sub><kbd>Ctrl</kbd>+<kbd>P</kbd> searches and runs commands, prompts, files, text (<code>#</code>), settings (<code>:</code>), sessions, checkpoints and videos (<code>!</code>) — what you use most comes first.</sub>
</td>
</tr>
<tr>
<td valign="top">
<img src="docs/assets/sessions.png" alt="The line that ends a task (time, files changed, tests passed), then a checkpoint taken, a $5 budget set, a fact pinned and the checkpoint list">
<br><sub><code>/checkpoint</code>, <code>/budget</code> and <code>/pin</code>: snapshots, a cost limit that asks, facts that survive compaction.</sub>
</td>
<td valign="top">
<img src="docs/assets/recap.png" alt="The /recap card: today's commits, lines added, files changed, sessions, tokens and day streak, with achievement badges">
<br><sub><code>/recap</code>: your day as a card and a short video, with streaks and achievements.</sub>
</td>
</tr>
<tr>
<td colspan="2" valign="top">
<img src="docs/assets/split-side-chat.png" alt="The dashboard split: the conversation in the middle, a side chat pane answering a question with formatted text, and the Agent Office on the right">
<br><sub>The split workspace (<kbd>Alt</kbd>+<kbd>\</kbd>): a side chat — or a sub-agent at work — next to the conversation. Side answers are formatted and never interrupt the agent.</sub>
</td>
</tr>
</table>

## 🧰 Features

### ⌨️ Made for the terminal

| | |
| --- | --- |
| **Permission modes** | `Shift+Tab` cycles default → ⏵⏵ accept edits → ⏸ plan → ⏵⏵ **auto** (does what you asked for; asks before pushing, publishing, paying, or anything you didn't ask for) |
| **Options in the `/` menu** | Type `/video ` (with a space) and its options drop down — the same for every command that has them; Tab or Enter picks one |
| **Talk while it works** | `Enter` steers the running turn; `Tab` queues a message for after it. UI-only commands (`/term`, `/split`, `/btw`, `/agents running`, `/browser use …`, `/queue`) act at once instead of queueing; `/queue` lists what's waiting, `/queue drop <n>` / `clear` removes it |
| **Stop just one thing** | `Esc` stops a running shell command and the agent carries on; `Esc` again stops the turn. Long commands show a spinner, elapsed time and live output |
| **Find** | `Ctrl+F` searches the whole conversation; `Enter` (or a click, in the dashboard) goes to the match — in place in the dashboard, in the full transcript inline (`/` searches there, `n`/`N` next/previous). `Ctrl+S` takes the search to past sessions, and resuming one lands on the match; `dcode-ai sessions --search "<words>"` does the same from the shell. `Ctrl+R` searches the prompts you sent. In the full transcript, `y` copies the code block in view; paste a session id (or a `dcode-ai://session/<id>` link) into `Ctrl+P` to jump to it |
| **Pins** | `Ctrl+K` on an empty prompt pins the latest reply; `Ctrl+X K` lists your pins (`Enter` puts one back in the prompt, `F6` copies) |
| **Context** | `@` fuzzy file search, `[Image #N]` paste (`Ctrl+V`, or `Alt+V` on Windows/WSL) — scaled to what the model uses before sending, `!` shell mode, `# note` memory |
| **Commands** | The `/` menu puts your recent commands first, groups the rest, and finds a command by a word in its description |
| **Diffs** | Approvals show a line-numbered diff (the choices always stay on screen); `/diff` or `/diff open` opens a full-screen viewer with hunk revert |
| **Insight** | `/context` grid with the window and compaction points, `/usage` token breakdown with cache hit rate, `/cost today\|week\|month` history by day, model and sub-agent (and what `model = "auto"` saved), a note when the prompt cache misses and why, `/effort`, `Ctrl+T` thinking |
| **Looks** | Claude's dark, light, colorblind-friendly and ANSI themes with a live `/theme` preview, plus `tokyonight`, `catppuccin`, `gruvbox`, `dracula`, `nord` … |
| **Comfort** | Desktop notifications, `/sounds` and `/speak`, `/terminal-setup` for Shift+Enter, `/vim` keys, `--plain` for screen readers |

### 🖥️ The dashboard (`Ctrl+\`)

| Tab | What you see |
| --- | --- |
| `Alt+1` **context** | The plan, token use, context fill, MCP servers |
| `Alt+2` **changes** | Every changed file. Review and revert per hunk |
| `Alt+3` **agents** | Sub-agents and what each one is doing right now |
| `Alt+4` **files** | Your **project explorer** (`.gitignore` respected), marking what the agent read (`·`), edited (`✎`) and is on now (`◉`). `Enter` adds `@file` to your message |
| `Alt+5` **office** | The Agent Office. Teams are drawn small so everyone fits |
| `Alt+6` **team** | Chat with the people on the session (paste a screenshot with `Ctrl+V`), plus the shared to-do list |
| `Alt+7` **scratch** | What the agent made along the way, live: test logs, screenshots, API responses, previewed (pictures as colour thumbnails) |
| `Alt+8` **swarm** | The swarm board: what each sub-agent claimed, its findings and questions, and workflow progress |

**Hide the side panels:** `Alt+L` hides or shows the left panel (session, agents), `Alt+R` the right one (the tabs above); the conversation takes the room, and the choice is remembered. Also `/dashboard left` / `/dashboard right`, remappable with `/keymap left_panel <key>` / `/keymap right_panel <key>`.

**Split workspace:** `Alt+\` (right) or `Alt+-` (below) opens a pane next to the conversation — a sub-agent at work, or a side chat. The message box writes to the focused pane (`Alt+O` or click to move, `Alt+A` changes what it shows, `Alt+W` closes it); the layout is remembered. `/split right|below|next|show|close` does the same (and `Ctrl+X` then `|` where the terminal doesn't take Ctrl+X).

**Terminal pane:** `/term` (or `Alt+T`) opens your shell — press it again to hide the pane while the shell keeps running, and again to bring it back — (PowerShell on Windows; `DCODE_AI_SHELL` picks another) in a pane beside the conversation, in the workspace folder, so you can run commands without leaving dcode-ai. From the inline view it switches to the dashboard first. While the pane has focus every key goes to the shell, including Ctrl+C, Tab and arrows, so vim, htop and the like work. `Alt+Z` gives it the whole screen, `Shift+PgUp` or the mouse wheel scrolls its history, `Alt+O` returns to the conversation and `Alt+W` ends the shell (from the conversation too, or while hidden); a hidden shell that exits tells you. Both keys can be remapped (`/keymap terminal <key>`, `/keymap close_pane <key>`). `Ctrl+\` back to inline keeps the shell running.

Click, scroll, drag to select and copy, and resize the side panels. `/timeline` scrubs through the session step by step; `/auto` lists what ran without asking you.

### 📋 A task board with a head agent (`/board`)

A Jira-style kanban for the project: **Backlog · To do · In progress · Review · Done**, with keys (`DCO-12`), priorities, blockers, milestones and review gates. Shared by every session in the project. Two spaces, kept apart: **Personal** (yours, this computer only) and **Jira** (synced with a Jira project).

| | |
| --- | --- |
| **Plan** | `/board plan <goal>`: the agent splits the goal into milestones and cards, with what blocks what and gates where you should check |
| **Run** | `/board run [n]`: the head agent takes the ready cards (nothing blocking them), starts up to `n` sub-agents in their own worktrees in parallel, moves each card along and picks up what became unblocked. Gated cards wait in Review for you |
| **Jira** | `/board jira SHOP` links the Jira space through Atlassian's MCP server: tickets come in, new Jira cards become tickets (required fields filled in), moving or renaming a card updates its ticket; in a card, `t` picks the workflow transition, `c`/`R` comment or reply, `w` logs time, `a` gets attachments, and `●` flags what others did. `/board jira SHOP me [sprint]` keeps only your tickets; `/board jira view add` saves other filters (`v` switches). `/board work SHOP-12` branches, starts the ticket and has the agent work it to a PR linked on the ticket. `/board jira today` is your Jira day at a glance (shown once a day, no model call) and `/board jira doctor` checks the live link. Personal cards never leave your computer |
| **Work it yourself** | Drag cards between columns with the mouse, or: `t` Personal/Jira, `←/→/↑/↓` move, `Shift+←/→` (or `<` `>`) move a card, `n` new, `e` rename, `p` priority, `b` blockers, `g` gate, `Enter` details, `o` open in Jira, `s` sync, `r` run |
| **Find your way** | `/` searches cards, `f` filters by assignee or label, `w` shows swimlanes by epic, `/board wip in_progress 3` sets a work-in-progress limit |

### 👥 Work together

| | |
| --- | --- |
| **Invite** | `/invite` prints one line to send: `dcode-ai join 192.168.1.9,p2p-…:8788/Qk3f… --name Priya`. It works on your Wi-Fi **and from any other network**, with nothing to set up. You're asked before anyone gets in, and choose whether they **watch and chat** or **drive** (ask the agent). Letting someone drive pauses auto mode. End-to-end encrypted with the invite's key |
| **Same interface** | Guests get the full TUI with the conversation so far, the dashboard and the office. They reconnect on their own after a Wi-Fi drop |
| **Voice calls** | `/call` opens a menu for mute, push-to-talk (`Ctrl+Space`), echo reduction and volume per person. Steady on weak Wi-Fi |
| **Chat** | `/chat` opens a chat window for people only; the agent never sees it. `Ctrl+V` sends a screenshot (shown as a thumbnail; `/chat open` views it full size), `/chat image <file>` a picture from disk |
| **Shared to-dos** | `/todo fix the login bug`: everyone sees the list and the agent gets the open items with every prompt. `/todo done` ticks one off |
| **Who's here** | `/people` lists everyone and `/kick` removes someone. Approvals stay with you unless you use `/invite --let-approve` |
| **No dcode-ai?** | `/invite web` adds a browser link and a QR code. `/watch` shares a read-only live page |
| **Hand over** | `/handoff <note>` packs the session into one file for a teammate to continue |

**Where can people join from?**

| From | How |
| --- | --- |
| 💻 The same machine | `dcode-ai join <session-id>`. No knock needed |
| 🏠 The same Wi-Fi or office | The `/invite` line. On WSL, `/invite` prints the one-time firewall command |
| 🌍 Anywhere, nothing to set up | The same `/invite` line. It carries a direct peer-to-peer link ([iroh](https://github.com/n0-computer/iroh): hole-punched QUIC, dialed by the host's key), so people on other networks join with no VPN, no server and no open ports. When two networks can't connect directly, iroh's public relays pass the encrypted bytes. `/invite lan` keeps an invite to your network |
| 🌍 Anywhere, with Tailscale (optional) | `dcode-ai setup tailscale` once on both computers; `/invite` adds the address too |
| 🌍 Anywhere, your own relay (optional) | `dcode-ai relay serve` on a small server you both reach, then `/invite relay <host:port>`. The relay only passes encrypted bytes |

If a join fails, dcode-ai tells you why: different networks, a blocked port, or a Wi-Fi that keeps devices apart.

### 🛠️ Fix from any terminal

```bash
eval "$(dcode-ai hook zsh)"     # in ~/.zshrc — also bash, fish, powershell
```

When a command fails, the shell shows `dcode-ai: Alt+F to fix`. Press `Alt+F` and dcode-ai opens in that folder, already asking why the command failed and how to fix it. It re-runs the command only if that's safe. Only the command, its exit code and the folder are sent — no output, no environment — with secrets in the command masked, and you see the exact text and confirm first.

### 🗂️ Sessions that last

- **Outlives the terminal** (Linux, macOS, WSL): close the terminal and the session keeps running; `dcode-ai` in the folder brings it back with the screen as you left it. `/detach` leaves on purpose, `dcode-ai bg` lists what's running.
- **Crash-safe:** saved after every step of a turn, so a crash or a closed terminal loses nothing.
- **Full resume:** `/resume` brings back the whole conversation in order, quickly, even for sessions with thousands of steps.
- **The `/resume` picker:** a tree of sessions with their forks and sub-agents, search over titles, content *and the files they changed*, and auto-generated titles.
- **Checkpoints that last:** `/undo`, `/redo` and `/rewind` keep their snapshots on disk, so they work after a restart or `/resume`, and across compactions.
- **The whole window, at a sensible cost:** the model's full context window (1M for Claude 5.x; Copilot's own limit per model) with compaction at `compact_at_tokens` (160k) so each turn stays cheap; a tool loop may grow to 400k before compacting mid-work. `/context window full|200k|<n>` changes it for a session.
- **Keep-warm:** on the Anthropic API backend, a pause of 4½ minutes while you're at the terminal gets a cache-price ping that keeps the prompt cache alive (up to 3 per pause, shown in `/cost` as keep-warm), so the next turn doesn't pay full price.
- **Idle compaction:** a long conversation left idle after that is compacted once, just before the provider's prompt cache expires, so your next turn starts small.
- **Small logs:** only what resume needs is stored. `dcode-ai sessions --tidy` shrinks old logs.
- **Nothing lost to compaction:** huge tool outputs are saved whole for the agent to read in parts, and the `context_archive` tool searches the conversation a compaction summarized.
- **`/export` and `/share`** as Markdown with secrets masked, to a file, the clipboard or a secret gist.
- **Named checkpoints:** `/checkpoint [name]` snapshots the whole working tree (untracked files too) without touching your branch or files; `/checkpoint restore <n>` puts it back exactly, after saving the current state so the restore can be undone.
- **Move a session to another computer:** `/move [file]` writes it to one file (secrets masked); `/move import <file>` on the other machine, then `/resume`.
- **A budget that asks:** `/budget <usd>` (or `[session] max_cost_usd`) warns at 80 % and, at 100 %, asks whether to go on with a raised budget instead of stopping cold.
- **Pins through compaction:** `/pin <fact>` keeps a fact word for word through every compaction; `/compact` says what went into the summary.
- **`/tasks`:** everything running in one list — shells, background jobs, sub-agents, schedules and the goal; `/tasks stop <ref>` ends one.
- **`/bugreport`:** one file for an issue — version, the newest crash, the log, config and recent events, secrets masked.
- **`/feedback`:** a picker — bug report or feature request as a prefilled GitHub issue (you review and submit it), rate the last reply good/bad (kept on your machine; `/feedback list`), or report a vulnerability privately.

### 🤖 Agents and automation

- **Sub-agents** in isolated git worktrees, with parent/child lineage. Merge, keep or discard their changes. They can run in the background while you keep chatting, within a token and time budget (`[harness] subagent_max_tokens`, `subagent_max_minutes`). The agents panel under the composer shows each one's task, latest step, time and tokens (failed ones marked `✗`); `↓` on an empty composer (or `Ctrl+G`, or `/agents running`) focuses it: **Enter** views a sub-agent's conversation read-only and live — even while the main agent is busy — showing its task (spawn boilerplate hidden), one-line tool calls (`t` folds them) and its worktree diff; `]` / `[` jump between messages (`m` merges, keeps or discards it; Esc back to the main agent), **`r`** switches to its session and **`/back`** returns (the footer shows `⎇ sub-agent` while you're in one), **`i`** puts its report in the composer, and `x` stops it. Background agents keep running across a switch and their results still reach the main agent; switching while it's busy or agents run asks for a second `r`.
- **Continue, fork, fleet:** the agent continues a sub-agent with `send_message` (history intact, same worktree) instead of starting over; `fork: true` gives a helper the whole conversation; **`/fleet [n] <task>`** splits a task into parallel sub-agents with dependencies and merges their branches as they finish; **`/bestof [n] [--models opus,sonnet] <task>`** has 2–4 sub-agents each do the whole task in their own worktree (on different models if you like), compares their diffs and checks, and merges the one you pick.
- **Swarm board:** sub-agents share a board (`swarm_post` / `swarm_read`): they claim their piece so nobody duplicates it, post findings and ask each other questions; new posts reach the others at their next step. `/fleet board` or the dashboard's swarm tab shows it.
- **Workflows on screen (`/workflows`):** every task live, stop or restart one while the others go on, stages that build on each other, and saved workflows to run again (`/workflows save`, `/workflows run`).
- **Sidekicks (`/sidekick reviewer`):** a read-only helper that stays for the session, looks at each turn's changes and speaks only when it found something. **`/grill`** has a second agent attack the plan before any code is written.
- **Sessions that message each other:** two sessions on the same computer can warn and ask each other; such a message never counts as your permission.
- **Workflow fan-out (`run_workflow`):** the agent runs a list of tasks (or one task per item: every file, every module, every failing test) with up to 8 sub-agents at a time, up to 100 tasks, each up to 2 hours, and gets every report back; progress (`12/40 done · 2 failed · ~6 min left`) shows on the swarm board, and cancelling stops them.
- **Agent files the Claude Code way:** `agents/*.md` with `tools`, `disallowedTools`, `model`, `permissionMode`, `maxTurns`, `effort`, `skills`, `isolation`, `background`.
- **`/goal <objective>`** keeps working across turns until it's done, within a budget you set. **`/loop 5m <prompt>`** reruns a prompt every interval in the session (watch CI, a deploy); **`/loop <prompt>`** lets the model say when to look again, or that it's done; `/loop stop` ends it. **`/autofix-pr`** is a loop that looks after this branch's PR: fixes failing checks and review comments, pushes, stops when green.
- **`/subtask <task>`** hands a task to a background agent that has the whole conversation; you keep going. **`/advisor <model>`** lets the agent ask a stronger model for advice before big or hard-to-undo changes.
- **The agent paces itself:** it can wait on a background job until its output shows something (`monitor`), come back later (`schedule_wakeup`, shown as the session's loop) or add a `/schedule` run (`schedule_task`), ping you (`push_notification`: desktop and `[ui] push_url`), and move the session, conversation and all, into a fresh worktree and back (`enter_worktree` / `exit_worktree`).
- **Smooth and light on the terminal:** a frame is drawn only when something changed (none at all while idle, at most 120 a second while typing); a streamed reply is re-rendered only when a line finishes, and appears line by line, catching up at once when the model sends a burst. Resizing mid-reply reflows the scrollback once more when the reply ends.
- **Clickable links:** URLs and file paths (`src/main.rs:42`) in the scrollback open on click in terminals with OSC 8 links (`[ui] hyperlinks`).
- **Screen readers:** a running screen reader is found at start (Narrator/NVDA/JAWS, VoiceOver, Orca) and animation turns off: still markers instead of spinners, replies shown at once. `/motion off` or `[ui] animations = false` does it by hand.
- **Type while it starts:** keys typed while the session comes up go into the prompt; Enter sends it as soon as it's ready.
- **Network allowlist for sandboxed commands:** with `sandbox_bash`, `sandbox_allowed_domains` sends commands through a local proxy that lets only those hosts through; Landlock (Linux 6.7+) or Seatbelt (macOS) blocks going around it.
- **`/focus`** (or `/brief`) shows only your prompts and the replies; **`/color <name>`** colours this session's prompt box. **`/auto-mode-setup`** proposes permission rules from the project; **`/team-onboarding`** writes a guide for teammates from how dcode-ai is used here; **`/skill-doctor`** shows each skill's prompt cost and use.
- **Fallback models** take over when the main one is overloaded. **`/btw`** answers a side question without derailing the turn.
- **Browser and app control:** a real Chrome or Edge window (or the dsurf browser when it's running — no debug port; `/browser use chrome|dsurf|auto` picks one and saves it as the default), or a desktop app (`/app open <name> [--new]`, `/app connect <name> <port>`, or the agent opens it itself). The agent waits for text to appear, takes screenshots it can see, and records steps you replay with `/browser save`. Page loads are awaited on load events, not fixed sleeps; `/browser doctor` checks each step of reaching dsurf or Chrome and names the one that fails.
- **`browser_task`:** multi-step browser or app work runs in a helper sub-agent; only its short report enters the conversation, so page dumps and screenshots don't fill your context (`[harness] browser_task_model` for a cheaper model).
- **Code Mode (`run_script`):** the agent chains several tool calls in one short JavaScript script (run by Boa, a pure-Rust engine) and only the result comes back. Each call goes through the normal permission checks — one that needs approval asks you mid-script — and shows in the transcript. `parallel([...])` runs read-only calls at once; `log`, `preview`, `sleep` built-ins; limits 10 minutes, 200 calls. `[harness] code_mode = false` turns it off.
- **Scheduled runs:** `/schedule add "weekdays 09:00" <prompt>` (also `daily`, `mon 18:30`, `every 2h`, cron) runs a prompt in the background while dcode-ai is open in the project — read-only by default, `--auto` for auto mode.
- **Talk to it:** `/talk` turns speech into text on your machine (Whisper in Rust, nothing uploaded). It runs in the background, so dcode-ai keeps working; it stops when you pause, and **Esc stops it** (listening, a reply being read aloud, the hands-free loop). `/talk ptt` is push-to-talk (Enter sends, pauses don't cut you off); `/talk test` checks your microphone (level, background noise, what it heard); `/talk loop` is a hands-free conversation; `/standup voice` turns your day into board cards and Jira comments.
- **Diagrams:** Mermaid flowcharts and sequence diagrams from replies, drawn full screen in the terminal (`/diagram`, Ctrl+]).
- **Away from the desk:** `/invite phone` puts approvals on your phone with Allow / Deny (a phone-friendly live page with chat bubbles, readable replies and a collapsible side panel); `[ui] push_url` pings you when something waits. `/slack on` and `/teams on` answer `@dcode-ai` questions about the project in Slack or Microsoft Teams (read-only, people you allow).
- **Show and share:** `/tour` walks a newcomer through the codebase; `/replay` turns a session into a terminal recording (GIF with `agg`).
- **AI demo videos:** `/record <what to show>` — the agent does it in the browser (through a `browser_task` sub-agent, so it stays cheap) while recording; a covered or background window is still recorded (screenshots when Chrome stops sending frames). It then edits the video itself (speeds up waiting, zooms on clicks, cursor, captions, title and end cards, generated background music) into an MP4 and a GIF. `/video edit "<what to change>"` re-edits in plain words.
- **Narrated tutorials (the [vidni](https://github.com/dhilipsiva/vidni) way):** the edit list carries a narration script (lines with permanent ids and sections). A draft voice speaks it (Piper, or the system voice: Windows speech, also from WSL; macOS `say`; espeak-ng), and the video waits for each line. `/video voice` records your own voice line by line, checked by Whisper; `/video hear` re-checks every take. One script makes a 16:9 video and a 9:16 short (`/video short`), with captions (SRT/VTT, a clean master too), chapters, thumbnails, and cards (section, bullets, quote). `/video publish` makes upload folders for YouTube, Shorts, Reels and WhatsApp Status with length checks; `/video approve` and `/video status` are your sign-off. Nothing is uploaded.
- **Video quality:** `/record --stills` takes one sharp, settled still per step with a slow camera move (dashboards, reports; immune to covered windows); every recording waits for the page to settle, outlines what is clicked, and **blurs private data** (emails, ticket ids, tokens, password fields, names you list). `/video setup voice [name]` installs Piper for a natural draft voice and `/video voices` lists, previews (`try`) and picks (`use`) voices, `respell` fixes pronunciation, `/video translate <language>` makes another-language version, `/video preview` is a quick draft, `/video note` / `/video apply` turn review notes into edits, and code and terminal cards show commands and source.
- **Edited like a pro screen recorder:** the recording sits on a gradient background with padding, rounded corners and a shadow; the camera zooms and pans on a spring (staying in between nearby clicks) with motion blur; a smoothed cursor and click sounds; word-by-word captions in a pill; crossfades between cards and footage; long waits cut, not fast-forwarded. Pages are recorded at a standard 1440×810 viewport in 1920×1080, so text stays sharp and readable however the browser window is sized or zoomed, and each click is marked on a still taken just before it. The camera frames the page's main content, `/video redo <step>` re-records one bad step in place, `/record --screen` records the whole desktop (on WSL, the Windows desktop; it checks for a first screenshot before the take starts) and `--webcam` adds you in a corner bubble; `/video show` draws stills and the contact sheet right in the terminal, and renders show percent done and time left.
- **Browser flows as smoke tests:** `/browser test save` / `run` replays saved steps and compares screenshots to a baseline; `/browser remember` keeps a site's sign-in for recordings; recordings follow links into new tabs.
- **Find and jump:** `Ctrl+P` then `?word` searches this conversation and opens the transcript at the message; `path:line` in replies is clickable — in the dashboard it opens in the right panel at that line (`e` takes it to your editor), inline it opens VS Code or your JetBrains IDE there; `@file#7-20` attaches only those lines; `/rewind` lists the files that would come back (`+3 −10`) before you confirm; `/recap` opens its card sharp in your picture viewer.
- **Comfortable to read:** long tool output shows its start and end, code blocks have labels, copy (`/copy code`) and line numbers, math (`$x^2$`, `\(x^2\)`, `$$\sum$$`, `\[\sum\]`) reads as `x²` and `∑`, prose wraps at a readable width, stray model markup is hidden, and the status line never cuts off the model name.
- **Small mercies:** after a turn a cheap model guesses your next message, shown dimmed in the empty prompt (`Tab` takes it; `[ui] prompt_suggestions = false` turns it off); `Esc` before the reply starts takes your message (and its images) back into the prompt — it never reaches the conversation; `Tab` after `/models `, `/theme `, `/mcp test|reconnect ` or `/agents ` offers your models, themes, servers and agents (`/agents <name>` shows that agent's file); a compaction that fails or falls back to a plain extract says so.
- **`/insights`:** what the agent did in this project — calls, failure rate, median and slowest time per tool, the slowest calls, approvals and errors, then cost by model and cache hits; `/insights session` for this conversation only.
- **Easy to follow:** runs of file reads and searches are one line (`Ctrl+O` opens them), your own messages stand out on a band, and each task ends with what changed: `✓ Done in 32s · 1 file changed +1 −1 · tests passed`. The footer shows how full the context is (`▰▰▰▱▱ 58%`), and the start screen offers to pick up your last session.
- **A dashboard your way:** resize panels with Alt+←/→ (or drag), hide them with `/dashboard left|right off`, zoom any panel with Alt+Z, side-by-side diffs on wide screens, and `[`/`]` to jump between prompts in the transcript view.
- **Editing screen recordings:** cuts and zooms come from where the screen changes (`/video autoedit`), `/video check` reports narration that overruns its footage before you render, `/video timeline` draws the edit as a time bar and `/video nudge` moves a line or zoom; narration can be anchored to text on the page. `record_pause` / `record_resume` keep sign-ins and waiting out of the take; WSL screen recording runs at about 15 frames a second; recordings may run 30 minutes.
- **Video extras:** a brand kit (logo, colours, font, intro/outro), YouTube chapters and a ready description, `/video doc` how-to guides from recordings, `/video render all`, and GPU encoding when available.
- **Talk extras:** `/talk wake` ("hey dcode"), `/talk lang [code]` (answers in the language you speak — `/talk lang ta` for Tamil), `/talk voice` (Piper or any Windows voice; each language gets a voice that speaks it, never an English one reading it), `/talk persona calm|brief|cheerful`. `/recap` makes a card and short video of your day, with streaks and achievements.
- **herdr and terminal tabs:** inside [herdr](https://herdr.dev) dcode-ai reports working / idle / needs-you and its session (so herdr's restore reopens it); every terminal's tab title follows its state.
- **Reviews:** `/verify` (a read-only reviewer over your diff), `/second-opinion` (a model from another family), `/security-review`, `/pr-comments`.
- **Headless and CI:**
  - `--json`, `--stream ndjson`, `--json-schema` (checked structured answers), `--input-format stream-json`, `-p --bestof 3`, `-p --dive`, `-p -c`, `--unattended` (refuse what needs approval, do the rest, list what's left), Unix-socket IPC, stable exit codes;
  - `dcode-ai ci` writes a GitHub step summary and is also a GitHub Action;
  - `dcode-ai --ask "…"` starts a session with a first message.
- **Editors:** `dcode-ai acp` speaks the Agent Client Protocol (Zed and others): sign-in from the editor (`dcode-ai login`), the agent's questions become editor prompts, and editors can ask for live token/cost totals.

### 🧩 Extensible the Claude Code way

- **Starter packs:** `dcode-ai setup` installs plugins for your role (Backend, UI/UX, DevOps, Automation, Data, Security) and languages. You can share them as a team file.
- **Plugins and marketplaces:** the `/plugins` browser comes with Anthropic's official, community and knowledge-work marketplaces built in. `/plugin install <folder | owner/repo | git URL>` installs one without leaving the session and lists every command it will run (hooks, MCP servers) with the commit it came from.
- **MCP:** `.mcp.json` (local, project and user scopes), plus a `/mcp` panel with OAuth sign-in, reconnect and per-folder on/off. Images, PDFs and other files a server sends are saved under `.dcode-ai/mcp-files/` with the right type (models that see images see them). `dcode-ai mcp serve` shares dcode-ai's tools with other agents. A server that exits or drops is started again on the next call; servers' prompts show in the `/` menu as `/server:prompt`. MCP `2025-06-18`: full tool schemas, concurrent calls with cancellation, `ping`/`roots`, tool-list changes, structured results, resources (`mcp__<server>__resources_list` / `resource_read`), `readOnlyHint` / `destructiveHint`, and `startup_timeout_sec` / `tool_timeout_sec` per server.
- **Skills, commands, agents, hooks:** `SKILL.md`, `commands/**/*.md`, `agents/*.md`, `hooks.json`, and a status-line command. 31 hook events, Claude Code's included (`PermissionRequest`, `Notification`, `PostToolBatch`, `FileChanged`, `PermissionDenied`, `PostCompact`, `CwdChanged`, `WorktreeCreate`, `StopFailure`, …), read from `.claude/settings.json` too, with Claude's contract: regex matchers (`Edit|Write`, `mcp__.*`), exit 2 blocks, JSON output (`permissionDecision`, `updatedInput`, `additionalContext`, `decision: block`), per-hook `timeout`, `CLAUDE_PROJECT_DIR`.
- **`/import`** brings in Cursor rules, `GEMINI.md` and MCP servers from Codex, Gemini CLI and Cursor.
- **OpenTelemetry:** `[telemetry] otlp_endpoint` exports each turn as a span with token and cost metrics; `dcode-ai schema` prints the JSON Schema of the event stream and IPC frames.
- **`CLAUDE.md` like Claude Code:** `~/.claude/CLAUDE.md`, every `AGENTS.md` / `CLAUDE.md` / `CLAUDE.local.md` / `.claude/CLAUDE.md` from the git root down to your folder, `/add-dir` folders, and `@path` imports inside them.
- **Language servers:** picked per project (rust-analyzer, typescript, pyright, gopls, clangd) or set in `.lsp.json`.

### 🛡️ Safe by default

- Permission modes from *plan* (read-only) to *bypass*. Edits and unfamiliar commands ask first.
- **Folder trust:** a folder whose own files would run commands (hooks, MCP servers, a status line, permission rules in `.dcode.toml` or `.mcp.json`) is asked about once, listing exactly what would run; a refused folder starts without them. `/trust` shows and changes it.
- Shell commands are parsed, not substring-matched: read-only ones just run, destructive ones are refused.
- `policy.toml` allow / ask / deny rules and **command prefix rules** (`[[rules]] prefix = "git push"`, `decision = allow | prompt | forbid`, with `match` / `not_match` examples checked at load), testable with `dcode-ai policy test execute_bash "git push"`.
- **Auto mode runs commands in a sandbox by itself** (Linux with Landlock, macOS): writes only in the project, temp folders and package caches.
- Optional shell sandbox (`sandbox_mode = "read-only" | "workspace-write"`): Landlock on Linux, Seatbelt on macOS, a network domain allow-list, and **credentials out of reach** (`~/.ssh`, `~/.aws`, sign-in files …). A blocked command can be re-run outside the sandbox only after asking you.
- Reading `.env` or `~/.ssh/…` asks first; core dumps and `ptrace` attach are off for dcode-ai itself; `dcode-ai sessions --scrub-secrets` (or `/doctor`) cleans tokens out of old sessions.
- A **syntax check after every edit** (Rust, JSON, TOML, YAML) tells the agent the moment it breaks a file.
- Secrets are masked in tool output and exports. Cap spending with `[session] max_cost_usd`.
- The session's local socket is private to you: other users on the machine can't connect to it.

### 🔧 Built-in tools

**Files:** `read_file` (line ranges, PDF, notebooks), `edit_file`, `apply_patch`, `write_file`, `notebook_edit` …
**Search:** `search_code`, `code_intel`, `repo_map` · **Shell:** `execute_bash`, `run_background`, `run_validation`
**Git** · **Web:** `web_search`, `fetch_url`, `browser`, `browser_task`, `wait_for_port` (waits until a local dev server answers before the browser opens it) · **Agents:** `spawn_subagent`, `send_message`, `run_script`, `ask_question`, `update_plan`, `invoke_skill`
Rarely used tools load on demand through `tool_search`, which keeps every request small.

## ⚙️ Configuration

```toml
# ~/.dcode-ai/config.toml     (per project: .dcode.toml, shared · .dcode-ai/config.local.toml, yours)
[provider]
default = "anthropic"          # anthropic | copilot | codex | openrouter | local

[provider.anthropic]
backend = "api"                # Console sign-in via `ant` (default); "claude-code" = your Claude plan, opt-in, unofficial
model = "claude-sonnet-5-5"    # or "auto": cheap model for quick ones, strong for real work

# [model]
# max_tokens = 16384           # longest reply per request (room for a whole file in one tool call)

# [model.routing]              # what "auto" picks between (defaults per provider)
# cheap = "claude-haiku-5-5"
# strong = "claude-opus-5-5"

# [provider.local]             # free, offline: Ollama or LM Studio (found automatically)
# model = "qwen3-coder:30b"    # empty = the server's first model; dcode-ai never downloads one
# base_url = "http://127.0.0.1:11434/v1"
# tool_calls = "auto"          # a model without tool support gets them as <tool_call> text; "native" | "text"

# [provider.codex]             # your ChatGPT plan (`dcode-ai login codex`)
# model = "gpt-6.2-sol"        # any slug /models lists for your account

# [provider.openrouter]        # hundreds of models, one sign-in (`dcode-ai login openrouter`)
# model = "openrouter/auto"    # or e.g. "anthropic/claude-sonnet-5", "deepseek/deepseek-chat:free"

# [network]
# ca_bundle = "~/corp.pem"    # company proxy: trust this certificate too

[session]
# max_cost_usd = 5.0           # a cost budget per session: asks before going over (/budget changes it)

[permissions]
mode = "default"               # plan | default | accept-edits | auto | dont-ask | bypass-permissions
sandbox_bash = true
# sandbox_allowed_domains = ["github.com", "*.npmjs.org", "localhost"]   # sandboxed commands reach only these

[memory.context]
max_window = "full"            # the model's whole window; or "200k", or tokens
compact_at_tokens = 160000     # compact early so each turn stays cheap (0 = only at the window's own point)
keep_warm = true               # API backend: keep the prompt cache alive through short pauses and long tool runs
keep_warm_max = 3              # pings per pause, then idle compaction
idle_compaction = true         # compact once before the prompt cache expires

[harness]
subagent_max_tokens = 2000000  # per sub-agent; 0 = no limit
subagent_max_minutes = 20
code_mode = true               # offer run_script (chain tool calls in one script)
# browser_task_model = "claude-haiku-5-5"   # cheaper model for browser_task helpers

[web]
browser = "auto"               # auto (dsurf when running, else Chrome) | chrome | dsurf — /browser use changes it

[ui]
theme = "claude"
# push_url = "https://ntfy.sh/<your-topic>"   # ping your phone when an approval waits
# stt_model = "base.en"                       # /talk: bigger, more accurate speech model ("tiny", "base", "small" = any language)
working_style = "bar"          # bar | dots | plain
prompt_suggestions = true      # a dimmed guess at your next message after each turn; Tab takes it
```

Every option is documented in [docs/configuration.md](docs/configuration.md). Videos also read a brand kit from `.dcode-ai/brand.json` (or `~/.dcode-ai/brand.json`): logo, colours, font, intro and outro — `/video brand init` starts one.

## 📚 Documentation

| Guide | What's inside |
| --- | --- |
| [**Usage**](docs/usage.md) | Keys, slash commands, CLI, sessions, sub-agents, permissions, tools, browser, automation |
| [**Extensibility**](docs/extensibility.md) | MCP, plugins, skills, commands, custom agents, hooks, language servers, ACP, CI |
| [**Configuration**](docs/configuration.md) | Every config key, providers and sign-in |
| [**IPC & NDJSON**](docs/ipc-ndjson.md) | Event envelopes and socket commands for orchestration |
| [**Architecture**](docs/architecture.md) | Crates, the turn loop, token accounting |
| [**Benchmarks**](docs/benchmarks.md) | Measuring performance before and after a change |
| [**Changelog**](CHANGELOG.md) | What changed in each release |

## 🛠️ Development

```bash
cargo build                                   # debug build
cargo test --workspace                        # all tests
cargo clippy --workspace --all-targets -- -D warnings
```

| Crate | Role |
| --- | --- |
| `common` | Shared types, config, events |
| `core` | Agent loop, providers, tools |
| `runtime` | Sessions, compaction, IPC, supervision |
| `cli` | The `dcode-ai` binary and terminal UX |
| `autoresearch` | Experiment loops |

New work starts as a plan in [`docs/plans/`](docs/plans/).

## License

[MIT](LICENSE) © Dhanush

<div align="center">
<sub>Built in Rust · made for people who live in the terminal</sub>
</div>
