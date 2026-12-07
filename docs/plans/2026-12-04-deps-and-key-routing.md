# Dependencies and key routing — 2026-12-04

Asked by the user (after the Ctrl+F jump fix): items 4, 7, 8, 9, 10, 11, 12
of the improvement list. Four phases, each its own commit; phase D is its
own release.

## Item 9. `crates/web-api` — already done
The folder no longer exists. Only a stale `.gitignore` line
(`crates/web-api/.env`) is left: remove it.

## Phase A — key routing (items 11, 12, 10)

### Found
Which popup owns the keyboard is decided in three places, each with its own
order:
- `tui/app/keys.rs` `handle_key_event`: a chain of ~30 `if g.x_open { … return }`
  blocks (sudo → setup → mcp → plugins → oauth → palette → video → info →
  model → connect → provider → project → branch → … → session picker (1083)
  → pins → sub-agents → find → history search → leader).
- `tui/app.rs` `menu_content_for_state`: palette → info → model → **session**
  → **connect** → find → … (session and connect swapped against keys.rs).
  Its result, `g.menu_content`, is written every frame and read nowhere.
- `tui/render/prompt_box.rs` `active_prompt_box`: a third order for what is
  drawn in the composer's place.
So the popup on screen and the popup taking keys can differ: the class of
"key does nothing" bug behind the Ctrl+F Enter report.

### Change
1. `enum Modal` (in `tui/state/types.rs`) listing every keyboard-owning
   popup, and `TuiSessionState::active_modal() -> Option<Modal>`: the one
   priority order, written once.
2. `handle_key_event` matches on `g.active_modal()` and calls one handler
   per modal; `active_prompt_box` draws from the same value.
3. Delete `menu_content_for_state`, `MenuContent` and `g.menu_content`
   (dead).
4. Item 10: the handlers move out of `keys.rs` into `tui/app/keys/`
   (`find.rs`, `history.rs`, `palette.rs`, `pickers.rs`, `prompts.rs`, …);
   `keys.rs` keeps the global keys. Same for the biggest blocks of
   `app.rs` (event loop vs. scrollback flush) and `state/mod.rs`
   (per-modal `impl` blocks), moved, not rewritten.

### Tests (item 12)
- For every `Modal` variant: open it on a test state, send Esc → the modal
  is closed (or a documented exception, e.g. an approval that needs an
  answer); send Enter → state changed (something was picked/submitted/
  closed), never a silent no-op.
- `active_modal()` with two popups open returns the documented winner,
  and `active_prompt_box` shows that same one.

## Phase B — chrono → jiff (item 4)

### Found
chrono 0.4 in all 5 crates; ~60 files. Uses: `Utc::now` (48),
`Local::now` (40), `DateTime<Utc>` fields in persisted types
(`common/session.rs`, `event.rs`, `board.rs`), `Duration::days/hours`,
`NaiveDate` parse, `from_timestamp`, `parse_from_rfc3339`, `format("%…")`.
Advisory `RUSTSEC-2026-0543` is ignored in `deny.toml`.

### Change
- `jiff` (with `serde`) as a workspace dependency.
- `DateTime<Utc>` → `jiff::Timestamp`; `Local::now()` →
  `jiff::Zoned::now()`; `chrono::Duration` → `jiff::SignedDuration` /
  `Span`; `NaiveDate` → `jiff::civil::Date`; `format` strings → `strftime`
  (same `%` syntax).
- Remove chrono from every `Cargo.toml` and the ignore from `deny.toml`.

### Compatibility (must hold)
Session files, event logs and the board are on disk already. Old files
must load: a test deserializes timestamps as chrono wrote them
(`2026-11-30T12:34:56.123456789Z`, also `+00:00` offsets) into the new
types, and a round-trip test keeps new files readable by the old format.

## Phase C — `p2p` Cargo feature (item 7)

### Found
iroh is used only in `cli/src/p2p.rs` (195 lines). `invite.rs` calls
`p2p::{listen, accept, dial, encode_id, is_id}`, `cmd_team.rs` calls
`p2p::enabled()`. Invites also work over TCP and the relay.

### Change
- `p2p = ["dep:iroh"]` in `crates/cli/Cargo.toml`, in `default` (nothing
  changes for users), `iroh` optional.
- Without the feature, `p2p.rs` is a stub with the same functions:
  `enabled()` false, `listen`/`dial` return "peer-to-peer isn't in this
  build", `is_id` still recognises `p2p-` ids so the error is clear.
- Measure the release binary with and without (record in this file);
  CI builds `--no-default-features` once so the stub keeps compiling.

## Phase D — reqwest 0.12 → 0.13 (item 8) — own release

### Found
reqwest 0.12 in the workspace (`rustls-tls`) and in `core` (`json`,
`stream`, `blocking`), 28 files; iroh pulls 0.13, so two copies ship.

### Change
- Bump to 0.13 everywhere. 0.13's rustls needs a crypto provider installed
  at start (`rustls::crypto::ring::default_provider().install_default()`
  first thing in `main`) and verifies against the OS certificate store
  instead of bundled roots.
