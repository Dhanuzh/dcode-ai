# Background agents panel (Claude Code parity)

Date: 2026-11-30

## Goal

When the agent starts several sub-agents, the inline TUI should look and work
like Claude Code's:

```
⏺ 5 agents launched (↓ to manage)
  ├ Rust browsers and shells
  ├ Commercial AI agent browsers
  └ Ardia repo deep dive

✻ Waiting for 5 background agents to finish
╭──────────────────────────────────────────╮
│ >                                        │
╰──────────────────────────────────────────╯
  ⏵⏵ auto mode · 5 agents · ↓ to manage           model · ctx
  ◐ Rust browsers and shells   web_search · servo     20s · 50.8k tokens
  ◐ Commercial AI browsers     fetch_url · …          20s · 53.7k tokens
```

## What exists today (read from code)

- `spawn_subagent` with `run_in_background`, `<task-notification>` on finish,
  `agent_output` / `agent_kill` / `send_message` — all work.
- `SubagentRow` (tui/state/types.rs) tracks id, task, phase, detail, running, log.
- **Bug:** Ctrl+G sets `subagent_modal_open`, and keys.rs handles Up/Down/Enter/x
  for it, but nothing draws the modal in the inline view (`MenuContent::SubAgents`
  is never matched). The user sees nothing and keys are swallowed.
- **Dead code:** `widgets/child_activity_overlay.rs` — `render_activity_overlay`
  is never called.
- Each spawn adds a `Sub-agent abc… — task` line and a `↳ abc… · tool · detail`
  line that updates in place, so N parallel agents give 2N scattered lines.
- Child token use is not forwarded to the parent (only tool calls, checkpoints,
  nested spawns, errors are mapped in `map_child_event_for_parent_broadcast`).

## Changes

1. **Token count per agent** (common + runtime)
   - New `AgentEvent::ChildSessionUsage { child_session_id, input_tokens, output_tokens }`.
   - `map_child_event_for_parent_broadcast` maps the child's `CostUpdated`
     (cumulative) to it. No exhaustive `match` on `AgentEvent` exists, so the
     new variant is additive.
2. **Row timing + tokens** (cli state)
   - `SubagentRow` gains `started: Option<Instant>`, `finished: Option<Instant>`,
     `tokens: u64`, `dismissed: bool`; derive `Default`.
   - Spawned → `started = now`; Completed → `finished = now`; Usage → `tokens = in+out`.
   - When a new turn starts, finished rows become `dismissed` (leave the panel,
     stay in Ctrl+G / dashboard history).
3. **Grouped launch block** (cli state + transcript)
   - New `DisplayBlock::AgentsLaunched { agents: Vec<(String, String)> }` (id, task).
   - `ChildSessionSpawned` appends to the newest unflushed `AgentsLaunched` block
     if only spawn tool blocks / agent lines sit after it; else pushes a new one.
   - Replaces the per-spawn `Sub-agent …` line and the `↳` activity lines (the
     panel now shows live activity; the dashboard Agents tab keeps the full log).
   - A finished background `spawn_subagent` tool block (`Agent … started in the
     background`) renders nothing — the group block stands for it.
   - Render: `⏺ N agents launched (↓ to manage)` + `├`/`└` task tree ("background"
     is left out: an explicit `run_in_background: false` spawn joins the group too).
4. **Agents panel under the footer** (new `tui/agents_panel.rs`)
   - Visible while any row is running or not dismissed, or while focused.
   - Row: dot · task · `phase · detail` · `20s · 50.8k tokens`, right-aligned stats.
   - Max 6 rows (+ `+N more`); when focused, the window follows the selection
     and the selected row is highlighted; hint line `↑↓ select · enter open ·
     x stop · esc back`.
   - This *is* the Ctrl+G view (fixes the invisible modal).
5. **Keys**
   - `↓` on an empty composer (not in history, no menu) with the panel visible
     → focus the panel. `↑` on the first row → back to the composer.
   - Existing Ctrl+G / Enter / x / Esc keep working.
6. **Footer + waiting line**
   - Footer left: ` · N agents · ↓ to manage` while agents run.
   - Spinner row when idle but agents run: `✻ Waiting for N background agents to finish`.

## Out of scope

- Agent type label (`general-purpose`): `ChildSessionSpawned` has no agent
  name; add later with the event if wanted.
- Removing `child_activity_overlay.rs` (left as is).

## Tests

- state: usage event sets tokens; spawn/complete set timestamps; spawns group
  into one block; activity no longer adds transcript lines; new turn dismisses
  finished rows.
- agents_panel: lines show task, stats, `+N more`, focused hint.
- transcript: group block renders header + tree; background spawn ToolDone hidden.
- Not built here (per standing instruction); run `cargo test -p dcode-ai-cli` to verify.
