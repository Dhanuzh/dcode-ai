# Search, auto-routing cost, local text tools — 2026-12-07

Asked by the user: items 5, 6, 7, 9, 11, 13, 15 of the follow-up list.

## Housekeeping (5, 6, 7)

- **5.** `cli/src/tui/app/snapshots/dcode_ai__*.snap` (7 files) are from
  the crate's old name; insta reads `dcode_ai_cli__*`. Delete them.
- **6.** Re-measure the release binary without speech and p2p
  (`--no-default-features`); record next to the other sizes.
- **7.** `a_session_outlives_its_terminal` (`cli/tests/tui_pty.rs`) sleeps
  a fixed 500 ms after the terminal closes, then expects `bg list` to show
  the session. Under load the host hasn't re-listed yet ("Connection
  refused"). Poll `bg list` (up to 15 s, like the end of the same test)
  instead of sleeping.

## Search

### 9. `/` inside the full transcript view
`transcript_overlay.rs` has `n`/`N` only after a `Ctrl+F` jump. Add a
search line at the bottom: `/` opens it, typing filters live (highlight +
count), Enter keeps the query and jumps to the first match at or below the
top row, Esc clears it. `n`/`N` then move between matches. Same
`transcript_find` field, so `Ctrl+F` and `/` share one query.

### 13. Click a result; jump in place in the dashboard
- **Click:** the `Ctrl+F` box records where its result rows were drawn
  (`find_hits: Option<(Rect, first_index)>`, like `dash_hits`); a left
  click on a row selects that match and jumps. Works wherever mouse capture
  is on (the dashboard; inline with `mouse_capture`).
- **Dashboard:** `jump_to_transcript_match` no longer opens the full-screen
  view there. It sets `transcript_jump` / `transcript_find`; the frame turns
  the block into a row (`render_blocks_range(0, b)` at the cache's width),
  scrolls the pane to put the match a third of the way down, stops
  following the tail, and highlights the query. The highlight clears on
  the next message sent or Esc on an empty prompt.
- Inline mode keeps opening the full transcript (finished messages are in
  the terminal's scrollback, which dcode-ai can't scroll).

### 11. Search past sessions
`/resume` already searches what past sessions said (`SessionPickerEntry::
search`, content loaded in the background). Missing pieces:
- **From `Ctrl+F`:** `Ctrl+S` in the find box hands the query to the
  `/resume` picker (opened with it typed in). The box hint says so, and
  says it when the query has no matches here.
- **Land on the match:** resuming a session picked by a content match opens
  the conversation with `transcript_find` set to the query (dashboard:
  scrolled to it; inline: the transcript view at it).
- **CLI:** `dcode-ai sessions --search` claims "content" but only matches
  id, name, summary and model. Make it search the conversation too (the
  picker's `session_search_text`, moved to a shared function) and print a
  snippet; `--json` gets a `match` field.

## 15. Auto routing and local models

### `/cost` for `model = "auto"`
Found: with auto routing the cost tracker is priced as the **strong**
model for every token (`supervisor/mod.rs:575`), so cheap-model turns are
over-counted and the savings are invisible; `usage.jsonl` records the
model as `auto`.
- `CostTracker` gets a per-request price: the agent records each request's
  tokens under the model it went to (`current_model()`), adding to
  `routed_usd` (what was spent) and `strong_usd` (the same tokens at the
  strong model's price).
- `TurnUsage` records the routed model actually used and
  `saved_usd = strong_usd − routed_usd` (skipped when 0; old lines load).
- `/cost` adds: `Auto routing: 41 of 60 turns on <cheap> — saved ~$3.20
  (vs <strong> for everything)`. Tests for the sum and the line.

### Text tool calls for local models without native tools
Found: a local model without tool support fails with "`gemma` can't call
tools" (`local.rs` `explain`). claude_code already speaks a text protocol
(`<tool_call>{json}</tool_call>`, a splitter that turns it into
`StreamChunk::ToolUse`, tool docs in the system prompt, history rendered
as text).
- Move that protocol (prompt builder, message rendering, splitter, call
  parsing, segment → chunk) out of `claude_code.rs` into
  `provider/text_tools.rs`, unchanged; claude_code uses it from there.
- `[provider.local] tool_calls = "auto" | "native" | "text"` (default
  auto). Auto: try native; on the "does not support tools" answer, retry
  once in text mode and remember that model for the session. Text mode:
  send no `tools`, the tool docs in the system message, assistant calls and
  tool results as text, and run the reply through the splitter.
- Tests: the fallback request has no `tools` and carries the docs; a
  streamed `<tool_call>` comes out as a `ToolUse`; history renders as text.

## Order
5, 7 → 15 cost → 15 local → 9 → 13 → 11 → 6 (release build last).
Then clippy (default and lean), the full tests, README.

## Result (2026-12-07)
- **6** lean release (no speech, no p2p): 43.6 MB (default 55.1, no p2p 45.8).
- **5** 7 stale `dcode_ai__*` snapshots deleted. **7** the PTY test waits
  for `bg list` (up to 15 s) instead of a fixed 500 ms.
- **15 cost:** `CostTracker::bill_to` (the routed model) with
  `routed_usd` / `unrouted_usd`; `TurnUsage.auto` + `saved_usd`; `/cost`
  line "Auto routing: N of M turns on the cheaper model — saved ~$X (P%
  less)". usage.jsonl now names the model that ran, not `auto`.
- **15 local:** protocol moved to `provider/text_tools.rs` (claude_code
  unchanged, its tests pass). `[provider.local] tool_calls`; auto retries
  once in text mode on "does not support tools" and remembers the model.
  Mock-server test covers the refusal, the split `<tool_call>` and the
  remembered second round.
- **9** `/` search line in the transcript view (live highlight and count).
- **13** Dashboard: Enter or a click on a result scrolls the pane to the
  match and highlights it (cleared by the next message). Clicks are
  dashboard-only: inline has no mouse capture by default and draws in a
  viewport whose rows aren't screen rows.
- **11** `Ctrl+S` in the find box → `/resume` searched for the query;
  picking a session found by its content lands on the match after
  resuming. `dcode-ai sessions --search` searches conversations too (words
  in any order) and prints the snippet; `--json` adds `matches`.
