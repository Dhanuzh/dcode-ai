# Sub-agent navigation — view, switch, back (2026-12-09)

## Problem

In the agents panel (↓ on an empty composer / Ctrl+G) **Enter** ran
`TuiCmd::ResumeSession(child)`: the whole runtime swapped to the child
session (`SessionRuntime::resume_in_process`). Nothing remembered where the
user came from, the footer did not say they were inside a sub-agent, and the
hint said `enter open`. Users got stuck in the child with no way back except
the session picker.

Side effects of the swap (item 9, checked in code):

- `resume_in_process` calls `supervisor.finish()` on the parent and aborts the
  event bridge. A parent's **background** sub-agents keep running (their
  tokio tasks are independent), but `deliver()` settles them into the **old**
  registry and sends `BackgroundAgentFinished` to a closed channel — the
  report is lost. Going back resumes the parent from disk with a fresh,
  empty registry.
- Commands sent during a turn wait until the turn ends (turns run inside the
  REPL loop), so a switch pressed while the main agent is busy fires later,
  without warning.

## Changes

1. **Enter = read-only view.** `TuiCmd::ViewSubagent(id)` loads the child's
   saved state (`SessionStore::load`) and opens the info modal: task, status,
   branch/worktree, the conversation (`> user`, `⏺ assistant`,
   `  ⎿ tool(args)`), then the live activity log. Esc closes it — focus is
   back on the main agent. Pure formatter `subagent_view::lines()`, tested.
2. **`r` = switch** to the sub-agent's session (the old Enter). The REPL
   pushes the current session id on `session_back_stack` first.
   **`/back`** pops it (falls back to the session's `parent_session_id`) and
   resumes there. (Esc twice on an empty prompt is rewind, so not Esc.)
3. **Where you are.** After every resume the TUI stores
   `parent_session` (from the session snapshot). Footer shows
   `⎇ sub-agent · /back`; the "Resumed session …" line adds
   `· sub-agent of <parent> · /back to return`.
4. **Hint row:** `↑↓ select · enter view · r switch · i insert · x stop · esc back`.
5. **Rows:** failed agents get a red `✗` and the word `failed`; the step
   column already shows the last tool; branch/worktree go in the view (no
   room in a row).
6. **Hidden rows:** the window already follows the selection; the hint now
   says `↑ N above · ↓ N more` so it reads as a scrolling list.
7. **`i` = insert result.** `TuiCmd::InsertSubagentResult(id)`: the
   registry's `output` if settled, else the child's last assistant message
   from disk, put in the composer as `Sub-agent <id> reported:\n…`.
8. **`/agents running`** opens the same list (bare `/agents` still lists
   agent definitions).
9. **Background agents survive a switch.** Before swapping, the REPL parks
   the old registry in `g.parked_agents` (owner session id + registry +
   reported ids). Each loop tick (`tick_parked_agents`, pure + tested):
   settled records mark their panel row done; when the owner session is the
   current one again, each newly settled record becomes a task notification
   (the same `agent_notification` text) so the parent hears the result.
   `x` also stops agents in parked registries.
10. **Confirm a risky switch.** `r` while the main agent is busy or
    sub-agents are running shows
    `main agent busy · N sub-agents running — r again to switch` (toast,
    3 s window); a second `r` switches. Busy: the switch runs after the
    turn ends (said in the toast).

## Tests

- view formatter: roles, tool calls, live log, truncation.
- panel hint: new keys, above/more counts, failed marker.
- `tick_parked_agents`: running → nothing; settled + owner current →
  one notification, not repeated; owner elsewhere → row marked done, no
  notification; entry dropped once all reported.
- `/back` / `/agents` present in slash entries (existing handler test).

## Result

Shipped in v1.3.4. New `tui/subagent_nav.rs` (view lines, report, park /
tick / stop for parked registries; 6 tests), panel hint + failed marker
(2 new tests), `TuiCmd::{ViewSubagent, SwitchToSubagent,
InsertSubagentResult}`, `/back` and `/agents running` in the REPL loop,
footer `⎇ sub-agent` badge, `parent_session` set at startup and on every
resume, `agents_registry` refreshed after a switch (it kept the old
session's). `/back` is not on Esc: Esc twice on an empty prompt is rewind.
