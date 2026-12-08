# Ideas from other CLIs — 2026-12-08

Asked by the user after reading recent release notes of Claude Code,
Codex, opencode and Crush: items 1–6, 11–16. Also ships the `Ctrl+F`
highlight fix (matches split across spans, the picked one in accent).

## 1. `@file#7-20` — attach only those lines
`common/src/mentions.rs`: after the path, accept `#7`, `#7-20`, `#7-`
and `#L7-L20`. The block becomes ```` ```file:path#7-20 ```` with those
lines, numbered, plus "lines 7–20 of 340". An out-of-range start is a
note, not an error. The composer colours the range with the path (same
parser).

## 2. Esc takes back the message
`core/src/agent.rs`: when a run is cancelled in its first request before
any text or tool call (thinking doesn't count), pop the user message
from the conversation and emit a new `AgentEvent::PromptTakenBack { text }`
instead of "Run cancelled". The TUI removes the `User` block and, if the
prompt is empty, puts the text back in it ("Stopped — your message is back
in the prompt"). Attachments: images stay staged only if still on disk;
otherwise the text alone.

## 3. Tab completion for values
Static options already drop down after `/command ` (Tab/Enter picks).
Missing: values that come from the session. New `SlashEntry::Value
{ command, value: String, what: String }`, filled from state each time
it changes: `/model` (recent + configured models, with the current one
marked), `/theme` (theme names), `/mcp` (server names after `test`,
`reconnect`, …), `/effort` (levels). Same filtering as options.

## 4. Click a path → view the file in the dashboard
`LineClickHit::OpenFile` opens the editor today. In the dashboard it opens
a **file view** in the right rail instead: the file with line numbers and
syntax colours (`markdown::Highlighter`), scrolled so the line is a third
down and marked. Keys when the rail has focus: ↑↓/PgUp/PgDn, `e` opens the
editor at that line, Esc closes. Inline (no rail) keeps the editor.

## 5. MCP servers that recover
- Bug: `StdioMcpClient::request` loops forever when the server exits
  (`read_line` → 0 bytes is treated as an empty line). Return "the server
  closed its output (it exited)".
- `McpTool::execute`: on a connection error (anything but a server's
  JSON-RPC `MCP error:` or the tool timeout), drop the client and connect
  again, then retry the call once. A server whose start failed is retried
  too (its failed start was cached for the session). Tools stay listed.
  Notice: "`<server>` reconnected".

## 6. Compaction failures are said
Already shown: "couldn't free enough room; auto-compact paused". Silent
today (tracing only): `supervisor` compaction / idle compaction errors,
the summary request failing (extract used instead) in both supervisor and
mid-turn, and a summary stream that errors part-way (partial summary).
All emit a `Notice`; a partial summary is discarded for the extract.

## 11. `/plugin install <address>` in the session
The installer already takes a folder, `owner/repo`, an https or `git@`
URL, or `name@market`, but only from the shell. In the TUI:
`/plugin install <address> [plugin]` installs in the background, shows what
it adds and **what it runs** (hook commands, MCP server commands) with the
commit it was installed at, then reloads extensions so it works at once.
No signatures exist for git plugins; the commit pin is the integrity
record (`/plugin update` shows old → new commit).

## 12. Copy a code block by keyboard
Exists: a clickable "copy" on each code block header, `/copy code [n]`.
Missing without a mouse: in the full transcript view, `y` copies the code
block nearest the top third of the screen (the header rows carry
`CopyText` hits).

## 13. MCP prompts as commands
Claude Code's "skills from MCP servers". Standard MCP has `prompts/list`
and `prompts/get`: list each server's prompts at startup and show them as
`/server:prompt` in the `/` menu; running one calls `prompts/get` with the
typed arguments (`key=value` or positional, matched to the prompt's
declared arguments) and sends the result as the message.

## 14. Math in replies
Markdown renderer: `$…$`, `\(…\)` inline and `$$…$$`, `\[…\]` display,
rewritten to Unicode (`\alpha`→α, `x^2`→x², `x_i`→xᵢ, `\frac{a}{b}`→a⁄b,
`\sqrt{x}`→√x, `\le`→≤, `\to`→→, `\sum`→∑ …), italic; display math on
its own indented line. Money is not math: `$5 and $10` stays as it is
(opening `$` followed by a non-space, closing `$` preceded by a non-space
and not followed by a digit — pandoc's rule).

## 15. Jump to a session by ID
The command palette: a query that looks like a session id (or 6+ of its
digits) gets a first row "Resume session …" → `/resume <query>` (which
already resolves a unique suffix).

## 16. Keep the cache warm during long tool calls
The keep-warm ping only runs while you're idle. A tool batch (a long
build, tests) running past 4½ minutes since the last request lets the
prompt cache expire. In the agent's tool loop, a third `select!` arm pings
(`provider.keep_warm`, Anthropic API only, at most 3 per batch); its
tokens are added to the cost after the batch.

## Order
6, 5 (small, fixes) → 1 → 2 → 12 → 15 → 3 → 16 → 14 → 4 → 13 → 11.
Each with tests; clippy (default + lean) and the full suite at the end;
README; release v1.3.0.

## Result (2026-12-08)
All twelve done, clippy clean (default and lean), the full workspace suite passes.
- **1** `@file#7-20` / `#7` / `#7-` / `#L7-L20`: the range is part of the mention (composer
  colouring and the transcript's `@path` collapse needed no change); numbered lines
  plus "(lines 7–20 of 340)"; a start past the end is a note.
