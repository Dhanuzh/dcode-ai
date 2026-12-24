# Dive panel and voice — plan

Date: 2026-12-22. Status: phases 1–4 done (v1.3.17).

The user asked for a Dive that feels like a polished desktop assistant:
- a good-looking panel that opens on the right side of the screen;
- talking to it while it works, to change what it's doing;
- spoken replies only when asked, silent otherwise.

We don't name it after OpenAI's product. It is the **Dive panel**.

## What already exists

| Piece | Where |
|---|---|
| Local speech-to-text (Whisper), VAD, "stop" words | `crates/cli/src/voice/stt.rs`, `vad.rs`, `whisper.rs` |
| Hands-free loop: listen → send → wait → read the whole reply aloud | `talk_session` in `crates/cli/src/repl/cmd_team.rs` (`TalkMode::Loop`) |
| Text to speech, stoppable (macOS `say`, Windows WinRT voices, `spd-say`) | `crates/cli/src/tui/notify.rs` (`speak_until`) |
| Steering a running turn (`g.steer(text)`, shown as "next step") | `crates/cli/src/tui/state`, `mid_turn.rs` |
| Desktop actions and the WSL → `dcode-ai.exe` bridge | `crates/core/src/desktop/` |

Gaps:
1. The loop **waits** while the agent works, so you can't talk to it mid-task.
2. It reads **every** reply aloud.
3. The only interface is the terminal.

## Design

### 1. Talk while it works (`TalkMode::Dive`)

`/dive voice` starts a new loop that never stops listening.

- **Agent idle:** a phrase is sent as a new request.
- **Agent busy:** a phrase becomes a steer message (`g.steer`). The agent picks it up at its next step ("no, the other file", "use Chrome instead").
- **"stop" / "cancel"** while busy cancels the turn (same as Esc). When idle, it ends voice.
- **Speaking over a spoken reply** cuts the reply off (barge-in). VAD hearing speech sets the `speak_until` stop flag.
- Tool sounds never reach the model; nothing is recorded or stored.

### 2. Silent unless the speaker is on (user's choice, 2026-12-22)

- Dive is silent by default.
- The panel's speaker button (or `[dive] speak = true`) turns spoken replies on. Each finished reply is then read aloud in its short form (`notify::speakable`).
- Speaking over it cuts it off.
- The setting is remembered in `~/.dcode-ai/dive-speak`.

### 3. The Dive panel (right side of the screen)

A native window built with **egui/eframe** (Rust; glow renderer; no web view, no JS).

**Look:**
- 380 px wide; full height minus the taskbar margin; docked to the right edge of the monitor that has the work area.
- Dark translucent "glass" with 18 px corner radius and a soft shadow.
- Always on top, no title bar, can be dragged.
- Collapses to a small pill: orb + status.

**Contents, top to bottom:**
1. **Orb.** An animated gradient circle:
   - breathing when idle;
   - rings that follow the mic level when listening;
   - spinning when working;
   - waves when speaking.

   Next to it: the status ("Listening…", "Working · step 4", "Speaking", "Done") and the current task.
2. **Live transcript:** what you are saying, word by word as Whisper returns it.
3. **Steps:** one row per action, with an icon and a short text ("Clicked "Sign up"", "Typed 24 characters", "Opened Notepad"). The current step has a shimmer. Steer messages show as "↪ you: …".
4. **Reply:** the agent's last answer, Markdown-light (bold, code, lists).
5. **Footer:**
   - a "Type or talk…" box;
   - mic button (on/off);
   - speaker button (on/off);
   - **Stop** button (red; same as Esc).

**Behaviour:**
- **Never steals focus** from the app being driven. The window is created with `WS_EX_NOACTIVATE` and is activated only when the user clicks the text box.
- **Hidden from screenshots** (`WDA_EXCLUDEFROMCAPTURE`; on macOS, sharingType none), so the model never sees or clicks the panel.
- The desktop backend treats the panel as dcode-ai's own window: it is never acted on and not listed in `windows`.

