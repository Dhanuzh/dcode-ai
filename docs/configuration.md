# Configuration

dcode-ai is configured via TOML. Two locations, merged with local overriding global:

| Scope   | Path                                      |
| ------- | ----------------------------------------- |
| Global  | `~/.dcode-ai/config.toml`                 |
| Project | `<workspace>/.dcode-ai/config.local.toml` |

One setting for one run, without touching a file:
`dcode-ai --set ui.theme=nord --set session.max_cost_usd=2`. It wins over both
files; a name that doesn't exist is an error.

All sections are optional; every field has a default (see
`crates/common/src/config.rs`). API keys resolve from the config value first,
then the environment variable named by `api_key_env`, then the OAuth auth store.

## `[provider]` — backend selection

```toml
[provider]
default = "anthropic"   # anthropic | copilot | codex | openrouter | local

[provider.anthropic]
backend       = "api"               # api (Console OAuth via `ant`, default) | claude-code (opt-in, unofficial)
base_url      = "https://api.anthropic.com"
model         = "claude-opus-5-6"   # aliases: opus, sonnet, haiku, fable
effort        = "high"              # low | medium | high | xhigh | max
oauth_profile = ""                  # `ant` profile; empty = active profile
temperature   = 1.0                 # only sent to models that still accept it

[provider.copilot]                  # GitHub Copilot — `dcode-ai login copilot`
model          = "gpt-4.1"          # any id from /models (e.g. claude-sonnet-5)
api_key_env    = "COPILOT_GITHUB_TOKEN"  # optional GitHub token for CI
# editor_version / editor_plugin_version / user_agent default to "dcode-ai/<version>";
# integration_id stays "vscode-chat" until GitHub registers one for dcode-ai.
# Copilot sign-in from dcode-ai is not an official GitHub integration (yet).

[provider.local]                    # Ollama / LM Studio on this machine — free, offline
base_url    = ""                    # empty: Ollama (127.0.0.1:11434), then LM Studio (127.0.0.1:1234)
model       = ""                    # e.g. "qwen3-coder:30b"; empty = the server's first model
temperature = 0.2
max_tokens  = 8192

[provider.codex]                    # your ChatGPT plan — `dcode-ai login codex`
model       = "gpt-6.2-sol"         # any slug /models lists for your account
base_url    = ""                    # empty: https://api.openai.com/v1 (proxies, tests)
auth_url    = ""                    # empty: https://auth.openai.com
plain_tools = false                 # true: send tools top-level instead of in a namespace

[provider.openrouter]               # many providers' models — `dcode-ai login openrouter`
model       = "openrouter/auto"     # any id /models lists, e.g. "anthropic/claude-sonnet-5"
base_url    = ""                    # empty: https://openrouter.ai/api/v1
temperature = 0.7
max_tokens  = 16384
api_key_env = "OPENROUTER_API_KEY"  # CI only; never asked for in the UI
```

**`default = "openrouter"`** reaches hundreds of models (Claude, GPT, Gemini,
DeepSeek, Kimi, Qwen, …) through one OpenRouter account. `dcode-ai login
openrouter` (or `/login openrouter`) opens OpenRouter's sign-in page (its OAuth
PKCE flow for apps: no client id, no secret); after you approve, OpenRouter
issues a key for dcode-ai, which is kept in `~/.dcode-ai/auth.json` (0600).
Over SSH, or with `DCODE_AI_NO_BROWSER=1`, the page shows a code to paste
instead. Usage is billed to your OpenRouter credits; models ending in `:free`
cost nothing. `dcode-ai logout openrouter` removes the key from this machine;
revoke it at https://openrouter.ai/settings/keys. Requests carry
`HTTP-Referer: https://dcode-ai.pages.dev` and `X-Title: dcode-ai`.

