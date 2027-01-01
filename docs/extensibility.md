# Extending dcode-ai

dcode-ai reads Claude Code's open file formats, so existing plugins, MCP
configs, skills, commands, agents and hooks work without changes.

- [Plugins and marketplaces](#plugins-and-marketplaces)
- [MCP servers](#mcp-servers)
- [Skills](#skills)
- [Custom commands](#custom-commands)
- [Custom agents](#custom-agents)
- [Hooks](#hooks)
- [Output styles](#output-styles)
- [Status line](#status-line)
- [Language servers](#language-servers)
- [Model routing](#model-routing)
- [Editors (ACP)](#editors-acp)
- [CI](#ci)

## Plugins and marketplaces

A plugin bundles commands, skills, agents, MCP servers, hooks and language
servers in the Claude Code layout:

```text
my-plugin/
├── .claude-plugin/plugin.json   # {"name": "my-plugin", "version": "1.0.0", "description": "…"}
├── commands/**/*.md             # → /my-plugin:<command>
├── skills/<skill>/SKILL.md      # → /my-plugin:<skill>
├── agents/*.md                  # → my-plugin:<agent>
├── .mcp.json                    # ${CLAUDE_PLUGIN_ROOT} expands to the plugin dir
└── hooks/hooks.json
```

**`/plugins`** opens the browser:

| Tab | Keys |
| --- | --- |
| Discover | type to search · `Space` install / uninstall · `Enter` details |
| Installed | `Space` enable / disable · `u` update · `x` `x` uninstall |
| Marketplaces | `a` add · `u` update · `x` `x` remove |
| Errors | problems loading plugins |

Anthropic's public marketplaces are added the first time it opens, once each
(one you remove stays removed): `anthropics/claude-plugins-official`,
`anthropics/claude-plugins-community` (`claude-community`) and
`anthropics/knowledge-work-plugins`. Claude Code's "Anthropic Directory" is the
claude.ai catalog behind your claude.ai sign-in, which dcode-ai does not use. Changes apply to the running session immediately; after
editing `.mcp.json` or hooks by hand, run `/reload`.

```bash
dcode-ai plugin marketplace add anthropics/claude-plugins-official   # owner/repo, git URL or dir
dcode-ai plugin search review
dcode-ai plugin install code-review@claude-plugins-official
dcode-ai plugin install ./my-plugin
dcode-ai plugin list
dcode-ai plugin disable my-plugin        # enable · update [name] · remove
```

Plugins live in `~/.dcode-ai/plugins/`, marketplaces in `~/.dcode-ai/marketplaces/`.
Plugins distributed through npm are not supported (dcode-ai has no Node runtime).

## MCP servers

Servers come from `[[mcp.servers]]` in config and from `.mcp.json` files:

| Scope | File |
| --- | --- |
| local (personal) | `.dcode-ai/mcp.json` |
| project (commit it) | `.mcp.json`, then Copilot's `.copilot/mcp-config.json` |
| user | `~/.dcode-ai/mcp.json` |

On a name clash TOML wins, then local > project > user > plugins. `${VAR}` and
`${VAR:-default}` are expanded. Tools appear as `mcp__<server>__<tool>`.

```bash
dcode-ai mcp add files -- npx -y @modelcontextprotocol/server-filesystem .
dcode-ai mcp add docs --scope project --transport http \
  -H 'Authorization: Bearer ${DOCS_TOKEN}' https://example.com/mcp
dcode-ai mcp list                # name · source · transport
dcode-ai mcp get docs            # secrets masked
dcode-ai mcp remove docs
```

In the TUI, `/mcp` opens the server panel: each server's status
(`✔ connected · N tools`, `! needs sign-in`, `✗ failed`, `○ disabled`). Enter
on a server: **Authenticate**, **Reconnect**, **Sign out**, **Disable**
(remembered for this folder until you enable it again). `/mcp test <name>`
connects and lists its tools. Signed-in servers renew their tokens on their
own, also when another dcode-ai window renewed them first.

**Many tools:** when servers bring more than 6 tools
(`[mcp] tool_search_threshold`, `0` = never), their schemas are not sent with
every request. The model sees their names and loads the ones it needs with
`tool_search` (keywords, or `select:<name>`), like Claude Code's deferred
tools. This keeps big servers from filling the context.

**Signing in to remote servers:** servers that use OAuth (e.g. Atlassian's
`https://mcp.atlassian.com/v2/mcp`) need signing in once: `/mcp` → the server →
**Authenticate** (or `dcode-ai mcp login <name>` in a shell). It opens the
browser and shows the sign-in URL (`c` copies it). If the browser can't reach
`localhost` after you approve (common on WSL), paste the address-bar URL into
the panel. The server connects as soon as you are signed in. The sign-in and the tokens are kept in `~/.dcode-ai/mcp-auth.json`
(owner-only) and refreshed automatically. `dcode-ai mcp logout <name>` forgets
them; `mcp list` shows `[signed in]`. A configured `Authorization` header
always wins. Header values like `${TOKEN}` must be set, or the server reports
which variable is missing.

**Protocol:** dcode-ai speaks MCP `2025-06-18` (older servers keep working).
Tool schemas reach the model whole (`$defs`, `$ref`, `oneOf`, …). Calls to
one server run at the same time; a call that times out or that you
interrupt is cancelled at the server. dcode-ai answers a server's `ping` and
`roots/list` (the workspace), re-lists tools when a server says they changed,
and shows `structuredContent` results. Servers that offer resources get
`mcp__<server>__resources_list` and `mcp__<server>__resource_read`. Tools a
server marks `readOnlyHint` may run in parallel (approval is unchanged);
`destructiveHint` tools always ask. A failing stdio server's last stderr
lines show in its error. Remote servers: answers are read as a stream,
server messages arrive on a background stream, an expired session is
started again, and the session is closed on exit.

**Time limits:** `startup_timeout_sec` (default 30) and `tool_timeout_sec`
(default 300) per server, in `[[mcp.servers]]` or `.mcp.json`. A call whose
server reports progress shows it under the running tool, and its limit counts
from the last report (six hours at most).

**dsurf:** the built-in `browser` tool already drives dsurf (through
`dsurf-mcp --relay`, with full page control). A `dsurf-mcp` server in
`.mcp.json` still loads, with a one-time note that both exist (dsurf asks
once for each).

**dcode-ai as a server:** `dcode-ai mcp serve` exposes dcode-ai's read and
search tools over stdio (`--allow-writes` adds edit tools), for example
`claude mcp add dcode -- dcode-ai mcp serve`.

## Skills

Skills are directories with a `SKILL.md`, found in:

- `.dcode-ai/skills/` and `.claude/skills/` in the workspace
- `.agents/skills/`, `.codex/skills/` and `.copilot/skills/` in the workspace (Codex's and Copilot's places)
- `~/.dcode-ai/skills/`, `~/.claude/skills/`, `~/.agents/skills/`, `~/.codex/skills/` and `~/.copilot/skills/`
- `AGENTS.md` sections and installed plugins

They load on demand through the `invoke_skill` tool or as `/skill-name`.
`dcode-ai skills list|add|remove|update` manages them.

## Custom commands

A Markdown file becomes a slash command: `.dcode-ai/commands/<name>.md` (or
`.claude/commands/`, workspace or user level) runs as `/name`.

```markdown
---
description: Review a file for bugs
model: sonnet
allowed-tools: Bash(git diff:*)
---
Review $ARGUMENTS for correctness bugs. Current diff:
!`git diff`
```

- `$ARGUMENTS` is everything typed after the command; `$1`…`$9` are single words.
- `` !`cmd` `` lines run before sending (when `allowed-tools` permits them or the
  command is read-only) and their output is inlined.
- Tools in `allowed-tools` are pre-approved for that command's turn only.
- Sub-directories namespace commands: `commands/git/log.md` → `/git:log`.

## Custom agents

Sub-agents defined as Markdown in `.dcode-ai/agents/` or `.claude/agents/`
(workspace or user), or in a plugin's `agents/`:

```markdown
---
name: test-runner
description: Runs the test suite and fixes failures. Use after code changes.
tools: Read, Grep, Bash, Edit      # optional; Claude Code or dcode-ai names
model: sonnet                      # optional; omit or `inherit` for the parent's model
---
You are a test specialist. Run the tests, read failures, fix them …
```

`/agents new <what it should do>` writes one for you, like Claude Code's
"Generate with Claude": the model picks a name, a description, the tools it
needs and its instructions, and saves `.dcode-ai/agents/<name>.md` (`--user`
for `~/.dcode-ai/agents/`). Existing agents are never overwritten.

The main agent sees them in `spawn_subagent`; the child runs with only the
listed tools and the body as its instructions. `/agents` lists definitions and
past sub-agent sessions.

## Hooks

```toml
[[hooks.user_prompt_submit]]           # before a prompt reaches the model
command = "./scripts/check-prompt.sh"  # receives {session_id, prompt} on stdin
blocking = true                        # non-zero exit stops the turn; stderr is shown

[[hooks.pre_tool_use]]
matcher = "execute_bash"
command = "./scripts/audit.sh"

[[hooks.stop]]                         # after every turn
command = "notify-send dcode-ai done"
```

Events: `session_start`, `session_end`, `user_prompt_submit`, `pre_tool_use`,
`post_tool_use`, `post_tool_failure`, `permission_request`, `notification`,
`approval_requested`, `pre_compact`, `subagent_start`, `subagent_stop`, `stop`
and more (see configuration). Plugin `hooks/hooks.json` files and Claude
Code's `~/.claude/settings.json`, `.claude/settings.json` and
`.claude/settings.local.json` (`"hooks"`; a folder's only once it is trusted)
map onto these.

Hooks follow Claude Code's contract, so its hooks work unchanged:

- **Input:** the event JSON on stdin, with Claude's fields too
  (`hook_event_name`, `tool_name` as Claude names it — `Bash`, `Edit` —,
  `tool_input`, `tool_response`, `cwd`, `stop_hook_active`). Hooks run in the
  workspace with `CLAUDE_PROJECT_DIR` and `DCODE_PROJECT_DIR` set.
- **Matchers** are regexes over the whole tool name, tried on dcode-ai's name
  and Claude's: `Edit|Write`, `mcp__github__.*`, `Bash`.
- **Exit 2 blocks** (stderr is the reason): a tool call (PreToolUse), a
  prompt, the end of a turn (Stop: the agent keeps going, up to 3 times), a
  permission request. Other non-zero exits are warnings — unless the hook
  says `blocking = true`, then any failure blocks.
- **JSON on stdout** (exit 0): `decision: "block"` + `reason`;
  `continue: false` + `stopReason`; `systemMessage`;
  `hookSpecificOutput.permissionDecision` `allow` (skips the prompt; a
  policy deny still wins) / `deny` / `ask` + `permissionDecisionReason`;
  `hookSpecificOutput.updatedInput` (rewrites the tool input);
  `hookSpecificOutput.additionalContext` (added for the model on prompt,
  session-start and after-tool hooks). Plain stdout of a prompt or
  session-start hook is context too.
- **`timeout`** per hook in seconds (default 60). Hooks of one event run in
  parallel.

## Output styles

`/output-style` switches how replies are written: **Default**, **Explanatory**
(adds `★ Insight` notes about choices and patterns) or **Learning** (hands
small pieces of code to you with `TODO(human)`). Custom styles are Markdown
files in `output-styles/` under `.dcode-ai/` or `.claude/` (project or home):

```markdown
---
name: Reviewer
description: Findings first, one line each
---
Answer like a senior code reviewer …
```

The choice is saved in `[ui] output_style`.

## Status line

```toml
[ui]
statusline_command = "~/.dcode-ai/statusline.sh"
```

The command gets session JSON on stdin (model, cwd, permission mode, tokens,
cost) every second; its first output line replaces the right side of the footer.

## Language servers

`code_intel` (definitions, references, symbols, diagnostics) picks the server
for the project's dominant language, preferring ones that are installed:
`rust-analyzer`, `typescript-language-server`, `pyright-langserver`, `gopls`,
`clangd`. Add more in `.lsp.json`, `~/.dcode-ai/lsp.json` or a plugin's
`lspServers`:

```json
{ "lspServers": {
    "ruby": { "command": "ruby-lsp", "args": ["--stdio"],
              "extensionToLanguage": { ".rb": "ruby" } } } }
```

Without a server it falls back to a fast local index.

## Model routing

```toml
[model]
compact_model = "haiku"      # conversation summaries
subagent_model = "sonnet"    # sub-agents without their own `model:`
fallback_models = ["claude-sonnet-5", "gpt-5"]  # tried in order when the model is overloaded or unavailable

[session]
max_cost_usd = 5.0           # stop at $5 estimated spend (0 = off)
```

## Editors (ACP)

`dcode-ai acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com)
over stdio: streamed replies and thinking, tool calls with results, the plan,
approvals as the editor's permission prompts, reopening saved sessions
(`session/load`) and image prompts. In Zed's `settings.json`:

```json
"agent_servers": {
  "dcode-ai": { "command": "dcode-ai", "args": ["acp"] }
}
```

When the editor offers them (`clientCapabilities`), dcode-ai reads and writes
files through the editor (`fs/read_text_file`, `fs/write_text_file`) — so it
sees unsaved changes and the editor tracks its edits — and runs shell commands
in editor terminals (`terminal/*`), shown live in the tool call. If an editor
request fails it falls back to the disk and its own shell.

Sign-in is ACP **terminal auth**: `initialize` lists one auth method that runs
`dcode-ai login` (the same picker as in the terminal). Until a provider is
signed in, `session/new` and `session/load` answer `-32000` ("Authentication
required"), so the editor offers the sign-in instead of failing on the first
prompt; `authenticate` checks again afterwards. A local model needs none.

The entry for the [ACP registry](https://github.com/agentclientprotocol/registry)
(which editors read for their "add agent" lists) is generated from a published
release with `scripts/acp-registry.sh <version>`.

`ask_question` reaches the editor as a `session/request_permission` request,
one option per choice, with the full question (free text, several choices,
the suggested answer) under `_meta.dcode.question`; the editor can answer with
`_meta.dcode.text` or `_meta.dcode.optionIds`, and cancelling picks the
suggested answer. Editors that set `clientCapabilities._meta.dcode.usage`
also get running token and cost totals as `usage_update` session updates.

## CI

```bash
dcode-ai ci --prompt "Review this PR for bugs"                     # read-only
dcode-ai ci --prompt-file task.md --allow-writes --max-cost 2      # edits; --allow-shell adds commands
```

Prints a JSON result (`status`, `output`, `changed_files`, tokens, cost), appends
a Markdown summary to `$GITHUB_STEP_SUMMARY`, and exits `0` completed, `1`
failed, `2` budget reached. As a GitHub Action:

```yaml
- uses: Dhanuzh/dcode-ai@main
  with:
    prompt: "Fix the failing test in tests/auth.rs"
    copilot-token: ${{ secrets.COPILOT_GITHUB_TOKEN }}
    allow-writes: true
    max-cost: "1.50"
```

With OpenRouter instead: `provider: openrouter` and `openrouter-key:`.
`unattended: true` refuses what needs approval and goes on.

### Ask it on GitHub (`dcode-ai github-bot`)

```bash
dcode-ai github-bot                       # writes .github/workflows/dcode-ai.yml
gh secret set COPILOT_GITHUB_TOKEN        # the model (or OpenRouter: see the file)
```

Commit the file to the default branch and allow GitHub Actions to create pull
requests (Settings → Actions → General). Then comment on an issue:

```text
/dcode fix this and add a test
```

The answer comes back as a comment and changes as a pull request; on a pull
request, changes are pushed to it as a commit. GitHub doesn't start other
workflows for what the bot pushes, so run your checks by hand or close and
reopen the pull request.

What keeps it safe on a public repository:

- Only people with write access can start it, and pull requests from forks are
  refused.
- The agent edits files and runs no commands. The token that can push is not in
  its environment, and the push happens after it has ended.
- Each run stops at $2 and after 30 minutes (change both in the file).

It reads the issue it is asked on. Anyone may have written that, so look at it
before you ask, and review the pull request like any other.

### Security review in CI

```bash
dcode-ai ci --security-review origin/main --sarif results.sarif --fail-on high
```

Reviews the branch's changes against the base. Like Shannon's "no exploit,
no report", the reviewer must trace each finding from untrusted input to the
dangerous call in the code: traced ones are `[verified]`, the rest
`[unverified]` (listed under *Needs checking*). The findings go into the JSON
result and, with `--sarif`, into a SARIF 2.1.0 file for GitHub code
scanning. `--fail-on low|medium|high` exits `3` only for **verified**
findings at that severity or above.

```yaml
- uses: Dhanuzh/dcode-ai@main
  with:
    security-review: origin/main
    sarif: dcode-ai.sarif
    fail-on: high
    copilot-token: ${{ secrets.COPILOT_GITHUB_TOKEN }}
- uses: github/codeql-action/upload-sarif@v3
  if: always()
  with:
    sarif_file: dcode-ai.sarif
```