**Process and protocol:**
- `dcode-ai dive panel` runs the window and talks JSON lines over stdin/stdout.
- In WSL the CLI runs `dcode-ai.exe dive panel`, found and downloaded the same way the desktop bridge does it.
- Natively it runs its own binary.

| CLI → panel | Meaning |
|---|---|
| `{"t":"state","state":"idle|listening|thinking|acting|speaking|done|error","text"}` | Orb and status |
| `{"t":"task","text"}` | A new task |
| `{"t":"step","icon","text"}` | One action |
| `{"t":"heard","text","final"}` | Live transcript |
| `{"t":"reply","text"}` | The final answer |
| `{"t":"level","v"}` | Mic level, 0–1, at most 20/s |
| `{"t":"speak","on"}` | Current speak setting |

| Panel → CLI | Meaning |
|---|---|
| `{"t":"say","text"}` | Typed text: a request when idle, a steer message when busy |
| `{"t":"stop"}` | Cancel the turn |
| `{"t":"mic","on"}` | Turn voice on or off |
| `{"t":"speak","on"}` | Change the speak setting |
| `{"t":"closed"}` | The panel was closed |

The TUI feeds the panel from the events it already gets:
- `ToolCallStarted` for desktop and browser → step;
- assistant text → reply;
- busy / idle → state.

**Starting it:**
- `/dive` with a task, or `/dive on` / `/dive voice`, opens the panel. `/dive panel off` keeps it closed; setting `[dive] panel = true|false`.
- `--dive` in one-shot mode doesn't open it.

## Phases

1. Voice: `TalkMode::Dive` (listen while busy → steer), barge-in, the speaker setting.
2. The panel: the eframe window, protocol, dock right, no-activate, capture exclusion. Windows first; macOS and X11 run it as a normal top-most window.
3. TUI wiring: spawn and feed the panel; panel input becomes requests and steer messages; the WSL bridge for the panel.
4. Docs (README, usage, CHANGELOG); live test on Windows; release.

## Risks

- **Binary size and build time:** eframe+glow adds about 3–5 MB. It sits behind the `dive-panel` cargo feature, on by default.
- **Linux without a display:** the panel fails softly ("no display; the terminal shows dive"), and the TUI keeps working.
- **Mic from WSL:** WSLg PulseAudio, already used by `/talk`.
- **Echo:** the speaker reaches the mic while it is speaking. Barge-in uses the existing call-mode echo guard (VAD threshold raised while speaking).

## Live test on Windows and compact redesign (2026-12-23, v1.3.18)

- Live run with v1.3.17: the panel docked right and stayed out of captures; a Calculator task with a mid-task change ended correctly.
- Bugs found there and fixed: winit dropped the no-activate and tool-window styles; the footer was cut off; small screen changes went unnoticed; letters typed at a permission prompt answered it.
- The panel is now a 324 pt card, as tall as its content, under the title bar at the top right.
- Voice reworked: one open microphone, phrases queued (`stt::phrases`), volume evened out, 10 s window, word hints, `small.en`/`base.en` made 8-bit. Checked end to end with recordings (`DCODE_AI_FAKE_AUDIO=<file.wav>`).
- Still untested live: a real voice and microphone, Esc-Esc stop.

## Panel buttons, key and saved tasks (2026-12-24, v1.3.19)

- Accept / Always allow / Reject in the panel; centered, movable, animated.
- Global key (Ctrl+Alt+D, Windows and WSL), Y/A/N answers after the key, remembered place, recent tasks.
- Saved desktop tasks: `core/src/desktop/{replay,tasks}.rs`, `run_task`.
- Text read from the picture (Windows.Media.Ocr) when an app shares almost no controls.
- **S5 (act while the reply streams) dropped.** Measured on 8 test calls: 9 ms between the finished tool call and the end of the reply, against 4.4 s of waiting for the model between steps. Instead, an action that opens another window returns its picture, which saves a model call.
- Not tested live: a real voice and mic, Esc-Esc, macOS and X11.
