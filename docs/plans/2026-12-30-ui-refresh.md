# UI refresh and popup redesign (v1.3.20)

Goal: a turn is easy to scan, every popup looks and works the same, and a
tool call is never printed instead of run.

## 1. Popups: one card

```
╭ Commands ─────────────────────────────── 1 of 4 ╮
│ ⌕ check▏                                         │
│                                                  │
│ COMMANDS                                         │
│ ❯ /checkpoint  named snapshots of the whole      │  soft band, full width
│                working tree: /checkpoint save    │  full text, selected row only
│   /talk        talk to the agent (runs in the …  │
╰ ↑↓ move · enter run · esc close ─────────────────╯
```

- Rounded border and title in the accent colour (permission prompts: amber),
  position on the top right, key hints on the bottom border.
- Selected row: `❯`, accent text, a soft band. No solid orange bar.
- Everything goes through `tui/popup.rs`: palette, `/` menu, model, agent and
  project pickers, `/resume`, `/connect`, info, sudo, starter packs, MCP,
  plugins, board card, video timeline, sign-in, and the prompts that replace
  the composer (permission, question, plan, rewind, theme, find, ...).
- Prompts still replace the composer; they only gain the card.
- ANSI-only themes have no band: marker and bold carry the selection.

## 2. Transcript

- Finished reads and searches next to each other become one line plus the
  names: `● Read 6 files, searched 3 times`. Click it (dashboard) or press
  Ctrl+O (full transcript) for each step. Failures and edits are never grouped.
  Inline, a group stays in the live pane until something else follows it, so
  the scrollback gets it once and complete.
- Prompts you typed: bold text on a soft band.
- End of a turn: `✓ Done in 3m 44s · 3 files changed +82 −14 · tests passed`,
  then `/diff to review · Esc Esc to undo`. "No files changed" is said only when
  no command ran that could have changed one. "Tests passed" only when the test
  command's own exit status is what was reported (no pipe, no `;`).
  A stopped or failed turn never gets the green tick.

## 3. Start card and footer

- Start card: version, model, folder, git branch, the last session in this
  folder with how to continue it, three things to try.
- Footer: `▰▰▰▱▱ 58%` context bar, amber near compaction.

## 4. Tool-call text protocol

- `<tool_call>` followed by stray tags (`<br>`) before its `{` is a call.
- `<tool_call>` directly before a native `<invoke>` is dropped, not printed.
- A `<tool_call> … </tool_call>` pair on lines of its own that still can't be
  read goes back to the model as `invalid_tool_call`. Mentions in backticks,
  code blocks and running prose stay text.

## 5. README

New screenshots of the start card, palette, permission prompt and a grouped
turn; the demo recorded again if it shows the old look.

## Result (2026-12-30, v1.3.20)

Built as planned. Also fixed on the way, found while testing with a real model:

- A failed `run_validation`, `git_status` or `git_diff` told the model only
  "failed"; `ToolResult::text()` now gives it the output.
- Rows of the `/` and `@` panels take clicks in the dashboard (`panel_area`,
  `panel_rows`, set when drawn).

Tested on Linux (WSL): all workspace tests, clippy with and without default
features, and by hand in tmux — inline and dashboard, 46 to 150 columns, dark
and light. Windows and macOS are covered by CI only.
