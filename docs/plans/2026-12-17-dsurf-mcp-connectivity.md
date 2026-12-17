# dsurf connectivity + MCP client hardening (2026-12-17)

Goal: make the dsurf browser link fast, honest and self-diagnosing, and bring
dcode-ai's MCP client up to MCP `2025-06-18` with a real message loop.
Everything on the dcode-ai side is forward-compatible: features that need a
newer dsurf are used only when dsurf advertises them in its `hello` reply.

## A. dsurf link (`crates/core/src/dsurf_link.rs`, `browser.rs`)

| # | Change | Notes |
|---|---|---|
| A1 | Connect without blocking status | `link()` keeps a separate connect lock; a `CONNECTING` flag lets `/browser` status answer "waiting for you to allow dcode-ai in dsurf" via `try_lock` instead of hanging up to 130 s. |
| A2 | Remember a refusal | `hello` answered "did not allow"/"declined" sets `DECLINED` for the process. `auto` then uses Chrome without asking again; `dsurf` backend errors with "/browser dsurf to ask again". `/browser dsurf` and `/browser use dsurf` clear it. |
| A3 | Ignore stale `running.json` | Parse `pid`; check the process is alive (`/proc/<pid>` on Linux, `kill -0` on macOS, `tasklist` on Windows and for a Windows dsurf seen from WSL). Result cached per (file, mtime); a failed connect drops the cache entry. |
| A4 | Versions | Parse `version` from `running.json`; send `protocol: 1` in `hello`; read an object reply `{protocol, version, features}` (older dsurf answers a string — still fine). Unknown-method errors mention the dsurf version. |
| A5 | Relay stderr | Pipe it; log lines at debug; keep the last line and add it to connect errors. |
| A6 | `tab.closed` event | Handle `{"method":"tab.closed","params":{"tab":N}}`: drop the route so the page goes dead at once. With feature `tab.closed`, `ensure_page` skips the per-action `tabs.list` poll. |
| A7 | Ordered CDP writes | `DsurfLink::start_request` enqueues synchronously (ordered) and returns the reply receiver; only the waiting is spawned. |
| A8 | Keepalive | With feature `ping`, ping every 15 s (5 s timeout); a missed ping kills the relay and marks the link dead. |
| A9 | Route cleanup | Routes carry a generation; `Page` drop unroutes its own generation only. Routes are cleared when the link dies, which ends each page's event loop and marks it dead. |
| A10 | `/browser doctor` | Backend, every `running.json` (pid alive, version, relay present), relay start + `hello`, `tabs.list`, ping — reports the first failing step. |

## B. MCP client (`crates/core/src/tools/mcp.rs`)

| # | Change | Notes |
|---|---|---|
| B1 | Full input schema | Keep `inputSchema` as a raw value (drop only `$schema`), make sure `type: object` and `properties` exist. Fixes `$defs`/`$ref`, `oneOf`, `additionalProperties`. |
| B2 | Protocol `2025-06-18` | Client offers `2025-06-18`, records the server's answer, sends `MCP-Protocol-Version` on HTTP after init. Results render `structuredContent` when `content` is empty. `mcp serve` answers the client's version when it knows it. |
| B3 | Message loop | Stdio: reader task routes replies by id; answers `ping` and `roots/list` (the workspace); `-32601` for other requests; `notifications/tools/list_changed` marks the server stale; `notifications/message` and `progress` go to tracing. |
| B4 | Concurrent calls | No transport mutex: pending map by id (stdio), per-request state (HTTP). |
| B5 | Cancellation | A request dropped or timed out sends `notifications/cancelled {requestId}`. |
| B6 | Per-server timeouts | `startup_timeout_sec`, `tool_timeout_sec` in config and `.mcp.json` (Codex's names). |
| B7 | Server stderr | Last 40 lines kept; startup failures and "server exited" errors carry the tail. |
| B8 | HTTP | Responses streamed as SSE and read event by event (server requests inside answered by POST); background GET stream for server messages (405 = none); 404 with a session id re-initializes once; DELETE on shutdown. |
| B9 | Pagination | `tools/list`, `prompts/list`, `resources/list` follow `nextCursor`. |
| B10 | Annotations | `readOnlyHint` lets calls run in parallel (never auto-approves: hints are the server's claim); `destructiveHint` makes approval ask in auto/accept-edits. |
| B11 | Resources | Servers advertising `resources` get `mcp__<server>__resources_list` and `mcp__<server>__resource_read` (read-only hints). |
| B12 | list_changed refresh | Before a turn, stale servers are re-listed: removed tools dropped, new ones added (behind `tool_search` once the list was sent). |

## C. dsurf + MCP

- C1: a `.mcp.json` server whose command is `dsurf-mcp` stays (the user's
  choice); while the browser backend can use dsurf, a one-time notice says
  both clients drive dsurf and each rings the doorbell.

## E. Faster browser steps

- E1: `wait_loaded` waits on CDP `Page.frameStartedLoading` /
  `frameStoppedLoading` / `loadEventFired` instead of fixed 250 ms + 300 ms
  sleeps and `readyState` polling (each poll is a round trip; two hops
  through dsurf's relay). Engages only when start/stop events actually
  arrive for the page; otherwise the old polling runs unchanged. A frame
  that never stops loading can't hold a finished page past 2 s.
- E2: `tab.closed` (A6) removes the per-step `tabs.list` round trip.
- E3: ordered fire-and-wait CDP sends (A7) keep commands pipelined.

## D. Needs dsurf changes (separate repo)

1. `hello` replies `{"protocol":1,"version":…,"features":["ping","tab.closed"]}`
   for clients that send `protocol` (keep the string reply for old clients).
2. `ping` method (answered on the connection thread, no UI op).
3. `tab.closed` event for attached tabs.
4. Forward `Page.frameStartedLoading` and `Page.frameStoppedLoading` (add to
   `FORWARDED_EVENTS` in `dsurf-engine-tauri/src/win.rs`, and the Linux/mac
   engine): turns on E1 for dsurf — the biggest speed win there.
5. "Full" control: `Network.*` events are already forwarded once
   `Network.enable` is sent; consider `Fetch`-free read-only extras
   (`Page.frameRequestedNavigation`, `Page.windowOpen` for popups) and
   `Target`-free new-tab following.
6. Remove a stale `running.json` at startup when its pid is gone (dcode-ai
   copes either way).

## Status (2026-12-17)

All dcode-ai items (A1–A10, B1–B12, C1, E1–E3) implemented; not yet
compiled (no build without the user's OK). dsurf items D1–D6 not started.

## Tests (to run when the user OKs a build)

- dsurf_link: parse pid/version; hello reply parsing; declined detection.
- mcp: schema passthrough keeps `$defs`; stdio server that sends `ping` and
  `roots/list` mid-call; concurrent calls; cancelled on timeout;
  pagination; annotations registry; structuredContent rendering.
