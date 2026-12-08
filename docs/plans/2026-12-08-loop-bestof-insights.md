# Loop, best of N, next-prompt suggestions, insights — 2026-12-08

Second batch of the day, picked by the user: 17–23. Released together with
the first batch (`2026-12-08-cli-parity-batch.md`) as v1.3.0.

## 17. `/loop [interval] <prompt>`
Rerun a prompt inside the session. `Repl` gets `loop_task: Option<LoopTask>`
(`prompt`, `every: Option<Duration>`, `next_at`, `runs`). Ticked in the TUI's
idle section after `/goal` (same rule: nothing queued, no approval or
question waiting, not busy).
- `/loop 5m check CI` — fixed interval (`30s`, `5m`, `1h`, `90` = seconds;
  min 30 s, max 24 h).
- `/loop check CI` — self-paced: the prompt carries a note asking the model
  to end with `next check: <duration>` or `loop done`; the reply is parsed
  (default 10 min when it says nothing, clamped 1 min–1 h).
- `/loop` shows it, `/loop stop` ends it; a failed or cancelled turn pauses
  nothing but is counted; the loop stops after 50 runs.
- Footer label "↻ loop · next 4m" (in the same slot as the goal label).

## 18. Best of N — `/bestof [n] [--models a,b,c] <task>`
A preset prompt like `/fleet`: the head agent starts n (2–4, default 2)
background sub-agents, each in its own worktree, each doing the **whole**
task independently, waits for all, compares their diffs (`git diff
<base>...<branch>`), runs the checks in each worktree, and presents a short
comparison with a recommendation; it asks the user which to keep
(`ask_user_question`), merges that branch, and leaves the others.
- `spawn_subagent` gets an optional `model` parameter (alias or id) so the
  attempts can use different models; it wins over `[model] subagent_model`
  but not over an agent file's own model. Plumbed `SpawnRequest.model` →
  `ChildSessionConfig.model` → `child_mode_and_model`.

## 19. Suggested next prompt
After a turn that ended normally, a cheap model (`btw::small_model`) guesses
the user's next message (≤ 12 words, or nothing). The answer comes back as
`TuiCmd::PromptSuggestion`; shown dimmed after the cursor in an empty
composer; Tab takes it (Enter does not send it). Cleared on any typing,
on submit and when a turn starts. `[ui] prompt_suggestions = true` (default
on); off in the lean build only if the config says so. Skipped when the turn
asked the user a question or the session is `--safe`.

## 20. `/insights`
From this workspace's `*.events.jsonl` (all sessions, or `/insights session`
for this one): per tool — calls, failures (%), median and slowest duration
(paired `ToolCallStarted`/`ToolCallCompleted` by `call_id`, from the
envelope timestamps); totals: sessions, turns, tool calls, approvals asked
and denied, errors; plus the existing cost-by-model and cache-hit lines from
the usage log. `runtime/src/insights.rs` (pure, tested); shown in the info
modal.

## 21. Math `\(…\)` and `\[…\]`
pulldown-cmark only knows `$`. Before parsing, rewrite `\(…\)` → `$…$` and
`\[…\]` → `$$…$$` outside code spans and fenced blocks (a small scanner in
`markdown.rs`).

## 22. Esc take-back restores images
`take_images_for_message` keeps a copy of what it took (`last_sent_images`);
`take_back_prompt` puts them back in `staged_image_attachments` when the
text goes back into the prompt.

## 23. Tab values
`/mcp reconnect <server>` (new text subcommand, same as the panel's
Reconnect) and `/agents <name>` (new: shows that agent's file — model,
tools, mode, path, the start of its instructions). `slash_values` takes the
workspace to list agent names.

## Order
21, 22, 23 (small) → 20 → 17 → 19 → 18. Tests each; clippy default + lean;
the full suite; README, CHANGELOG; release v1.3.0.

## Result (2026-12-08)
All seven done; clippy clean (default and lean); the full workspace suite passes.
- **17** `cli/src/loop_task.rs` (parse, pacing, label; tested) + `Repl::{cmd_loop,
  tick_loop, loop_after_turn}`; a cancelled run stops the loop; footer `loop_label`.
- **18** `/bestof` preset (`bestof_args`, `bestof_prompt`, tested); `spawn_subagent`
  `model` → `SpawnRequest.model` → `ChildSessionConfig.model`, after an agent file's
  model, before `subagent_model`.
- **19** `btw::suggest_next_prompt` on the small model after each successful turn
  (not during a `/loop`, not `--safe`); `TuiCmd::PromptSuggestion` dropped if another
  turn ran meanwhile; dimmed with a `tab` hint; cleared when a turn starts.
- **20** `runtime/src/insights.rs` (serde_json `Value`, pre-filtered lines, start/end
  paired by `call_id`); usage-log cost lines appended for the workspace view.
- **21** `markdown::tex_delimiters` rewrites `\(…\)`/`\[…\]` outside code.
- **22** `last_sent_images` restored on take-back.
- **23** `/mcp reconnect <server>`, `/agents <name>`; `slash_values` takes the workspace.