- **2** Esc before any text or tool call in the first request (thinking aside) pops the
  user message and emits `PromptTakenBack`; the TUI drops the block (re-flushing the
  scrollback if it was printed) and refills an empty prompt. Images are not restored.
- **3** `SlashEntry::Value`: `/models <name>` (current, recent, provider defaults,
  aliases, `auto`; `/models <name>` now switches directly), `/theme <name>`,
  `/mcp test <server>`. `/effort` already had its static levels.
- **4** `FileView` in the dashboard rail (numbered, syntect colours, the line marked
  a third down); ↑↓/PgUp/PgDn/g/G/wheel, `e` editor, Esc closes. Inline keeps the editor.
- **5** Fixed a real hang: a stdio server that exited made `request` spin on EOF until
  the 2-minute tool timeout. Now EOF is an error, and a connection failure resets the
  client and retries the call once ("had dropped; reconnected").
- **6** Notices for: automatic/idle compaction errors, the summary model failing
  (extract used), and a summary stream that broke part-way (partial summary discarded
  mid-turn, it used to be kept).
- **11** `/plugin install <source> [plugin]` in the session, in the background; the
  report lists what it adds, every hook and MCP command it runs, and the commit; then
  extensions reload. `dcode-ai plugin update` prints old → new commit and a GitHub
  compare link. No signature scheme exists for git plugins, so none is checked.
- **12** `y` in the full transcript copies the code block nearest a third down.
- **13** `prompts/list` per server in the background (startup and `/reload`), shown as
  `/server:prompt`; arguments by position or `key=value`, required ones checked;
  `prompts/get` text sent as the message.
- **14** Math used to be dropped entirely (pulldown-cmark's math events fell to `_`).
  Now TeX → Unicode (`tui/math.rs`), inline italic, display on its own indented
  line; `$5 and $10` stays money (pulldown's rule). `\(…\)` is not handled.
- **15** Command palette: a session id, `dcode-ai://session/<id>` or 6+ digits →
  "Resume …"; `/resume` accepts the link form.
- **16** `WarmDuringTools`: during a tool batch a third `select!` arm pings at 4½ min
  after the last request (max 3), with exactly the last request's prompt; costs added
  after the batch. On when `[memory.context] keep_warm` is on and the provider supports it.
