# Why nobody is picking up dcode-ai, and what to do about it (2026-12-19)

## Short answer

The engineering isn't wasted. dcode-ai has 183k lines of working Rust, reaches parity with most of Claude Code and Codex (see `2026-12-08-claude-code-gap-analysis.md`), and has features nobody else has. As a **product**, though, it entered the most crowded category in developer tools without a clear reason to switch. Its two headline promises are also the ones experienced readers trust least. More features won't fix that. Trust, focus and proof will.

## What the research found

### 1. The market is saturated, and the winners already own the obvious pitches

| Tool | Stars (approx., Aug–Dec 2026 blogs) | What it owns |
|---|---|---|
| OpenCode | ~200k | open source, any model, **official** Copilot partner |
| Claude Code | ~120–160k | Anthropic's own; the reference UX |
| Codex CLI | ~85–140k | OpenAI's own, Apache-2.0, Rust |
| Gemini CLI | ~105k | Google's free tier |
| Pi | ~100k | **minimal**: small, hackable |
| cmux | HN #2 | **parallel agent sessions** (one focused idea) |

"Open-source Claude Code alternative" is OpenCode's pitch. "Rust" is Codex's. "Small" is Pi's. A new post saying all three is ignored by default.

### 2. The headline sign-ins are the riskiest part (verified in our code)

- **Claude plan through the `claude` binary.** Anthropic's terms limit subscription sign-in to Claude Code and Claude.ai. It started technical blocks in January 2026, and in March 2026 OpenCode removed Claude OAuth after **legal requests** from Anthropic. Anthropic's Agent SDK docs say third parties may not offer claude.ai login without approval. dcode-ai drives the user's own `claude`, which is the same grey zone. Readers who followed that story see "use your Claude plan" and think "my account could get banned".
- **Copilot presents itself as VS Code.** `crates/common/src/config.rs:1332-1334` defaults to `editor_version = "vscode/1.90.0"` and `integration_id = "vscode-chat"`. The device-login client ID's owner is still unknown (memory, 2026-10). GitHub **officially** partners with OpenCode (changelog, 2026-01-16); dcode-ai isn't approved. Anyone who reads `copilot.rs` sees an impersonated client.
- Result: the feature that makes dcode-ai different ("uses what you already pay for") is the one cautious users avoid, and it makes the project look like a ToS risk.

### 3. It looks AI-generated, and Reddit and HN discount that

- 183k lines from one person in about 8 months, one squashed commit, about 90 releases, and long emoji-table READMEs. Readers in 2026 quickly label this pattern "vibe-coded" and stop reading. Coverage of the vibe-coding backlash shows even small style tells (em dashes) trigger it.
- Rust's own project adopted an LLM policy (Aug 2026), which shows how r/rust feels about it.
- The fix isn't hiding AI use. Be open about it, show a human behind the project, and show tests and benchmarks.

### 4. The claims don't match what readers can check

- The README says "small"; `/usr/local/bin/dcode-ai` is **58 MB**.
- "Starts instantly" and "careful with credit" come with no numbers. `docs/benchmarks.md` is 795 bytes, from June.
- There's no Terminal-Bench or SWE-bench score, which is the number the round-ups rank agents by.

### 5. Too many ideas, no single one

Office, voice calls, video recording, a board, dsurf, a dashboard, sub-agents and three providers. A reader can't tell in five seconds what it's *best* at. Pi grew by doing less; cmux by doing one thing.

### 6. Smaller issues

- A different Rust project, `dikaofcx/dcode` ("fast, local-first coding agent in Rust"), shows up in the same search, so the names compete.
- One Reddit post with no traction is normal. One practitioner's Show HN got 2 points and still sent visitors. Launches take several targeted tries, and day 2 to day 12 matter as much as launch day.
- We don't have the Reddit post's link, subreddit or text, so the diagnosis above is general.

## Plan

### Phase 0: decisions only the user can make (blocks phases 1–2)

1. **Claude sign-in:** keep the `claude`-binary backend as default, make it opt-in with a clear warning, or switch the default to `backend = "api"` (Console OAuth via `ant`, which is allowed)? *Recommendation: make it opt-in, with a warning.*
2. **Copilot:** stop sending VS Code identity by default, and apply to GitHub for an official integration (like OpenCode did)? *Recommendation: yes to both. Until approved, send dcode-ai's own `Editor-Version`, and say "unofficial" in the docs.*
3. **API keys / OpenRouter (bring your own key):** this reverses the OAuth-only rule (AGENTS.md). It's the single biggest reach factor and the fully compliant route to Claude. *User's call.*
4. **The wedge:** pick the **one** thing dcode-ai leads with. Options:
   - **A. The spawner:** "Run 5 agents in parallel worktrees, review and merge their diffs, headless or in a dashboard." It fits the AGENTS.md "spawner for heavy tasks" goal and has proof in the market (cmux). Needs `--input-format stream-json`, `--json-schema` and `/race N` (gap analysis 10–11).
   - **B. The visual one:** Agent Office plus narrated `/record` demo videos. Nobody else has these, they're very GIF-able, and they appeal to people who make product demos.
   - **C. The tiny fast one:** a lean build, measured startup, RAM and size. Competes with Pi, so it's a weak wedge on its own.
   *Recommendation: A as the product, B as the eye-catching visual in posts.*

### Phase 1: trust (about 1 week, mostly not code)

