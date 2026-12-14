# Codex (ChatGPT plan) sign-in; Google/Gemini removed (plan, 2026-12-14)

Asked by the user: run the full Windows test, remove Gemini / Antigravity,
integrate Codex login and its models.

## Decisions (user, 2026-12-14)

- **Remove all Google**: the Gemini-on-Vertex provider (`gcloud` sign-in),
  its models, limits, prices, and every Antigravity leftover. Old configs
  with `[provider.google]` and auth files with a `google` entry still load
  (ignored, dropped on save), like the earlier removed providers.
- **Codex = OpenAI "Sign in with ChatGPT" (SIWC) for open-source apps,
  done by dcode-ai itself** — not the `codex` binary, never the Codex CLI's
  own OAuth client (AGENTS.md). Pure Rust, dcode-ai's own tools.

## Source (OpenAI docs, preview)

https://developers.openai.com/siwc/token-sharing-open-source and its pages
sign-in, models-and-inference, preview-limitations, token-reference,
errors-and-recovery. "ChatGPT plan usage is available to all open-source
partners"; paid or hosted apps need OpenAI's interest form. Preview: rules
may change — keep the adapter small and the errors explicit.

## Sign-in (`dcode-ai login codex`, `crates/cli/src/oauth_login.rs`)

1. Host id: `urn:uuid:<v4>`, created once, kept in the auth store
   (`codex.host_id`), reused for every sign-in on this machine.
2. Loopback listener on `127.0.0.1:<port>` (try 1455, else any free port),
   path `/auth/callback`; never `localhost`. Same redirect URI in authorize
   and token exchange.
3. Authorize: `https://auth.openai.com/api/accounts/authorize` with
   `response_type=code`, `client_id` (= `dynamic_agent_client` the first
   time, then the saved issued id), `agent_name_hint=dcode-ai` (first
   registration only), `ext_agent_host_id`, `redirect_uri`,
   `scope=openid profile email offline_access resource.invoke chatgpt.tokens.use.direct`,
   `resource=https://api.openai.com/v1`, `state`, `nonce`, PKCE S256.
   Reuse `core::mcp_oauth` PKCE/random helpers.
4. Callback: check `state`; `error=access_denied` → stop ("plan usage not
   granted"). New registration must carry `client_id` (else fail); on
   re-auth a different `client_id` → reject.
5. Token: form POST `https://auth.openai.com/api/accounts/oauth/token`
   (`grant_type=authorization_code`, issued `client_id`, `code`,
   `code_verifier`, `redirect_uri`, `resource`). No secret. Save
   `access_token`, `refresh_token`, `id_token`, `expires_at`, `scope`,
   `client_id`, `subject`, `email` in `~/.dcode-ai/auth.json` (0600).
   Granted scope must include `chatgpt.tokens.use.direct` and
   `resource.invoke`, else fail loudly.
6. ID token: verify RS256 signature against the JWKS from
   `https://auth.openai.com/.well-known/openid-configuration` (`ring`,
   already in the lockfile), `iss`, `aud` = issued client id, `exp`,
   `nonce`.
7. No browser (SSH): print the URL; the user pastes the redirected URL.
8. Text says **Sign in with ChatGPT** (OpenAI's label).
9. Logout: POST the revocation endpoint (`token`, `token_type_hint=refresh_token`,
   `client_id`), then drop tokens; keep `host_id` and `client_id`.

## Refresh

Access tokens live 1 h, refresh tokens 30 days and rotate. Refresh 5 min
before expiry, serialized (one mutex, re-read the store after taking it),
form POST `grant_type=refresh_token`, issued `client_id`, `refresh_token`,
`resource`; no `scope`. `invalid_grant`, `refresh_token_*`, `token_expired`
→ clear tokens, "run `dcode-ai login codex` again".

## Provider (`crates/core/src/provider/codex.rs`, `ProviderKind::Codex`)

- `POST https://api.openai.com/v1/responses`, `Authorization: Bearer`.
  Reuse `openai_responses_request_body` + `spawn_openai_responses_stream`,
  then strip what the route rejects: `max_output_tokens` (and never
  `temperature`, `top_p`, `metadata`, `user`, `truncation`,
  `previous_response_id`). `store:false`, `stream:true`, system text in
  `instructions` (already so).
- Tools: the route wants function tools "in namespaces or `additional_tools`
  input items". **Phase 0 must confirm the exact shape** with a real
  sign-in; fall back to top-level `tools` only if that is accepted.
- Success only on `response.completed`; `response.failed` / `incomplete`
  → error (empty completions fail loudly, as everywhere).
- Errors → `ProviderError` with the docs' advice:
  `subscription_sharing_usage_limit_exceeded` (429) → "ChatGPT plan limit
  reached — see ChatGPT settings → Usage", no auto-retry;
  `*_unavailable` (503) → bounded retry (existing `retry.rs`);
  `subscription_sharing_user_not_eligible` / `invalid_user` → auth error,
  no OAuth loop; `unsupported_capability` (400) → show `error.param`.
- Models: `GET https://api.openai.com/v1/models` → `models[]` with
  `visibility == "list"`, use `slug` / `display_name`. A catalog, not an
  entitlement. Default model: first listed; config `[provider.codex] model`.
- Limits/costs: plan usage — cost shown as "plan" (no $), context window
  from `model_limits` (gpt-5/6 family), else 200k.

## Google removal (files)

core `provider/google.rs` (delete), `provider.rs`, `factory.rs`, `cost.rs`,
`skills.rs`, `harness.rs` (prompt still lists "OpenAI, Anthropic,
OpenRouter, and Antigravity"); common `config.rs` (`GoogleConfig`,
`vertex_model_id`, `ProviderKind::Google` → `Codex`), `auth.rs`,
`model_caps.rs`, `provider_runtime.rs` (`google_signed_in`); runtime
`model_limits*.rs`, `supervisor`; cli `oauth_login.rs`, `signin.rs`,
`main.rs`, `import.rs`, `repl*.rs`, `cmd/info.rs`, `cmd_doctor.rs`,
`cmd_settings.rs` (stale `/login`/`/provider`/`/logout` help lists
openai/openrouter/antigravity/opencodezen), `slash_commands.rs`,
`web_server.rs`, `web_chat.html` (Antigravity key logic, `/provider`
usage), `tui/connect_modal.rs`, `oauth_status.rs`, `onboarding.rs`,
`slash_entries.rs`, `status_bar.rs`, `tests/cli_commands.rs`; docs
`README.md`, `docs/configuration.md`, `docs/usage.md`, `AGENTS.md`,
`CHANGELOG.md`. **Kept**: Gemini entries in `model_limits`, `cost`,
`model_caps`, `status_bar`, `copilot.rs` (Copilot serves Gemini models),
and `/import` of Gemini CLI MCP servers / GEMINI.md (an import, not a
provider). `google` / `gemini` / `vertex` names → `None` with a
"removed" note; `codex` / `chatgpt` / `openai` → `Codex`.

## Phases

0. Live check with a real ChatGPT account: registration, token, `/models`,
   one streamed turn with one function tool (find the tool shape).
1. Remove Google (compiles, tests green on Linux + Windows).
2. Codex sign-in + auth store + refresh (unit tests: authorize URL,
   callback checks, JWKS verify with a test key, refresh serialization).
3. Codex provider + models + errors (mock-server tests like `mcp_oauth`).
4. TUI/onboarding/connect picker/doctor/status; docs, README, CHANGELOG.
5. Windows test run again (`cargo.exe test --workspace`).
