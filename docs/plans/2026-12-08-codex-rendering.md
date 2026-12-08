# Rendering and accessibility from Codex — 2026-12-08

From reading openai/codex (`codex-rs/tui`, `network-proxy`, 0.156.1) next to
dcode-ai. Asked by the user: the five rendering points and the four
features. Already present in dcode-ai, so not rebuilt: per-block wrap cache
(`BLOCK_CACHE`), width-change reflow (purge + re-flush, row-capped).

## 1. Draw only when something changed (`tui/app.rs`)
Today every loop pass draws (40 ms busy, 120 ms idle). Now a pass draws
when: an input event was handled, `transcript_rev` or the new `ui_rev`
changed (`apply_event` bumps it; so does anything that calls
`touch_transcript`), something animates (busy, running tool, connect
modal, a shell pane, a toast), or a heartbeat is due (1 s idle, for clocks
and footer timers). Input bursts coalesce: while more input is already
waiting and the last draw was under 8.3 ms ago (120 fps), handle it first.

## 2. Streamed replies render at line ends (`tui/transcript.rs`)
The streaming reply's complete lines (up to the last `\n`) go through the
Markdown renderer once per new line, cached (`STREAM_CACHE`: the committed
prefix, width, line-number flag → lines). The unfinished last line shows
as plain wrapped text, so a half-written `**bold` doesn't flicker and a
long reply isn't re-parsed every frame.

## 3. Adaptive pacing (`tui/stream_pacing.rs`, pure, tested)
Codex's two gears: Smooth reveals one completed line per tick (~33 ms);
CatchUp reveals everything queued. Enter CatchUp at ≥ 8 queued lines or the
oldest waiting ≥ 120 ms; leave when ≤ 2 lines and < 40 ms, held 250 ms;
no re-entry for 250 ms unless severe (≥ 64 lines or ≥ 300 ms). The end of a
reply shows everything. Off in reduced motion (everything at once).

## 4. Resize during a reply
A width change while a reply streams reflows once more when the turn ends,
so lines flushed during the drag get the final width.

## 5. Wrap reuse
Covered by the block cache and (2).

## 6. Clickable links (OSC 8) in the scrollback
`insert_before` prints every cell in order (no diff), so the opener can sit
in a link's first cell and the closer in its last. After a flush is
rendered, each row is scanned for `https?://…` and for `path:line` /
`path` that exists under the workspace (→ `file://` URL). A match touching
the row's right edge is skipped (it may be wrapped). The live pane is a
diffed buffer and is left alone. `[ui] hyperlinks` (default on; off for
`TERM=dumb`/`linux`).

## 7. Screen readers: reduced motion (`tui/motion.rs`)
`[ui] animations = false`, `/motion [on|off]`, or detected at start (Windows:
`SPI_GETSCREENREADER` or Narrator running; macOS: VoiceOver on; Linux: Orca
running). Reduced: static `●` instead of spinners and the blinking tool
bullet, no shimmer, no pacing; with (1), the screen is only rewritten when
something changed.

## 8. Type while it starts (`cli/src/startup_draft.rs`)
While the session is built (provider, MCP, tools), keys are read in raw mode
into a one-line draft (`› text · starting…`). Enter marks it to send. The
TUI opens with the draft in the prompt, or sends it. Ctrl+C quits. Stopped
before the provider picker opens.

## 9. Network allowlist for sandboxed commands (`runtime/src/net_proxy.rs`)
`[permissions] sandbox_allowed_domains = ["github.com", "*.npmjs.org"]`
(unset = network as today; `[]` = none). With `sandbox_bash`, a local
HTTP/HTTPS proxy (CONNECT and absolute-form HTTP) on 127.0.0.1 allows only
those hosts (403 with the reason otherwise); commands get `HTTP(S)_PROXY`,
`ALL_PROXY`, lower-case too. Enforced: Linux Landlock ABI v4 allows TCP
connect only to the proxy's port (kernels before 6.7: env only, said once);
macOS Seatbelt denies network-outbound except the proxy and unix sockets.

## Order
1, 2, 3, 4 → 6 → 7 → 8 → 9. Tests each; clippy default + lean; suite;
README, CHANGELOG.

## Result (2026-12-08)
All nine done; clippy clean; the full suite passes (`script_child` memory
test is load-sensitive, passes alone). Not cross-compiled for Windows here
(`ring` needs mingw); CI's `check-windows` covers `motion.rs`.
- **1** `app.rs`: `drawn_key` (transcript_rev, ui_rev, size), animating /
  heartbeat (250 ms busy, 1 s idle), `FRAME_INTERVAL` input coalescing;
  `ui_rev` bumped in `apply_event`, `push_block`, `set_busy*`, `show_toast`,
  `touch_transcript`.
- **2–3** `transcript::streaming_lines` + `STREAM_CACHE`;
  `tui/stream_pacing.rs` (`StreamPacer`, `split_shown`), ticked in the loop
  while a reply streams; `None` pacer (tests, other views) shows everything.
- **4** `reflow_after_turn`.
- **6** `tui/hyperlinks.rs`, applied in the scrollback flush only; off on
  `TERM=dumb|linux` and the old Windows console.
- **7** `tui/motion.rs`; `/motion`.
- **8** `cli/src/startup_draft.rs` (termios on Unix: echo/canonical/signals
  off, output processing kept).
- **9** `runtime/src/net_proxy.rs`; Landlock `NetPort` rule verified on this
  kernel (6.18): the proxy port connects, another port is refused.
