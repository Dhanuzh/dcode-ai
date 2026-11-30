# Hardening round (2026-11-30)

Picked by the user from the comparison with other CLIs' recent commits
(Crush #4369, Claude Code 2.1.332, Copilot CLI 1.0.117, OpenCode 2.x).

1. **MCP tool names valid everywhere** — `mcp_tool_name(server, tool)`:
   `[A-Za-z0-9_-]`, ≤ 64, long names end in an FNV-1a hash (stable across
   runs). Server prefix through `mcp_tool_prefix` (supervisor filters);
   scripts' `mcp.server.tool()` resolves through `__mcp_name`.
2. **Read tool on special files** — metadata first: FIFO, socket, device,
   directory → an error naming it, no read.
3. **Composer draft across prompts** — `sync_prompt_draft()` sets the draft
   aside when an approval/question opens (checked each tick and before each
   key) and puts it back when none is left and the composer is empty.
4. **Queue on exit** — drain commands sent during the turn first; an exit
   (`TuiCmd::Exit`, `/exit`, `/quit`, `/q`, `/restart`) clears the follow-up
   queue and steering inbox.
5. **Background update: restart now** — updates already install in the
   background; `/restart` exits like `/exit` and re-executes the binary on
   disk with `--resume <id>` (fresh when nothing was said). Unix `exec`
   keeps the terminal and works under `dcode-ai host`; Windows runs it and
   waits.
6. **`crates/web-api`** — removed; its `.env` (real secrets) moved to
   `~/.dcode-ai/backup/web-api.env` (0600), not deleted.

Check: unit tests for 1 and 2; live in tmux: `/restart` fresh and with a
conversation (resumed).
