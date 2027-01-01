# Changelog

## 1.3.26 — 2027-01-01

### Added
- **`dcode-ai github-bot`** writes a GitHub workflow into your repository: a comment like `/dcode fix this and add a test` on an issue has dcode-ai work on it there. The answer comes back as a comment, changes as a pull request (on a pull request, as a commit). Only people with write access can start it, pull requests from forks are refused, and the agent edits files without running commands.
- **Voice and captions in `/video`.** Ask for a narrated video: the agent writes the lines, a Piper voice (`/talk voice add`) reads them, the scenes are timed to the voice, and the lines show as captions. Music gets quieter under the voice.
- **`--set key=value`** changes one setting of `config.toml` for this run only, e.g. `--set session.max_cost_usd=2`. Repeatable; a name that doesn't exist is an error.
- **`--private`** keeps nothing of the conversation: no saved session, event log, input history, usage entry or automatic memory, and the files it needed on the way (long outputs, screenshots, pasted pictures, the scratch folder) are removed at the end. Changes to your files stay. The model's provider still sees what you send.
- **Codex and Copilot skills work as they are:** `.agents/skills`, `.codex/skills` and `.copilot/skills`, in the project and in your home folder. A project's `.copilot/mcp-config.json` is read too, under the same folder-trust question as `.mcp.json`.
- **Your home folder, a disk or a system folder is never deleted by the agent.** `rm -rf ~`, `rm -rf /*`, `find ~ -delete`, formatting a disk and the like are refused in every permission mode, even with an allow rule. On Linux and macOS `rm` checks again when a script runs it, so `rm -rf "$DIR/"` with an empty `DIR` is stopped too. It guards against accidents, not against a program that deletes files by itself.
- **Long commands are explained in the permission prompt:** "Deletes build, then pushes to origin main" under the command. Worked out from the command itself, without a model.
- **Progress of long MCP calls** shows under the running tool, and a call that keeps reporting progress no longer times out.
- **A warning when a session is already open in another terminal,** where each would overwrite the other's messages.
- The GitHub Action takes `unattended` and `openrouter-key`.

### Changed
- **The first request is over a third smaller** (12,489 → 7,804 tokens in an empty project). Rarely used tools (the task board, schedules, worktrees and others) load when they're needed, and the built-in instructions are a third as long.
- The built-in instructions no longer carry rules meant for dcode-ai's own code, such as "no JavaScript", into your projects.
- A new message counts before it is sent when dcode-ai decides whether to compact: pasting something big near the limit compacts first.
- **`/delete` asks first.** It used to delete the session at once. In the line-based mode: `/delete yes`.
- **A model or permission mode picked while the agent works is used from its next step,** not after the turn. `/models <name>`, Shift+Tab and F2 too.
- **`/video` renders in less than half the time:** 8 seconds of video took 21 s and now take 9 s on the same machine.
- **Popups open while the agent works.** `/models`, `/status`, `/sessions`, `/resume`, `/config`, `/theme`, `/permissions`, `/usage`, `/context`, `/tasks`, `/mcp`, `/connect`, `/help`, `/diff`, `/dashboard`, `/memory`, `/doctor`, `/plugins`, `/rename`, `/export` and the other commands that only show something no longer wait for the turn to end. This also holds during `/review`, `/fix`, `/video` and other commands that start a turn, where `/term` and `/btw` had to wait too.
- What you pick there and can't change under a running turn (another provider or session) says "… when this turn ends", then happens. A theme changes at once.
- **One Enter in the command popup (Ctrl+P) runs the command.** It used to type it into the input box for a second Enter. Commands that need words are still typed out.
- A command from the popup that has to wait is listed above the input box (`/queue`), like a typed one.

### Fixed
- **`/delete` really deletes.** Starting the fresh session saved the deleted one again, so its conversation and checkpoints stayed in `.dcode-ai/sessions/`. If you deleted sessions before, look there (or in `/sessions`) and delete them again.
- Model shortcuts that old versions wrote into every config file (`default` → `gpt-4o-mini`, `coding` → `MiniMax-M2.5`, `claude` → Claude 3.7 and others) are gone from `/models`. Ones you changed stay; `claude` now means the current default Claude model.
- `/personality`, `/keymap`, `/statusline`, `/set-editor` and `/thinking` save only their own setting. They used to write the whole session's settings to the folder's config, this run's flags included.
- `fetch_url` refuses the addresses where cloud servers hand out their credentials (`169.254.169.254` and similar), also after a redirect or behind another name.
- `zbus` is updated for a security advisory (RUSTSEC-2026-0752: a deadlock could stop a D-Bus service from answering).

## 1.3.25 — 2027-01-01

### Added
- **`/video <what it should show>`:** the agent writes an animated web page about your project, looks at stills of it, and renders it to an MP4. This is how coding agents make videos; here it needs no Node. A hidden browser shows the page at the exact time of each frame, so motion is smooth on any machine. The page has no network and can read only the project's files. `/video setup` downloads ffmpeg.
- `/talk voice add <name>` downloads a natural Piper voice; `/talk voice add` lists them.

### Removed
- **The screen recorder and video editor** (`/record` and the old `/video` commands), replaced by the new `/video`. Videos you already made stay in `.dcode-ai/videos/`.
- **The Slack and Teams bots** (`dcode-ai slack`, `dcode-ai teams`, `/slack`, `/teams`). The agent can still drive the Slack and Teams apps.
- **Achievements**, and the card `/recap` drew: it is two lines of text now.
- `/motion`: `[ui] animations = false` turns animations off, and a screen reader still does so by itself.

### Changed
- **Fewer commands that overlap.** The old names still work when typed:
  - `/tasks` is also `/ps` and `/bashes`, and shows each job's latest output.
  - `/usage` is also `/cost` and `/stats` (`/usage today|week|month`, `/usage stats`).
  - `/btw` is also `/side` (`/btw chat`, `/btw end`) and `/subtask` (`/btw --task <task>`).
- **The current Claude models:** Opus 5.6 is the default, and `opus`, `sonnet` and `fable` mean Opus 5.6, Sonnet 5.6 and Fable 5.2. If your config still names the model before, it moves to the new one once and dcode-ai tells you. The price is the same or lower. `/models claude-opus-5-5` goes back, and that choice stays.
- Opus 5.6 and Fable 5.2 need 30-day data retention on Anthropic's side. An organization with zero data retention can stay on `claude-opus-5-5`.
- `/models` lists the full names and versions when Claude runs through Claude Code, instead of only `opus`, `sonnet` and `haiku`.

### Fixed
- With the direct Claude API, the 5.6 models refuse a conversation whose earlier part changed, as it does after compaction. dcode-ai now asks for the old thinking to be dropped instead.
- Cost estimates count cached input at the newer models' lower price.

## 1.3.24 — 2027-01-01

### Added
- **Works behind a company proxy:** `[network] ca_bundle = "~/corp.pem"` trusts your company's certificate besides the system's. `DCODE_AI_CA_BUNDLE` does the same, and `NODE_EXTRA_CA_CERTS` is used if you already set it for Claude Code. Certificate errors now say what to do, and `dcode-ai doctor` shows the file in use.
- **`--unattended` for scripts:** with `-p`, `run`, `spawn` or `ci`, an action that needs approval no longer ends the whole run. It is refused, the agent does the rest, and what's left for you is listed at the end (`refused` in the JSON). Questions take the suggested answer at once instead of waiting five minutes. It never allows more than before.

### Changed
- Scheduled runs are unattended by themselves, so one refused step no longer stops them.

### Security
- A project can't choose which certificates are trusted: `[network]` in a project's config files is ignored, and so are certificate variables (`SSL_CERT_FILE` and similar) in its `.env`.

## 1.3.23 — 2026-12-31

### Added
- **`/workflows`: watch big jobs live.** When the agent fans a job out to many sub-agents, this screen shows every task: waiting, running, done or failed, with its report. Stop or restart one task while the others go on. It also opens while the agent works.
- **Workflows with stages:** find, then fix, then review. Each stage gets the reports of the one before.
- **Keep a workflow:** `/workflows save <name>` puts it in `.dcode-ai/workflows/`, and `/workflows run <name> [changes]` runs it again.
- **Sessions can message each other.** Two dcode-ai sessions on the same computer can warn and ask each other, for example when one changes an API the other uses. The receiving agent is told that it is another agent's word and not yours. After three such turns in a row they wait for you. Turn it off with `[session] peer_messages = false`.
- **`/sidekick reviewer`:** a read-only helper that stays for the whole session, looks at what each turn changed, and speaks only when it found something. Also `/sidekick tests`, or in your own words: `/sidekick watch for SQL built from strings`.
- **`/grill`:** a second agent attacks the plan before any code is written. The main agent checks each point in the code, asks what only you can decide, and shows the improved plan.

### Changed
- **Auto mode runs commands in a sandbox by itself** where the system can do it (Linux with Landlock, macOS): they can write in the project, temp folders and package caches, and nowhere else, and can't read credentials such as `~/.ssh`. Programs that need your sign-ins (`git`, `gh`, `docker`, cloud tools) run as before. `sandbox_mode = "off"` turns it off.
- Commands such as `/bestof`, `/review` and `/plan` show what you typed instead of the long instructions they stand for.
- Plan mode lets the agent start sub-agents that can only read.
- `run_background` commands use the sandbox too. Before, `sandbox_mode` covered only normal commands.

### Fixed
- Starting dcode-ai on a very busy computer could end with "the background session didn't start" or "Connection refused". It now waits.
- Plan mode and read-only sub-agents no longer refuse the repository map and the sub-agents' note board.

### Security
- Text that dcode-ai adds below your message (hook output, notes about tools) no longer counts as your words when auto mode checks an action.

## 1.3.22 — 2026-12-31

### Added
- **`/bestof` shows the attempts side by side:** files and lines changed, time, tokens, check results and the biggest files of each attempt in its own column. One key picks the winner. The numbers come from git, not from the model. On a narrow terminal they are a list.
- **`/auto` lists what ran without asking you:** edits, commands and connected tools, each under the message it was for. Enter opens rewind there, to undo the file changes. Changes in other services are not undone.

### Changed
- **One prompt for several changes at once.** When the agent changes several things in a connected tool together (three Jira projects, say), one prompt lists all of them, with one answer for all.
- **Auto mode counts your answers.** If dcode-ai asks "Delete project 9?" and you pick an answer, its safety check knows it. What you refused stays refused until you ask for it.
- **Auto mode skips needless checks:** `S=folder; npx tsc`, quoted text such as `grep 'a|b'`, and simple `for` and `if` lines made of ordinary commands. A `rm` or `sudo` inside such a line still counts as risky.
- **The agent knows what auto mode asks about,** so it asks less in the chat and refuses less.
- **Slow tool servers don't hold up the others.** Each server's tools arrive as soon as it is ready. A call to a server that is still connecting, or a search for its tools, waits for it instead of failing with `Unknown tool`.
- **A tool server that fails is one line** in the chat. `/mcp` shows what it said and connects it again.
- **A tool that keeps failing no longer ends the task at once.** The agent is told to try another way first.
- **A web page that refuses automated reads** is offered to the browser tool, under the browser's own permission rules.
- **Notice when the prompt cache has expired** on a long conversation: how many tokens the next message sends at full price, and about what that costs.
- **Quieter start:** no permission question when `--permission-mode` or your config already chose a mode, and no message about the speech model.
- "Don't ask again for this exact command" replaces a copy of a long command.

### Fixed
- **`/bestof` on Claude started only one agent at a time.** Repeated identical calls in one reply were dropped, and the attempts all get the same task.
- After you pick a `/bestof` winner, you are no longer asked about each attempt's changes again.
- When the agent has already read a sub-agent's report, that agent's "finished" notice no longer starts an extra turn.
- Browser screenshots that time out: the tab is brought to the front and tried once more. If there is still no picture, the agent gets the page as text.
- `--permission-mode` was overruled by the mode remembered for the folder.

## 1.3.21 — 2026-12-31

### Changed
- **Auto mode asks much less.** Before it asks, a quick model check looks at the action and at what you asked for. If the action is plainly part of your request, it runs. This used to cover only shell commands. Now it also covers connected tools marked destructive (a Jira update, for example), scripts on web pages, clicks such as Submit or Delete, starting a program, and deletions.
  - You are still asked before a `git push`, a history rewrite, publishing, deploying, `sudo`, cloud commands, reading credentials files, payments and everything your `ask` rules name.
  - The check sees only your own messages as your wishes: not web pages, tool output, file contents, or what another agent wrote.
- **New logo:** a "d" with three lanes, and the middle one wins.
- **Permission prompts show what will change.** For a connected tool: every field, such as `projectId 9`. For a browser click: the button and the page. For a page script: the script. For a command: its start and its end, where only the first line used to show. What doesn't fit is marked as cut.
  - Prompts from sub-agents show the same.
- **Connected tools have readable names:** `Tracker · updateProject · project 1` instead of `tracker - executeDestructive (MCP)(updateProject)`, also in "don't ask again for …".
- **The same operation several times in a row is one line:** `Tracker · updateProject ×3` with `projects 1, 2, 3` below. `Ctrl+O` or a click opens the calls.
- **Scripts end in one line:** `Script done · 3 calls · all ok`. `Ctrl+O` shows what they printed.
- **Auto mode's check is a small `✓ checked` on the step**, not a message of its own.

### Fixed
- **"Always allow" did nothing for tools marked destructive** in auto and accept-edits mode, so a script that updated 15 things asked 15 times. It now holds for the session. When one tool offers many operations, it covers only the one you allowed: allowing `updateProject` doesn't allow a delete.
- The check no longer approves commands that read a credentials file or run outside the sandbox. Those always ask you.
- When the check couldn't be reached, its "ask" was remembered for the whole session. It now tries again next time.

### Security
- Updated the library behind Linux desktop notifications (`zbus`) after a security notice.

## 1.3.20 — 2026-12-30

### Added
- **A line that says what a task did:** `✓ Done in 3m 44s · 3 files changed +82 −14 · tests passed`, and below it how to review the changes and how to undo them.
  - It says "no files changed" only when nothing ran that could have changed one, and "tests passed" only when the test command's own result says so.
  - Stopped and failed tasks are marked as such.
- **Runs of small steps are one line:** `Read 6 files, searched 3 times`, with their names below. `Ctrl+O` opens them all; in the full-screen view you can also click one.
- **A new start screen:** the git branch, the last conversation in this folder with how to continue it, and three things to try.
- **The footer shows how full the context is:** `▰▰▰▱▱ 58%`. It turns amber shortly before the conversation is compacted.

### Changed
- **All popups have one design:** a rounded card with its title and position (`3 of 41`) at the top, the keys that work on the bottom edge, and the selected row on a band. That covers permission prompts, questions, menus, pickers, sign-in and settings.
- **Long descriptions in lists** end in `…`, and the selected row shows its text in full.
- **Your own messages stand out** on a soft band. Themes that use only the terminal's 16 colours keep them bold, without a band.
- `Ctrl+O` now goes through three steps: all tool output open, all folded, as usual.
- New README demo and screenshots.

### Fixed
- **The agent sometimes stopped in the middle of a task and printed `<tool_call>` and JSON as text.** This happened with the Claude Code backend and with local models, when the model put stray markup such as `<br>` before the call. The call now runs. One that really can't be read goes back to the model to try again, instead of ending the task.
- A stray `<tool_call>` line no longer shows above some steps.
- **When a build or a test run failed, the agent was told only "failed".** It now gets the output, so it can see which test broke. The same goes for failed `git status` and `git diff`.
- `Ctrl+O` didn't open file reads, although the hint next to them said so.
- Clicking a command or a file in the `/` and `@` lists works in the full-screen view.

## 1.3.19 — 2026-12-24

### Added
- **Answer permission prompts in the Dive panel** with **Accept**, **Always allow** and **Reject**, instead of going back to the terminal.
  - It shows all of what the agent wants to do: the whole command, the text it would type, or the button it would click.
  - It says what "Always allow" would cover. As in the terminal, that lasts for the session.
  - A click answers only the prompt you see, and the buttons wake up after half a second, so a stray click can't approve anything.
  - Answering in the terminal still works. The agent can't press these buttons itself.
- **A key for the Dive panel (Windows and WSL):** Ctrl+Alt+D brings it up from any app, ready to type. Press it again to talk.
  - When a permission prompt is open, the key lets you answer it from the keyboard: Y, A or N. Until you press it, what you type goes to your app and never answers anything.
  - It works from the first `/dive` of a session. `/dive hotkey always` turns it on from the start, `/dive hotkey off` turns it off, and `/dive hotkey win+shift+d` picks other keys.
  - Closing the panel now hides it, so the key can bring it back.
- **Saved desktop tasks:** do something once with `/dive`, then click **Save this task** in the panel or type `/dive tasks save <name>`. Run it again with a click, `/dive tasks run <name>`, or by asking for it.
  - The steps run by themselves, without asking the model about each one. Buttons and fields are found by name, so windows can have moved.
  - It asks you once first, and shows every step. When a step can't be found it stops, and the model finishes the rest.
  - Passwords and card details are never saved; at that step it asks you to type them.
- **Recent tasks in the Dive panel:** when it's idle, click one to do it again. `/dive tasks clear` forgets them.
- **The desktop tool reads text from the picture (Windows)** in apps that don't share their buttons, so it can click on words instead of guessing a position. It uses the text recognition built into Windows, on your computer.

### Changed
- **"Always allow" is narrower.** Commands that delete, push, publish or need root now get only that exact command, not every later `rm` or `git push`. In the browser and on the desktop, it no longer covers clicks that send, delete or pay, or starting a program: those ask each time.
- **Faster on the desktop:** when an action opens another window, the agent sees it right away instead of spending another model call to look.
- **The Dive panel remembers where you dragged it.**
- **The Dive panel opens in the middle of the screen, and you can drag it anywhere** by any empty part of the card, not only its header. On macOS and Linux it still opens at the top right.
  - Dropped partly off the screen, or grown past its edge, it glides back in.
  - Moving it no longer takes the focus on Windows.
- **The Dive panel is animated:**
  - It fades in and out, and grows, shrinks and folds smoothly.
  - While the agent works, two lights run round its edge, arcs circle the orb and a light passes over the headline.
  - New steps slide in, checks draw themselves, and colours blend from one state to the next.
  - Bars in the orb move with your voice.
  - At rest it holds still, so it costs next to nothing.

### Fixed
- When MCP servers finished loading late, the note about their tools was shown as part of your next message, and as the task in the Dive panel. It's for the model only.
- **The Dive panel no longer blocks the agent.** On Windows, a click, drag, scroll or highlight under the panel was refused as "dcode-ai's own terminal window". The panel now glides out of the way first.

## 1.3.18 — 2026-12-23

### Fixed
- **Typing while it works can't approve anything by accident.** A permission prompt that opened while you were typing took the next letters as its answer: the `a` in "change…" meant "always allow".
  - An answer key now counts only when no other key follows it for a third of a second. Anything longer is a message.
  - Enter sends that message to the agent, and the prompt stays open for your answer.
  - "yes but slower" is a message too; only a plain "yes" is a yes.
- **Desktop actions notice small changes.** One new digit in a calculator was read as "nothing changed", and three of those stopped the run. The screen comparison is now fine enough to see it, and still ignores a blinking caret.
- **The Dive panel no longer takes the focus when you click it.** On Windows it also stays out of Alt+Tab. Its bottom row is no longer cut off.
- **`/dive voice` hears you properly.**
  - The microphone stays open the whole time. It used to close between phrases, which clipped first words and lost what you said while it was still working out the last phrase.
  - Eight seconds of silence no longer ends voice.
  - It uses a better speech model: `small.en` when you have it (`/talk model small.en`, about 3 seconds a phrase), otherwise `base.en` (about 1 second). `[ui] stt_model` still decides when set.
  - Quiet microphones are heard, and every recording is evened out in volume first.
  - Background noise is no longer turned into made-up words.
  - The panel shows "Hearing you…" and a ring that follows your voice.
- `/talk model tiny`, `base` and `small` are kept after a restart; they were dropped when the config was read.
- **The Dive panel's fold and close buttons work.** Pressing them started a window drag instead.
- Windows 11 no longer draws a thin box around the Dive panel.
- A change you type or say mid-task shows as a change in the panel instead of replacing the task.

### Changed
- **New Dive panel:** a small card that is only as tall as what it shows, instead of a full-height column.
  - The header shows the current step, the task and the time. Below it are the last three steps, with earlier ones one click away.
  - It uses the system's own font, and sits below the title bar so a maximized window's close button stays free.
  - It redraws only when something moves.
- **Faster speech recognition:** short phrases are read in a 10-second window instead of 30, and larger models are made 8-bit after the download (`small.en`: 970 MB to 260 MB).
- A desktop permission prompt says what it's about: "launch notepad", not "launch".
- Steps read plainly: "Clicked “Seven”" and "Looked at Calculator" instead of element numbers, positions and file names.
- The transcript shows `/dive <task>` instead of the whole page of instructions behind it.

## 1.3.17 — 2026-12-22

### Added
- **The Dive panel:** `/dive` opens a native window docked to the right of the screen. It's built with egui, so there is no web view.
  - It shows a status orb, the task, each step live (a spinner, then a check or cross) and the reply.
  - It has a text box, mic, speaker and Stop buttons.
  - It never takes the keyboard from the app being driven, it's hidden from the screenshots the model sees, and the desktop tool never acts on it.
  - In WSL it runs through the Windows build. `/dive panel off` turns it off.
