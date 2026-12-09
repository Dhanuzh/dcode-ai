# Claude Code compatibility, sub-agent follow-ups, security, larger items (2026-12-09)

Four groups picked by the user from the gap analysis
(`2026-12-08-claude-code-gap-analysis.md`, local) and the CodeWhale plan
(`2026-12-09-codewhale-ideas.md`). Done phase by phase; each phase ends
green (fmt, clippy `-D warnings`, tests) and gets its own Result note.

## Phase 1 — Claude Code compatibility

### 1a. Instructions (`core/src/instructions.rs`, new; `harness.rs`)

Today: workspace-root `AGENTS.md`, `.dcode-airc`, `.dcode-ai/instructions.md`
and subfolder files (`nested_instructions.rs`). Root `CLAUDE.md` is never
read.

- Load, in order (general → specific): `~/.claude/CLAUDE.md`, then from the
  git root (or the workspace when not in git) down to the workspace: each
  folder's `AGENTS.md`, `CLAUDE.md`, `CLAUDE.local.md`. A file whose text
  equals an earlier one is skipped (a symlinked `CLAUDE.md → AGENTS.md`).
- `@path` imports in those files: `@./x.md`, `@docs/a.md`, `@~/notes.md`;
  relative to the importing file; max depth 5; cycles skipped; not inside
  code fences or inline code; only existing files; 256 KB total cap.
- `/add-dir` folders contribute their `AGENTS.md` / `CLAUDE.md`.
- One section, `Project instructions` with `<file source="…">` blocks (the
  nested-instructions format).

### 1b. Hooks (`core/src/hooks.rs`, `common/src/config.rs`, `common/src/claude_settings.rs` new)

- **Load Claude Code settings hooks:** `~/.claude/settings.json`,
  `<ws>/.claude/settings.json`, `<ws>/.claude/settings.local.json`, same
  parser as plugin `hooks.json` (shared function). Origin `claude:<file>`.
- **Regex matchers:** a matcher is a regex anchored on the whole name
  (`^(?:…)$`); `Edit|Write`, `mcp__.*` work; a plain word still matches
  exactly. Claude tool names match our tools (`Edit` ↔ `edit_file`): the
  matcher is tried on both names. Invalid regex → literal compare.