- Check: Anthropic, Copilot, Vertex, local (http://localhost), MCP over
  HTTP, plugin downloads, behind a corporate proxy/CA.
- Release note: "HTTPS now trusts the system certificate store" (helps
  corporate CAs; a machine with no CA store installed needs one).

## Order
A → B → C, then release; D as the next release on its own.
Each phase needs `cargo check` / `cargo test` / `cargo clippy` to verify
(dependency and type changes across 60+ files can't be checked by
reading).

## Result (2026-12-07)

### A — key routing
- `Modal` + `TuiSessionState::active_modal()` (`tui/state/modals.rs`): one
  priority order. The key handler dispatches on it (`app/keys.rs` → one
  `match`); `active_prompt_box` and the centered popups in `app/frame.rs`
  draw only that modal. `MenuContent` / `menu_content` / `tui_types.rs`
  deleted (written every frame, read nowhere).
- Changed on purpose: a pending **approval now wins** over any picker
  (keys and screen); it used to be drawn while the picker took the keys.
- Bugs the new test found and fixed: approval **Esc** now denies, as the box
  says ("No, and tell dcode-ai what to do differently (esc)") — it used to
  cancel the whole turn (or arm rewind when idle); **Info** popup closes on
  Enter; **project picker** with no projects closes on Enter.
- Splits: `app/keys.rs` 2,668 → ~2,130 (`app/keys/{prompts,pickers,find}.rs`);
  `state/mod.rs` 2,986 → ~2,000 (`state/modals.rs`); `app.rs` 2,657 → ~1,880
  (inline tests to `app/{approval_parse_tests,editor_open_tests}.rs`, their
  snapshots moved to `app/snapshots/`).
- Tests: `app/modal_tests.rs` — every `Modal` (the `match` in `open` is
  exhaustive, so a new popup must be listed) closes on Esc and acts on Enter;
  approval-over-picker; drawn box == key owner.

### The seven popups that never worked (fixed 2026-12-07)
`app/keys.rs` force-closed seven popups on every key, before their
handlers ran. Now:
- **Sub-agents** (`Ctrl+G` / ↓ on an empty prompt): the agents panel was
  already drawn; only the force-close broke its keyboard focus.
- **Ctrl+R prompt history**, **branch picker** (`/branch`), **permission
  picker**, **Claude sign-in code box**: drawn as prompt boxes in the
  composer's place (`render/prompt_box.rs`). The sign-in code is masked.
  Ctrl+R keeps a copy of the history for drawing
  (`composer_history_search_items`).
- **Pins**: Ctrl+K pinned replies that nothing could show. `Ctrl+X K`
  opens the list; Enter puts a pin back in the prompt (it used to scroll
  the transcript to the top).
- **Provider picker**: removed — nothing opened it (`/provider` opens the
  connect popup); its state, keys, outcome and `TuiCmd` are gone.
- Permission picker reached only 5 of its 6 modes (Auto was missing).
- Tests: every popup that opens is drawn (`every_popup_that_opens_is_drawn`),
  survives an arrow key, closes on Esc and acts on Enter.

### Sizes (release, Linux x86_64)
default 55.1 MB · without `p2p` 45.8 MB (iroh ≈ 9.3 MB) · without speech
and p2p (`--no-default-features`) 43.6 MB (speech ≈ 2.2 MB; 2026-12-07).

### B — chrono → jiff 1.1
- `DateTime<Utc>` → `jiff::Timestamp` everywhere (session, events, board,
  usage, memory). Old files load: test in `common/src/session.rs` (`Z`,
  nanoseconds, `+05:30`).
- `schedule.rs` stores `next_run` / `last_run` as `Timestamp` (was
  `DateTime<Local>`); old `+05:30` values read as the same instant (test).
  Shown in local time (`schedule::local_time`).
- In-memory activity/timeline times are `Timestamp` (Copy); converted to
  local only for display.
- chrono is still in the tree through **reedline**; the `deny.toml` ignore
  stays with an updated note.

### C — `p2p` feature
- `p2p = ["dep:iroh"]`, in `default`. Without it `lib.rs` uses
  `p2p_off.rs`: same functions, `enabled()` false, `listen`/`dial` say the
  build has no peer-to-peer. CI runs clippy on `--no-default-features`.

### D — reqwest 0.13
- One reqwest (0.13.5) in the tree; OpenSSL is gone from it (core used to
  get native-tls from reqwest 0.12's defaults).
- rustls with **ring** (`rustls-no-provider`; the `rustls` feature would add
  aws-lc-rs, a C build). Clients come from `dcode_ai_core::http::{client,
  builder, blocking_client, blocking_builder}`, which install the provider
  once; `clippy.toml` refuses `reqwest::Client::new()` & co. elsewhere.
- Certificates: OS store via rustls-platform-verifier (0.12 here used
  native-tls, also the OS store), so corporate CAs keep working.
- Release note: "HTTPS is now rustls everywhere (no OpenSSL); certificates
  still come from the system store."
