# wait_for_port, TUI polish, housekeeping — 2026-12-10

## 1. `wait_for_port` tool (core)
The agent opened `https://localhost:4321/...` before the dev server was up
and wasted a browser sub-agent on "Cannot GET". A read-only tool that waits
until something answers.

- Input: `port` (required), `host` (default `127.0.0.1`), `path` (optional:
  also wait for an HTTP answer, status < 500, `https` when `tls: true`; self-
  signed certs accepted for local hosts only), `timeout_secs` (default 60,
  max 300).
- Polls every 250 ms (TCP connect, then the HTTP GET when `path` is given).
- Success: `port 4321 is up after 3.2s (HTTP 200 for /)`. Timeout: an error
  naming what was last seen (refused / HTTP 502 / TLS error) and a hint to
  check the server's output (`run_background` logs).
- Only local hosts (`localhost`, `127.0.0.1`, `::1`, `0.0.0.0`): it is a
  readiness check, not a network scanner.
- Read-only: no approval, runs concurrently, `W Wait · port 4321` in the UI.
- Browser tool description and `browser_task` prompt: wait for a local dev
  server with `wait_for_port` before navigating.

## 2. TUI polish (cli)
- **Remap `Alt+T` / `Alt+W`**: `terminal` and `close_pane` join the
  remappable actions in `[ui] keymap` (`translate_key` rewrites them to the
  defaults, so the handlers stay as they are).
- **Sub-agent view: collapse and jump.** In the view, `t` hides / shows tool
  lines, `]` / `[` jump to the next / previous message (user or reply).
  Footer hint lists them.
- **Queue editing.** The "after this turn" rows: `Ctrl+Backspace`/`Alt+Del`
  … kept simple: `↑` on an empty composer already edits the last; add
  `/queue` — lists queued messages; `/queue drop <n>` removes one,
  `/queue clear` empties it; runs mid-turn (UI only).
- **Hidden terminal exits**: when the hidden shell ends, a toast "Hidden
  terminal exited (code N) · Alt+T starts a new one" once.

## 3. Housekeeping
- `hardening.rs`: `mut` unused on Windows — `#[cfg_attr(not(unix),
  allow(unused_mut))]`.
- Windows CI already runs on pushes to every branch and on pull requests;
  v1.3.6 only broke because the release went straight to `main` without a
  local clippy. No workflow change: release from a branch / PR, or run
  clippy first.
- Commit the Alt+T / Alt+W change with the above.