- **Per-hook `timeout`** (seconds, Claude's field) instead of a fixed 60 s.
- **Env:** `CLAUDE_PROJECT_DIR` and `DCODE_PROJECT_DIR` (workspace),
  `CLAUDE_SESSION_ID`.
- **Exit codes by event (Claude's contract):** exit 2 blocks on
  `PreToolUse`, `UserPromptSubmit`, `Stop`, `SubagentStop`,
  `PermissionRequest`; stderr is the reason. Other non-zero exits are
  warnings. dcode-ai's own `blocking = true` keeps "any non-zero blocks".
- **JSON output** on stdout (exit 0), parsed into `HookOutcome`:
  `continue: false` + `stopReason`; `decision: "block"` + `reason`;
  `hookSpecificOutput.permissionDecision` (`allow` / `deny` / `ask`) +
  `permissionDecisionReason`; `hookSpecificOutput.updatedInput` (PreToolUse);
  `hookSpecificOutput.additionalContext` (UserPromptSubmit, SessionStart,
  PostToolUse) and `systemMessage` (shown to the user); `suppressOutput`.
  Plain stdout on UserPromptSubmit / SessionStart is context too.
- `HookRunner::run` returns `HookOutcome` (merged over hooks: deny wins,
  contexts appended, last `updatedInput` wins). Call sites: PreToolUse
  (deny → tool error; allow → skip the approval prompt; updatedInput →
  replace input), PostToolUse (block → reason appended to the result;
  additionalContext appended), UserPromptSubmit (block; context appended to
  the prompt), Stop (block → one more turn with the reason, max 3 in a row),
  SessionStart (context into the first turn).
- **`Notification` and `PermissionRequest` separate:** new
  `notification` event (fired for `Notice` / push notifications / approval
  waits) and `permission_request` (the approval prompt). TOML
  `approval_requested` stays as an alias of `permission_request`.

## Phase 2 — Sub-agent follow-ups

- **Live view:** the view modal refreshes from the row's live log and the
  child's saved messages each second while open (`TuiCmd::ViewSubagent`
  re-issued by a tick when `info_modal_title` starts with `sub-agent`).
- **Diff in the view:** worktree sub-agents show `git diff --stat` of their
  branch vs base, with `m` merge / `d` discard (existing SubagentChanges
  flow).
- **`/back` after any resume:** `ResumeSession` from the picker into a
  session with a parent pushes the previous session too.

## Phase 3 — Security (from the CodeWhale plan, batch 1)

1. Sandbox deny-read of secrets (`~/.ssh`, `.aws`, `.gnupg`, `.kube`,
   `.docker/config.json`, `.netrc`, `.npmrc`, `.pypirc`, `.config/gcloud`,
   `.config/gh`, dcode tokens, `.env*` but not `.env.example|sample|template`);
   `[sandbox] deny_read`; read_file / search tools refuse them too.
2. Process hardening: `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`; opt-out
   `DCODE_AI_NO_HARDENING`.
3. Syntax check after edits (tree-sitter, ≤3 MB, languages already linked).
4. Large tool output spilled to a file + `retrieve_tool_result`; a
   `context_archive` tool reading `archived_history(epoch)`.
5. `dcode-ai sessions scrub-secrets` (+ doctor hint).

## Phase 4 — Larger items

1. Sandbox modes (`read-only` / `workspace-write` / `full`), network off in
   sandbox with a domain allow-list, retry-unsandboxed with approval.
2. Prefix rules for commands (`[[rules]] prefix, decision, reason,
   match / not_match` examples checked at load).
3. `/import` from Cursor (`.cursorrules`, `.cursor/rules/*.mdc`), Codex
   (`AGENTS.md`, `~/.codex/config.toml` MCP), Gemini (`GEMINI.md`).
4. OTLP export (traces + token/cost metrics) behind a feature/config.
5. JSON Schema for `AgentEvent` and IPC frames (`dcode-ai schema`).

## Result

- **Phase 1** (Claude Code compatibility): done. `core/instructions.rs`
  (CLAUDE.md discovery + `@imports`); hooks rewritten to Claude's contract
  (`core/hooks.rs`, settings.json hooks, regex matchers, JSON output,
  PermissionRequest / Notification, Stop-hook re-entry, timeouts,
  parallel). Fixed: PostToolUse matchers never fired; plugin exit 1
  blocked.
- **Phase 2** (sub-agent follow-ups): done. Live sub-agent view with
  worktree changes and `m` merge; `/back` after any resume.
- **Phase 3** (security): done.
  - 3.1 `common/secret_paths.rs` + `SandboxPlan` (Landlock allow-around,
    Seatbelt deny). Landlock can't cut a file out of a writable folder, so a
    workspace `.env` stays readable there; covered by 3.1b.
  - 3.1b approval asks for credential reads (file tools and shell commands
    naming one).
  - 3.2 `cli/hardening.rs` (`PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`).
  - 3.3 `core/syntax_check.rs`: Rust-native parsers (`syn`, serde
    JSON/TOML/YAML) instead of tree-sitter (C grammars); only files that
    parsed before the edit are checked.
  - 3.4 spill already existed (`.dcode-ai/tool-output/`, read with
    `read_file` ranges, so no separate `retrieve_tool_result`); added
    `context_archive` over the compaction archives.
  - 3.5 `runtime/secret_scrub.rs`, `sessions --scrub-secrets`, `/doctor`
    check + fix.
- **Phase 4**: done.
  1. `sandbox_mode` off / read-only / workspace-write; `unsandboxed: true`
     retry always asks; sandbox-denial hint.
  2. `common/command_rules.rs`: `[[rules]]` prefix rules with checked
     examples, per-part evaluation of compound commands.
  3. `cli/import.rs`: `/import` (preview) and `/import apply`.
  4. `runtime/otlp.rs`: OTLP/HTTP JSON via reqwest (no tonic / prost);
     turn spans + token/cost metrics.
  5. `schemars` derives on `event.rs`; `dcode-ai schema`.
