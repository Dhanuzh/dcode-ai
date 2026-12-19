# OpenRouter provider with browser sign-in (plan, 2026-12-19)

The user decided on 2026-12-19, as option B of the adoption plan: add OpenRouter as a fifth provider. It keeps the OAuth-only rule. The user signs in in the browser (OAuth PKCE), and no key is pasted.

## Source

OpenRouter docs, read 2026-12-19: `docs/use-cases/oauth-pkce`, `docs/api-reference/authentication`, `api/v1/models`.

- Authorize: `https://openrouter.ai/auth?callback_url=…&code_challenge=…&code_challenge_method=S256&state=…`. It also accepts `key_label`, `limit` (USD) and `expiration`. There is no client ID and no app registration; the app is identified by `callback_url`. Localhost callbacks work on any port.
- Headless: leave out `callback_url`. The page then shows a code for the user to paste. Codes are single-use and expire after 10 minutes.
- Exchange: `POST https://openrouter.ai/api/v1/auth/keys` with JSON `{code, code_verifier, code_challenge_method:"S256"}`, which returns `{key}` (`sk-or-v1-…`). The key works until the user revokes it at https://openrouter.ai/settings/keys. There is no refresh.
- API: base `https://openrouter.ai/api/v1`, OpenAI chat completions with `Authorization: Bearer`. App headers: `HTTP-Referer: https://dcodes.site` and `X-Title: dcode-ai` (the docs also use `X-OpenRouter-Title`; send both). Models: `GET /models`.

## Design

### Sign-in (`dcode-ai login openrouter`, `crates/cli/src/oauth_login.rs`)
1. A loopback listener on `127.0.0.1:<free port>`, path `/callback`.
2. PKCE S256 and `state` from `core::mcp_oauth::{Pkce, random_token}`. `key_label=dcode-ai (<hostname>)`.
3. The URL is printed and the browser opened. Then wait for the callback, check `state`, and treat `error` as a failure. There's a 5-minute timeout, and Ctrl+C cancels.
4. Exchange the code for the key, then save it in `~/.dcode-ai/auth.json` (0600) as `openrouter: { api_key, created_at }`. Mark OpenRouter as the preferred provider.
5. Logout deletes the key locally and tells the user to revoke it at openrouter.ai/settings/keys (a key can't revoke itself without a management key).
6. No browser (SSH, `--no-browser`, or `DCODE_AI_NO_BROWSER`): use the headless URL, and read the pasted code on stdin.
7. CI and env: `OPENROUTER_API_KEY` (`[provider.openrouter] api_key_env`) is used when set. That's for CI only, and the UI never asks for it.

### Provider (`crates/core/src/provider/openrouter.rs`, `ProviderKind::OpenRouter`)
- `POST {base}/chat/completions` with `openai_request_body` and `spawn_openai_stream(resp, "openrouter")`, the same as `local.rs`. Add `"usage": {"include": true}` so the stream reports real cost.
- Errors go through `map_provider_error`. Special cases: 401 means "OpenRouter key invalid or revoked — run `dcode-ai login openrouter`"; 402 means "out of OpenRouter credits — add credits at openrouter.ai/settings/credits", which is fatal with no retry. Empty completions still fail loudly.
- Models: `GET /models` gives the `id`s; the context length comes from `context_length`. Default model: `anthropic/claude-sonnet-4.5`-style IDs aren't hard-coded; the config default is `openrouter/auto`, and users pick with `/models`.
- Capabilities: native images when the model's `architecture.input_modalities` contains `image`. Keep this simple in v1: use `model_caps` by family name.

### Config (`[provider.openrouter]`)
`base_url = "https://openrouter.ai/api/v1"`, `model = "openrouter/auto"`, `temperature`, `max_tokens`, `api_key_env = "OPENROUTER_API_KEY"`. The old removed-provider configs (`[provider.openrouter]` with `api_key`) now load into this section; a pasted `api_key` in config is ignored, with a note.

### Wiring
Every place that matches `ProviderKind::Codex` / `Local`:
- common: `config.rs`, `model_caps.rs`, `auth.rs`, `provider_runtime.rs`
- runtime: `model_limits_api.rs`, `supervisor`
- core: `provider.rs`, `factory.rs`, `cost.rs`
- cli: `main.rs`, `oauth_login.rs`, `signin.rs`, `repl.rs`, `repl_helpers.rs`, `cmd_doctor.rs`, `cmd/info.rs`, `web_server.rs`, `tui/onboarding.rs`, `tui/connect_modal.rs`, `slash_commands.rs`/`slash_entries.rs`

Also: `from_cli_name("openrouter" | "or")`, the sign-in picker entry, `/provider openrouter`, `/login openrouter`, `/logout openrouter`, and doctor.

### Docs
README (provider table, "Is this allowed?" row, Why card), `docs/configuration.md`, `docs/usage.md`, CHANGELOG, and AGENTS.md (the provider list is a learned preference: add OpenRouter, user decision 2026-12-19).

## Tests
- Unit: authorize URL (both modes), callback state check, the exchange body, key parsing, the provider's error mapping (401/402), and config parsing including the legacy `[provider.openrouter]`.
- Mock server: a streamed chat-completions turn with one tool call (pattern from the local provider tests).
- Live: one sign-in and one turn, by the user (it needs their OpenRouter account; free models exist, e.g. `:free` IDs).

## Phases
1. Config, auth store and ProviderKind wiring (compiles).
2. Sign-in and logout.
3. Provider, models and errors.
4. TUI pickers, doctor, docs.
5. Build, test, then a live check with the user.
