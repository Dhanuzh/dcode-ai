# Get dcode-ai listed where agent users already look (2026-12-20)

## Why

Research on 2026-12-20 (herdr 56k stars, claurst 10.4k) showed that the
growth of a new agent comes from where people already browse, not from
features. dcode-ai already has the two integrations that would put it in
such places, but it is **listed in neither**:

| Directory | dcode-ai support | Listed? |
|---|---|---|
| ACP registry (`agentclientprotocol/registry`, read by Zed, JetBrains and other editors' "add agent" lists; 50+ agents incl. codex-acp, opencode, goose, vtcode, kimi, qwen-code) | `dcode-ai acp` (`crates/cli/src/acp_server.rs`) | No |
| herdr's agent page ("Supported by the agent itself": Command Code, Crush, Kiro CLI, Muse Code, Prime Agent) | `crates/cli/src/herdr.rs`: `pane report-agent` with `--state`, `--seq`, `--agent-session-id` and resume argv, `pane release-agent` on exit; matches herdr 0.9.5 docs | No |

## Phase 1: ACP registry (code + one PR)

The registry has two hard rules dcode-ai does not meet yet:

1. **An auth method.** `initialize` returns `"authMethods": []`. The
   registry needs Agent Auth or Terminal Auth. Terminal Auth fits:
   `dcode-ai login` already is the interactive sign-in (picker for
   Claude, Copilot, Codex, OpenRouter, local).
   - `initialize`: `"authMethods": [{"id": "dcode-ai-login", "name":
     "Sign in", "description": "Claude, GitHub Copilot, ChatGPT,
     OpenRouter or a local model", "type": "terminal", "args":
     ["login"]}]`.
   - `session/new` (and `session/load`) with no ready provider: return
     the ACP auth-required error (`-32000`, with the auth methods) instead
     of failing later on the first prompt. Readiness = the same check
     `default_provider_ready` in `main.rs` uses (move it somewhere `acp_server`
     can call it).
   - `authenticate`: re-check readiness; ok if ready, else the same
     auth-required error.
   - Tests: initialize lists the method; session/new without sign-in
     returns -32000; with a provider it returns a session.
2. **An icon.** `docs/assets/acp-icon.svg`: 16×16, monochrome, only
   `fill="currentColor"` / `fill="none"`.

Then the listing:

3. `scripts/acp-registry.sh <version>` writes `dcode-ai/agent.json` from
   the release: id `dcode-ai`, name "dcode-ai", description (one line,
   leads with parallel agents + sign-in with your own plan), repository,
   website `https://dcodes.site`, license MIT + `license_url`,
   `distribution.binary` for `darwin-aarch64`, `darwin-x86_64`,
   `linux-aarch64`, `linux-x86_64`, `windows-x86_64` pointing at the
   v`<version>` archives, each with `sha256` read from the published
   `.sha256` asset, `cmd` `./dcode-ai` (`dcode-ai.exe` on Windows; the
   archives hold the bare binary, see `release.yml` lines 127/137), `args`
   `["acp"]`.
4. Release 1.3.13 with phase 1's code.
5. **PR to `agentclientprotocol/registry`** from the user's GitHub account
   (fork, add `dcode-ai/agent.json` + `dcode-ai/icon.svg`). Outward-facing:
   only with the user's go-ahead. Registry CI validates the schema.
6. Later releases: re-run the script and open a version-bump PR (or ask
   whether the registry auto-updates; several entries pin versions).

Check before the PR: Zed (or another ACP client) installs dcode-ai from
the manifest, sign-in runs `dcode-ai login`, a prompt works. The user
tests in Zed if they have it; otherwise a scripted JSON-RPC session over
stdio covers initialize → auth-required → login → session/new → prompt.

## Phase 2: herdr's agent page (no code, one Discussion)

herdr **closes unsolicited pull requests automatically**
(`CONTRIBUTING.md`: only maintainers and `.github/APPROVED_CONTRIBUTORS`).
Feature and listing requests go to **GitHub Discussions**. So:

- Re-verify the integration against herdr's current release (state
  changes, blocked on approval prompts, resume after restart, release on
  exit) in a real herdr session — the user runs it, since it needs herdr
  installed.
- The user opens one short Discussion: "dcode-ai reports its state
  through `pane report-agent` (working/blocked/idle, `--seq`, resume
  argv, `release-agent`); could it be added to *Supported by the agent
  itself*?" with a link to `crates/cli/src/herdr.rs` and a GIF of the
  sidebar. No patch, no root-cause text (their rules).
- Never open a PR there.

## Phase 3: headless parity (code, later)

claurst ships these and dcode-ai does not (`run` has `--prompt`,
`--stream human|ndjson|off`, `--json`, `--model`, `--safe`,
`--permission-mode`):

- `--json-schema <file>`: structured final answer, validated, exit code
  on mismatch.
- `--input-format stream-json`: user messages on stdin as NDJSON.
- `--resume <id>` / `--continue` on `run`.
- `run --bestof N`: the spawner from scripts (the pitch below).

## Phase 4: pitch

README and launch posts lead with the thing neither herdr nor claurst
does: `/bestof 3` — three agents race in isolated worktrees, you keep the
best diff. herdr only shows agents; it does not pick between them.

## Not doing

- An npm wrapper (`npx dcode-ai`): it would need Node; AGENTS.md says
  Rust-native only. The registry's binary distribution needs none.
- Copying anything from claurst: it was built from a spec of Claude
  Code's leaked source.

## Progress

- [x] Phase 1 code (auth method + legacy `_meta.terminal-auth`, auth-required on session/new|load, `authenticate` re-check, icon `docs/assets/acp-icon.svg`, `scripts/acp-registry.sh`, LICENSE file — the repo had none). Registry CI runs `initialize` and checks the auth type; it bumps versions hourly by itself, so no bump PRs.
- [x] Release 1.3.13 (published binary verified against the registry validator's initialize)
- [x] Registry PR: agentclientprotocol/registry#896 (opened 2026-12-20 from Dhanuzh/registry)
- [ ] herdr check in a real session (user)
- [ ] herdr Discussion (user)
- [x] Phase 3: `--json-schema`, `--input-format stream-json`, `-p -c/-r`, `-p --bestof N [--bestof-models] [--bestof-merge]` (`crates/cli/src/headless.rs`); first three checked live on OpenRouter, bestof by unit tests
- [x] Phase 4: README header leads with `/bestof`