- **Talk while it works:**
  - `/dive voice` keeps the mic listening during a run. What you say becomes a change of course that the agent reads at its next step, as typing into the panel does.
  - "Stop" cancels the run.
- **Silent by default:** replies are read aloud only when the panel's speaker button is on. The setting is remembered.

### Changed
- **Faster, steadier desktop actions:** instead of a fixed 250 ms pause after each click or keypress, the desktop tool watches small frames every 40 ms. It goes on as soon as the screen has changed and settled, usually in 100–200 ms. Slow apps get up to 0.7 s, and `launch` up to 2 s, before an action counts as having changed nothing.

## 1.3.16 — 2026-12-21

### Added
- **`desktop` tool, built in:** `/dive` now works in any app, not just the browser, with nothing to install.
  - `look` takes a screenshot with the front window's controls numbered: Windows UI Automation, macOS Accessibility, or positions only on Linux X11.
  - Actions: click, double_click, right_click, move, drag, type, press, scroll, windows, focus, launch, wait, point (guide mode; an on-screen box on Windows), `do` batches, status.
  - Safety:
    - Moving the mouse or typing pauses it, and Esc twice stops it.
    - It never acts on dcode-ai's own terminal.
    - Three actions in a row that change nothing stop it.
    - Clicking Send, Delete, Pay and similar labels asks first. Password, card and bank fields ask even in bypass mode. Typing into a terminal, Win+R and `launch` also ask.
  - WSL drives the Windows desktop through the Windows build of dcode-ai (`dcode-ai.exe desktop serve`). That build is downloaded and SHA-256-checked on first use, or ahead of time with `dcode-ai desktop setup`.
  - `type` and `press` take `window`: if a different window is in front, nothing is typed.
  - On Windows, long text goes in through the clipboard and your own clipboard is restored afterwards, because modern editors drop fast keystrokes. `launch` brings the new window to the front, or says it couldn't.
  - `dcode-ai desktop status` shows what your desktop supports.

### Changed
- `dcode-ai dive setup` (DeskDive) is now optional; `/dive` no longer points to it.

## 1.3.15 — 2026-12-21

### Added
- **`/dive`:** the agent does a task by looking at the screen and acting on it while you watch, type or talk.
  - `/dive <task>` runs a task once.
  - `/dive guide <task>` points at what to click and refuses to click or type itself.
  - `/dive on|off` makes every prompt a dive.
  - `/dive voice` turns dive mode on and starts `/talk loop`.
  - `dcode-ai -p "…" --dive` works from scripts.
- **New `browser` tool actions:**
  - `look`: a screenshot with element numbers drawn on it. When the screen hasn't changed it sends no picture.
  - `do {steps}`: up to 12 actions in one call. It stops at the first failure or when the page changes, and refuses `eval` steps before running anything.
  - `point {ref, note}`: highlights an element with a note.
- **Whole desktop:** `dcode-ai dive setup` / `remove` adds DeskDive (github.com/lymvista/DeskDive, installed separately) as an MCP server. dcode-ai never downloads or installs it.

### Changed
- **Risky browser actions ask first.** On a site that isn't local, clicking Delete, Send, Publish, Confirm and similar labels (several languages) asks, even in auto mode. Payments and card or bank fields ask even in bypass-permissions mode. Ctrl/Cmd+W, Ctrl/Cmd+Q and Alt+F4 always ask.
- **Old screenshots are dropped from the conversation.** Only the newest tool screenshots stay as pictures; older ones become a line of text, so long browser runs don't resend dozens of images.

## 1.3.14 — 2026-12-20

### Added
- **Structured answers:** `dcode-ai -p "…" --json-schema <file|json>` asks for
  one JSON value, checks it against the schema (types, required, properties,
  additionalProperties, items, enum, const, bounds), retries once with the
  problems, prints just the JSON (`structured_output` with `--json`) and
  exits 1 if it never matches.
- **Several turns from stdin:** `--input-format stream-json` runs each line
  (Claude Code's `{"type":"user","message":…}`, `{"prompt":…}` or a JSON
  string) as a turn of one session.
- **Best of N from scripts:** `-p "…" --bestof 2..4 [--bestof-models a,b]
  [--bestof-merge]` — the attempts are compared and the reply ends with
  `BEST: <branch>`; nothing is merged unless asked.
- `-p` with `-c` / `-r <id>` continues a saved session instead of starting one.

## 1.3.13 — 2026-12-20

### Added
- **Sign-in from editors (ACP).** `dcode-ai acp` now offers sign-in as ACP
  terminal auth (`dcode-ai login`), and `session/new` / `session/load`
  answer "Authentication required" (-32000) until a provider is signed in,
  instead of failing on the first prompt. This is what the ACP registry
  (the "add agent" list in Zed and other editors) requires.
- `scripts/acp-registry.sh <version>` writes dcode-ai's ACP registry entry
  (archives and checksums of a published release, plus a monochrome icon).
- A `LICENSE` file (MIT, as Cargo.toml and the README already said).

## 1.3.12 — 2026-12-19

### Added
- **OpenRouter provider**: `dcode-ai login openrouter` (or `/login
  openrouter`) signs in through OpenRouter's browser sign-in (OAuth PKCE,
  no key to paste) and reaches hundreds of models: Claude, GPT, Gemini,
  DeepSeek, Kimi and more, including `:free` ones. `/provider openrouter`,
  `/models`, real context sizes from OpenRouter's catalog, doctor and
  status. Over SSH the sign-in page shows a code to paste.

### Changed
- **Claude now defaults to `backend = "api"`** (Console OAuth via `ant`).
  Signing in with a Claude plan through your own `claude` is opt-in
  (`backend = "claude-code"`) and prints a warning: Anthropic's terms limit
  plan sign-in to Claude Code and Claude.ai. Configs that already set
  `backend` keep it.
- **Copilot requests name dcode-ai** (`Editor-Version`,
  `Editor-Plugin-Version`, `User-Agent` = `dcode-ai/<version>`) instead of
  VS Code. Configs that already set these keep their values.

### Fixed
- **`replay`** recordings show each tool call with its own result (parallel
  calls used to get each other's), format replies (bold, code, bullets,
  headings) instead of showing raw markdown, show the workspace path as `.`,
  and say why `agg` failed (e.g. no monospace font) instead of only that it did.

## 1.3.11 — 2026-12-17

