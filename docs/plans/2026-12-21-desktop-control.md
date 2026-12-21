# Desktop control built into dcode-ai (2026-12-21)

The user won't install DeskDive. `/dive` gets its own `desktop` tool, in the
one `dcode-ai` binary, so the agent can see and act on the whole desktop.
Ideas come from reading lymvista/DeskDive (MIT/Apache, v0.4.1, e80f974); no
code is copied.

## What DeskDive does that we keep

- Screenshot, then act with absolute input, then look again; resend nothing
  when the screen is unchanged.
- Physical takeover: input that is not ours (Windows low-level hooks:
  `LLMHF_INJECTED` / `LLKHF_INJECTED` flags plus our own `dwExtraInfo`
  marker) pauses automation. Esc twice within 350 ms stops it.
- Three actions in a row that change nothing pause it.
- Our own overlay window is hidden from capture
  (`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`).
- Launching runs a named program, never model text in a shell.

## What we do differently

- **Numbered elements.** DeskDive is pixels only on Windows. We read the
  foreground window's controls (Windows UI Automation, macOS Accessibility)
  and draw their numbers on the screenshot, like the browser's `look`, so the
  model clicks `[7] button "Save"` instead of guessing a point. Pixel
  `x, y` clicks stay for apps without accessibility data.
- **No overlay engine, no daemon, no model catalog.** Confirmations use
  dcode-ai's own approval prompt; models are dcode-ai's providers.
- **Never act on dcode-ai's own terminal.** The window that was in front when
  the session started is "home": clicks on it and typing while it is in front
  are refused, so the agent can't approve its own prompts.
- **Risk gate** reuses `/dive`'s words (send, delete, pay…) on element
  labels; password fields and payments ask even in bypass mode; typing into
  a terminal window and `launch` always ask.

## Layout

`crates/core/src/desktop/`:

| File | What |
| --- | --- |
| `mod.rs` | the `desktop` tool, request handling, look/marks, guards, risk |
| `marks.rs` | drawing element numbers on the screenshot (built-in digit font) |
| `windows.rs` | GDI capture, `SendInput`, LL hooks, UI Automation, overlay for `point` |
| `macos.rs` | `screencapture`, CGEvent input, AX elements, idle-time takeover |
| `x11.rs` | X11 `GetImage`, XTest input, EWMH windows, idle-time takeover |
| `bridge.rs` | WSL: run the Windows `dcode-ai.exe desktop serve` over stdio |

## WSL

dcode-ai in WSL can't see the Windows desktop. It starts
`dcode-ai.exe desktop serve` (JSON lines on stdio) and forwards each call.
The exe is found from `DCODE_AI_WINDOWS_EXE`, then
`~/.dcode-ai/windows/<version>/dcode-ai.exe`, then `dcode-ai.exe` on PATH;
if none answers the protocol, the matching release zip is downloaded from
GitHub, checked against its `.sha256`, and unpacked there
(`dcode-ai desktop setup` does it ahead of time). Same app, nothing else to
install.

## Phases

1. Windows + WSL bridge (all actions, takeover, Esc Esc, overlay `point`).
2. macOS (Screen Recording + Accessibility permissions).
3. Linux X11 (Wayland: not supported; says so).

## Progress

- [x] Plan
- [x] Core tool, marks, risk, guards
- [x] Windows backend
- [x] WSL bridge + `desktop serve|setup|status`
- [x] macOS backend (type-checked for `x86_64-apple-darwin`; not run)
- [x] Linux X11 backend
- [x] `/dive` uses it; docs