**`default = "codex"`** uses OpenAI models on your own ChatGPT plan through
OpenAI's **Sign in with ChatGPT** for open-source apps (a preview from OpenAI).
`dcode-ai login codex` opens the browser; the first time, dcode-ai registers its
own OAuth client for your account and this machine (never the Codex CLI's) and
reuses it afterwards. Tokens live in `~/.dcode-ai/auth.json`; the one-hour access
token is refreshed automatically (refresh tokens last 30 days).
`dcode-ai logout codex` revokes them. Requests go to the Responses API with
dcode-ai's own tools, stateless (`store: false`). Usage counts against your plan's
limits; when one is reached dcode-ai stops and says so — it never moves the
request to other billing. `DCODE_AI_CODEX_ACCESS_TOKEN` supplies a token in CI.
`plain_tools` is a fallback switch while OpenAI's preview settles how the route
takes function tools.

**`default = "local"`** talks to a model server on this machine through its
OpenAI-compatible API (`/v1/chat/completions`, `/v1/models`). There is nothing to
sign in to and nothing leaves the machine. dcode-ai never downloads a model: with
none installed it says which `ollama pull` to run. The model must support tool
calls (qwen3-coder, qwen2.5-coder, llama3.1, mistral-small, gpt-oss…); one that
doesn't gets a clear error.

Older configs that name removed providers (`openai`, `openrouter`, `opencodezen`,
`antigravity`, `google`, …) still load: those sections are ignored and the default falls back
to Claude.

**`backend = "claude-code"` (opt-in, unofficial)** uses your Claude account through your own
signed-in Claude Code binary (`claude auth login`). dcode-ai runs `claude -p` as a
model only — built-in tools, MCP, settings, skills and CLAUDE.md loading are all
off and its system prompt is replaced — and describes dcode-ai's own tools in the
system prompt. Claude calls them with `<tool_call>{json}</tool_call>` blocks, so
approvals, sandbox, undo and the freshness guard all apply. One `claude` process
per session receives only new messages each turn; history rewrites (compaction,
rewind) restart it with a transcript, as does a reply that invents
`<tool_result>` blocks (cut at that point). Usage counts against your Claude
plan's limits. `ANTHROPIC_API_KEY`/`ANTHROPIC_AUTH_TOKEN` are removed from the
child's environment so it always bills the account.

> [!WARNING]
> Anthropic's terms limit Claude plan (Pro/Max) sign-in to Claude Code and
> Claude.ai. This backend drives your own `claude` and never sees its token, but
> Anthropic hasn't approved it and may block it. Use it at your own risk; `api`
> is the supported route.

**`backend = "api"` (default)**: Anthropic sign-in is OAuth through Anthropic's official
[`ant` CLI](https://github.com/anthropics/anthropic-cli/releases): run
`dcode-ai login anthropic` (or `/login anthropic` in the TUI), which drives
`ant auth login`. dcode-ai then asks `ant auth print-credentials --access-token`
for short-lived tokens (refreshed automatically) and sends them as
`Authorization: Bearer` with `anthropic-beta: oauth-2025-04-20`. Usage is billed
to the Anthropic Console org/workspace you pick at login. Claude.ai Pro/Max
subscription login is not supported — Anthropic's terms do not allow third-party
apps to use it.

Credential precedence: `ANTHROPIC_AUTH_TOKEN` (CI / workload identity) → `ant`
OAuth profile → legacy `sk-ant-*` key (only when `ant` is not installed).

Request shape follows the model: current models (Opus/Sonnet/Haiku 5.x,
Fable 5.x, Opus 4.7/4.8) get adaptive thinking with summarized reasoning,
`output_config.effort`, no sampling parameters, and a 64K `max_tokens` floor;
thinking blocks are replayed with their signatures. Prompt caching is automatic.

## `[model]` — generation behavior

```toml
[model]
default_model   = "claude-opus-5-6"
max_tokens      = 8192
enable_thinking = true        # stream extended-thinking tokens
thinking_budget = 4096
aliases         = { fast = "claude-haiku-4-5-20251001" }   # /model fast
```

**`model = "auto"`** (in a provider's section, or `default_model`) routes each
request: quick questions, look-ups and small edits go to the cheap model;
planning, debugging, building and long or open-ended requests to the strong one.
A cheap answer that fails, comes back empty or keeps failing a tool moves the run
up to the strong model. Each request reports its pick ("auto → … (a quick one)").
Costs are estimated at the strong model's prices.

```toml
[model.routing]               # defaults: haiku-5-5 / opus-5-6 (Claude),
cheap  = "claude-haiku-5-5"   # gpt-5-mini / claude-sonnet-5 (Copilot),
strong = "claude-opus-5-6"    # the one model (local)
```

Aliases and configured defaults are user-owned configuration. Available model
IDs are not bundled into dcode-ai; use `/models` or `dcode-ai models --json` to
read the active provider's live catalog.

## `[permissions]` — what the agent may do

```toml
[permissions]
mode = "default"   # default | plan | acceptEdits | dontAsk | bypass
allow = []          # tool/command patterns auto-approved
deny  = []          # patterns always blocked
ask   = []          # patterns that force a prompt
startup_approve_all = false
sandbox_mode = "off"            # off | read-only | workspace-write (sandbox_bash = true = workspace-write); not set: on in auto mode only
sandbox_writable_roots = []     # extra writable folders (~ expands)
# sandbox_allowed_domains = ["github.com"]  # only these hosts (unset: network as is)
sandbox_protect_secrets = true  # sandboxed commands can't read credentials
sandbox_deny_read = []          # more paths they can't read
```

Prefix rules for shell commands live in `policy.toml` (`[[rules]]`, see
[usage](usage.md#policy-files)).

## `[telemetry]` — OpenTelemetry export

```toml
[telemetry]
otlp_endpoint = "http://localhost:4318"   # or "env" for OTEL_EXPORTER_OTLP_ENDPOINT
otlp_headers = { authorization = "Bearer …" }   # OTEL_EXPORTER_OTLP_HEADERS adds to them
include_prompts = false
```

Each turn is sent (OTLP/HTTP, JSON) as a `dcode-ai.turn` span — one trace
per session, `gen_ai.*` attributes for model and tokens, cost — plus
`dcode_ai.tokens` (by type) and `dcode_ai.cost` delta metrics. Only the
folder name, model, ids, tokens and cost leave the machine; the first 200
characters of the prompt (secrets masked) only with `include_prompts`. A
collector that is down never slows a turn. Off without an endpoint.

## `[network]` — company networks

```toml
[network]
ca_bundle = "~/corp.pem"   # trust these certificates besides the system's (PEM, full path or ~/)
```

For companies that check HTTPS traffic with their own certificate: without it
requests fail with `invalid peer certificate`. Ask IT for the certificate as a
PEM file. If it is already installed in your system, you don't need this.

`DCODE_AI_CA_BUNDLE` wins over the config; `NODE_EXTRA_CA_CERTS` is used when
neither is set. Your `claude` program gets the same file. Peer-to-peer invites,
git and the commands the agent runs use their own settings.

Whoever owns the certificate can read the traffic, so only
`~/.dcode-ai/config.toml` and your environment count. A project's config files
and `.env` can't set it.

## `[session]` — persistence & loop limits

```toml
[session]
history_dir            = ".dcode-ai/sessions"
max_turns_per_run      = 100
max_tool_calls_per_turn = 50
checkpoint_interval    = 1
auto_compact_on_finish = false
cleanup_period_days    = 30   # delete sessions untouched this long, at startup (0 = keep)
max_cost_usd           = 0.0  # stop the agent at this estimated spend (0 = off)
verify_after_edits     = false
```

`dcode-ai sessions --prune <DAYS>` deletes old sessions on demand.

## `[harness]` — instructions & skills

```toml
[harness]
built_in_enabled          = true
project_instructions_path = ".dcode-airc"
local_instructions_path   = ".dcode-ai/instructions.md"
skill_directories         = [".dcode-ai/skills"]
include_repo_map          = false   # prepend a PageRank-ranked repo map to the
                                     # system prompt (top 25 files). Off by default
                                     # — it adds tokens every session.
```

## `[mcp]` — Model Context Protocol servers

Two transports. **stdio** spawns a local process; **Streamable HTTP** posts
JSON-RPC to a URL. A server with `url` set uses HTTP; otherwise it spawns `command`.

```toml
[mcp]
expose_in_safe_mode = false

# stdio transport
[[mcp.servers]]
name    = "my-server"
command = "node"
args    = ["server.js"]
enabled = true
# env = { KEY = "value" }, cwd = "..."

# Streamable-HTTP transport
[[mcp.servers]]
name    = "remote"
url     = "https://mcp.example.com/rpc"
enabled = true
# Auth / extra headers. Values support ${ENV_VAR} expansion so secrets
# stay out of the file.
headers = { Authorization = "Bearer ${MCP_TOKEN}" }
tool_search_threshold = 6    # more MCP tools than this → loaded on demand via tool_search (0 = never)
```

The HTTP transport accepts both `application/json` and `text/event-stream`
responses and threads the `Mcp-Session-Id` header through after initialize.

## `[hooks]` — lifecycle shell commands

Each is a list of `HookCommand`. Available events (Claude Code's names in
a plugin's `hooks.json` map onto these):
`setup`, `session_start`, `instructions_loaded`, `user_prompt_submit`,
`user_prompt_expansion`, `pre_tool_use`, `post_tool_use`, `post_tool_failure`,
`post_tool_batch`, `permission_request`, `notification`, `approval_requested`,
`permission_denied`, `file_changed`,
`subagent_start`, `subagent_stop`, `task_created`, `task_completed`,
`worktree_create`, `worktree_remove`, `pre_model_switch`, `post_model_switch`,
`cwd_changed`, `directory_added`, `config_change`, `pre_compact`,
`post_compact`, `interrupt`, `stop`, `stop_failure`, `session_end`.

Each hook gets the event as JSON on stdin, with `session_id` and
`hook_event_name` and the event's own fields (`paths` for `file_changed`,
`from`/`to` for `cwd_changed` and the model switches, `error` for
`stop_failure`, `trigger` for `post_compact`, …).

```toml
[[hooks.pre_tool_use]]
matcher = "Edit|Write"     # regex over the tool name (dcode-ai's or Claude's)
command = "./scripts/guard.sh"
timeout = 10               # seconds (default 60)
```

Exit 2 blocks; JSON output decides like Claude Code's — see
[extensibility](extensibility.md#hooks).

## `[web]` — web search / fetch

Configures the `web_search` and `fetch_url` tools (provider keys, enable flags).
`fetch_url` never opens a cloud server's metadata address (`169.254.169.254`,
`metadata.google.internal` and similar): it hands out the server's credentials.

### `[[web.webhooks]]` — event webhooks

Each entry POSTs selected runtime events as JSON (the same `EventEnvelope`
shape as the session event log / SSE stream) to an external URL. Emitted from
service sessions (`dcode-ai serve`, `dcode-ai web`, spawned runs).

```toml
[[web.webhooks]]
url = "https://example.com/dcode-hook"
# Which events to send. Available:
#   SessionCompleted     — session ended (any reason)
#   ToolApprovalRequired — a tool call is waiting for approval
#   TurnCompleted        — the agent returned to idle after a turn
#   Error                — a turn failed
enabled_events = ["SessionCompleted", "ToolApprovalRequired"]
# Optional shared secret. When set, each request carries
#   X-Dcode-Signature: sha256=<hex>
# — an HMAC-SHA256 of the exact request body, keyed with this secret
# (GitHub-webhook style). Verify it server-side before trusting the payload.
secret_header = "my-shared-secret"
```

Delivery is fire-and-forget: failures are ignored and never block the agent.

## `[memory]` — persistent project memory

```toml
[memory]
file_path = ".dcode-ai/memory.json"

[memory.context]
auto_compact = true         # compact automatically (alias of enable_auto_summarize)
auto_compact_at = 0         # 0 = automatic (window − reply − summary room, ~77% of 200k); else a %
prune_tool_outputs = true   # clear old tool output before summarizing
context_window_target = 0   # with auto_detect_context_window = false: the window in tokens
```

`auto_summarize_threshold` from older versions is no longer used.

## `[ui]` — terminal UI

```toml
[ui]
theme             = "..."     # or use /theme
output_style      = "default" # or use /output-style (explanatory, learning, custom)
editor            = "vim"
mouse_capture     = true
code_line_numbers = true
scroll_speed      = 3
hide_tips         = false
prompt_suggestions = true     # after a turn, a cheap model guesses your next message (dimmed; Tab takes it)
animations        = true      # spinners, shimmer, replies line by line; false = reduced motion (automatic with a screen reader)
hyperlinks        = true      # clickable URLs and file paths in the scrollback (OSC 8)
```