### Added
- **`/browser doctor`**: checks each step of reaching dsurf or Chrome
  (running.json, pid, relay, dsurf's answer, tabs) and names the one that fails.
- **MCP `2025-06-18`**: structured results, resource tools
  (`mcp__<server>__resources_list` / `resource_read`), `roots/list`,
  tool-list changes picked up before the next turn, paginated lists,
  `startup_timeout_sec` / `tool_timeout_sec` per server.
- **MCP tool annotations**: `readOnlyHint` tools run in parallel,
  `destructiveHint` tools always ask.

### Fixed
- **MCP tool schemas** reached the model without `$defs`, `$ref`,
  `additionalProperties` and the like, so tools using them were called wrong.
- **MCP servers that ask something mid-call** (`ping`, `roots/list`) no
  longer hang the call until it times out; calls to one server no longer
  wait for each other; timed-out or interrupted calls are cancelled at the
  server; a failing server's stderr shows in its error.
- **Remote MCP servers**: streamed answers are read as they come (answering
  server requests on the way), an expired session is started again, and
  the session is closed on exit.
- **dsurf**: `/browser` status no longer hangs while dsurf asks you; a
  "no" is remembered for the session instead of asked on every step; a
  stale `running.json` from a crashed dsurf is ignored; the relay's error
  shows in connect errors; CDP messages go out in order.
- **Faster browser steps**: page loads are awaited on load events instead
  of fixed sleeps and polling.
- A `dsurf-mcp` server in `.mcp.json` next to the built-in dsurf browser
  gets a one-time note (each asks dsurf's permission separately).

## 1.3.10 — 2026-12-14

### Fixed
- Windows: sign-in links (ChatGPT, and any link with a query string)
  opened cut off at the first `&` — `cmd /c start` splits there — so
  OpenAI showed "missing required parameter". Links now open through
  `rundll32 url.dll,FileProtocolHandler`.
- ChatGPT sign-in keeps the client OpenAI issued even when the code
  exchange fails, so trying again reuses this machine's registration (as
  OpenAI asks), and a refused exchange shows OpenAI's full reply.

## 1.3.9 — 2026-12-14

### New
- **Hide the dashboard's side panels.** `Alt+L` hides or shows the left
  panel (session, agents), `Alt+R` the right one (context, changes, …);
  remembered. `/dashboard left|right` toggles too; remap with
  `/keymap left_panel <key>` / `/keymap right_panel <key>`.
- **Codex (ChatGPT) provider.** `dcode-ai login codex` — *Sign in with
  ChatGPT* — uses OpenAI models on your own ChatGPT plan through OpenAI's
  sign-in for open-source apps (preview). dcode-ai registers its own OAuth
  client for your account and this machine, verifies the ID token, keeps the
  tokens in `~/.dcode-ai/auth.json` and refreshes them; `/models` lists your
  plan's models; plan limits stop the turn with a pointer to ChatGPT's Usage
  page. `dcode-ai logout codex` revokes the sign-in. `[provider.codex]`.

### Removed
- **Google Gemini (Vertex AI)** provider and `dcode-ai login google`, and the
  last Antigravity leftovers (web UI, system prompt, help text). Configs with
  `[provider.google]` or `default = "google"` still load (ignored). Gemini
  models through Copilot are unaffected.

### Fixed
- A Responses-API stream that closes before `response.completed` is now an
  error, not a finished reply (Copilot's codex models too).
- The web UI no longer asks for an API key when switching to a sign-in
  provider.
- `/connect`, `/logout` and `/provider` help listed removed providers.
- Windows: AltGr characters (`@ \ { } [ ] | ~ €` on German, French,
  Nordic, Polish … layouts) were dropped by the input box — Windows reports
  AltGr as Ctrl+Alt — and AltGr+ß (`\`) toggled the dashboard.
- Windows: `autoresearch` tests ran `echo` / `sleep`, which aren't programs
  there; Windows-only clippy errors in test code (`--all-targets`).
- Workspace `repository` / `homepage` fields were unused (cargo warning).

## 1.3.8 — 2026-12-13

### New
- **Questions in editors (ACP).** When the agent calls `ask_question`,
  `dcode-ai acp` sends it to the editor as a `session/request_permission`
  prompt with one option per choice. The full question rides along under
  `_meta.dcode.question`, so editors that can show free text or several
  choices may answer with `_meta.dcode.text` / `_meta.dcode.optionIds`.
  Cancelling picks the suggested answer.
- **Token and cost updates over ACP.** Editors that set
  `clientCapabilities._meta.dcode.usage` (dsurf does) get cumulative input /
  output tokens and estimated cost as `usage_update` session updates.

## 1.3.7 — 2026-12-10

### New
- **`wait_for_port` tool.** The agent waits until a local dev server
  answers on a port (optionally an HTTP path; self-signed https accepted)
  before opening it in the browser or testing it, instead of hitting
  "Cannot GET" or sleeping. Local hosts only, read-only, loaded on demand;
  browser helper agents always have it.
- **Terminal pane toggle.** `Alt+T` shows / hides the terminal pane — the
  shell keeps running while hidden. `Alt+W` ends it from anywhere (the
  conversation, or while hidden). Both can be remapped:
  `/keymap terminal <key>`, `/keymap close_pane <key>`. A hidden shell that
  exits tells you once.
- **`/queue`** lists the messages typed during a turn; `/queue drop <n>`
  and `/queue clear` remove them. Works while the agent runs.
- **Sub-agent view keys:** `t` folds tool calls into a count, `]` / `[`
  jump between messages.

### Fixed
- Windows build: clippy's unused `mut` in process hardening.

## 1.3.6 — 2026-12-10

### New
- **Pick the agent's browser.** `/browser use chrome`, `/browser use dsurf`
  or `/browser use auto` (dsurf when it's running, else Chrome — as before)
  switches at once and saves the default as `[web] browser` in
  `~/.dcode-ai/config.toml`. With `dsurf` chosen and dsurf not running, the
  `browser` tool says so instead of opening Chrome. `/browser` shows the
  choice.

### Fixed
- **Enter in the agents panel works while the agent runs.** The sub-agent
  view opened only after the turn ended; now it opens at once.
- **UI-only commands don't wait for the turn.** `/term`, `/split <where>`,
  `/btw …`, `/agents running` and `/browser [use …]` act immediately instead
  of queueing "after this turn". Commands that need the session still queue,
  in order.
- **Readable sub-agent view.** A spawned agent's first message shows only
  its task (instructions and parent context hidden), tool calls read as one
  line (`browser navigate · https://…`) instead of raw JSON, replies use `●`
  (the wide `⏺` overlapped text in some fonts), long lines wrap under their
  own text, and messages, replies and tool lines are coloured.

## 1.3.5 — 2026-12-09

### New
- **Claude Code memory files load like in Claude Code.** `CLAUDE.md` at the
  project root was never read (only `AGENTS.md`). Now: `~/.claude/CLAUDE.md`,
  then every folder from the git root down to the workspace (`AGENTS.md`,
  `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md`), then `/add-dir`
  folders. Copies are skipped. **`@path` imports** in them (relative, `~/`,
  5 levels, not in code).
- **Claude Code hooks work unchanged.**
  - Hooks in `~/.claude/settings.json` and a trusted folder's
    `.claude/settings.json` / `.claude/settings.local.json` load.
  - Matchers are regexes over dcode-ai's or Claude's tool name
    (`Edit|Write`, `mcp__.*`, `Bash`).
  - Exit 2 blocks (tool call, prompt, turn end, permission request).
  - JSON output: `permissionDecision` allow/deny/ask, `updatedInput`,
    `additionalContext`, `decision: "block"`, `continue: false`,
    `systemMessage`. A Stop hook that blocks sends the agent back to work
    (up to 3 times). PreToolUse hooks run before the permission prompt.
  - Input has Claude's fields (`hook_event_name`, `tool_name`, `tool_input`,
    `tool_response`, `cwd`); hooks run in the workspace with
    `CLAUDE_PROJECT_DIR` / `DCODE_PROJECT_DIR`.
  - Per-hook `timeout`; hooks of one event run in parallel.
  - `PermissionRequest` and `Notification` are separate events
    (`permission_request`, `notification`); a PermissionRequest hook can
    answer the prompt.

- **Sub-agent view follows the agent.** The view (Enter in the agents
  panel) updates live — new activity at once, the saved conversation each
  second — and a worktree sub-agent's changes show at the top (stat +
  diff); **`m`** opens merge / keep / discard for them.
- **`/back` after any resume** into a sub-agent's session (the picker too),
  not only after `r`.

- **Security.**
  - **Sandboxed commands can't read credentials**: `~/.ssh`, `~/.aws`,
    `~/.gnupg`, `~/.kube`, `.netrc`, `.npmrc`, gh / gcloud / Azure config,
    Claude and dcode-ai sign-in files, `[permissions] sandbox_deny_read`
    (and workspace `.env` files on macOS). On by default with the sandbox
    (`sandbox_protect_secrets`).
  - **Reading a credentials file asks first** — `read_file .env`, or a shell
    command naming `~/.ssh/id_rsa` — in every mode but bypass.
  - **Process hardening** (Linux): no core dumps, no `ptrace` attach to
    dcode-ai (`DCODE_AI_NO_HARDENING=1` skips).
  - **`dcode-ai sessions --scrub-secrets`** redacts tokens and keys still
    saved in old session files and compaction archives; `/doctor` reports
    them and offers the fix.
- **Sandbox modes.** `[permissions] sandbox_mode = "read-only" |
  "workspace-write" | "off"` (`sandbox_bash = true` stays
  workspace-write). A command the sandbox blocked can be re-run outside it
  (`"unsandboxed": true`) — always after asking you.
- **Prefix rules for commands.** `[[rules]]` in `policy.toml`: `prefix`,
  `decision` (allow / prompt / forbid), `reason`, and `match` /
  `not_match` examples checked at load. Compound commands are judged part
  by part.
- **Syntax check after edits.** A Rust, JSON, TOML or YAML file that
  parsed before an edit and doesn't after it: the tool result says where.
- **`context_archive` tool.** After a compaction the agent can search and
  read the conversation the summary replaced.
- **`/import` brings in other agents' setups.** Cursor rules
  (`.cursorrules`, `.cursor/rules/*.mdc`) and `GEMINI.md` go into
  `AGENTS.md`; MCP servers from Codex (`~/.codex/config.toml`), Gemini CLI
  and Cursor go into `.mcp.json` / `~/.dcode-ai/mcp.json`. `/import` shows
  what it found, `/import apply` adds it; nothing already there changes.
- **OpenTelemetry export.** `[telemetry] otlp_endpoint` sends each turn as
  a span (one trace per session) plus token and cost metrics.
- **`dcode-ai schema`** prints the JSON Schema of the event envelope,
  commands and responses (for NDJSON / IPC clients).

### Changed
- `/import` no longer copies `CLAUDE.md` into `AGENTS.md`: `CLAUDE.md` is
  read as it is.

### Fixed
- After-tool hooks with a `matcher` never ran (no tool name was passed).
- Plugin hooks that failed with exit 1 blocked tool calls; only exit 2
  blocks, as in Claude Code.

## 1.3.4 — 2026-12-09

### New
- **Sub-agent navigation.** In the agents panel (`↓` / `Ctrl+G`):
  - **Enter views** the sub-agent's conversation read-only (task, status,
    branch, worktree, messages, tool calls, live activity); Esc returns to
    the main agent. Before, Enter switched the whole session with no way back.
  - **`r` switches** to its session; **`/back`** returns to where you came
    from (or the session's parent). The footer shows
    `⎇ sub-agent · /back to main` and the resume line names the parent.
  - **`i` inserts** a finished sub-agent's report into the composer.
  - **`/agents running`** opens the list from the prompt.
  - Hint row reads `enter view · r switch · i insert · x stop · esc back`
    with `↑ N above · ↓ N more`; failed agents show `✗ failed`.
- **Switch confirmation.** `r` while the main agent is busy or sub-agents
  are running explains what happens and needs a second `r`.

### Fixed
- **Background agents lost on a session switch.** Their results went to the
  closed session and were dropped; now they are kept and handed to the main
  agent when you come back (`● Agent … while you were away`), and `x` can
  still stop them. The panel's stop key also used the old session's list
  after a switch.

## 1.3.3 — 2026-12-08

### New
- **`/feedback` picker:** bug report · feature request · good result · bad
  result · security issue; a note goes in the prompt, Enter sends it.
  - `/feedback bug|feature [note]` opens a **prefilled GitHub issue**
    (version, OS, terminal, model, your note; no paths or names) — nothing is
    sent until you submit it. A bug also writes the masked report file to
    attach.
  - `/feedback good|bad [note]` rates the last reply; kept only in
    `~/.dcode-ai/feedback.jsonl`. `/feedback list` shows the tally.
  - `/feedback security` opens the private advisory form.

### Fixed
- **Opening links on Windows** cut URLs at `&` (`cmd /C start`); now opened
  without a shell.

## 1.3.2 — 2026-12-08

### New
- **Frames only when something changed.** The UI drew a frame every 40–120 ms;
  now it draws when input arrives or the screen would change (a heartbeat
  each second for clocks), at most 120 a second, and handles a burst of
  keys before drawing.
- **Streamed replies render at line ends.** Finished lines are rendered once
  each (cached), the unfinished line on its own, so a long reply isn't
  re-parsed every frame. Lines appear one per tick and catch up at once
  when the model sends a burst (Codex's adaptive pacing).
- **Clickable links** (OSC 8) for URLs and existing file paths in the
  scrollback. `[ui] hyperlinks = false` turns them off.
- **Reduced motion for screen readers:** found at start (Windows, macOS,
  Linux) or `/motion off` / `[ui] animations = false`.
- **Type while the session starts;** Enter sends it once it's ready.
- **`[permissions] sandbox_allowed_domains`:** sandboxed commands reach only
  these hosts, through a local proxy; Landlock (Linux 6.7+) and Seatbelt
  (macOS) block direct connections.

### Fixed
- **A resize while a reply streamed** left lines flushed during the drag at
  the old width; the scrollback is reflowed once more when the reply ends.

## 1.3.1 — 2026-12-08

### New
- **29 hook events.** Besides the old ones: `setup`, `instructions_loaded`,
  `user_prompt_expansion`, `post_tool_batch`, `permission_denied`,
  `file_changed` (the files a tool batch wrote), `task_created` /
  `task_completed`, `worktree_create` / `worktree_remove`,
  `pre_model_switch` / `post_model_switch`, `cwd_changed`,
  `directory_added`, `config_change`, `post_compact`, `interrupt`,
  `stop_failure`. A plugin's `hooks.json` with Claude Code's names maps onto
  them.
- **Agent tools:** `monitor` waits on a background job until its output
  matches (or it ends); `schedule_wakeup` has the session look again later
  (it becomes the `/loop`); `schedule_task` adds a `/schedule` run;
  `push_notification` pings you (desktop and `[ui] push_url`);
  `enter_worktree` / `exit_worktree` move the session, conversation and all,
  into a new worktree and back.
- **`/autofix-pr [n|stop]`**: a loop that fixes the PR's failing checks and
  review comments, pushes, and stops when it's green.
- **`/subtask <task>`**: a background agent with the whole conversation.
- **`/advisor <model|off>`**: the agent asks a stronger model for advice at
  hard moments (`[model] advisor_model` keeps it).
- **`/focus`** (`/brief`): only your prompts and the replies.
  **`/color <name|#rrggbb|off>`**: the prompt box colour.
- **`/auto-mode-setup`**: permission rules proposed from the project, written
  to `.dcode.toml` on yes. **`/team-onboarding`**: a teammates' guide in
  `docs/dcode-ai-onboarding.md`. **`/skill-doctor`**: each skill's prompt
  cost and how often it was used.
- **`/release-notes` reads better:** version and date over a rule, sections,
  one bullet per item wrapped with a hanging indent, no Markdown marks;
  `/release-notes 10` or `all` shows more.

### Fixed
- **Windows: a second `/update` failed with "Access is denied"** (it
  reinstalled the same version over the locked old binary), and
  **`/restart` started the old binary**. Now an update already installed is
  not repeated, `/restart` starts the new `dcode-ai.exe`, and old copies are
  tidied up at start.
- **Plugin hooks for `PostToolUseFailure` and `PermissionRequest` were
  dropped.**

## 1.3.0 — 2026-12-08

### New
- **`/loop`.** `/loop 5m <prompt>` reruns a prompt every interval inside the
  session (watch CI, a deploy); `/loop <prompt>` lets the model say when to
  look again (`next check: 15m`) or that it's done. The footer shows when the
  next run is; `/loop stop` ends it (it also stops by itself after 50 runs or
  when you cancel a run).
- **`/bestof [n] [--models a,b] <task>`.** 2–4 sub-agents each do the whole
  task in their own worktree, on different models if you ask; the head agent
  compares their diffs and checks, recommends one, asks which to keep and
  merges it. `spawn_subagent` takes a `model`.
- **A guess at your next message.** After a turn a cheap model suggests what
  you'll likely say next, dimmed in the empty prompt; `Tab` takes it.
  `[ui] prompt_suggestions = false` turns it off.
- **`/insights`.** Per tool: calls, failure rate, median and slowest time;
  the slowest calls; approvals and errors; then cost by model and cache hits.
  `/insights session` for this conversation only.
- **`@file#7-20`** attaches only those lines (also `#7`, `#7-`, `#L7-L20`),
  numbered, with "lines 7–20 of N".
- **Esc takes your message back.** Stopping before the reply starts (thinking
  aside) removes the message from the conversation and puts it, with its
  images, back in the prompt.
- **Click a path to see the file.** In the dashboard a `path:line` in the
  transcript opens the file in the right panel at that line (↑↓, PgUp/PgDn,
  `e` for your editor, Esc closes).
- **`Tab` completes values:** `/models <name>` (and it switches straight
  away), `/theme <name>`, `/mcp test|reconnect <server>`, `/agents <name>`.
  New: `/mcp reconnect <server>`, `/agents <name>` shows that agent's file.
- **Plugins from inside the session:** `/plugins install <folder |
  owner/repo | git URL> [plugin]` installs in the background, says what the
  plugin adds and every command it will run, and the commit, then loads it.
  `dcode-ai plugin update` prints old → new commit and a GitHub compare link.
- **MCP prompts as commands:** a server's prompts show in the `/` menu as
  `/server:prompt` (arguments by position or `key=value`).
- **Math reads well:** `$x^2$`, `\(x^2\)`, `$$\sum$$` and `\[\sum\]` are
  drawn as `x²` and `∑`; `$5 and $10` stays money.
- **Copy a code block by keyboard:** `y` in the full transcript.
- **Jump to a session:** paste a session id, `dcode-ai://session/<id>` or 6+
  of its digits into `Ctrl+P`.
- **The prompt cache stays warm through long tool runs** (API backend,
  `keep_warm` on): a tool batch running past 4½ minutes refreshes it, at most
  three times.

### Fixed
- **A stdio MCP server that exited hung the next call** until the 2-minute
  tool timeout. Now it fails at once, the server is started again and the
  call retried once.
- **Math in replies was dropped** from the transcript entirely.
- **A compaction summary cut off part-way was kept**; it is now thrown away
  for the plain extract, and failed or fallen-back compactions say so.
- **`Ctrl+F` highlights the matched word** again, including matches split
  across styled text; the selected match is in the accent colour.

## 1.2.1 — 2026-12-07

### Security
- **Invite encryption updated** to snow 0.10.3 (RUSTSEC-2026-0626: a
  tampered handshake could stop an invite connection).
- **serde_json 1.0.157** (RUSTSEC-2026-0649, RUSTSEC-2026-0650: deeply
  nested JSON from an untrusted source could overflow the stack).
- curve25519-dalek 5.1.0 (RUSTSEC-2026-0620; only affected AVX-512
  builds, which dcode-ai doesn't use). A yanked pin-project-lite replaced.

## 1.2.0 — 2026-12-07

### Changed
- **HTTPS is rustls everywhere; OpenSSL is gone.** reqwest 0.13 with rustls
  (ring). Certificates still come from the system store, so corporate CAs
  keep working; a machine with no CA store installed needs one.
- **Dates use jiff instead of chrono.** Session files, event logs, the
  board, usage and schedules written by older versions still load.
- **Peer-to-peer invites are a Cargo feature** (`p2p`, on by default).
  `cargo build --no-default-features` leaves out iroh and speech: 43.6 MB
  instead of 55.1 MB. Invites still work over the LAN, Tailscale and the
  relay.
- **A permission request comes first**: it is drawn and answered before
  any open picker. One order now decides which popup is shown and which
  takes the keys.

### New
- **Find goes to the match.** `Ctrl+F` then Enter jumps to the selected
  match — in place in the dashboard (a click on a result does the same),
  in the full transcript inline. `/` searches inside the full transcript;
  `n` / `N` move between matches.
- **Search past sessions.** `Ctrl+S` in the find box opens `/resume`
  searched for the same words; resuming a session found by what was said
  lands on the match. `dcode-ai sessions --search "<words>"` now searches
  the conversations too and prints the text around the match (`--json`:
  `matches`).
- **`/cost` shows what `model = "auto"` saved**: how many turns took the
  cheaper model and the saving against the strong model for everything.
- **Local models without tool support work.** `[provider.local]
  tool_calls = "auto"` (default): when the server says the model can't use
  tools, dcode-ai describes them in the prompt and reads `<tool_call>`
  text instead (`"native"` / `"text"` to choose).
- **Pins**: `Ctrl+X K` lists the replies pinned with `Ctrl+K`; Enter puts
  one back in the prompt, `F6` copies.

### Fixed
- **Popups that opened invisibly and closed on the next key now work:**
  `Ctrl+R` prompt history, the sub-agents list, `/branch`, the permission
  picker and the Claude sign-in code box (the code is masked).
- **Auto routing cost** was priced as the strong model for every token, and
  usage was logged under `auto`; it is now priced and logged per model.
- **Esc on a permission request** denies it, as the box says, instead of
  cancelling the whole turn.
- The permission picker could not choose **Auto**.
- The info popup ignored Enter; an empty project picker ignored Enter.
- Removed the provider picker nothing could open (`/provider` opens the
  connect popup).

## 1.1.3 — 2026-12-02

### Security
- **dsurf's launch token no longer reaches the agent's commands.** When
  dsurf's agent panel starts dcode-ai it passes a token that lets dcode-ai
  work in your current tab without a prompt. dcode-ai now reads it once at
  startup and removes `DSURF_TOKEN` / `DSURF_FOLLOW_USER` from its
  environment, so bash commands, hooks, MCP servers and package scripts it
  runs can't pick it up. dsurf now requires dcode-ai 1.1.3 for its panel.

### Fixed
- **Closing the agent's dsurf tab** no longer leaves the `browser` tool
  timing out: it moves to another agent tab, or opens a new one.
- **`file://` pages in dsurf**: instead of a blank tab, a clear message —
  dsurf only opens http(s); serve the folder locally, or use Chrome with
  `DCODE_AI_BROWSER_BACKEND=chrome`. Popups dsurf can't open stay as they are.
- **`/browser remember` in dsurf** says it isn't needed (sign-ins stay in
  dsurf) instead of a raw cookie error.
- **Finding dsurf from WSL** asks Windows for its folder once, not on every
  check.
- A dsurf request that timed out was never forgotten (small leak).

## 1.1.2 — 2026-12-01

### New
- **Background agents panel** under the composer, like Claude Code: one row
  per sub-agent with its task, latest step, run time and tokens
  (`20s · ↓ 50.8k tokens`). `↓` on an empty composer (or `Ctrl+G`) focuses
  it: `↑↓` pick, Enter opens, `x` stops, Esc or typing goes back.
- **Agents started together share one block**: `● 5 agents launched
  (↓ to manage)` with a tree of their tasks, instead of a line per agent
  plus a live activity line each.
- **Footer and waiting line**: `· 3 agents · ↓ to manage` while they run,
  and `✻ Waiting for 3 background agents to finish` between turns.
- **dsurf as the browser**: when the dsurf browser is running, the
  `browser` tool drives it instead of launching Chrome — through
  `dsurf-mcp --relay` and dsurf's owner-only control socket, no debug port
  opened (also a Windows dsurf from WSL). dsurf asks once before letting
  dcode-ai in; work happens in dsurf's isolated agent window, or the tab
  you're on with `/browser dsurf tab`. `DCODE_AI_BROWSER_BACKEND=chrome`
  turns it off.
- **dsurf's agent panel can run on dcode-ai** (`dcode-ai acp`): the
  `browser` tool follows the tab you're on.

### Fixed
- **`Ctrl+G` showed nothing in the inline view**: the sub-agents list was
  opened but never drawn, and the keys pressed went to it unseen. The new
  panel is that list.
- **ACP `cwd` of `~`** (sent by a Windows dsurf, which can't know the WSL
  home folder) now means your home folder instead of failing.

## 1.1.1 — 2026-11-30

### New
- **Google Gemini (Vertex AI)** as a fourth provider: `dcode-ai login google`
  (or "Google Gemini" in the sign-in picker and `/provider`) signs in with
  Google's own `gcloud` (`gcloud auth application-default login`) and picks
  your Google Cloud project. dcode-ai asks gcloud for an hour-long token
  when needed and stores none. `/provider google`, `/models` (Gemini 3.5
  Flash, 3 Pro preview, 2.5 Pro, 2.5 Flash; any id works),
  `[provider.google] project / location / model`. Clear messages when the
  Vertex AI API is off or the "Vertex AI User" role is missing. (Not the
  Antigravity sign-in: Google doesn't allow other tools to use it.)
- **`/talk call`**: a spoken conversation. Replies are read aloud sentence
  by sentence while they're written (code is mentioned, not read; tool
  work in a few words: "reading main.rs…"); talk over a reply to cut it
  off; "goodbye" or Esc hangs up.
- **`/talk check`**: walks through the microphone, pause detection, the
  wake word, push-to-talk, another language and the reply voice, then
  lists ✓/✗ with what to fix.
- **`/talk model`**: shows and switches the speech model (tiny.en,
  base.en, tiny, base, small — sizes shown; downloaded on first use).
- **Video: keycaps** for keys pressed while recording (`Ctrl` `Shift` `P`),
  at the bottom for a moment (`key_badges`: false hides them).
- **Video: callouts** — `callouts` in the edit list: an arrow, a box or a
  label pointing at something for a few seconds.
- **Video: fades over cuts** — a short dissolve where the edit jumps over
  a cut-out stretch (`cut_fades`: false for hard cuts).
- **`/video fix`**: the agent fixes what `/video check` found (shortens a
  line that runs past its footage or slows that part, moves lines and zooms
  out of cut-away parts) and renders again.
- **`/video timeline edit`**: move narration lines and zooms with the keys
  (↑↓ pick, ←→ 0.1 s, Shift 1 s, Enter saves, Esc cancels).

## 1.0.99 — 2026-11-30

### Fixed
- **Claude couldn't see pasted images or screenshots** with the Claude
  account backend (`claude`): the conversation went to it as text only, so
  the model got `[Image #1]` and a path it couldn't open — then the file
  was deleted after sending. Images now go along as image blocks (as with
  the API backend), up to the 8 newest per turn; browser screenshots and
  images from MCP tools reach it too.
- **Images forgotten after the first step (Copilot and Claude)**: an
  attached image was deleted and replaced by "[image processed and removed
  after send]" as soon as the model first replied — so once it read a file
  or ran a tool, its next step no longer had the picture ("I can't see the
  images, they were removed"). Images now stay for the whole session.

## 1.0.98 — 2026-11-30

### New
- **`/restart`**: an update installed in the background is used right away,
  without losing your place: dcode-ai exits as `/exit` does and starts
  again on the new binary, resuming this conversation. The "updated to …"
  notice now points to it.

### Fixed
- **MCP tools with unusual names broke every request**: a server called
  `my.server`, a tool with a space or a colon, or a name over 64 characters
  made Copilot and the Claude API refuse the whole request. Names are now
  cleaned up to `[A-Za-z0-9_-]` and kept to 64 (long ones end in a short
  stable hash); `mcp.server.tool()` in scripts still finds them.
- **Reading a named pipe hung the turn**: the read tool now refuses a FIFO
  (e.g. a `.env` served by a secrets manager), a socket, a device or a
  folder and says what it is, instead of waiting for a writer forever.
- **Answering a permission prompt or question lost your half-typed
  message** (y / n / a cleared the composer; Enter could even send the
  draft as the answer). The draft is set aside while the prompt is open and
  comes back after.
- **Messages queued before `/exit` ran anyway**: quitting (also Ctrl+C
  twice, `/restart`) now drops the queue, and commands sent during a turn
  run before the queued messages.

### Housekeeping
- Removed the leftover `crates/web-api` folder.

## 1.0.97 — 2026-11-27

### Fixed
- **"The cursor position could not be read within a normal duration"**:
  some terminals don't answer the cursor-position query, and dcode-ai
  stopped at start. It asks once more, then opens the view at the bottom
  of the screen and doesn't ask that terminal again (no 2 s freeze on each
  resize).

## 1.0.96 — 2026-11-27

### Fixed
- **Side chat after switching model or provider**: `/btw` kept asking with
  the model of the last turn — after `/provider copilot` it sent Copilot
  the Claude model name and failed. It now uses the model and provider in
  use right away.

## 1.0.95 — 2026-11-26

### Fixed
- **Linux: "GLIBC_2.43 not found"**: 1.0.94's Linux binaries were built on
  a newer image and only ran on the newest distros. They're built on
  Ubuntu 22.04 again (glibc 2.35: Ubuntu 22.04+, Debian 12+), and
  `install.sh` checks glibc first and says what to do on older systems.

### Better
- **Sign-in picker**: `dcode-ai login` (no provider) opens it, as does the
  first launch. Each choice shows its state — `✓ signed in`, `sign in`, or
  `not set up` with how to fix it (install Claude Code, start Ollama) — and
  the cursor starts on one that can work here: on a machine without
  `claude`, that's Copilot. `1`–`3` pick directly.

## 1.0.94 — 2026-11-26

### Faster
- **Starts in about a third of the time**: the screen waited for every MCP
  server to connect (up to 3 s — 4.4 s to the first frame with four
  servers). It comes up at once now; the first message waits for what's
  left of those 3 s, so the servers' tools are still there for it.

### Fixed
- **Terminal pane blank on Windows**: Windows' console host asks the
  terminal where the cursor is when a shell starts and shows nothing until
  it hears back; the pane now answers (any program asking gets an answer).
- **Terminal pane opened cmd.exe on Windows**: it now opens PowerShell 7
  (`pwsh`), else Windows PowerShell, else `%COMSPEC%`. `DCODE_AI_SHELL`
  picks any shell, on every system.
- **The research loop could panic** on start-up of its metric parser or
  when an experiment's output couldn't be captured; both are errors now.

### Developer
- `speech` Cargo feature (on by default): `cargo build
  --no-default-features` builds without Whisper/candle (2.3 MB smaller).
- 11 unused dependencies removed; the biggest files split (`jira_sync`
  into a folder, `main.rs` subcommands into `cmd/`, tests into their own
  files).

## 1.0.93 — 2026-11-25

### New
- **Terminal pane** (`/term`, Alt+T): your shell in a pane beside the
  conversation, started in the workspace folder. From the inline view it
  switches to the dashboard. With the pane focused every key goes to the
  shell (Ctrl+C, Tab, arrows, F-keys, pastes), so full-screen programs
  work; colours, bold and the cursor show. Alt+Z gives it the whole
  screen, Shift+PgUp/PgDn or the wheel scroll 2,000 lines of history,
  Alt+O goes back to the conversation, Alt+W ends the shell. If the shell
  exits, Enter starts a new one.

### Security
- `url` 2.5.9 (RUSTSEC-2026-0592: a deeply nested `blob:` URL could
  overflow the stack).

## 1.0.92 — 2026-11-25

### Fixed
- **Permission choices hidden at the bottom**: when an approval's preview
  was taller than the space left, the question and its Yes/No choices were
  cut off. The preview now shortens ("… 17 more lines above the choices")
  and the choices always show; Ctrl+O still shows the whole change.
- **New files previewed in two columns** with an empty left half: approvals
  use one column; the full diff view goes side by side only when lines are
  removed.
- **Edit approvals lost their line numbers** for tools sending
  `old_text`/`new_text`; both spellings are read now.
- **Dashboard agents tab cut tasks mid-word**: a sub-agent's task wraps to
  two lines on word boundaries.

### New
- `/diff open` opens the full-screen diff view (same as bare `/diff`).

## 1.0.91 — 2026-11-22

### Changed
- **Code Mode scripts run in their own process**: a script building a huge
  array could fill the machine's memory, and one stopped with Esc kept
  computing. Each script now runs in a child `dcode-ai` — capped at 4 GiB
  on Linux (a script that hits it gets "out of memory", nothing crashes),
  killed when you stop the run or it passes its 10-minute limit, and gone
  if dcode-ai itself exits.
- **Default `max_tokens` is 16,384** (was 8,192): room for a whole file in
  one tool call; a reply only costs what it uses.

### Fixed
- **`[model] max_tokens` in your config was ignored**: the `--max-tokens`
  flag's default always replaced it. Only an explicit flag overrides now.
- **`-t` reset a configured thinking budget** to 5,120.
- **`dcode-ai plugin search rust | head -8` crashed** with "failed printing
  to stdout: Broken pipe" (and wrote a crash report). Output piped into a
  reader that closes early now ends quietly.
- **MCP servers that refuse to connect** show their own error message
  instead of their raw response (which could be a whole HTML page).

## 1.0.90 — 2026-11-22

### Security
- **Folder trust**: a folder's own files could make dcode-ai run commands
  the moment it started there — hooks and `statusline_command` in
  `.dcode.toml`, MCP servers in `.mcp.json`, permission rules that skip
  asking. Now the first interactive start in such a folder lists exactly
  what would run and asks; a refused folder starts without them (its other
  settings still apply). Asked once per folder; `/trust` shows the list,
  `/trust on|off|reset` changes it.

### Added
- **`/tasks`**: everything running for the session in one list — shells the
  agent started, your `/run-bg` jobs, sub-agents, scheduled runs and the
  goal. `/tasks stop sh<N> | job<N> | #<N> | goal` stops (or pauses) one.
- **MCP files and images**: images, audio, PDFs and other files an MCP tool
  sends are saved under `.dcode-ai/mcp-files/` with the right extension —
  also when the server calls them `application/octet-stream` (the type is
  read from the file) — and a model that sees images sees them. Text
  resources come back inline, resource links by address. A content type
  dcode-ai doesn't know no longer fails the whole call.
- **The model knows when an MCP server failed to load** (at start, late
  and after `/reload`), instead of taking it for a server with no tools.

### Fixed
- **A config that couldn't be read was reset**: changing one setting
  (`/theme`, `/vim`, permission rules, hooks, `.mcp.json` servers) while
  the file was locked or unreadable rewrote it with only that setting.
  Unreadable files are now left alone, and every settings file is written
  atomically (a crash mid-save keeps the old one).
- **Project settings leaked into your global config**: finishing
  onboarding and `/quiet` saved the whole session config — this folder's
  settings and command-line flags included — as `~/.dcode-ai/config.toml`.
- **Windows files**: `edit_file` and `apply_patch` couldn't match text in
  files with `\r\n` line endings; edits now match and keep the file's
  line endings and byte-order mark (`write_file` too, when overwriting).
- **A status line command that prints without end** (`yes`) could use
  gigabytes of memory; output is now cut off at the first line.
- **Hooks**: a non-blocking hook that couldn't start stopped the tool call
  it watched; a hung hook hung the agent (now stopped after 60 s); endless
  hook output was kept in memory.
- **After `/resume`**, a permission question cut off by the session ending
  no longer shows "Waiting for permission…".
- **Help and hints show your `/keymap` keys** instead of the defaults.

## 1.0.89 — 2026-11-21

### Added — Code Mode 2
- **Scripts ask instead of failing**: a call inside `run_script` that needs
  approval now asks you (or the auto-mode check) like any call — "always
  allow" and partial hunk approval work too. A denial throws inside the
  script so it can carry on. Time spent waiting for you doesn't count
  against the script's limit.
- **You see what a script does**: every tool call a script makes shows in
  the transcript, the event log, `--json` streams and the web page, so
  edits that finished before Esc are visible.
- **`parallel([...])`**: run several calls at once from a script
  (read-only ones together); results come back in order as
  `{ok, text}` / `{ok: false, error}`.
- **`log`, `preview(value, n)`, `sleep(ms)`** built-ins; a script may
  declare its own names instead.
- **Longer scripts**: 10 minutes and 200 tool calls (was 60 s and 50).

### Fixed
- **No duplicate side chats**: splitting again with no sub-agents running
  opened another copy of the same side chat; now it says there's nothing
  more to show (sub-agents get panes when they run).

### Changed
- README: a screenshot of the split workspace with the side chat.

## 1.0.88 — 2026-11-19

### Fixed
- **Side chat answers are formatted**: the split workspace's side chat and
  the `/btw` panel draw answers as Markdown — headings, numbered and
  bullet lists, **bold**, `code` — instead of showing `**`, `###` and
  backticks. Each question is a bold `›` line with a rule between
  exchanges, "thinking…" while it answers, and the pane title counts the
  questions ("side chat · 2").

## 1.0.87 — 2026-11-19

### Fixed
- **Split workspace keys**: Ctrl+X is taken as "cut" by many terminals and
  editors (VS Code, Windows Terminal setups), so Ctrl+X `|` did nothing.
  The split now uses **Alt+\\** (or Alt+|) for a pane to the right,
  **Alt+-** below, and with panes open **Alt+O** next pane, **Alt+A**
  change what it shows, **Alt+W** close — from the normal view too (it
  opens the dashboard). **`/split right|below|next|prev|show|close`**
  always works and is in the `/` menu; Ctrl+X `|` still works where the
  terminal passes Ctrl+X through.
- The dashboard's tab hint says Alt+1-8 (the swarm tab is Alt+8).

## 1.0.86 — 2026-11-19

### Fixed
- **"`tool_use` ids were found without `tool_result`"**: stopping a run
  while a tool was working (or a guest's message arriving then) left that
  call without a result, and the API refused every later request. Each
  unanswered call now gets a "cancelled" result before the next request —
  sessions already stuck this way work again.
- **`repo_map` taking minutes**: it now follows `.gitignore`, skips files
  over 256 KB, reads in parallel and stops reading after 20 s (slow disks
  and WSL `/mnt` drives).
- **QR codes that wouldn't scan** (`/invite`, `/watch`): drawn pure black
  on white with a quiet border whatever the theme, never wrapped or cut;
  a window too narrow says how many columns it needs.
- **Web page**: a guest's message showed twice; a stopped run left a
  spinner and "working…"; API errors showed as raw JSON.

### Added
- **`/` commands on the web page**: type `/` for a menu — `/chat`, `/todo`,
  `/stop` (stops the agent), `/approve`, `/deny`, `/name`, `/clear`,
  `/help` — with arrow keys, Enter or Tab. Host commands (`/review`…) say
  they run only in the host's terminal. A hint line under the box, a
  softer focus ring, and send errors that say what happened.

## 1.0.85 — 2026-11-19

### Added
- **Swarm board**: sub-agents share a message board (`swarm_post`,
  `swarm_read`). They claim their piece before starting so nobody
  duplicates it, post findings, and ask and answer each other; a new post
  reaches every other running sub-agent at its next step. The dashboard's
  new **swarm** tab (Alt+8) and `/fleet board` show it; `/fleet` uses it.
- **Workflow fan-out (`run_workflow`)**: the agent runs a list of tasks —
  or a template once per item (every file, module, failing test) — with
  up to 8 sub-agents at a time (up to 100 tasks, each up to 2 hours) and
  gets every report back in one result. Progress (`12/40 done · 2 failed
  · ~6 min left`) is posted to the swarm board; cancelling the turn stops
  the agents it started.
- **Split workspace**: in the dashboard, `Ctrl+X |` (right) or `Ctrl+X -`
  (below) opens up to three panes next to the conversation — a sub-agent's
  live activity, or a side chat. The message box writes to the focused
  pane: a message for that agent (read at its next step) or a side
  question (`/btw`, kept as a thread). `Ctrl+X o` / arrows / a click move
  focus, `Ctrl+X a` changes what a pane shows, `Ctrl+X x` closes it; the
  layout is remembered.
- **Local models (free, offline)**: `/provider local` (or "Local model" at
  first start) uses Ollama or LM Studio, found automatically on their usual
  ports (`[provider.local] base_url` for another). `/models` lists what the
  server has. dcode-ai never downloads a model — it says which
  `ollama pull` to run, and says so plainly when a model can't call tools.
- **Automatic model routing**: `model = "auto"` sends quick questions,
  look-ups and small edits to a cheap model and planning, debugging and
  building to a strong one (`[model.routing] cheap`, `strong`; defaults per
  provider). A cheap answer that fails, comes back empty or keeps failing
  a tool moves the run up to the strong model. Each request says which it
  took ("auto → claude-haiku-5-5 (a quick one)").
- **Search this conversation**: `Ctrl+P` then `?word` finds messages in
  this conversation (also without `?` for 3+ letters) and opens the
  transcript at the one you pick.
- **Clickable `path:line`**: a project file named in a reply opens in VS
  Code (`code -g`), your JetBrains IDE (inside its terminal), or the system
  opener, at that line.
- **`/rewind` shows what comes back**: before you choose, it lists the
  files restoring the code would change (`src/a.rs  +3 −10`, "comes back
  (deleted since)").

### Changed
- **`/recap`** opens its card sharp in your picture viewer instead of a
  blurry preview in the terminal (`/recap --inline` for the old way; over
  SSH it stays inline).

## 1.0.84 — 2026-11-19

### Changed
- **A new live web page** (`/watch`, `/invite web`, `/invite phone`):
  chat bubbles for people's messages, replies drawn as Markdown (lists,
  bold, links, code blocks with a copy button), tool steps as a compact
  list with a spinner / ✓ / ✗ (long runs fold into "+N earlier steps"),
  a "working…" indicator, coloured avatars for the people here, and an
  approval card that glows and stays in reach. A message box that grows,
  Enter sends and Shift+Enter makes a new line; a "↓ latest" button when
  you've scrolled up. Light and dark follow the system.
- **Collapsible side panel**: Activity, Here now, Shared to-dos and Files
  touched each fold (a folded card shows a one-line summary), and the ◧
  button hides the whole panel; both are remembered in the browser.
- **On a phone**: the page fits the screen, the side panel opens as a
  sheet from the bottom (◧), approval cards sit right above the message
  box with big Allow / Deny buttons, and your name is set in the sheet.

## 1.0.83 — 2026-11-19

(1.0.82 was tagged but its build failed — the new pre-commit hook was
committed without its executable bit — so it was never published; its
changes ship here.)

### Fixed
- **Stray markup in replies**: lines like `<retrieval_document>` that some
  models wrap tool output in are no longer shown (outside code blocks), and
  a reply of nothing else isn't shown at all.
- **The status bar cut the model name off** ("claude-opus-"): when the line
  is too narrow, the mode's key hint goes first, then the model shortens
  (`opus-5.5`), then MCP news; what still doesn't fit is cut from the left.
- **The dashboard's scratch preview cut log lines** at the panel edge: they
  wrap now.

### New — reading
- **Long tool output** shows its first and last lines (where test results
  and errors are) around "… +N lines (ctrl+o to expand)".
- **Code blocks** always have a label row (the language, or "code") with
  click-to-copy and their length; long blocks number their lines;
  `/copy code` copies the newest code block (`/copy code 2` the one before).
- **Readable width**: on very wide terminals prose wraps at 100 columns;
  code and tables keep the full width.
- **Transcript view** (Ctrl+O / `/transcript`): `[` and `]` jump to the
  previous / next prompt.

### New — dashboard
- **Resize with keys**: Alt+←/→ the side panel, Alt+Shift+←/→ the sessions
  panel; dragged or keyed widths are remembered (`~/.dcode-ai/tui.json`).
- **Choose the panels**: `/dashboard left off|on`, `/dashboard right off|on`,
  `/dashboard reset`.
- **Zoom**: Alt+Z fills the screen with the focused panel (Esc returns);
  `/files open` pops the files panel out.
- **Side-by-side diff** in the full diff view when the terminal is at least
  140 columns wide.

### Developer
- Dev builds keep line numbers only for our code and no debug info for
  dependencies: a full build and test run takes ~6 GB (was 60–100 GB).
- The pre-commit hook checks only the crates a commit touches (the full
  suite runs in CI) and keeps the build folder in check
  (`scripts/sweep.sh`); `scripts/release.sh <version> "<summary>"` releases
  in one step.

## 1.0.81 — 2026-11-18

### Fixed — quitting
- **Leaving dcode-ai left a broken screen**: the session's background host
  said "exited" before the last of its output reached your terminal, so the
  screen clean-up and the parting line could be lost. It now waits for the
  session's output to end first, and the terminal always gets its normal
  modes back (mouse, paste, focus reports, cursor).
- **The input box and status line stayed on screen** after quitting, with
  the shell prompt in the middle of them. Quitting now moves what's left of
  the conversation into the scrollback, wipes the input box and status line,
  and puts the prompt right under the conversation — like Claude Code.
- The parting line comes straight away (before the session finishes
  saving), with this session's cost: `Session saved · $0.42 this session.
  Resume it with: dcode-ai --resume <id>`.

## 1.0.80 — 2026-11-18

### Recording
- **Smoother screen recording on WSL**: about 15 shots a second (was 5) —
  one bitmap reused, shots written to a Windows folder instead of across
  the WSL share; identical shots are dropped, so a still desktop doesn't
  fill the disk.
- **Pause and resume**: `record_pause` / `record_resume` keep sign-ins and
  waiting out of the take; the paused time is cut from everything (frames,
  steps, private boxes), and a webcam clip stays in step.
- **The cap is announced**: recordings may run 30 minutes (was 10); under
  2 minutes left, browser actions and `record_note` say so, and
  `record_stop` says when the cap cut the take.

### Editing
- **Automatic cuts and zoom for screen recordings**: where the picture
  doesn't change is sped up or cut, and a burst of change in a small part
  of the screen gets a zoom — done when a screen recording stops, or
  `/video autoedit [id]` for an existing one (narration already written
  keeps its footage). A real 11-minute demo became about 5 minutes.
- **Text anchors**: a narration line or zoom can say `"anchor": "Context
  window"` — it's placed where that text first shows on the page (browser
  recordings keep each step's visible text), so a re-take needn't have its
  timestamps redone.
- **Edit report**: `/video check [id]` (and `video_render` with
  `check: true`) — final length, narration longer than its footage, lines
  and zooms in cut-away parts, zooms that merge, anchors not found — before
  spending minutes on a render.
- **Timeline**: `/video timeline [id]` draws the edit as a time bar (kept,
  faster, cut; zooms; narration; cards); `/video nudge [id] <line|zoom-N>
  <±seconds>` moves one.

## 1.0.79 — 2026-11-18

### Fixed
- **Half a reply hidden in the inline view** ("↑ 285 lines above · Ctrl+O
  shows the whole reply" long after the turn ended): a tool left marked
  "running" when a turn was cut off (Esc, an error, an interrupted `/talk`)
  kept every later message out of the terminal's scrollback, stuck in the
  small live pane with its top cut. A turn's end now marks such tools
  stopped, and nothing is held back while idle.

### New — Ctrl+P does more
- **Picks run**: a command that needs nothing more (`/recap`, `/pins`,
  `/models`…) runs when picked; one that needs words (`/pin <fact>`) goes
  to the prompt.
- **Prefix modes**: `>` commands, `@` files, `#` text inside the project's
  files, `:` settings (model, permission mode, theme, talk voice and
  persona, budget…, with current values), `!` history — recent sessions
  (Enter resumes), checkpoints (restore goes to the prompt) and videos
  (Enter opens).
- **Frecency**: what you pick often and lately ranks first; opening the
  palette shows your recent picks.

## 1.0.78 — 2026-11-18

### New
- **`/talk voice`**: pick the voice spoken replies are read in — a Piper
  voice (natural) or any Windows voice, including the newer ones
  (`/talk voice` lists them, `/talk voice system` goes back).
- **`/talk lang <code>`** (e.g. `/talk lang ta`): listens for that language
  instead of guessing it — guessing is unreliable for languages like Tamil
  on small speech models. `[ui] stt_model = "base"` or `"small"` are bigger
  multilingual models that hear such languages much better (a larger
  download, only when you choose it).

### Fixed
- **Answers in another language were read out as nonsense** by an English
  voice (Tamil text read by "Microsoft David"). Replies now use a voice that
  speaks the answer's language — a Piper voice for it first, then a Windows
  one — and when there is none, the answer is shown, not read, with how to
  add a voice for that language.

## 1.0.77 — 2026-11-18

### Fixed
- `/checkpoint` failed with "Author identity unknown" in a repository
  without a git user name or email; checkpoints now fall back to a
  `dcode-ai` identity for their hidden commits.
- Ctrl+P lists commands whose name matches before ones that only mention
  the word (searching "check" now puts `/checkpoint` first).

### Docs
- README screenshots: the `/` options dropdown, Ctrl+P search, session
  commands and the `/recap` card.

## 1.0.76 — 2026-11-17

### Fixed
- **`/record --screen` on WSL captured nothing** ("no frames were
  captured" at the end of the take): the PowerShell screenshot loop is fed
  through `powershell -Command -`, which only runs a multi-line block at
  the end once a blank line follows it — so the loop never started. The
  script now ends with one (a live test records the Windows desktop).
- A screen recording now waits for its first screenshot (up to 15 s) and
  fails at `record_start` if none comes, instead of after the whole take.
- Screen frames are timed from when the screenshots actually start, not
  before PowerShell's start-up, so narration lines up with the screen.

## 1.0.75 — 2026-11-17

### New — sessions
- **`/checkpoint [name]`**: a snapshot of the whole working tree (untracked
  files too) without touching your branch, index or files;
  `/checkpoint list`, `restore <n>` (the state before is saved first, so a
  restore can be undone), `drop <n>`. Per-turn `/undo` and `/rewind` stay.
- **`/move [file]`**: carry a session to another computer in one file
  (secrets masked); `/move import <file>` there, then `/resume`.
- **`/budget <usd>`**: a cost budget for the session — a heads-up at 80 %,
  and at 100 % it asks to go on with the budget raised (or stops) instead
  of stopping cold. `[session] max_cost_usd` is the default; runs with
  nobody to ask still stop.
- **`/pin <fact>`** keeps a fact word for word through every compaction
  (`/pins`, `/unpin <n>`); `/compact` now says what went into the summary
  (messages, tool calls, files).

### New — browser and recording
- **Smoke tests from browser flows**: `/browser test save <name>` replays
  the saved steps and keeps a screenshot per step as the baseline;
  `/browser test run [name|all]` replays and reports steps that look
  different or fail.
- **Sign-in reuse**: `/browser remember [site]` keeps a site's sign-in
  (its cookies and the sign-in service's, session ones too) and puts it
  back whenever the browser opens that site; `/browser forget <site>`.
- **Multi-tab recordings**: a click that opens a new tab while recording is
  followed in the recorded tab.

### New — video
- `description.txt`: a ready-to-paste description with YouTube chapter
  timestamps (when there are three or more chapters of 10 s or longer);
  `/video publish` uses it.
- **Brand kit**: `.dcode-ai/brand.json` (or `~/.dcode-ai/brand.json`) —
  logo, colours, font, intro and outro — on every render; `/video brand`
  shows it, `/video brand init` starts one.
- `/video render all` re-renders every recording.
- `/video doc`: a step-by-step how-to guide (Markdown + self-contained
  HTML) from the stills and narration, the clicked element outlined.
- **GPU encoding** with NVENC, QuickSync, VideoToolbox or AMF when ffmpeg
  has one that works here (`DCODE_AI_ENCODER=libx264` forces software).

### New — TUI
- **Ctrl+P** also searches slash commands, recent prompts and files.
- A desktop notification when a long render or a background sub-agent
  finishes while you're elsewhere.
- Pictures (`/video show`, `/recap`) are real images in kitty, WezTerm,
  Ghostty and iTerm2 outside the full-screen view.
- **`/recap`**: today in a card and a 6-second video — commits, lines,
  files, sessions, tokens, day streak — with achievements (streaks,
  commits, bugs closed, days); new ones show as a toast.

### New — talk
- `/talk wake`: say "hey dcode" and then what you need, hands-free.
- `/talk lang`: the multilingual speech model; the agent answers in the
  language you spoke, read by a voice for it when one is installed.
- `/talk persona calm|brief|cheerful`: how spoken replies sound.

### Fixed
- Piper voices downloaded by name didn't run ("Phonemes must be one
  codepoint"): voices now come from the voice set that matches the
  installed Piper, and a voice that fails its test is removed so it can be
  downloaded again.
- `/bugreport` writes one file for an issue: version, system, the newest
  crash (panics are now saved), the log, config and recent events, with
  secrets masked.
- Fuzz tests for the `<tool_call>` text protocol and the IPC frame reader.
- The `chrono` "unmaintained" advisory no longer fails the supply-chain
  check (no vulnerability; it stays until the dependencies move on).

## 1.0.74 — 2026-11-17

### Fixed — recordings
- **Small, hard-to-read footage**: a page in a wide or zoomed-out browser
  window was recorded as a narrow strip of tiny text. Recordings now lay the
  page out at a standard 1440×810 viewport and capture it at 1920×1080,
  whatever the window size or browser zoom; the window's own viewport comes
  back when the recording stops (`viewport: "window"` keeps it as it is).
- **The marker landed in the wrong place**: in stills mode the only still
  was taken after a click, often on the page the click opened, and the
  element had been scrolled since the previous still. Now a still is taken
  just before each click or typing, with the element in view, and the
  highlight, click ripple and zoom show only on that still, letting go when
  the next page comes in. Steps are timed at the click, not after the page
  it opens has loaded.
- **Smeared stills**: no motion blur on stills while the camera moves.
- Elements are scrolled into view instantly, so smooth-scrolling pages no
  longer click at a stale position.
- **Markers end when the page changes**, in live recordings too: a click
  that opens another page no longer leaves its highlight, ripple or zoom on
  the new page (the picture changing by more than a third ends them).
- Rendering an older stills recording says how many clicks have no still
  before them (so aren't marked) and points at `/video redo`.

### New — recording
- **Re-record one step**: `/video steps` numbers a recording's steps;
  `/video redo [id] <step>` has the agent bring the browser to just before
  that step, record only it, and splice the new take in — frames, events,
  private and content boxes, zooms, narration times and cuts after it move
  by the difference in length.
- **Auto-frame**: after each step the recorder measures where the page's
  main content is (text and images, leaving out fixed bars, navigation,
  headers and footers); the camera rests framed on it (up to 1.6×) instead
  of on wide empty margins. `autoframe: false` in edl.json turns it off.
- **Whole-screen recording**: `/record --screen` records the desktop —
  apps, the terminal — with ffmpeg (gdigrab on Windows, avfoundation on
  macOS, x11grab on Linux; on WSL the Windows desktop through PowerShell).
  The agent marks each step with the new `record_note` tool.
- **Webcam picture-in-picture**: `/record --webcam` records your camera
  alongside; the render puts it in a round bubble in a corner that follows
  the edit's cuts and speed. Any clip works via `webcam` in edl.json
  (`file`, `offset`, `corner`, `size`, `shape`).
- **Pictures in the terminal**: `/video show [id] [contact|thumbnail|<frame>]`
  and `/video frames [id]` draw the contact sheet and stills in the
  transcript with half-block characters (any terminal with colour).
- **Render progress**: `/video render`, `preview` and `short` show the
  percent done and the time left on one line that updates in place.

### New — voice
- **Pick a Piper voice**: `/video voices` lists voices (installed, in use,
  more to download); `/video setup voice <name>` downloads one;
  `/video voices try <name> [text]` plays a sample first;
  `/video voices use <name> [id]` makes it the draft voice (or one video's
  `draft_voice`). Changing the voice re-voices the draft lines.

### New — talk
- **Push-to-talk**: `/talk ptt` — pauses don't end it; Enter sends what you
  said, Esc puts it in the prompt instead.

### Fixed — reliability
- **Guests joining a session on macOS** never showed up for the host, and
  their messages were lost (the macOS CI join tests, failing since 1.0.64):
  a one-shot IPC command closes right after writing, and macOS can't look
  up the sender of a closed socket, so it was refused as "another user".
  The socket is private to you already (0600 in a 0700 folder); only a
  known other user is refused now.
- CI runs the live recording and render tests in release mode against a
  headless Chrome.
- A test checks that every option in the `/` menu is one its command's
  handler knows, so the dropdowns can't drift from the commands.

## 1.0.73 — 2026-11-17

### Fixed
- **The input box stopped answering after `/video open`** (and after a
  sign-in opened the browser): the player was started with this terminal's
  input, and on WSL a Windows program took the keyboard. Players and
  browsers now start fully detached.

### New — videos edited like a professional screen recorder
- **On a background**: the recording sits on a soft gradient (or a colour,
  or your image) with padding, rounded corners and a shadow
  (`background`, `padding`).
- **A real camera**: zoom and pan follow a critically damped spring — no
  linear slides — and nearby actions keep the camera in, panning from one
  to the next instead of bouncing out and in. Motion blur while it moves
  (`motion_blur`).
- **A smoothed cursor**, larger, that dips as it clicks; a soft click
  sound on each click (`click_sounds`).
- **Captions** in a rounded pill, the words lighting up as they are said.
- **Crossfades** between the title, cards and the footage instead of
  fading through black.
- **Pacing**: long waits are cut (a moment after the last action, a
  moment before the next) instead of fast-forwarded; idle time before the
  first action and after the last is trimmed.
- **Even narration**: every line levelled to the same loudness.
- A gentler highlight on the element being used.

### New — options in the `/` menu
- Commands with options show them in a dropdown after `/command ` —
  `/video ` lists list, open, preview, render, edit, short, voice, note,
  translate, publish…; likewise every command that takes options
  (`/talk`, `/board`, `/schedule`, `/app`, `/browser`, `/invite`, `/watch`,
  `/slack`, `/teams`, `/goal`, `/cost`, `/effort`, `/transcript`,
  `/permission-bypass`, `/bashes`, `/project`, `/compact`, `/memory`,
  `/permissions` (and its modes), `/hooks`, `/mcp`, `/project-config`,
  `/export`, `/share`, `/side`, `/stop`, `/provider`, `/update` — 37 in
  all). The command on its own is the first row; Tab or Enter picks one;
  one that needs more text (`translate <language>`) waits for it. Words
  that only resemble an option stay your text (`/memory the build…`).

## 1.0.72 — 2026-11-17

### New — better demo videos
- **Stills mode** (`/record --stills`, vidni's way): one sharp, settled
  screenshot per step, with a slow camera push-in over each and a dissolve
  between them. Best for dashboards and reports, and unaffected by a
  covered browser window. The agent picks it for pages where nothing
  animates.
- **The page settles after every step** while recording (loaded, then two
  identical screenshots a quarter second apart) — no spinners or
  half-drawn tables in the video.
- **Highlight**: the element clicked or typed into gets an outline while
  the rest dims a little (`highlight`).
- **Privacy blur**: the recorder finds emails, ticket ids (`ABC-123`),
  API keys and tokens, password and email fields, and the names you give
  (`redact`), and the video pixelates them (`privacy`; more boxes with
  `blur`).
- **`/video setup voice`**: downloads Piper and a natural English voice;
  the draft narration uses it from then on.
- **`respell`**: how the draft voice says words ("UX" → "you ex"); the
  captions keep the written form.
- **Hear your take**: `/video voice` plays each take back; Esc within 3 s
  records it again.
- **`/video translate [id] <language>`**: the agent translates the script
  (same line ids) and renders `video.<lang>.mp4` with captions; a voice per
  language with `voices`.
- **`/video preview`**: a quick low-resolution draft to check timing.
- **Review notes**: `/video note [id] <line> <what to change>`,
  `/video notes`, `/video apply` (the agent applies them).
- **Code and terminal scenes**: `inserts` of kind `code` or `terminal`,
  in a bundled monospace font (Adwaita Mono, OFL).
- **Contact sheet** (`contact.png`, 12 frames) after each render —
  `/video open contact`.

### Faster and cheaper
- Frames are drawn on every core.
- GIFs merge unchanged frames (much smaller for stills and pauses).
- `record_stop` sends the agent a compact event summary and the draft
  script, not the whole edit list; `video_render` merges the fields the
  agent sends onto the saved edit list.

## 1.0.71 — 2026-11-16

### Fixed
- **Screen recordings came out as one still image** (1–3 frames for the
  whole video):
  - Each frame was confirmed to Chrome with a message id too big for it
    (over 32 bits), so Chrome dropped the confirmations and stopped
    sending frames. Confirmations now use ordinary ids.
  - Chrome sends no frames at all for a tab it thinks is hidden — on
    Windows, a window covered by your terminal. When the live frames go
    quiet, the recorder now takes screenshots instead (3–4 a second), so
    the video keeps moving. Recording brings the tab to the front first,
    and tells the agent when the page still reports hidden.
  - Chrome that dcode-ai starts now runs with occlusion throttling off and
    vidni's screenshot surface switch, so a covered window keeps painting.
    Close an already-open dcode-ai Chrome window once to pick these up.
- **Windows CI:** the background-session host is Unix-only; its shared
  pieces no longer fail clippy on Windows.

### Changed
- **`/record` drives the browser through a `browser_task` sub-agent**:
  the page snapshots stay out of the main conversation (a dashboard demo
  used ~780k tokens before), while every click still lands in the
  recording's event track.

## 1.0.70 — 2026-11-16

### Fixed
- **dcode-ai froze while `/talk` listened**: talking ran inside the command
  loop, so nothing else responded until it finished. In the TUI it now runs
  in the background — keep typing, scrolling and working.
- **One key stops talking: Esc.** It ends listening (what you said goes
  into the prompt), cuts off a reply being read aloud, and ends `/talk
  loop`; Esc again cancels a transcription. While the agent works, Esc also
  cancels the turn as usual.

### New
- **`/talk test`**: a microphone check — live level meter, the audio
  backend, background noise and loudest level, whether speech was
  detected, and what Whisper heard, with a hint when something is wrong
  (no sound, muted, noisy room).

## 1.0.69 — 2026-11-16

### New — narrated tutorial videos, the vidni way
Modelled on [vidni](https://github.com/dhilipsiva/vidni) (MIT/Apache): one
script makes every version of a video, a draft voice first, then your own.
- **Narration script** in the edit list: `lines` with permanent ids (your
  takes are filed under them), `at`, `text`, `section` (chapters) and `only`
  (some cuts). `/record` now writes it; `/video script` shows it.
- **Draft voice**, cached per line: Piper when installed, else the system
  voice — Windows speech (also from WSL), macOS `say`, espeak-ng. The video
  holds where a line needs longer than the action; the music ducks under
  the voice; captions follow what is said.
- **Your voice:** `/video voice [id] [line]` prompts line by line, records,
  trims, and checks each take with Whisper; `/video hear` checks them all.
  Takes replace the draft voice line by line.
- **Cuts:** a 9:16 short beside the 16:9 video (`/video short`, or
  `"cuts": ["long", "short"]`): the page full width with the title above
  and captions below, clear of what the apps cover; `short-review.png`
  shades those edges.
- **Cards** placed into the video (`inserts`): section, bullets, quote, or a
  hold on the frame.
- **Outputs:** captioned and clean (`video-clean.mp4`) masters,
  `captions.srt/.vtt`, `chapters.txt`, `thumbnail.png`,
  `short-thumbnail.png`.
- **`/video publish`**: `out/<platform>/<cut>/` for YouTube, YouTube Shorts,
  Instagram Reels and WhatsApp Status (TikTok, LinkedIn, X on request) with
  video, captions, title, description with chapters, thumbnail, and length
  checks. Nothing is uploaded.
- **Sign-off:** `/video approve` records the files' sha256; `/video status`
  shows takes, renders, and anything changed since approval. Recording
  takes and approving are yours — the agent has no tool for them.

## 1.0.68 — 2026-11-16

### Fixed
- **`/talk` kept listening and never produced text**: the voice detector
  only learned the background noise level during silence, so a steady sound
  (a fan, microphone hiss, a gain change) counted as speech forever —
  listening ran the full 90 seconds and dcode-ai looked frozen. It now adapts
  to steady noise too, so a pause is noticed.
- **Esc while talking threw the recording away**: Esc while listening now
  means "done talking" — what you said is transcribed. Esc while
  transcribing still cancels.
- **Esc during the agent's reply was swallowed** after `/talk send` and in
  `/talk loop`: Esc belongs to `/talk` only while it listens or transcribes.
- Whisper stuck repeating itself on noisy audio stops early instead of
  decoding to the limit.
- The "listening… / transcribing…" status updates one line in place, with a
  seconds counter, instead of adding a line every second.

## 1.0.67 — 2026-11-16

### New
- **AI screen recordings (`/record <what to show>`)**: the agent does the
  task in the browser (or a connected desktop app) while recording, then
  edits the video itself: waiting sped up, a smooth zoom toward what it
  clicks, a cursor with click ripples, one caption per step, title and end
  cards, and generated background music (royalty-free, made on your
  machine). Out comes an MP4 with music (when `ffmpeg` is installed — `/video
  setup` downloads it), a GIF and a captions file, in `.dcode-ai/videos/`.
  The recorder logs every action the agent takes (what, where, when), so the
  edit is planned from that log instead of guessed from the picture; no
  frames are sent to the model.
- **`/video`**: `edit [id] <what to change>` re-edits in plain words
  ("under 30 seconds, bigger captions, no music") without recording again;
  `list`, `open [id]`, `render [id]`, `setup`. The agent can also use
  `record_start`, `record_stop` and `video_render` on its own ("make a demo
  video of the new settings page").

## 1.0.66 — 2026-11-16

### Fixed
- **`/talk` said "stopped" after every recording**: finishing listening set
  the same flag Esc uses, and since 1.0.65 transcription stops on that flag
  — so every transcription ended at once. Only Esc counts as stopping now.

## 1.0.65 — 2026-11-13

### Fixed
- **`/talk` / voice stand-up no longer leave the TUI stuck**: the talk-stop
  flag is now always cleared after voice capture/transcription paths,
  including error/early-return branches, so keyboard input and normal Esc
  behavior reliably recover after transcribing.

### Improved
- **`/talk` stop handling is RAII-safe**: talk mode now uses a drop guard so
  stale stop state cannot leak across command exits.
- **Transcription now reports heartbeat progress** (`✎ transcribing… Ns`) so
  long model load/transcribe stages are visible instead of appearing frozen.
- **Esc cancellation now reaches transcribe work too**: stop tokens are checked
  during decode loops, not only during microphone capture.
- **Optional STT warm-up at TUI startup** (`[ui] warm_stt_model = true` by
  default) reduces first `/talk` latency when the model is already downloaded.
- **Regression tests added** for talk-stop state cleanup and stale-state
  replacement (`talk_stop_guard_*`).

## 1.0.64 — 2026-11-13

### New
- **Sessions that outlive the terminal** (Linux, macOS, WSL): an
  interactive session now runs in a small background host; your terminal
  only shows it. Close the terminal and the session — a turn in progress,
  background agents, a pending approval — keeps going. Run `dcode-ai` in the
  folder again and it offers to attach ("A session is running here in the
  background — attach? [Y/n]"), with the screen as you left it. `/detach`
  leaves on purpose; `dcode-ai bg` lists the background sessions, `dcode-ai
  bg attach [id]` shows one, `dcode-ai bg kill <id>` stops one. While no
  terminal is attached the session counts as unfocused, so approvals notify
  you (desktop, `[ui] push_url`). `[session] keep_running = false` turns it
  off; Windows keeps the old behaviour for now.
- **Code Mode is measured**: `/cost` shows how many scripts ran, the tool
  calls inside them and the tokens their intermediate results kept out of
  the conversation. After 20 scripts that kept under ~300 tokens each out,
  Code Mode turns itself off (and `/cost` says so);
  `[harness] code_mode_auto = false` keeps it on regardless.
- **Warm start on resume**: on the Anthropic API backend, a resumed
  conversation's prompt cache is warmed right away, so the first turn
  doesn't wait on (or pay full price for) the whole history.
- **Scheduled runs that change files work in a worktree**: `/schedule add
  … --auto` runs in its own branch, so your checkout is never touched; the
  finish note names the branch to merge.
- **Teams answers in the thread**: the answer payload now carries the
  thread (`replyToId`, `channelId`, `teamId`, `card`), so a Workflows flow
  with "Reply with an adaptive card in a channel" posts it as a reply —
  `dcode-ai teams setup` shows both flows.
- **Esc stops `/talk`** while it listens (and ends a hands-free loop).

### Security
- **The session socket is private**: on Unix its folder is only yours
  (0700; never a shared `/tmp/dcode-ai` another user could create first),
  the socket is 0600, and the session refuses connections from other users.
  On Windows, where the socket is local TCP, a client must first send the
  secret kept in the session's marker file — before, any program on the
  machine could connect and send messages or approve tool calls.

## 1.0.63 — 2026-11-12

### New
- **Talk to the agent (`/talk`)**: speak instead of typing. Speech is
  turned into text on your machine by Whisper (run in Rust; the ~40 MB
  model downloads once to `~/.dcode-ai/models/`) — audio never leaves the
  computer. `/talk` puts what you said in the prompt to check, `/talk send`
  sends it, `/talk loop` is hands-free: it answers aloud and listens again
  until you say "stop". `[ui] stt_model = "base.en"` for a bigger, more
  accurate model.
- **Voice stand-up (`/standup voice`)**: talk through your day; the agent
  writes the Yesterday / Today / Blockers note, updates and adds board
  cards, and drafts Jira comments — asking before it posts any.
  `/standup <notes>` does the same from typed notes.
- **Diagrams in the terminal (`/diagram`, Ctrl+])**: Mermaid flowcharts
  and sequence diagrams from replies drawn full screen with boxes and
  arrows; Tab between diagrams, `c` copies the source. Replies with a
  diagram show a hint under it. Other diagram kinds show their source.
- **Approvals on your phone (`/invite phone`)**: scan the code, let yourself
  in, and approvals and questions show on the page with Allow / Deny — it
  buzzes and blinks when one waits. `[ui] push_url` (an ntfy-style URL)
  also gets "dcode-ai needs you in <folder>" when something has waited 30 s
  while you're away from the terminal — no code or commands are sent.
- **Codebase tour (`/tour [area]`)**: a guided, read-only walk through the
  project for a newcomer — what it is, the map, what to read first, one
  request end to end, where tests and config live.
- **Slack (`/slack on`)**: `@dcode-ai <question>` in a channel gets an
  answer about this project in the thread, read from the code on your
  machine (read-only). Socket Mode: no public URL or open port. Only the
  Slack members you allow can ask. Set up once with `dcode-ai slack setup`
  (it prints the app manifest to paste); `dcode-ai slack serve` runs it
  without a session.
- **Microsoft Teams (`/teams on`)**: the same for Teams — `@dcode-ai
  <question>` in a channel, answered read-only from your machine. Teams can
  only reach a bot over public HTTPS, so it uses an *outgoing webhook* (a
  team owner adds it; no admin or Azure) through a tunnel you run
  (Tailscale Funnel, a dev tunnel or a Cloudflare tunnel); every request
  must carry the webhook's signature. Teams waits only 5 s, so it replies
  "looking into it" at once and posts the answer to the channel through a
  Workflows webhook. Set up with `dcode-ai teams setup`; `dcode-ai teams
  serve` runs it without a session.
- **Replays (`/replay`)**: a session as a terminal recording (asciinema
  `.cast`) with the long pauses shortened — `dcode-ai replay <id> --play`
  plays it, `--gif` makes a GIF when `agg` is installed.
- **Sign-in expiry warning**: when your Claude sign-in (through `claude`)
  expires within 10 days — or the Copilot sign-in was revoked — dcode-ai
  says so at start with the command to renew; `dcode-ai doctor` lists each
  sign-in and when it expires; a scheduled run is skipped (and you're told)
  instead of failing on a lapsed sign-in.

## 1.0.62 — 2026-11-12

### New
- **Continue a sub-agent (`send_message`)**: the agent can message a
  sub-agent it started — a follow-up, a fix to its work, the next step —
  instead of starting a new one and re-explaining. A running agent reads it
  at its next step; a finished one is resumed with its whole history, in
  the same worktree with the same tools, and replies (in the background or
  not, like `spawn_subagent`). Only this session's own agents; one you
  stopped stays stopped.
- **Fork**: `spawn_subagent` with `fork: true` starts the helper with a copy
  of the whole conversation instead of a summary — for side work that needs
  everything discussed so far.
- **`/fleet [n] <task>`**: a head agent splits the task into work items with
  dependencies, runs the ready ones as background sub-agents in their own
  worktrees (n at a time, default 3), continues one with `send_message` when
  it needs a fix, merges each finished branch before starting what waited
  on it, and reports what was merged and what's left. Like `/board run`,
  without making cards.
- **More agent-file settings** (Claude Code's names, so `.claude/agents`
  files work unchanged): `disallowedTools`, `permissionMode` (never more
  than the parent's mode allows), `maxTurns`, `effort`, `skills` (their
  instructions go in the agent's prompt), `isolation: worktree|none`,
  `background: true`.

### Fixed
- **Sub-agents see the conversation as it is now**: the parent context a
  sub-agent got was a summary of the conversation from when the session
  started; it's now the conversation at the moment it's spawned.

## 1.0.61 — 2026-11-12

### New
- **Status in herdr and terminal tabs**: inside a [herdr](https://herdr.dev)
  pane dcode-ai now reports itself — working, idle, or blocked with what it
  waits on ("needs approval: edit_file") — plus what it's working on and its
  session, so herdr's session restore reopens the same conversation. Before,
  herdr showed dcode-ai as an unknown idle agent. In every terminal the tab
  title follows the state: `✳ dcode-ai · <task>` while working,
  `● dcode-ai needs you` when blocked.
- **`browser_task`**: multi-step browser and desktop-app work (logins, forms,
  collecting data across pages, testing a flow) runs in a helper sub-agent
  with only the browser and read-only file tools. Only its short report
  enters the conversation — page text and screenshots stay out of your
  context. Same budget, approvals and `x` to stop as other sub-agents; the
  page stays open afterwards. `[harness] browser_task_model` sets a cheaper
  model for it.
- **Prompt-cache keep-warm**: on the Anthropic API backend, after 4½ minutes
  idle (while you're at the terminal) dcode-ai re-reads the conversation at
  cache price so the next turn stays cached instead of paying full price
  again — up to 3 times per pause, then idle compaction as before. Shown in
  `/cost` as `(keep-warm)`. `[memory.context] keep_warm = false` turns it
  off, `keep_warm_max` sets the count.
- **Code Mode (`run_script`)**: the agent can chain several tool calls in one
  short JavaScript script — run by Boa, a JavaScript engine written in Rust
  (no Node). Only what the script prints or returns comes back, so
  intermediate results don't fill the conversation. A script can call only
  tools your mode allows without asking; anything that would need approval
  fails inside the script and the agent calls it directly instead. Hooks,
  undo checkpoints and secret masking apply to every call. Limits: 50 calls,
  60 s, 20k characters. `[harness] code_mode = false` turns it off.
- **Scheduled runs (`/schedule`)**: `/schedule add "weekdays 09:00" <prompt>`
  — also `daily 09:00`, `mon 18:30`, `every 2h` or a cron expression. Runs go
  in the background (read-only by default, `--auto` for auto mode) while
  dcode-ai is open in the project; one missed while it was closed runs once
  on the next start; a run never overlaps itself. `list`, `run`, `pause`,
  `resume`, `rm`. You get a note and a desktop notification when one
  finishes; the run is in `/resume`.
- **The agent opens apps itself**: browser actions `open_app {app, new?}`
  and `apps`, so "open Postman and …" works without `/app` first.
- **`/app open <name> --new`**: a separate copy with its own profile beside
  the one you have open (Electron apps; VS Code keeps your extensions) —
  no need to close your work.
- **`/app connect <name> <port>`**: attach to an app you started with
  `--remote-debugging-port=<port>`.

### Fixed
- **The agent knows it can drive apps**: the browser tool is loaded on
  demand, and its entry in `tool_search` now says it drives web pages *and
  desktop apps* — before, the agent answered "I can't control VS Code".
  Connecting an app (`/app open` / `/app connect`) loads the browser tool
  and tells the agent the app's name to use as `target`.

## 1.0.60 — 2026-11-12

### Fixed
- **Mouse wheel and text selection in the normal view**: configs written by
  older versions carry `[ui] mouse_capture = true`, which kept the wheel
  captured in the normal view — where the conversation lives in the
  terminal's scrollback, so nothing scrolled. The normal view now always
  leaves the mouse to the terminal; the dashboard and overlays still use it.

### New
- **Smaller images, fewer tokens**: pasted screenshots, attached images and
  browser screenshots are scaled to what the model actually uses (1568px on
  the long edge, ~1.15 megapixels) before they're sent — once per image,
  cached — instead of at full size.
- **A findable `/` menu**: recently used commands first, then grouped
  (Session, Context & cost, Board & Jira, Team, Agents & tools, Settings,
  Help — shown dim on the right), each with its description; typing three
  letters also finds commands by a word in their description (`/jira` →
  `/board`).
- **Board power features**: `/` searches cards (key, title, description,
  assignee, labels, parent); `f` cycles filters — unassigned, each
  assignee, each label; `w` shows swimlanes by parent/epic (or milestone);
  `/board wip <column> <n>` sets a work-in-progress limit (the column's
  count turns red past it). The header shows what's narrowing the board.
- **Long replies**: while a reply is taller than the normal view's pane, a
  dim line says how much is above and that `Ctrl+O` shows it all.
- **Desktop apps (Electron / WebView2)**: `/app open vscode|slack|discord|
  postman|notion|teams|outlook` (or a path to the app) starts it with a
  debug port and connects; the agent then drives it like the browser, with
  the browser tool's `target`. `/app list`, `/app close <name>`. An app
  that's already running is reported first (it would ignore the debug
  flag). Native apps without a web view come next.

## 1.0.59 — 2026-11-11

### Fewer credits
- **The prompt cache stays intact**: the tool list (which the provider
  caches first) now only grows at its end — tools `tool_search` loads are
  appended in the order loaded, `tool_search` keeps its definition and
  place once sent, and MCP servers that connect late go behind
  `tool_search` (announced once) instead of changing the list. Each of
  these used to make the next request a full-price cache miss.
- **Cache-miss notice**: when a turn reads little from the cache after
  turns that read a lot, a note says so and why (tools changed, compacted,
  expired while idle, prompt changed).
- **`/cost today|week|month`**: tokens, cache-hit rate and cost by day and
  model, sub-agents counted separately. Each turn's split (fresh, cache
  reads/writes, output, cost, session, parent) is now kept in
  `usage.jsonl`.
- **Sub-agent budgets**: `[harness] subagent_max_tokens = 2000000` and
  `subagent_max_minutes = 20` (0 = no limit); past either a sub-agent is
  stopped and returns what it had. `x` in the sub-agents list stops a
  background agent.

### Jira
- **`/board jira doctor`**: a live, read-only check of the link — the
  server and its tools, who you are, the site, the project, what the pull
  finds, and a ticket's workflow — each problem with how to fix it.
- **`/board jira today`**: your Jira day from the board, no model call —
  new activity, overdue and due today, waiting on you, in progress,
  blocked, new. Shown once a day when a session starts
  (`/board jira today off` stops that).

### Changed
- **The whole context window, at today's cost**: dcode-ai no longer caps
  every model at 200k. The window is the model's own (1M for Claude 5.x on
  the Anthropic API), while compaction still happens early —
  `[memory.context] compact_at_tokens = 160000` — so each turn re-sends
  about as much as before. Inside a tool loop the context may grow to
  `turn_headroom_tokens` (400k) instead of compacting mid-work; it's
  compacted at the next turn or while idle. `max_window = "200k"` (or a
  number, or per model under `[memory.context.model_windows]`) caps it;
  `/context window full|200k|<n>|default` changes it for the session.
  `/context` shows the window, the compaction points and the model's full
  window; the footer gauge shows `% of 1.0M`.

### Fixed
- **Copilot limits come from Copilot**: the window for a Copilot model is
  what this account's Copilot catalog accepts (e.g. 200k for
  `claude-sonnet-5`, 272k for `gpt-5.3-codex`), not the model maker's
  figure — requests could exceed it before.
- Switching models mid-session no longer drops the context budget to a
  fixed 128k window.
- `model[1m]` works: the marker is stripped before the request (the
  `claude` binary still gets it), and the session uses the whole window.
- Summaries use the cheap model only when what it must read fits its own
  window.

## 1.0.58 — 2026-11-11

### Changed
- **A card, beautifully**: Enter on a board card opens a redesigned view —
  key and type with status and priority as chips, the title in bold, a
  two-column grid of who and when (assignee, reporter, created, updated,
  due, parent, branch), then sections: activity, Details (the ticket's
  fields, aligned), Description (headings, `•` bullets, quotes), Linked,
  Attachments, Comments (author and time), Move (the workflow's moves as
  numbered chips), Waiting to sync, and History. Bigger panel; the key
  hints stay pinned at the bottom with a `↓ more` cue while you scroll.
  Jira's `[CHART] Time in Status` plumbing is no longer shown or stored.
- **Team chat only once people can join**: the dashboard's team tab (and
  Alt+6, and tab cycling) stays hidden until `/invite` opens a session,
  you join someone, or you open `/chat`; after `/invite stop` it goes
  again unless there's chat to read.

## 1.0.57 — 2026-11-11

### Fixed
- **Scrolling and copying in the normal (inline) view**: after opening the
  board, a diff or the transcript — or leaving the dashboard — dcode-ai kept
  the mouse, so the wheel didn't scroll and text couldn't be selected. The
  inline view now leaves the mouse to the terminal (native scrollback and
  selection); the dashboard and overlays still take it. `[ui] mouse_capture
  = true` opts back into in-app wheel scroll and drag-to-copy.

### New
- **Idle compaction**: a long conversation left idle is compacted once,
  just before the provider's prompt cache expires (after 4 minutes), so the
  compaction reads the context at cache price and your next turn starts
  small. Only above 40k tokens, never while you're typing or something
  runs. `[memory.context] idle_compaction`, `idle_compaction_min_tokens`,
  `idle_compaction_after_secs`.
- **Checkpoints that last**: `/undo`, `/redo` and `/rewind` (Esc Esc) keep
  their turn snapshots on disk (`<sessions>/<id>.checkpoints/`, file
  contents stored once each; newest 100 turns, 256 MB), so they work after
  a restart or `/resume`. A compaction no longer cuts rewind off: the
  history it replaces is archived, and rewinding to a message from before
  it restores that conversation and the files.
- **`/board work <KEY> [worktree]`**: makes the card's branch
  (`bsi-513-<title>`; refuses with a hint on uncommitted changes), moves it
  to In progress (its ticket follows) and has the agent work it — the card
  in full, tests, a commit, a PR titled `BSI-513: …` — then posts the PR's
  link on the ticket. `worktree` hands it to a sub-agent in its own
  worktree. The agent's `board_update` gets a `comment` field for that.
- **Ticket activity**: when someone else comments on or moves one of your
  tickets, the card shows `● Supriya commented` / `● moved to Resolved`,
  a toast says so, and a desktop notification when the terminal isn't
  focused. Opening the card clears it.
- **Log time and get attachments**: in a card's view `w` logs time
  (`2h 30m reviewed the PR`) and `a` downloads its attachments to
  `.dcode-ai/attachments/<KEY>/` (git-ignored) and opens them. Or
  `/board jira log <KEY> <time> [note]`, `/board jira get <KEY> [n|all]`.
  The card lists attachments and time spent.
- **Saved views**: `/board jira view add <name> <JQL>` (e.g. several
  projects: `project in (BSI, OPS) AND assignee = currentUser()`),
  `/board jira view <name>|default`, `view rm <name>`; `v` on the board
  cycles them, and the Jira tab shows which.
- **Resume picker**: search finds sessions by the files they changed.

## 1.0.56 — 2026-11-11

### Fixed
- **`/board jira <PROJECT> me` shows only your tickets — for good**: a
  background sync that set out before the filter changed came back ~10s
  later and filled the board with the whole project's tickets. A round
  whose link changed while it was out now drops what it read. `me` is kept
  as `me` and asked of Jira as `assignee = currentUser()` — no lookup of
  who you are that can fail and leave the board unfiltered. Relinking keeps
  your `/board jira field` values and clears tickets from the old filter.
- **Moving a ticket to Done**: workflows whose done transitions have a
  screen (BSI: "Resolve Issue", "Close Issue") refused the move without a
  resolution. The transition's required resolution is now filled ("Done",
  else "Fixed", …). A move Jira's workflow can't make says where the ticket
  *can* go.
- **Review / Backlog on a workflow without them**: the card stays in
  Review (Backlog) with a note instead of failing, and the next pull no
  longer throws it back while Jira hasn't moved the ticket.
- A board file that doesn't read is never overwritten with an empty board.

### New
- **Pick the transition yourself**: in a Jira card's full view, `t` lists
  the moves its workflow allows from where it is (`1 Resolve Issue →
  Resolved · 2 Close Issue → Closed · …`) — type the number or a name. Or
  `/board jira move <KEY> [number|transition|status]` (no name lists them).
  A required resolution is filled as for column moves.
- **Comments from the board**: `c` comments, `C` adds a service-desk
  internal note, `R` replies to the newest comment (quoting it — Jira has
  no threaded replies). Or `/board jira comment <KEY> [internal] <text>`.
  Comments wait on the card until sent; a refused one is kept in the card's
  notes.
- **Sprint filter**: `/board jira BSI me sprint` (or `/board jira sprint
  on|off`) shows only tickets in the open sprints, any status.
- **Every page of a big filter**: a sync follows `nextPageToken` (up to
  1000 tickets) instead of stopping at 100; when even that's cut off it
  says `1000+ tickets` and forgets nothing it didn't get to.
- **More of each ticket on the board**: the search uses the v2 server's
  evidence view (reporter, description, account ids), and each ticket that
  changed since the last look gets its details read once — parent/epic,
  custom fields (Task Type, planned dates, …), sub-tasks and linked
  tickets, and the newest five comments. Shown in the card's full view
  (Enter; ↑↓ or the wheel scroll it) and to the agent's `board_view`.

## 1.0.55 — 2026-11-05

### Fixed
- **"Only my tickets" stays on**: a dcode-ai session from an older version
  still open in the same folder could rewrite the board without the
  assignee filter, and every ticket in the project came back. The board now
  keeps fields it doesn't know when it saves, a ticket that isn't yours is
  dropped even if the server's search lets it through, and narrowing the
  filter clears the tickets pulled before. Close older sessions, then
  `/board jira <PROJECT> me` once.
- **Making tickets on Atlassian's v2 server**: the issue type goes as
  `issueType`; fields the project requires (a "Task Type" choice, planned
  start and end dates, an estimate) are filled from `/board jira field`,
  your latest ticket of that type, or today's date — the card's notes say
  which. With a filter on your account the new ticket is assigned to you
  (so it doesn't vanish at the next sync). A refusal the server doesn't
  flag as an error is shown as one, and a create whose answer names no
  ticket is never sent again (no duplicates).
- **Moving tickets on the v2 server**: transitions and issue types are read
  through `executeRead` when the server has no tool of its own for them;
  the compact view's named status category picks the right column.
- A create Jira keeps refusing is retried once a minute, not every few
  seconds.

### New
- Renaming a Jira card or changing its description updates the ticket.
- `/board jira <PROJECT> me` (or `assignee <name>`) links and filters at
  once; `/board jira field <name> = <value>` sets a value new tickets get.

## 1.0.54 — 2026-11-04

### New
- **Only your Jira tickets**: `/board jira assignee <name or email>` (or
  `me`) keeps only one person's tickets on the board; `/board jira assignee
  all` brings back the whole project. The header shows whose tickets these
  are. Cards you haven't sent yet stay when the filter changes.
- **The board with the mouse**: click Personal / Jira to switch, click a card
  to select it (again to see it in full), drag a card to another column to
  move it (and its Jira ticket), scroll the column under the pointer, click
  outside the details to close them.

### Fixed
- Linking Jira through Atlassian's remote MCP server: the site's id is read
  from `cloudId` (the server's name for it). A site that doesn't match now
  lists the sites your account can see.

## 1.0.53 — 2026-11-04

### New
- **Jira on the board, kept apart from your own tasks**: the board has two
  spaces, **Personal** (this computer only) and **Jira**. `/board jira
  <PROJECT>` links the Jira space to a project through Atlassian's MCP
  server: the project's open and recent tickets come in, with their status,
  priority and assignee; a card you (or the agent) add to the Jira space
  becomes a ticket; moving a card moves its ticket. It syncs every minute and
  right away after a change (`s` in the board, `/board sync`). Personal cards
  never go to Jira. `t` switches spaces, `o` opens a ticket in the browser.
  Setup: `dcode-ai mcp add atlassian --transport http
  https://mcp.atlassian.com/v1/mcp`, then `dcode-ai mcp login atlassian`.
- **A task board with a head agent (`/board`)**: a Jira-style kanban for the
  project (Backlog · To do · In progress · Review · Done) with keys like
  `DCO-12`, priorities, blockers, milestones and review gates.
  `/board plan <goal>` has the agent lay out the cards; `/board run [n]`
  makes it the head agent: it starts up to `n` sub-agents in their own
  worktrees on the ready cards, in parallel, moves cards along as they
  finish and picks up what became unblocked. Gated cards wait in Review for
  you. Move cards yourself with `Shift+←/→`, add with `n`, and more.
- **Scratch tab** (`Alt+7` in the dashboard): what the agent made along the
  way — test logs, screenshots, API responses — live, with a preview
  (pictures as colour thumbnails, JSON pretty-printed, logs from the end).
- **Pictures in team chat**: `Ctrl+V` in the chat box sends the screenshot
  on your clipboard; guests too. Shown as a thumbnail in the team tab and
  as a picture on the browser page; `/chat open` views it full size,
  `/chat image <file>` sends one from disk. Pictures are for people only:
  the agent never sees them.

### Changed
- On a narrow dashboard the tab names are short (`ctx · diff · agt …`) so
  all seven fit.

## 1.0.52 — 2026-11-04

(1.0.51 was tagged but not released: its Windows build failed.)

### New
- **Join from any network, nothing to set up**: `/invite` now adds a direct
  peer-to-peer link to the line (via iroh: hole-punched QUIC, dialed by the
  host's key). People on another Wi-Fi, at home or abroad, join with the
  same `dcode-ai join …` line: no Tailscale, no relay of your own, no open
  ports. When two networks can't be punched through, the encrypted packets
  go through iroh's public relays. The usual invite handshake runs inside
  it, so nobody on the way can read anything or learn the key.
  `/invite lan` (or `DCODE_AI_P2P=0`) keeps an invite to your network.
- **"Updated to vX" with what's new**: the first start after an update says
  which version you came from and lists what's new since then (once).

### Changed
- Long turns are no longer paused after 5M tokens
  (`[session] turn_token_alarm` is gone; old config files still load).
  The loop guard stays: the same tool call 4 times in a row still pauses.

## 1.0.50 — 2026-11-03

### New
- **Guest roles on `/invite`**: when someone knocks you pick **Let them in
  to watch and chat** (they see everything, chat with people and join
  calls; nothing they send reaches the agent), **Let them in to drive**
  (they can ask the agent to do things; approvals stay with you), or
  **No**. Browser guests get the same choice.
- **Auto mode pauses for drivers**: letting someone drive while you're in
  auto mode switches you to default mode, so the agent asks you before
  acting on their requests (Shift+Tab turns it back on).
- **Alt+F shows what it sends**: `dcode-ai fix` sends only the command, its
  exit code and the folder (no output, no environment). Secrets in the
  command (bearer tokens, passwords, `API_KEY=…`, `user:pass@` URLs, …) are
  masked, and it shows the exact text and asks `Send it? [Y/n]` first
  (`--yes` skips the question).
- **Automatic updates**, like Claude Code: a new release is installed in the
  background and used the next time you start dcode-ai. Turn it off with
  `[ui] auto_update = false` or `DCODE_AI_AUTO_UPDATE=0`. Homebrew installs
  and system folders that need sudo get a note instead.

### Fixed
- `Ctrl+D` in the dashboard focuses the tab you're on instead of jumping to
  the changes tab.
- In the files tab, `←`/`→` move between tabs again (`Enter`/`Space` open
  and close folders).
- The welcome box shows the `Ctrl+\` dashboard shortcut.

## 1.0.49 — 2026-11-03

### Security
- `~/.dcode-ai/auth.json` (your GitHub/Copilot sign-in tokens) is now
  written readable only by you (0600) from the moment it exists, and an
  existing file with wider permissions is tightened the next time dcode-ai
  reads it. Before, it used the default file mode, which on many systems
  let other users on the same machine read it. Found in a security review.

## 1.0.48 — 2026-11-02

### New
- **Project explorer in the dashboard**: the files tab shows your whole
  project (respecting `.gitignore`), with what the agent touched marked on
  it (`✎ 4✎`, `· 2r`, `◉` now, `●` on folders with touched files inside).
  `↑/↓` move, `→`/`←` open and close folders, `Enter` on a file adds
  `@file` to your message, `t` switches to "touched only". Click rows and
  scroll with the wheel too.
- **"Alt+F to fix" from any terminal**: `eval "$(dcode-ai hook zsh)"` (also
  `bash`, `fish`, `powershell`) in your shell's rc file. When a command
  fails it says `dcode-ai: Alt+F to fix`; Alt+F opens dcode-ai on that
  command to find out why and fix it. It only re-runs the command if that's
  safe, otherwise it asks. `DCODE_FIX_KEY=g` picks another key. Also
  `dcode-ai --ask "…"` to start a session with a first message.
- **Relay mode**: join and call from any network, no VPN.
  `dcode-ai relay serve` on a machine both sides can reach (a small VPS),
  then `/invite relay <host:port>`. The relay only pairs connections and
  passes encrypted bytes — it never sees the invite key or anything
  readable.

### Improved
- **Much smaller session logs**: streamed text pieces and heartbeats aren't
  saved any more (resume never used them), and opening a session with a big
  old log tidies it — dropping those and capping huge old tool results the
  way new logs store them. `dcode-ai sessions --tidy` does every session at
  once: real logs went from 31.3 MB to 4.9 MB.

## 1.0.47 — 2026-11-02

### Improved
- **Files tab is easier to read**: a legend (`· read (2r = twice) · ✎
  edited · ◉ now · time = last touched`); folders the agent only listed are
  marked on the folder's own line (`webparts/ · listed`) instead of
  appearing twice; and after a resume the times are the real ones from the
  log (`2h`, `3d`), not "55s" for everything. `/timeline` keeps real times
  on resume too.
- **Team tab says who's here**: `here: Priya · Sam (watching)` above the
  chat, or — when you're alone — "Nobody else is here yet — /invite to
  bring someone in".

## 1.0.46 — 2026-11-02

### Fixed
- **Resuming showed the history out of order, and only part of it.** A
  session resumed by an older version (before 1.0.32) has its history in two
  logs; they were read one after the other, so an earlier stretch came
  *after* the latest one and today's messages ended up hidden in the middle.
  They're now merged by time. And `/resume` printed only the last 200 blocks
  ("earlier messages not shown"); it now prints the whole conversation (up
  to 3,000 blocks), rendered on all cores — a real 1,500-block session
  resumes in about a second.
- **The mouse stopped working** after opening a full-screen view
  (`/office`, `/timeline`, `/diff`, the transcript) or after leaving the
  dashboard: they turned mouse capture off on the way out. It stays on now.

## 1.0.45 — 2026-11-02

### Fixed
- **Long replies were cut off outside the dashboard.** Finished messages are
  moved into the terminal's scrollback with partial-screen scrolling, and
  terminals drop lines scrolled out of a partial region instead of keeping
  them — so a reply taller than the screen lost its beginning or end. They
  now scroll the whole screen (as Windows already did), which every
  terminal keeps.
- Lines with an emoji or other wide character were pushed one column right
  when moved into scrollback.
- Outside the dashboard, scrolling up with the mouse wheel left a long reply
  streaming on below the screen; the view now follows again when you're
  back at the bottom, and always when a new message starts.
- **The dashboard lagged in long sessions**: every streamed word (and the
  blinking dot of a running tool) re-rendered the whole conversation —
  markdown and syntax colours for every message. Finished messages are now
  rendered once and reused.

## 1.0.44 — 2026-11-02

### New
- **Menus instead of typing**: `/call` (in a call) opens a menu — mute,
  push-to-talk, echo reduction, volume for someone (pick the person, then
  25–200%), hang up. `/kick` alone lists the guests to remove; `/todo done`
  lists the open to-dos to tick off. Menus show even while the agent works.
- **A chat window**: `/chat` (or `Alt+6` in the dashboard) opens the team
  tab like a chat app — messages as bubbles (yours on the right) with a box
  at the bottom to type in; it sends at once, even mid-turn. The shared
  to-dos sit on top.
- **A compact office for teams**: with more than two in the office, the
  dashboard draws everyone small (headsets and speaking waves included), so
  five or more fit in the side panel. `/office` stays full size.
- **Tailscale**: `/invite` puts this machine's Tailscale address in the line
  next to the LAN one, and `join` tries each. `dcode-ai setup tailscale`
  checks for Tailscale and, after asking, runs Tailscale's own installer
  (winget on Windows and WSL, Homebrew on macOS, the official script on
  Linux); you sign in through Tailscale.
- **`join` explains a failed connection**: "you're on 192.168.1.x and the
  host is on 192.168.0.x — different networks…", or that the firewall or the
  Wi-Fi blocks it.

### Fixed
- A guest's office showed everyone who joined (themselves included) leaving
  after 25 s: the host didn't pass "still here" heartbeats on to guests.

## 1.0.43 — 2026-11-02

### Calls, phase 2
- **Less echo without headphones**: your microphone doesn't send what your
  speakers just played; speaking up over someone still gets through.
  `/call echo off` with headphones.
- **Push-to-talk**: `/call ptt`, then hold **Ctrl+Space** to talk (the
  footer shows `hold ctrl+space` / `● talking`).
- **Volume per person**: `/call volume Priya 50` (only for you). `/call`
  alone lists who's in the call and your settings.
- **Weak Wi-Fi**: each speaker's buffer adapts (grows after a stutter,
  shrinks when steady), gaps are filled with faded audio instead of
  clicks, and audio that falls behind is dropped rather than played late
  (also right after a reconnect).
- **Local `dcode-ai join` gets everything invited guests get**: the full
  interface, the call, chat and to-dos, with no knock. The host's TUI opens
  a private invite on 127.0.0.1 whose key only your user can read. All
  calls are one call: the host, local joins and LAN guests hear each other.
  `/invite stop` no longer ends the call for people on this machine.

## 1.0.42 — 2026-11-02

The 1.0.40 release build stopped on a new lint in Rust 1.99 (and the 1.0.41
tag went out on that same commit); 1.0.42 is 1.0.40 with it fixed.

## 1.0.40 — 2026-11-02 (not published)

### New
- **Voice calls** (`/call`, `/mute`, `/hangup`): talk with the people on
  the session, like a Teams call, while the agent works. The host starts a
  call after `/invite`; guests type `/call` to join. The footer shows
  `🎙 call · 3 · 2:14`; in the office everyone in the call wears a headset
  and whoever is speaking gets sound waves. Audio goes host ↔ guests over
  the invite's encrypted connection — never recorded, never logged, never
  sent to the agent. Linux and WSLg use the PulseAudio protocol in pure
  Rust (works with PipeWire; nothing extra linked, so dcode-ai still starts
  without sound); macOS and Windows use the system audio. Headphones
  recommended (no echo cancellation yet).
- **Find in the conversation** (`Ctrl+F`): a find box with the number of
  matches and the matching lines, the match highlighted; Enter/↓ next,
  ↑ previous.
- **Live command progress**: a running shell command shows a spinner, how
  long it has run, and its latest output. **Esc stops just that command**
  (the agent is told and carries on); Esc again stops the whole turn.
- **Toasts** for comings and goings (joined, left, joined the call,
  reconnecting) instead of transcript lines.
- **Light themes**: the office gets a bright room and QR codes are drawn
  the right way round.

### Fixed
- Ctrl+F opened a search nobody could see, and the next key closed it.
- After copying a link (e.g. `/invite`, `/watch`), a clipboard library
  warning was printed over the TUI on Linux/WSL.

## 1.0.39 — 2026-11-01

### New
- **Team chat**: `/chat <text>` talks to the people on the session — not
  the agent. In the transcript (`💬 Priya: …`), in their office bubble, and
  in the dashboard's new **team** tab (`Alt+6`). Guests and the browser page
  can chat too.
- **Shared to-do list**: `/todo <text>` adds, `/todo done <n>` ticks off,
  `/todo` lists. Everyone sees it (team tab, browser page), and the agent
  gets the open items with every prompt (hidden in the transcript) so it
  works on them and says when one is done. Kept in the session, so
  `/resume` brings it back.
- **`/people`** lists who is with the session; **`/kick <name>`** removes an
  invited guest (they can't rejoin with that invite).
- **Guests reconnect on their own** after a Wi-Fi drop: no knock, same
  desk, and the session doesn't see them leave if they're back within 20s.
- The guest's screen shows the host's project ("Dhanush's d-note"), not the
  guest's own folder.
- **QR code** for `/invite web` and `/watch lan` links, to open on a phone.

## 1.0.38 — 2026-11-01

### New
- **Guests get the same interface**: joining over `/invite` in a terminal
  now opens the full dcode-ai UI, not plain text — the conversation so far,
  live replies and tool calls, the dashboard and `/office` (the host's desk
  marked "(host)", yours "(you)"). Type to send; `/quit` leaves. Commands
  that would change the host's session say so. `--plain` keeps the text
  mode. Guests don't need a sign-in of their own.
- README: an Agent Office screenshot.

### Fixed
- The office showed dcode-ai's own `<task-notification>` messages as what
  you last said.

## 1.0.37 — 2026-11-01

### New
- **`/invite`**: let someone on another computer join with one line, no
  SSH. `/invite` prints (and copies) `dcode-ai join <ip>:8788/<key> --name
  <their name>`; when they run it you're asked "Priya wants to join — let
  them in?". The connection is encrypted and authenticated with the
  invite's key (Noise), guests can send messages (approvals stay with you
  unless `/invite --let-approve`), and `/invite stop` ends it.
- `/invite web`: the same port also serves the live page with an "Ask to
  join" button and a message box, for people without dcode-ai (plain
  HTTP).

### Fixed
- A message from someone the session hadn't seen say hello showed as from
  "someone"; it now carries their name.

## 1.0.36 — 2026-11-01

### New
- **People in the Office**: everyone on a session now has a desk in the
  Agent Office, under their name. You sit at the first desk with a
  notebook; whoever is on `dcode-ai join` sits at a guest desk with a mug;
  whoever has the `/watch` page open stands at the side holding one. What
  someone says shows in their bubble for a few seconds; people wave when
  they leave. The dashboard's office tab lists who is here.
- `dcode-ai join <id> --name <you>` (default: git `user.name`, else your
  login). The session shows `⇢ Priya joined`, `⇢ Priya: …` and
  `⇠ Priya left`, and the agent gets the message as `(from Priya) …`, so it
  knows who asked.
- The `/watch` page takes an optional name (kept in that browser) and lists
  who else is here.

## 1.0.35 — 2026-11-01

### New
- **Agent Office** (`/office`, dashboard `Alt+5`): every agent — the main
  one and each sub-agent — as an animated pixel-art character at a desk,
  acting out what it's doing: typing while it edits or writes, a glowing
  green screen for shell commands, reading, a head bob while thinking, a
  raised hand when it needs your approval, asleep when idle, arms up when
  done. A speech bubble says what (`Edit auth.rs`, `$ cargo test`,
  `? edit_file`). Sub-agents walk in when they start and leave when they
  finish. Pick an agent to see its recent activity. Drawn with half-block
  pixels in the terminal (no images); twice as big when there's room.

### Fixed
- Full-screen views (diff, timeline, office, transcript) opened over the
  dashboard showed bits of it through (stray letters at the edges, the old
  footer); they now start from a clear screen.
- `/watch lan` from another device: `/watch lan <port>` keeps a fixed port,
  and on WSL it prints the one-time firewall commands (mirrored networking
  blocks incoming connections in the Hyper-V firewall; NAT mode needs a
  port forward).
- The end-to-end test for `dcode-ai join` failed on macOS (socket paths
  there are limited to ~104 bytes and the test's temp folder was long).

## 1.0.34 — 2026-10-31

### See it
- **Live file map**: a `files` tab in the dashboard (`Alt+4`) and `/files`
  show every file the agent read and edited as a tree; the file it is on
  is marked, edits are counted.
- **`/timeline`**: the session as steps you can scrub (your messages, tool
  calls with ✓/✗, replies, compactions, sub-agents) with a scrubber bar
  and each step's details; Enter on one of your messages rewinds there.
- **`/sounds on`**: a bell when a long turn finishes or dcode-ai needs you;
  **`/speak`** reads the last reply aloud.

### Share it
- **`/watch`**: a live, read-only web page of the session to share. This
  machine only by default, `/watch lan` for your network; a random token
  per link; nothing goes through an outside service.
- **`dcode-ai join <id>`**: another terminal on a running session — see it
  live, send messages (queued until the agent is free), `/approve`,
  `/deny`, `/stop`.
- **`/handoff <note>`**: one file for a teammate (secrets masked) with your
  note, the open todo list and the changed files; importing it shows the
  note and gives it to the agent.

## 1.0.33 — 2026-10-31

From an end-to-end run of every command against a mock model
(`docs/plans/2026-10-31-m33-e2e-audit.md`).

### Fixed
- `/permission-bypass` no longer turns every prompt off in one step: it
  explains and needs `/permission-bypass on`.
- `-p "…" --json` prints one JSON result, and `-p` piped into another
  program prints only the answer (no headers or cost lines).
- An `@file` completed with Tab sends on the first Enter.
- `/init` writes only `AGENTS.md`; the empty `.dcode-ai/instructions.md`
  template earlier versions created is no longer sent with every request.
- Reviewers started by `/verify`, `/security-review` and `/second-opinion`
  no longer stay "running" in the dashboard.
- Esc keeps the partial reply and then says "Interrupted".
- `/retry` re-sends what you typed, not dcode-ai's own messages; `/stop`
  says when nothing is running; `/compact` declines on a tiny conversation
  instead of paying for a summary.
- `--help` describes every subcommand; `policy test` and `doctor` explain
  themselves (doctor shows OAuth sign-in instead of asking for API keys).

### Tests
- New end-to-end tests: `@` mention + Tab + Enter, Esc interrupt, bypass
  confirmation, `-p` and `--json` output.

## 1.0.32 — 2026-10-31

### Fixed
- **Resume showed only part of a conversation**: resuming used a
  throwaway session id under the hood, and the TUI wrote the resumed
  conversation's events to that id's log. The next resume replayed only
  the original log, so the latest messages were missing (and the
  throwaway logs had no saved state). Resume now keeps the session's own
  id, a new session's start is written to its own log, and replay can't
  switch the live session. Logs split by older versions are read back in
  order on resume, so earlier conversations show in full again.
- A resumed session whose history was only a compaction summary could be
  deleted on exit as "empty".
- With `auto_detect_context_window = false` and no window set, compaction
  ran on the first message (the window was taken as 0).
- A compaction that removed nothing was still reported.

### Tests
- End-to-end tests drive the real terminal UI against a local mock model:
  quit, continue twice, `/new`, `/resume <id>`, `-r <id>` must keep the
  whole history in the right session's log; an approved `write_file` runs
  and shows after resume.

## 1.0.31 — 2026-10-31

### Automatic compaction, reworked
Modelled on Claude Code, Codex, Gemini CLI and opencode
(`docs/plans/2026-10-31-m31-compaction-rework.md`).
- **One window**: the footer, `/context` and the triggers all use the
  model's window and the prompt size the provider reported. Before, the
  footer used 200k while compaction used a shrunken ~100k target and fired
  at ~35% of the real window.
- **Late, and in two steps**: at the auto-compact point (~77% of a 200k
  window) old tool output is cleared first, with no model call; only if
  that isn't enough is the history summarized. In a 400-step test session
  this means 5 compactions instead of dozens, each from ~153k down to ~49k.
- **What survives a compaction**: the summary framed as a hand-off, your
  own recent messages word for word (up to 20k tokens), and the list of
  files changed.
- **Guards**: a compaction that doesn't shrink the history by 30% is
  thrown away; three in a row pause automatic compaction until `/compact`.
  A "prompt too long" error clears old tool output before retrying.
- **Footer**: `N% until auto-compact` instead of "context N% used ·
  /compact"; `/context` shows the auto-compact point.
- Config: `[memory.context] auto_compact_at` (a % of the window, 0 =
  automatic) and `prune_tool_outputs`; `auto_summarize_threshold` is no
  longer used.

## 1.0.30 — 2026-10-31

### New
- **Cheap explore sub-agents**: `spawn_subagent {explore: true}` runs a
  read-only lookup (no worktree) on Haiku / `[model] compact_model`.
- **Browser `find {query}`**: only the elements and text that mention it,
  instead of a whole snapshot.
- **`/usage` explains cache misses**: why the Claude process restarted
  (history rewritten, prompt or tools changed, process ended) and how many
  requests re-sent the prompt without the cache.
- **`dcode-ai remote <host> [--dir] [--keep]`**: use dcode-ai on a server
  over SSH (`--keep` runs it in tmux there so it survives disconnects);
  `attach <id> --ssh host` follows a server session.
- **`dcode-ai session export|import`**: hand a session to a teammate as one
  file, secrets and your home folder masked; it shows up in `/resume`.
- **Verified security findings** (idea from Shannon's "no exploit, no
  report"): the security reviewer traces each finding from input to sink
  and marks it verified or unverified. `dcode-ai ci --security-review
  <base> --sarif <file> --fail-on high` writes SARIF for GitHub code
  scanning and fails only on verified findings (exit 3); the GitHub Action
  has matching inputs.
- A test drives the real terminal UI in a pseudo-terminal on every CI run:
  startup, typing, a bracketed paste and a key-burst paste staying in the
  prompt, Shift+Tab, the dashboard, quitting.

### Fixed
- Choosing hunks (`h`) in an `edit_file` approval applied the **whole**
  edit; now only the chosen hunks are written (and the model is told). It
  works for `edit_file` and `write_file`, paths are taken from the
  workspace, choosing none denies, and the `h` hint shows only when there
  is more than one hunk.


### Uses less of your plan
- **Browser results by difference**: after a click, key press, scroll,
  `wait_for` or submitted form on the same page, the agent gets only what
  changed instead of the whole page again (it was ~3–4k tokens per step).
  Element numbers now stay the same while the page is open.
- **Big tool output is saved, not carried**: outputs over 16k characters
  keep their head and tail in the conversation; the full text goes to
  `.dcode-ai/tool-output/` for the agent to read in parts.
- **Burn alarm**: a turn pauses after 5M tokens (`[session]
  turn_token_alarm`) or when the same tool call repeats 4 times in a row.
  Send "continue" to go on.
- MCP tools load on demand from 6 tools instead of 15.
- Compaction keeps a fifth of the window and waits until the conversation
  has grown by a fifth again, using one token count everywhere (a
  mismatch let it run again soon after).

### Honest numbers
- No dollar estimates on a Claude plan or Copilot (they don't bill per
  token); `/usage` says the tokens count toward the plan's limits.
- **`/context`** shows system prompt, skills list, tools, MCP tools,
  summary, conversation, and the "provider extra" the provider counted on
  top (thinking it keeps, its tokenizer).
- **`/stats`** shows tokens per day and per project for the last 14 days
  (kept locally in `~/.dcode-ai/usage.jsonl`).

### Also
- Rewinding code and conversation takes the browser back to the page that
  was open then.
- A release now has to pass a long-session test: the real supervisor runs
  250 tool steps with a large fixed prompt and must not compact on nearby
  steps, stack summaries, drop the recent conversation, or pause.

## 1.0.28 — 2026-10-30

### Fixed
- **Compaction ran on every step and burned credit** (1.0.27): on the
  Claude Code backend the real prompt includes a large fixed part (system
  prompt, tools, MCP tools) that compaction can't shrink, so it triggered
  again after every tool call — each time a summary call plus a restarted
  Claude process. It now subtracts that fixed part, only compacts when the
  conversation itself is big (45% of the window), and at most once mid-turn.
- **Summaries piled up**: each compaction added a summary next to the
  older ones, which were never summarized again, and the real conversation
  was slowly replaced by hundreds of summaries. The newest summary now
  folds the earlier ones in; a session with stacked summaries merges them
  at its next compaction.
- Compaction keeps the recent messages that fit ~30% of the window instead
  of a fixed 50 messages, so one compaction frees real room.
- **Safety net**: a conversation never holds more than one summary —
  stacked ones are merged without a model call when a session is resumed
  and before every turn. Tests now replay a 300-step session with a large
  fixed prompt and check it compacts rarely, never on nearby steps, and
  always keeps the recent conversation.

## 1.0.27 — 2026-10-28

### Fixed
- **Auto mode kept asking for edits** after `/resume` or switching project:
  the new session started in the config's mode while the footer still said
  auto. The mode now carries over; auto asks only for deletions and risky
  commands.
- **Pasted paragraphs were sent on their own** where the terminal has no
  bracketed paste (Windows console): keys that arrive together are now
  treated as one paste, so line breaks stay in the prompt until you press
  Enter.
- **Image paste on Windows / WSL**: `Alt+V` reads the Windows clipboard
  first under WSL, and an image file copied in Explorer is attached too.

### Uses less of your plan
- **Copilot**: follow-up requests the agent makes after its own tool
  results are marked as agent-initiated (`X-Initiator`), so only your
  prompts count as premium requests.

### Better
- **Automatic compaction like Claude Code**: it now measures the real
  prompt size the provider reports (system prompt and tools included), and
  a long turn compacts itself mid-way (from 85%) instead of running into
  the limit. Shown as "Compacting conversation…".
- **Dashboard**: drag over the transcript to select and copy text; drag a
  rail's edge to resize it.

## 1.0.26 — 2026-10-28

### Uses less of your plan
- **System prompt halved**: the list of installed skills took 15k of its
  20k characters on every request. Each skill is now one short line within
  a budget (the rest listed by name) — about 2.4k fewer tokens per request.
- **Rarely used tools load on demand** (browser, notebooks, binary
  inspection, copy / move / rename, symbol queries), like MCP tools.
- **Compaction starts at 70%** and runs on a cheap model (Haiku on Claude,
  or `[model] compact_model`); summaries keep the files that were touched.
- **`/usage` shows where tokens go**: fresh input, cache reads, cache
  writes, output, the cache hit rate and how often the Claude process
  restarted. The turn line now counts every token processed.

### New
- **Crash-safe sessions**: the session is saved after every step of a turn,
  so a crash or a closed terminal loses nothing.
- **Browser**: `wait_for` text to appear or go away; every click and typed
  value is recorded — `/browser save [name]` stores the steps and the agent
  can `replay` them later; screenshots are shown to models that can see
  images (API backend, Copilot).
- **Approvals show a line-numbered diff** of the real file for edits.
- **`/resume` shows a tree**: forks and sub-agent sessions under their parent.
- **Working line options**: `[ui] working_style = "bar" | "dots" | "plain"`
  and `[ui] shimmer = false`.
- `/keymap` remaps also apply in the full-screen diff view.

## 1.0.25 — 2026-10-27

### Changed
- **The browser follows your tabs**: if the tab dcode-ai drives is closed
  or blank while you are on another tab, it moves to yours (and says so)
  instead of reporting an empty page. New browser actions: `tabs` lists the
  open tabs, `switch` moves to one, `new_tab` opens a page in a new tab.

## 1.0.24 — 2026-10-27

### New
- **Browser control**: the agent can drive a real Chrome or Edge window —
  open pages, read them, click, type, press keys, scroll, take screenshots,
  read the console and run JavaScript — to test your web app or work through
  a site. It opens its own browser profile (logins you make there are kept);
  on WSL it uses your Windows Chrome. `/browser` shows the status;
  `/browser open [url]`, `/browser connect <port>` (attach to a Chrome you
  started with `--remote-debugging-port`), `/browser close`. Reading a page
  never asks; clicking and typing follow your permission mode; running
  JavaScript always asks. It never types into password fields.

### Fixes
- **Resumed sessions came back empty ("0 messages restored")**: after
  `/new`, `/fork` or a resume, events kept going to the first session's log,
  and in a folder without a sessions folder yet nothing was logged at all.
  Each session now writes its own log, and resuming a session whose log is
  missing or incomplete rebuilds the conversation from its saved messages —
  which also brings back sessions affected before this release.

## 1.0.23 — 2026-10-27

### New
- **Full-screen diff view**: Enter or click on a file in the dashboard's
  changes tab, or `/diff`, opens every changed file with its diff side by
  side — line numbers, colours, `n`/`p` between hunks, `r r` to revert a
  hunk, `q` to close. The changes tab itself is now a compact file list.
- **`@` file search like Claude Code**: fuzzy (`@gitint` finds
  `git_integration.rs`), folders included (`@src/tui/` lists what's inside),
  `.gitignore` respected, new files show up, matched letters highlighted.
- **Shell mode looks like Claude Code's**: typing `!` turns the prompt into
  a pink `!` with "! for shell mode" below.

### Changed
- **dcode-ai's own working line**: a sweeping bar with what the agent is
  actually doing — `▰▰▱▱▱▱ writing · 12s · ↓ 1.2k tokens · esc to stop` —
  and `✓ done in 12s` when a turn ends.
- **Context is kept within 200k tokens** (like Claude Code) unless you pick
  a `[1m]` model. Models that report a 1M window let the conversation grow
  far longer before compacting, so every step re-read much more and used
  more of your plan.

## 1.0.22 — 2026-10-27

### Uses less of your Claude plan
The Claude Code backend keeps one `claude` process per session so the
conversation stays in Claude's prompt cache. Several things restarted that
process, and every restart re-sent the whole conversation at the (2×)
cache-write price:
- **Auto mode's command check** (55 times in one recent log) borrowed the
  session's process: each check restarted it twice. It now runs in its own
  short-lived process, on Haiku instead of your main model.
- **Tools loaded later** (MCP tools found with `tool_search`, MCP servers that
  finish connecting after the first message) changed the system prompt. New
  tools are now announced in the next message instead.
- **Esc** killed the process mid-reply. The reply now finishes unseen in the
  background and the process is kept.
- The command check's answers are reused when only an `export PATH=…`
  prefix differs.

### New
- **`/resume` searches what was said**, not just titles: type "oauth
  fixed" to find the session where that happened; matches show a snippet.
- **Sessions name themselves** after the first turn (a short title from a
  cheap model); bare `/rename` picks a new one.
- **Desktop notifications** when a turn finishes, or an approval or a
  question waits, while the terminal is in the background: a Windows toast
  (also from WSL), macOS notification or `notify-send`.
- **Shell commands can be undone**: in a git workspace, files changed by
  commands the agent runs (`sed`, generators, formatters…) are restored by
  `/undo` and `/rewind` too. Your staging area is never touched.
- **PDFs and Jupyter notebooks**: `read_file` reads PDFs page by page and
  notebooks as numbered cells with outputs; the new `notebook_edit` tool
  replaces, inserts or deletes a cell.
- **`/share`** posts the conversation as a secret GitHub gist with secrets
  masked and copies the link.
- **`/project-config`** saves the model or permission mode to the shared
  `.dcode.toml`; `/permissions allow <rule> --project` adds team rules there.
- **First-run tips**, shown once.
- **Tokens per turn** in the "✻ Cooked for 12s · 48.3k tokens" line.

### Changed
- **`/doctor` checks what matters now** — sign-in, git, ripgrep, config
  files, MCP servers, session disk use — and offers to fix it: install
  ripgrep, turn off a failing MCP server, clean old sessions.

### Fixes
- **`/export` wrote an empty file.** It now saves the whole conversation as
  Markdown (secrets masked); `/export copy` copies it.

## 1.0.21 — 2026-10-27

### New
- **Install with Homebrew**: `brew tap dhanuzh/dcode-ai
  https://github.com/Dhanuzh/dcode-ai && brew install dcode-ai` (the
  release keeps the formula up to date; `brew upgrade dcode-ai` updates).
- **Linux ARM (aarch64) builds**: `install.sh`, `dcode-ai update` and
  Homebrew pick them up.
- **Resume hint on exit**: quitting prints `dcode-ai --resume <id>` for the
  session, like Claude Code.
- **Subfolder instructions**: `AGENTS.md` / `CLAUDE.md` / `CLAUDE.local.md`
  in subfolders load when the agent first works there.
- **Context warning**: from 80% full the footer shows
  `context 85% used · /compact` (red from 95%).

### Changed
- **Ctrl+C works like Claude Code**: it interrupts a running turn, else
  clears what you typed (↑ brings it back), else shows "Press Ctrl-C again
  to exit" in the footer; a second press within 2 s exits. Ctrl+D on an
  empty prompt does the same.
- **Disabling an MCP server in `/mcp` is remembered** for the folder until
  you enable it again.
- **`/goal` survives `/resume`**: the goal is saved with the session and
  comes back paused; `/goal resume` continues it.
- **Cheaper file reads**: `read_file` takes `offset` / `limit`, and a big
  file without a range returns its beginning with a note on how to read on,
  so the agent reads only the part it needs.

### Fixes
- An MCP server signed in from two dcode-ai windows no longer drops to
  "needs sign-in" when the other window renewed (and rotated) its token.
- `dcode-ai update` on a Homebrew install points to `brew upgrade` instead
  of replacing Homebrew's copy.

## 1.0.20 — 2026-10-26

### New
- **Questions look like Claude Code's**: when the agent asks you something,
  the question takes the prompt's place with a title chip, numbered options
  and a one-line description under each, the recommended one marked and
  selected. Press a number to pick, or just start typing to answer in your
  own words ("Type something."). Questions with several valid answers let
  you tick more than one (Space) and Submit. Esc still lets you answer in
  the prompt.
- **`/btw <question>`**: ask a quick side question about the work, even
  while the agent is busy. The answer appears in a panel above the prompt
  and is never added to the conversation.
- **Sub-agent merge prompt**: when a sub-agent finishes with changes on its
  own branch, you're asked to merge them into your branch, keep the branch
  for later, or discard it (`d` shows the diff). Its work is committed on
  its branch first, so nothing uncommitted is lost (this also fixes
  `dcode-ai worktrees merge`).
- **`/memory tidy`** removes empty notes and exact or near-duplicate
  memories, after showing you the list.
- **`/terminal-setup`** makes Shift+Enter insert a newline: it adds the
  binding to VS Code / Cursor / Windsurf (also from WSL), Windows Terminal or
  Alacritty. In kitty, Ghostty, foot and WezTerm Shift+Enter now works as is,
  and `\` then Enter adds a new line in any terminal.

### Fixes
- **Slow resume of long sessions**: tool results were saved whole in the
  session log (one search result was 23 MB) and replayed on every resume.
  They are now saved capped like the model sees them, old logs are trimmed
  while loading, and only the newest 200 messages are printed (`/transcript`
  has the rest). Syntax highlighting loads in the background at startup.
- **Repeating replies are stopped**: if the model starts outputting the same
  text over and over, dcode-ai stops the reply and keeps one copy, instead
  of burning tokens.

## 1.0.19 — 2026-10-26

### New
- **`/mcp` panel with sign-in**: `/mcp` lists servers with their status
  (connected · tools, needs sign-in, failed, disabled). Enter on a server:
  Authenticate, Reconnect, Sign out, Disable. Authenticate signs in right in
  the session, like Claude Code: the browser opens, the panel shows the URL
  (`c` copies it), and if the browser can't reach localhost after you
  approve (WSL), paste the address-bar URL into the panel. The server
  connects as soon as you're signed in, with no restart.
- **More plugins**: `/plugins` now also adds Anthropic's community
  (`claude-community`, ~2,280) and knowledge-work marketplaces next to the
  official one, about 2,700 plugins. Official ones are listed first.
- **`/copy link`** copies the newest link in the conversation whole (long
  wrapped URLs can't be mouse-copied cleanly).

### Fixes
- **After `/resume` (or `/project`), answers went nowhere**: approving a
  command, answering a question and Esc all still pointed at the previous
  session, so a resumed session waited five minutes on every approval and
  then reported it as denied, questions stayed on "Waiting input…", and Esc
  did not stop the turn. Approvals, questions, Esc, mid-turn messages and
  sub-agent launches now follow the session you resumed.
- A cancelled run no longer prints "run cancelled" twice.

## 1.0.18 — 2026-10-23

### New
- **Send a message while dcode-ai works**: press Enter during a turn and the
  agent reads it at its next step (after the current tool calls, or before
  it would stop) and answers in the same turn. Tab (or Alt+Enter) queues it
  for after the turn instead. Waiting messages are listed above the prompt
  (`· next step` / `· after this turn`); ↑ takes them back to edit, and Esc
  puts them back in the prompt.

### Changed
- **`/resume` picker** redrawn Claude-style in place of the prompt: full
  width, a search line, and two rows per session (title, then
  `3h ago · model · branch · tokens`). The current session and empty
  sessions are left out.

## 1.0.17 — 2026-10-23

### New
- **sudo in commands asks through a popup**: in the TUI, `! sudo …` and the
  agent's own sudo commands (after you approve them) ask for the password in
  the masked popup instead of printing sudo's prompt over the screen. Commands
  run without a terminal and with `SUDO_ASKPASS` pointing at dcode-ai's
  helper; the password reaches only sudo and is wiped after use. Outside the
  TUI nothing changes.

### Changed
- In the TUI, agent and `!` commands no longer inherit the terminal, so a
  tool that wants to prompt there (ssh, gpg) fails fast instead of drawing
  over the screen and hanging.

## 1.0.16 — 2026-10-23

### New
- **sudo password popup for `/update`**: when dcode-ai lives in a system
  folder (`/usr/local/bin`), the verified download is kept and a masked
  popup asks for your sudo password (three tries). The password goes straight
  to `sudo -S` on stdin, is never shown, logged, stored or sent to the model,
  and is wiped from memory after use. `dcode-ai update` in a terminal lets
  sudo ask there itself.

### Fixes
- An update that stopped half way no longer leaves `dcode-ai-update-*`
  folders in the temp directory.

## 1.0.15 — 2026-10-23

### Fixes
- The "new version available" hint never appeared in the TUI (the check only
  ran in `--plain`). It now shows once per version, as a small line right
  under the welcome box; a version found by the background check during the
  session is announced once in the transcript. Checks run every 6 hours
  instead of 20.

## 1.0.14 — 2026-10-22

### New
- **`/goal <objective> [--budget N]`**: dcode-ai keeps working across turns
  until the objective is done. The agent closes the goal with `update_goal`
  only after verifying it; a goal also stops at its token budget, after 50
  automatic turns, or on Esc. `/goal pause | resume | clear`; the footer
  shows `◎ goal · turn N`. (Design after Codex's goals.)
- **Background sub-agents**: in the TUI, sub-agents run in the background by
  default — the main agent gets an id at once and a `<task-notification>`
  with the report when the agent finishes. New `agent_output` (progress,
  optional wait) and `agent_kill` tools. A sub-agent's risky actions now ask
  you in the main session instead of being refused. (Design after Alter
  Zero's agent tools.)
- **Fallback models**: `[model] fallback_models = [...]` (up to three) are
  tried in order when the model is overloaded, rate-limited or unavailable;
  the transcript notes the switch.

### Fixes
- A sub-agent asking for a sub-agent of its own waited ten minutes for a
  reply that never came; sub-agents no longer get that tool.
- Approval prompts without tool details no longer show "0 fields".

## 1.0.13 — 2026-10-22

### New
- **`/update`**: install the latest release from inside a session; the
  welcome screen's "update available" line points to it. Downloads retry
  when a freshly published release isn't reachable yet.
- **Installer**: when `/usr/local/bin` needs sudo it offers `~/.local/bin`
  (the default), so `dcode-ai update` never needs sudo; it warns when that
  folder isn't on your PATH or an older copy would still be used.

### Changed
- Pasting an image no longer freezes the screen: the clipboard is read in the
  background and the footer shows "⧗ pasting image…".
- The empty prompt is just `>` (no "Try …" text).
- A remembered permission choice is applied quietly; the footer shows the
  mode.

## 1.0.12 — 2026-10-22

### Fixes
- **Claude backend loops**: when Claude wrote its native function-call markup
  (`<invoke name="…">`) instead of dcode-ai's `<tool_call>`, the calls were
  printed as text and the model repeated them for minutes. They now run;
  a call repeated word for word in one reply runs once and the third repeat
  ends the reply.
- **MCP**: a slow server no longer delays startup (dcode-ai waits at most 3 s;
  servers keep connecting in the background and join at the next turn) and
  is no longer dropped after 15 s. Servers connect in parallel. A server that
  fails says so in the transcript, with `dcode-ai mcp login <name>` for
  sign-in errors.

### New
- **`dcode-ai update`** (`--check`, `--force`): downloads the latest release
  for your platform, verifies its checksum and replaces the binary.
- Faster start: the Claude sign-in check is cached for 10 minutes (startup
  ~60 ms instead of ~400 ms); logging out clears it.
- Auto mode says when its model check approved a command.
- `--plain`: Tab opens a completion menu (commands with descriptions, skills,
  `@` files).
- `/permissions forget` and `/permissions folders` for remembered startup
  choices.
- `/setup` picker shows roles and languages side by side, no scrolling.
- Sub-agents: a worktree left unchanged is removed with its branch; one with
  changes is reported with the merge command.
- Releases: notes come from the CHANGELOG, and a Homebrew formula
  (`dcode-ai.rb`) is attached; `install.sh` no longer falls back to a
  deleted version.

## 1.0.11 — 2026-10-22

### Fixes
- The welcome box shows again when the folder's permission choice is
  remembered (the note used to hide it). The startup tip mentions auto mode.

## 1.0.10 — 2026-10-22

### Changed
- The startup permission question is asked once per folder: the answer
  (Manual, Accept edits or Auto) is remembered in `~/.dcode-ai/folders.json`
  and applied silently next time. A new folder still asks. Picking a mode in
  `/permissions mode` updates the remembered choice.

## 1.0.9 — 2026-10-21

### New
- **Smarter auto mode**: commands that are neither read-only nor ordinary dev
  tools get a quick model check (safe → runs, otherwise you are asked);
  risky actions still always ask.
- **`/security-review`**: a security reviewer over the pending change, or the
  branch against its base when nothing is uncommitted.
- **`/pr-comments [n]`**: fetches the pull request's reviews and inline
  comments with `gh` and summarizes what reviewers ask for.
- **`/permissions` rule editor**: lists every rule with its source;
  `allow|ask|deny|remove <rule>` edits them live and in the config
  (`--user` for all projects). The mode picker is `/permissions mode`.
- **`/hooks add|remove`**: edit hooks for all eleven events without
  opening a config file.
- **Auto memory**: the agent remembers corrections, preferences and
  non-obvious project facts by itself; notes about you are kept in
  `~/.dcode-ai/memory.json` and recalled in every project. `/memory auto
  on|off`, `/memory forget <id>`.
- **`/setup` picker**: tick roles and languages with Space, Enter installs.
  Packs live in `packs/packs.toml` and update with `dcode-ai setup --update`.

### Fixes
- Sub-agents now really work in their own worktree: their shell ran in your
  checkout before. They also follow your permission mode instead of
  bypassing it.
- Tool calls that write or run commands in one batch run in order (a read
  after a write sees it); a batch mixing a denied call and others no longer
  waits until cancelled.
- `read_file` says "File not found" instead of "outside the workspace".

### Faster
- `dcode-ai sessions`, `status`, `logs`, `plugin`, `mcp`, `setup` and other
  commands that don't call a model start in ~60 ms instead of ~500 ms.
- Fewer dependencies (removed genai, mcpr, globset, cli-prompts and an old
  crossterm); the binary no longer compiles shared modules twice.

## 1.0.8 — 2026-10-21

### New
- **Auto mode**, like Claude Code's: Shift+Tab cycles default → accept edits
  → plan → auto (`⏵⏵ auto mode on`). Reads, edits and ordinary commands run
  without asking; risky actions (deleting files, `git push`, `reset --hard`,
  publishing, deploying, `sudo`, cloud CLIs, `curl | sh`) still ask, and
  known-destructive commands are refused. Also in the startup chooser and as
  `--permission-mode auto`.
- **Starter packs** (`dcode-ai setup`, `/setup`): pick your roles (Backend,
  Frontend / UI-UX, DevOps, Automation, Data / ML, Security) and languages
  (detected from the repo) and dcode-ai installs the plugins that fit from
  the official marketplace, lists missing language tools with their install
  command, and asks before adding any MCP server. `--remove`, `--save
  team.toml` / `--from team.toml`, and your own packs in
  `~/.dcode-ai/packs/` or `.dcode-ai/packs/`. Entirely optional — never
  offered at startup.
- **`/second-opinion`**: a model from a different family (GPT/Gemini via
  Copilot for a Claude session, Claude otherwise) reviews your uncommitted
  changes; your agent fixes each finding or explains why it is not a
  problem. `[session] cross_review = true` runs it after every turn that
  changed files; `[session] second_opinion_model` picks the reviewer.
- **Editors (ACP)**: with an editor that offers them, files are read and
  written through the editor (unsaved changes included) and shell commands run
  in editor terminals shown in the tool call.
- **`/add-dir <path>`** (and `--add-dir`, `[permissions]
  additional_directories`): let dcode-ai read and edit another folder
  besides the workspace, like Claude Code's additional directories.
- **MCP OAuth sign-in**: `dcode-ai mcp login <name>` signs in to
  OAuth-protected remote MCP servers such as Atlassian (PKCE, dynamic client
  registration, automatic refresh); `mcp logout`; `mcp list` shows the
  sign-in state. Unset `${VAR}`s in MCP headers now fail with a clear error.
- **`/agents new <description>`** writes a sub-agent file for you (name,
  description, tools, instructions), validated before it is saved; `--user`
  saves it for every project.
- **Startup permission chooser**: Manual (ask before edits and commands),
  Accept edits, or Auto (every tool, this session only), replacing the yes/no
  "approve all tools?" popup.

## 1.0.7 — 2026-10-20

### New
- `/vim`: vim keys in the prompt like Claude Code: Esc → NORMAL (`h l w b
  0 $ x dd dw cw cc D C u p`), `i a A I o O` → INSERT; the footer shows
  `-- INSERT --` / `-- NORMAL --`. Saved in `[ui] vim_mode`.
- `/compact [focus]` now really compacts, like Claude Code: the model
  summarizes the whole conversation (giving most detail to what you ask it
  to focus on) and the session continues from that summary.

### Fixes
- Copilot: a Claude model id Copilot does not offer (e.g. `--model sonnet`,
  which names the Anthropic API's newest Sonnet) now uses Copilot's newest
  model of the same family instead of failing with `model_not_supported`.
- The startup "approve all tools?" popup: Esc now dismisses it, and typing
  dismisses it too, with your keystrokes going to the prompt (a first message
  typed quickly was swallowed).
- Requests without tools no longer send `"tools": null`, which GitHub Copilot
  rejected, so compaction summaries on Copilot fell back to a plain extract.
- Dashboard (Ctrl+\\): the mouse wheel scrolls the transcript and clicks on
  tabs, hunks and agents work in real terminals. The dashboard now turns on
  mouse capture (the inline view still leaves the mouse to the terminal).

## 1.0.6 — 2026-10-16

### Fixes
- Claude: protocol examples no longer break or cut a turn. `<tool_call>`
  inside a ``` code block, a placeholder like `<tool_call>{json}</tool_call>`,
  and a backtick-quoted tag split across stream chunks are all plain text.
- A tool call Claude writes but that cannot be parsed (or is never closed)
  is returned to it as a failed `invalid_tool_call` result so it can retry,
  instead of failing the turn.

## 1.0.5 — 2026-10-15

### New (Claude Code parity)
- **MCP tool search**: with more than 15 MCP tools (`[mcp]
  tool_search_threshold`), their schemas are loaded on demand through
  `tool_search` instead of being sent with every request.
- `/release-notes` shows what's new; `/todos` shows the agent's task list.
- Scripting flags like Claude Code: `--append-system-prompt <text>`,
  `--allowed-tools` and `--disallowed-tools` (Claude names such as `Read`,
  `Edit`, `Bash(git:*)`, or dcode-ai rules such as `execute_bash:cargo *`).

## 1.0.4 — 2026-10-15

### New (Claude Code parity)
- **Ctrl+B** moves a running shell command to the background; it keeps
  running, shows in the footer and `/bashes`, and the agent is notified
  when it finishes. Running commands show `(ctrl+b to run in background)`.
- **Thinking keywords**: `think hard`, `think harder` / `megathink` and
  `ultrathink` raise reasoning effort for that message (highlighted as you
  type).
- **Output styles**: `/output-style` with Default, Explanatory (★ Insight
  notes) and Learning (`TODO(human)`), plus custom `output-styles/*.md`.
- **Session cleanup**: sessions untouched for 30 days are deleted at startup
  (`[session] cleanup_period_days`, 0 = keep); `dcode-ai sessions --prune
  <DAYS>`.

## 1.0.3 — 2026-10-15

### Background shells (Claude Code style)
- `run_background` jobs show in the footer (`· 1 shell`), turns end with
  `✻ Crunched for 1m 9s · 1 shell still running`, and a finished job prints
  `● Background command "…" completed (exit code 0)` and wakes the agent with
  its exit code and last output.
- `/bashes` lists background jobs; `/bashes kill <id>` stops one.

### Changes
- `bypass-permissions` runs shell commands without asking (destructive
  commands are still refused).

## 1.0.2 — 2026-10-15

### Fixes
- Claude: writing about the `<tool_call>` protocol (in backticks, or a bare
  tag followed by prose) no longer fails the turn with "unterminated tool
  call"; a quoted `<tool_result>` no longer cuts the reply short.

## 1.0.1 — 2026-10-15

### Sessions
- `/resume` opens the session picker; `/resume <id>` jumps to a session.
- Switching sessions no longer hangs on MCP servers that ignore an unknown
  `shutdown` request (stdio servers are closed the MCP way, 3s cap each).
- A session that stopped mid-turn reopens idle, not stuck on "Thinking…".
- `-c` picks the most recent session; the picker and `-c` skip sub-agent
  sessions; sessions whose process is gone show as `ended`.
- No approve-all popup when reopening a conversation.

### Provider and model
- `/model`, `/provider`, F2 and sign-in remember your choice globally, and
  startup keeps it instead of switching to the last signed-in provider.

### Fixes
- Windows: file tools no longer reject workspace paths with 8.3 short names.
- Hooks that exit without reading their input are not reported as failed.

## 1.0.0 — 2026-10-15

First stable release: the Claude + GitHub Copilot edition. Changes since 0.0.43:

### Providers and sign-in
- Only two providers remain: **Claude** (your own signed-in `claude` binary by
  default, or Console OAuth via `ant`) and **GitHub Copilot** (device login).
  All other providers and API-key setup were removed; old configs still load.
- Copilot: native Messages API for Claude models, Responses API for codex
  models, image input on vision models.

### Terminal UI (Claude Code look and feel)
- `>` / `●` / `⎿` transcript grammar, Claude themes with a live `/theme` picker.
- Prompt input drawn with rules above and below (pink in `!` shell mode);
  approvals, `/rewind` and plan → build prompts replace the composer.
- `[Image #N]` and `[Pasted text #N +L lines]` chips, deleted as one unit.
- Shift+Tab mode cycle, Esc Esc rewind (code and conversation), `?` shortcuts,
  `/context`, `/effort`, `--plain` mode for screen readers.
- Ctrl+\ full-screen dashboard: sessions/agents rail, transcript, and a right
  rail with context, changes (per-hunk review and revert) and agents tabs
  (Alt+1/2/3, or Ctrl+D then ←/→).

### Extensibility
- Claude Code formats: `.mcp.json`, `commands/**/*.md`, `agents/*.md`, hooks,
  plugins and marketplaces with a `/plugins` browser, `/reload`.
- `dcode-ai mcp serve`, status line command, cost budget.
- Language servers chosen per project (`.lsp.json`, plugin `lspServers`).

### Automation and editors
- `dcode-ai ci` + GitHub Action (JSON result, step summary, exit codes).
- `dcode-ai acp`: Agent Client Protocol server for editors such as Zed, with
  `session/load` and image prompts.

### Safety
- `policy.toml` allow/ask/deny rules, `dcode-ai policy show|test`.
- macOS Seatbelt sandbox for shell commands (Linux uses Landlock).
- `/verify` read-only verifier, optional `verify_after_edits`.

### Tools
- `inspect_binary`: read-only static inspection of ELF/PE/Mach-O files
  (sections, symbols, imports, linked libraries, strings, cargo-auditable
  crates, Go build info).