- Apply the Phase 0 sign-in decisions. Add a short "Is this allowed?" section to the README that names exactly what each provider path does.
- Measure honestly and publish `docs/benchmarks.md`: binary size (full and `--no-default-features`), cold start, idle RAM, tokens per task against Claude Code and OpenCode. Fix the README claims to match.
- Run Terminal-Bench (or SWE-bench Lite) once on one model and publish the score. *This uses model calls on the user's plan, so it needs a go-ahead.*
- Repo hygiene: issue templates, CONTRIBUTING, 5–10 `good first issue`s, a public roadmap issue. Stop squashing history, and release weekly rather than daily.
- Add an "About" line that names the human: who builds it and why, plus a note on how AI was used (it was built *with* Claude Code and dcode-ai itself; say so plainly).

### Phase 2: focus (1–2 weeks of code, for wedge A)

- `--input-format stream-json` and `--json-schema` (gap analysis 10–11).
- `/race N "<task>"`: N sub-agents in worktrees, side-by-side diff review, merge the best.
- Move the README's "Why" section to that single story. Keep the extras folded (already done in `ecedb3f`).

### Phase 3: show it (the demo GIF)

Tools: `vhs` (Go, MIT) needs `ttyd` and `ffmpeg`. Go is installed; ttyd and ffmpeg aren't.

```bash
go install github.com/charmbracelet/vhs@latest        # → ~/go/bin/vhs
sudo apt install -y ffmpeg                            # needs sudo
# ttyd: static binary from github.com/tsl0922/ttyd/releases (x86_64) → ~/.local/bin/ttyd
```

Draft tape (`docs/assets/demo.tape`). It runs a real session on a small throwaway repo, so it uses a few model requests:

```
Output docs/assets/demo.gif
Set Shell zsh
Set FontSize 16
Set Width 1200
Set Height 700
Set Theme "Catppuccin Mocha"
Set TypingSpeed 40ms
Type "cd /tmp/dcode-demo && dcode-ai" Enter
Sleep 3s
Type "the parse_date test fails, find out why and fix it" Enter
Sleep 45s
Type "/diff" Enter
Sleep 4s
Ctrl+\
Sleep 4s
```

A second GIF for wedge A (`/race 3`) comes after Phase 2. A short Agent Office clip goes in the posts.

### Phase 4: launch again, targeted (after phases 1–3)

- Rewrite the posts (`launch-posts.md` in the scratchpad) around the wedge, with real numbers and the "Is this allowed?" answer up front.
- Order: r/commandline and r/rust first (focus on the architecture, be open about AI use), then Show HN on Tuesday to Thursday, 8–10am US Eastern. Keep the first comment short (long promotional ones get auto-killed). r/LocalLLaMA only with tested local models named.
- Plan the follow-up: a post on day 2, 5 and 12 (one feature or a benchmark each), and reply to every issue the same day.
- Get listed in awesome-coding-agent and the "best CLI agents" round-up articles.

## Not recommended

- More parity features before Phase 1. They don't change the first impression.
- Renaming now. Do it only if the name collision causes real confusion.
- Paid promotion or asking for upvotes. HN penalizes it.

## Progress (2026-12-19)

Decisions taken (user said "do it" to the recommendations): Claude `claude-code` backend opt-in with a warning; Copilot identity names dcode-ai; lead with the spawner. Bring-your-own-key is **not** decided and not started.

Done, not built or tested yet (needs `cargo build` / tests, and a live Copilot check):
- `AnthropicBackend` default → `Api`; warning printed by `login_claude_code` (`crates/common/src/config.rs`, `crates/cli/src/oauth_login.rs`).
- Copilot `editor_version` / `editor_plugin_version` / `user_agent` default to `dcode-ai/<version>`. `integration_id` stays `vscode-chat`, because an unregistered id would likely be rejected. **A live request must confirm that GitHub accepts the new headers before release.** If it doesn't, revert these three defaults.
- README: "Is this allowed?" section, Claude row, measured-speed claim, `/bestof` leads the spawner card. `docs/configuration.md`, CHANGELOG (Unreleased), `docs/benchmarks.md` (58 MB, 5.5 ms start, 13 MB).
- `.github/ISSUE_TEMPLATE/*`, PR template, `CONTRIBUTING.md` (with the AI-use note).

Found during the work:
- The wedge is mostly built already: `/bestof [n] [--models …]` (parallel worktrees, compared, one kept), `/fleet`, and `dcode-ai schema` (gap C9). It was buried at README line ~397. Phase 2 shrinks to `--input-format stream-json`, `--json-schema`, and a headless `run --bestof`.
- The GIF needs no vhs: `dcode-ai replay [id] --gif` renders a session through `agg` (installed to `~/.local/bin/agg`, v1.9.0). Demo repo: the scratchpad `dcode-demo/` (failing `parse_date` test).

Still open: record the GIF; apply to GitHub for an official Copilot integration (only the user can); Terminal-Bench run; Phase 2 code; relaunch posts.

Update (later 2026-12-19): built (release) and tested — `dcode-ai-common` 100/100, `dcode-ai-cli` lib 538/538, clippy clean. A live Copilot request with `dcode-ai/1.3.11` identity headers succeeded (gpt-4.1). `replay` fixed (call/result pairing, markdown, path hiding, agg error); `docs/assets/demo.gif` rendered from a real session and placed at the top of the README. On WSL, agg needs `--font-dir` with a monospace font (Cascadia Mono from `C:\Windows\Fonts`).
