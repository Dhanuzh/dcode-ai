//! Sign-in flows:
//! - Claude: the user's own Claude Code login (`claude auth login`), or
//!   Anthropic Console OAuth via the official `ant` CLI for the API backend.
//! - GitHub Copilot: GitHub device-flow login, token stored in `auth.json`.
//! - Codex: OpenAI's "Sign in with ChatGPT" for open-source apps (browser,
//!   loopback callback, dcode-ai's own registered client), tokens stored in
//!   `auth.json`.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use dcode_ai_common::auth::{AuthStore, CopilotAuth, LoggedProvider};

/// Default GitHub OAuth app for the Copilot device login. Override with
/// `[provider.copilot] oauth_client_id` or `DCODE_AI_COPILOT_CLIENT_ID` to
/// sign in through your own GitHub OAuth app.
const DEFAULT_COPILOT_CLIENT_ID: &str = "Ov23li8tweQw6odWQebz";

fn copilot_client_id() -> String {
    std::env::var("DCODE_AI_COPILOT_CLIENT_ID")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            dcode_ai_common::config::DcodeAiConfig::load()
                .ok()
                .and_then(|c| c.provider.copilot.oauth_client_id)
        })
        .unwrap_or_else(|| DEFAULT_COPILOT_CLIENT_ID.to_string())
}
const COPILOT_DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const COPILOT_ACCESS_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";

/// Anthropic sign-in is delegated to Anthropic's official `ant` CLI
/// (`ant auth login`), which owns the OAuth client, PKCE, token storage and
/// refresh. dcode-ai only drives it and reads short-lived access tokens.
const ANT_INSTALL_HINT: &str = "Anthropic sign-in needs Anthropic's `ant` CLI: https://github.com/anthropics/anthropic-cli/releases (macOS: `brew install anthropics/tap/ant`)";

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum OAuthProvider {
    Anthropic,
    Copilot,
    /// OpenAI models on your ChatGPT plan ("Sign in with ChatGPT").
    Codex,
    /// Many providers' models through one OpenRouter sign-in.
    #[value(name = "openrouter", alias = "or")]
    OpenRouter,
}

#[derive(Debug, Clone)]
pub struct AnthropicLoginPrompt {
    pub authorization_url: String,
    pub code_verifier: String,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum LogoutTarget {
    Anthropic,
    Copilot,
    Codex,
    #[value(name = "openrouter", alias = "or")]
    OpenRouter,
    All,
}

pub fn show_auth_status() -> anyhow::Result<()> {
    let store = AuthStore::load().unwrap_or_default();
    let mark = |ok: bool| {
        if ok {
            "✓ signed in"
        } else {
            "✗ not signed in"
        }
    };
    let claude_via = if anthropic_uses_claude_code() {
        "Claude account (Claude Code)"
    } else {
        "API (ant OAuth)"
    };
    println!();
    println!("  ┌──────────────┬──────────────────────────────┐");
    println!("  │ Provider     │ Status                       │");
    println!("  ├──────────────┼──────────────────────────────┤");
    println!(
        "  │ claude       │ {} │",
        pad_status(mark(anthropic_ready()))
    );
    println!("  │   via        │ {} │", pad_status(claude_via));
    println!(
        "  │ copilot      │ {} │",
        pad_status(mark(store.copilot.is_some()))
    );
    println!(
        "  │ codex        │ {} │",
        pad_status(mark(codex_signed_in()))
    );
    println!(
        "  │ openrouter   │ {} │",
        pad_status(mark(openrouter_signed_in()))
    );
    if let Some(c) = store
        .codex
        .as_ref()
        .filter(|c| c.signed_in() && !c.email.is_empty())
    {
        println!("  │   account    │ {} │", pad_status(&c.email));
    }
    println!("  └──────────────┴──────────────────────────────┘");
    println!();
    Ok(())
}

fn pad_status(s: &str) -> String {
    let width = 28usize;
    let len = s.chars().count();
    if len >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - len))
    }
}

pub fn logout(target: LogoutTarget) -> anyhow::Result<()> {
    logout_with_output(target, |line| println!("{line}"))
}

pub fn logout_with_output<F>(target: LogoutTarget, mut emit: F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    let mut store = AuthStore::load().unwrap_or_default();
    if matches!(target, LogoutTarget::Anthropic | LogoutTarget::All) {
        if anthropic_uses_claude_code() {
            emit(
                "dcode-ai no longer uses Claude. Your Claude Code login is untouched (`claude auth logout` signs it out).",
            );
        } else {
            ant_logout(&mut emit);
        }
        store.anthropic = None;
        if matches!(store.preferred_provider, Some(LoggedProvider::Anthropic)) {
            store.preferred_provider = None;
        }
    }
    if matches!(target, LogoutTarget::Copilot | LogoutTarget::All) {
        store.copilot = None;
        if matches!(store.preferred_provider, Some(LoggedProvider::Copilot)) {
            store.preferred_provider = None;
        }
    }
    if matches!(target, LogoutTarget::Codex | LogoutTarget::All)
        && let Some(codex) = store.codex.as_mut()
        && codex.signed_in()
    {
        if let Some(refresh) = codex.refresh_token.clone()
            && !codex.client_id.is_empty()
        {
            revoke_codex(&codex.client_id, &refresh, &mut emit);
        }
        // Keep the host id and issued client: OpenAI asks apps to reuse them.
        codex.access_token = None;
        codex.refresh_token = None;
        codex.id_token = None;
        codex.expires_at = None;
        if matches!(store.preferred_provider, Some(LoggedProvider::Codex)) {
            store.preferred_provider = None;
        }
    }
    if matches!(target, LogoutTarget::OpenRouter | LogoutTarget::All) && store.openrouter.is_some()
    {
        store.openrouter = None;
        if matches!(store.preferred_provider, Some(LoggedProvider::OpenRouter)) {
            store.preferred_provider = None;
        }
        emit(&format!(
            "OpenRouter key removed from this machine. To revoke it too, delete the `dcode-ai` key at {}",
            dcode_ai_core::provider::openrouter::KEYS_URL
        ));
    }
    store.save()?;
    emit("Logged out.");
    Ok(())
}

/// Revoke the ChatGPT refresh token (best effort: a failure is reported,
/// the local sign-in is dropped either way).
fn revoke_codex<F: FnMut(&str)>(client_id: &str, refresh_token: &str, emit: &mut F) {
    let config = dcode_ai_common::config::DcodeAiConfig::load().unwrap_or_default();
    let auth_base = config.provider.codex.auth_base();
    let (client_id, refresh_token) = (client_id.to_string(), refresh_token.to_string());
    // Logout runs from sync and async callers alike: own thread, own runtime.
    let result = std::thread::spawn(move || -> Result<(), String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let http = dcode_ai_core::http::builder()
                .build()
                .map_err(|e| e.to_string())?;
            dcode_ai_core::codex_oauth::revoke(&http, &auth_base, &client_id, &refresh_token).await
        })
    })
    .join()
    .unwrap_or_else(|_| Err("revocation thread panicked".into()));
    if let Err(e) = result {
        emit(&format!(
            "warning: couldn't revoke the ChatGPT sign-in at OpenAI ({e}); it is removed here"
        ));
    }
}

/// Sign out of the `ant` OAuth profile dcode-ai uses for Anthropic.
fn ant_logout<F: FnMut(&str)>(emit: &mut F) {
    if !dcode_ai_common::provider_runtime::has_ant_cli() {
        return;
    }
    let ok = dcode_ai_common::provider_runtime::windows_compat_command("ant")
        .args(["auth", "logout"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        emit("warning: `ant auth logout` failed; run it manually to clear the Anthropic profile");
    }
}

pub async fn login(provider: OAuthProvider) -> anyhow::Result<()> {
    login_with_output(provider, |line| println!("{line}")).await
}

pub async fn login_with_output<F>(provider: OAuthProvider, mut emit: F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    let already = match provider {
        OAuthProvider::Anthropic => anthropic_ready(),
        OAuthProvider::Copilot => copilot_signed_in(),
        OAuthProvider::Codex => codex_signed_in(),
        OAuthProvider::OpenRouter => openrouter_signed_in(),
    };
    if already {
        emit("Already logged in. Use `dcode-ai logout ...` first if you want to re-login.");
        return Ok(());
    }
    match provider {
        OAuthProvider::Anthropic => login_anthropic(&mut emit).await,
        OAuthProvider::Copilot => login_copilot(&mut emit).await,
        OAuthProvider::Codex => login_codex(&mut emit).await,
        OAuthProvider::OpenRouter => login_openrouter(&mut emit).await,
    }
}

/// An OpenRouter key is stored (or `OPENROUTER_API_KEY` is set).
pub fn openrouter_signed_in() -> bool {
    dcode_ai_core::provider::openrouter::signed_in()
}

/// How long the OpenRouter browser sign-in may take.
const OPENROUTER_LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// OpenRouter's OAuth PKCE sign-in: the user approves in the browser and
/// OpenRouter issues a key for dcode-ai. No client id, no secret. Over SSH
/// (or with `DCODE_AI_NO_BROWSER=1`) the page shows a code to paste instead.
async fn login_openrouter<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    use dcode_ai_core::provider::openrouter as or;
    use std::io::IsTerminal;

    let config = dcode_ai_common::config::DcodeAiConfig::load().unwrap_or_default();
    let api_base = config.provider.openrouter.api_base();
    let pkce = dcode_ai_core::mcp_oauth::Pkce::new();
    let state = dcode_ai_core::mcp_oauth::random_token();
    let host = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this computer".into());
    let label = format!("dcode-ai ({host})");
    let headless = (std::env::var_os("SSH_CONNECTION").is_some()
        || std::env::var("DCODE_AI_NO_BROWSER").is_ok_and(|v| v == "1"))
        && std::io::stdin().is_terminal();

    emit("");
    emit("OpenRouter sign-in — many providers' models through one account");
    let code = if headless {
        let url = or::authorize_url(None, &pkce, &state, &label);
        emit(&format!("  1. Open: {url}"));
        emit("  2. Approve, then paste the code the page shows here and press Enter:");
        let line = tokio::task::spawn_blocking(|| {
            let mut s = String::new();
            std::io::stdin().read_line(&mut s).map(|_| s)
        })
        .await??;
        let code = line.trim().to_string();
        if code.is_empty() {
            bail!("no code pasted; OpenRouter sign-in cancelled");
        }
        code
    } else {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let callback = format!(
            "http://127.0.0.1:{}{}",
            listener.local_addr()?.port(),
            or::CALLBACK_PATH
        );
        let url = or::authorize_url(Some(&callback), &pkce, &state, &label);
        emit(&format!("  Open this link if the browser didn't: {url}"));
        emit(
            "  (If the page can't connect back, Ctrl+C and run with DCODE_AI_NO_BROWSER=1 to paste a code.)",
        );
        try_open_browser(&url);
        tokio::select! {
            r = tokio::time::timeout(
                OPENROUTER_LOGIN_TIMEOUT,
                wait_openrouter_callback(&listener, &state),
            ) => r.map_err(|_| anyhow::anyhow!(
                "OpenRouter sign-in timed out. If the page couldn't reach this computer (WSL, containers), run `DCODE_AI_NO_BROWSER=1 dcode-ai login openrouter` and paste the code instead"
            ))??,
            _ = tokio::signal::ctrl_c() => bail!("OpenRouter sign-in cancelled"),
        }
    };

    let http = dcode_ai_core::http::client();
    let key = or::exchange_code(&http, &api_base, &code, &pkce)
        .await
        .map_err(anyhow::Error::msg)?;
    let mut store = AuthStore::load().unwrap_or_default();
    store.openrouter = Some(dcode_ai_common::auth::OpenRouterAuth {
        api_key: key,
        created_at: Some(jiff::Timestamp::now().as_second()),
    });
    store.preferred_provider = Some(LoggedProvider::OpenRouter);
    store.save()?;
    emit("Signed in to OpenRouter ✓");
    emit(&format!(
        "  The key is kept in ~/.dcode-ai/auth.json; see or revoke it at {}",
        or::KEYS_URL
    ));
    Ok(())
}

/// Serve OpenRouter's redirect once; other paths get a 404.
async fn wait_openrouter_callback(
    listener: &tokio::net::TcpListener,
    state: &str,
) -> anyhow::Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 16 * 1024];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]).to_string();
        let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
        if !path.starts_with(dcode_ai_core::provider::openrouter::CALLBACK_PATH) {
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let parsed = url::Url::parse(&format!("http://127.0.0.1{path}"))?;
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let result = dcode_ai_core::provider::openrouter::check_callback(
            |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
            state,
        );
        let message = match &result {
            Ok(_) => "Signed in to dcode-ai with OpenRouter. You can close this tab.".to_string(),
            Err(e) => format!("Sign-in failed: {e}"),
        };
        let body = format!(
            "<!doctype html><html><body style=\"font-family:sans-serif\"><h3>{}</h3></body></html>",
            html_escape(&message)
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        return result.map_err(anyhow::Error::msg);
    }
}

/// A ChatGPT sign-in is stored (or a token is in the env).
pub fn codex_signed_in() -> bool {
    dcode_ai_core::provider::codex::signed_in()
}

/// How long the browser sign-in may take.
const CODEX_LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// "Sign in with ChatGPT": the first time, dcode-ai registers its own client
/// for this user and host; later sign-ins reuse it.
async fn login_codex<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    use dcode_ai_core::codex_oauth as siwc;

    let config = dcode_ai_common::config::DcodeAiConfig::load().unwrap_or_default();
    let auth_base = config.provider.codex.auth_base();
    let mut store = AuthStore::load().unwrap_or_default();
    let mut saved = store.codex.clone().unwrap_or_default();
    if saved.host_id.is_empty() {
        // Chosen once per machine, before the first sign-in.
        saved.host_id = siwc::new_host_id();
        store.codex = Some(saved.clone());
        store.save()?;
    }

    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", siwc::PREFERRED_PORT)).await {
        Ok(l) => l,
        Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    let redirect_uri = siwc::redirect_uri(listener.local_addr()?.port());
    let pkce = siwc::Pkce::new();
    let state = siwc::random_token();
    let nonce = siwc::random_token();
    let url = siwc::authorize_url(&siwc::AuthorizeRequest {
        auth_base: &auth_base,
        client_id: &saved.client_id,
        host_id: &saved.host_id,
        redirect_uri: &redirect_uri,
        pkce: &pkce,
        state: &state,
        nonce: &nonce,
        id_token_hint: saved.id_token.as_deref(),
    });

    emit("");
    emit("Sign in with ChatGPT — Codex models on your own ChatGPT plan");
    emit(&format!("  Open this link if the browser didn't: {url}"));
    try_open_browser(&url);

    let callback = tokio::select! {
        r = tokio::time::timeout(
            CODEX_LOGIN_TIMEOUT,
            wait_codex_callback(&listener, &state, &saved.client_id),
        ) => r.map_err(|_| anyhow::anyhow!("ChatGPT sign-in timed out"))??,
        _ = tokio::signal::ctrl_c() => bail!("ChatGPT sign-in cancelled"),
    };

    // Keep the issued client now: OpenAI says a failed exchange starts a
    // fresh sign-in "with the issued client ID retained".
    if saved.client_id.is_empty() {
        let mut store = AuthStore::load().unwrap_or_default();
        let entry = store.codex.get_or_insert_with(|| saved.clone());
        entry.client_id = callback.client_id.clone();
        store.save()?;
    }

    let http = dcode_ai_core::http::builder().build()?;
    let tokens = siwc::exchange_code(
        &http,
        &auth_base,
        &callback.client_id,
        &callback.code,
        &pkce,
        &redirect_uri,
    )
    .await
    .map_err(|e| {
        if e.code == "invalid_grant" {
            anyhow::anyhow!(
                "{e} — OpenAI refused this sign-in code; run `dcode-ai login codex` again (it reuses this machine's registration)"
            )
        } else {
            anyhow::anyhow!("{e}")
        }
    })?;
    if !tokens.plan_granted() {
        bail!(
            "ChatGPT sign-in didn't grant plan usage (scopes: {}). Run `dcode-ai login codex` again and allow access.",
            tokens.scope.as_deref().unwrap_or("none")
        );
    }
    let id_token = tokens
        .id_token
        .clone()
        .context("ChatGPT sign-in returned no ID token")?;
    let identity = siwc::verify_id_token(&http, &auth_base, &id_token, &callback.client_id, &nonce)
        .await
        .map_err(|e| anyhow::anyhow!("ChatGPT sign-in: {e}"))?;
    if !saved.subject.is_empty() && saved.subject != identity.subject {
        // A different account: its registration is its own (never mix one
        // registration's client with another account's tokens).
        if !saved.client_id.is_empty() && saved.client_id == callback.client_id {
            bail!(
                "this registration belongs to another ChatGPT account; run `dcode-ai logout codex` and sign in again"
            );
        }
    }

    let mut store = AuthStore::load().unwrap_or_default();
    store.codex = Some(dcode_ai_common::auth::CodexAuth {
        host_id: saved.host_id,
        client_id: callback.client_id,
        access_token: Some(tokens.access_token),
        refresh_token: tokens.refresh_token,
        id_token: Some(id_token),
        expires_at: tokens.expires_at,
        subject: identity.subject,
        email: identity.email.clone(),
    });
    store.preferred_provider = Some(LoggedProvider::Codex);
    store.save()?;
    if identity.email.is_empty() {
        emit("Logged in with ChatGPT ✓");
    } else {
        emit(&format!("Logged in with ChatGPT ✓ ({})", identity.email));
    }
    Ok(())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Serve the loopback callback once; other paths get a 404.
async fn wait_codex_callback(
    listener: &tokio::net::TcpListener,
    state: &str,
    saved_client_id: &str,
) -> anyhow::Result<dcode_ai_core::codex_oauth::Callback> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 16 * 1024];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]).to_string();
        let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
        if !path.starts_with(dcode_ai_core::codex_oauth::CALLBACK_PATH) {
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let parsed = url::Url::parse(&format!("http://127.0.0.1{path}"))?;
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let result = dcode_ai_core::codex_oauth::check_callback(
            |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
            state,
            saved_client_id,
        );
        let message = match &result {
            Ok(_) => "Signed in to dcode-ai with ChatGPT. You can close this tab.".to_string(),
            Err(e) => format!("Sign-in failed: {e}"),
        };
        let body = format!(
            "<!doctype html><html><body style=\"font-family:sans-serif\"><h3>{}</h3></body></html>",
            html_escape(&message)
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        return result.map_err(anyhow::Error::msg);
    }
}

fn anthropic_config() -> dcode_ai_common::config::AnthropicConfig {
    dcode_ai_common::config::DcodeAiConfig::load()
        .unwrap_or_default()
        .provider
        .anthropic
}

/// Signed in for the configured Claude backend (Claude Code account or `ant`).
pub fn anthropic_ready() -> bool {
    dcode_ai_common::provider_runtime::anthropic_signed_in(&anthropic_config())
}

pub fn copilot_signed_in() -> bool {
    AuthStore::load().unwrap_or_default().copilot.is_some()
}

/// Why Claude sign-in can't start on this machine (the tool it needs is
/// missing), or `None` when it can.
pub fn claude_login_blocker() -> Option<&'static str> {
    use dcode_ai_common::provider_runtime::{has_ant_cli, has_claude_cli};
    if anthropic_uses_claude_code() {
        (!has_claude_cli()).then_some(
            "Claude needs Claude Code (`claude`) installed: https://claude.com/claude-code — then choose it again",
        )
    } else {
        (!has_ant_cli()).then_some(ANT_INSTALL_HINT)
    }
}

pub fn anthropic_uses_claude_code() -> bool {
    anthropic_config().backend == dcode_ai_common::config::AnthropicBackend::ClaudeCode
}

async fn login_anthropic<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    if anthropic_uses_claude_code() {
        return login_claude_code(emit).await;
    }
    login_anthropic_ant(emit).await
}

/// Claude account sign-in, owned entirely by Anthropic's own `claude` binary.
/// dcode-ai never sees the account token; it only runs `claude` later.
async fn login_claude_code<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    if !dcode_ai_common::provider_runtime::has_claude_cli() {
        bail!(
            "Claude account sign-in needs Claude Code (`claude`) installed: https://claude.com/claude-code"
        );
    }
    emit("");
    emit("Note: Anthropic's terms limit Claude plan sign-in to Claude Code and Claude.ai.");
    emit("Using it through dcode-ai is unofficial and Anthropic may block it. The supported");
    emit("route is `[provider.anthropic] backend = \"api\"` (Console sign-in via `ant`).");
    emit("");
    emit("Claude account login (via `claude auth login`)");
    let mut cmd = dcode_ai_common::provider_runtime::windows_compat_command_tokio("claude");
    cmd.args(["auth", "login", "--claudeai"]);
    let status = cmd
        .status()
        .await
        .context("failed to run `claude auth login`")?;
    if !status.success() || !dcode_ai_common::provider_runtime::claude_code_signed_in() {
        bail!("`claude auth login` did not complete");
    }
    mark_anthropic_preferred()?;
    emit("Logged in to Claude ✓");
    Ok(())
}

async fn login_anthropic_ant<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    if !dcode_ai_common::provider_runtime::has_ant_cli() {
        bail!("{ANT_INSTALL_HINT}");
    }
    emit("");
    emit("Anthropic OAuth login (via `ant auth login`)");
    // Interactive terminal: let `ant` own the whole flow (browser + callback).
    let mut cmd = dcode_ai_common::provider_runtime::windows_compat_command_tokio("ant");
    cmd.args(["auth", "login"]);
    let status = cmd
        .status()
        .await
        .context("failed to run `ant auth login`")?;
    if !status.success() {
        bail!("`ant auth login` failed ({status})");
    }
    mark_anthropic_preferred()?;
    emit("Logged in to Anthropic ✓");
    Ok(())
}

fn mark_anthropic_preferred() -> anyhow::Result<()> {
    let mut store = AuthStore::load().unwrap_or_default();
    // Any legacy minted API key is superseded by the OAuth profile.
    store.anthropic = None;
    store.preferred_provider = Some(LoggedProvider::Anthropic);
    store.save()?;
    Ok(())
}

/// A running `ant auth login --no-browser`, waiting for the user to paste the
/// code shown on the authorize page. Held between the TUI opening its login
/// modal and the user submitting the code. `kill_on_drop` ends an abandoned
/// attempt when a new one replaces it.
struct PendingAntLogin {
    child: tokio::process::Child,
    stdout: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
}

static PENDING_ANT_LOGIN: std::sync::Mutex<Option<PendingAntLogin>> = std::sync::Mutex::new(None);

/// Start `ant auth login --no-browser` and return the authorize URL it prints.
/// The process keeps running until [`finish_anthropic_login`] feeds it the code.
pub async fn begin_anthropic_login_prompt() -> anyhow::Result<AnthropicLoginPrompt> {
    use tokio::io::AsyncBufReadExt;

    if !dcode_ai_common::provider_runtime::has_ant_cli() {
        bail!("{ANT_INSTALL_HINT}");
    }
    let mut cmd = dcode_ai_common::provider_runtime::windows_compat_command_tokio("ant");
    cmd.args(["auth", "login", "--no-browser"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().context("failed to start `ant auth login`")?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("`ant auth login` has no stdout"))?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();

    let url = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(line) = lines.next_line().await? {
            if let Some(start) = line.find("https://") {
                return Ok::<_, std::io::Error>(Some(line[start..].trim().to_string()));
            }
        }
        Ok(None)
    })
    .await
    .context("timed out waiting for `ant auth login` to print the authorize URL")??
    .ok_or_else(|| anyhow::anyhow!("`ant auth login` exited without an authorize URL"))?;

    *PENDING_ANT_LOGIN.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingAntLogin {
        child,
        stdout: lines,
    });
    Ok(AnthropicLoginPrompt {
        authorization_url: url,
        code_verifier: String::new(),
    })
}

/// Feed the pasted authorization code to the pending `ant auth login`.
pub async fn finish_anthropic_login(_code_verifier: &str, raw_code: &str) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;

    let code = raw_code.trim();
    if code.is_empty() {
        bail!("No code provided");
    }
    let pending = PENDING_ANT_LOGIN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let Some(PendingAntLogin {
        mut child,
        mut stdout,
    }) = pending
    else {
        bail!("no Anthropic login in progress; run /login anthropic again");
    };
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(code.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
    }
    let mut transcript = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(60), async {
        while let Ok(Some(line)) = stdout.next_line().await {
            transcript.push(line);
        }
        child.wait_with_output().await
    })
    .await
    .context("timed out waiting for `ant auth login` to finish")??;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            transcript.join(" ")
        } else {
            stderr
        };
        bail!("Anthropic login failed: {detail}");
    }
    mark_anthropic_preferred()
}

async fn login_copilot<F>(emit: &mut F) -> anyhow::Result<()>
where
    F: FnMut(&str),
{
    #[derive(serde::Deserialize)]
    struct DeviceResp {
        device_code: String,
        user_code: String,
        verification_uri: String,
        interval: Option<u64>,
    }
    #[derive(serde::Deserialize)]
    struct TokenResp {
        access_token: Option<String>,
        error: Option<String>,
        interval: Option<u64>,
    }

    let client_id = copilot_client_id();
    let client = dcode_ai_core::http::client();
    let start = client
        .post(COPILOT_DEVICE_CODE_URL)
        .header("Accept", "application/json")
        .json(&serde_json::json!({"client_id": client_id, "scope": "read:user"}))
        .send()
        .await
        .map_err(|e| anyhow::Error::msg(dcode_ai_core::http::explain(&e)))?;
    if !start.status().is_success() {
        bail!("Copilot device-code failed: {}", start.status());
    }
    let d: DeviceResp = start.json().await?;
    emit("");
    emit("GitHub Copilot login");
    emit(&format!("  1. Open:  {}", d.verification_uri));
    emit(&format!("  2. Enter: {}", d.user_code));
    let _ = open_browser(&d.verification_uri);

    let cancel = Arc::new(tokio::sync::Notify::new());
    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        cancel_clone.notify_one();
    });

    let mut secs = d.interval.unwrap_or(5);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
    let github_token = loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(secs) + Duration::from_secs(3)) => {}
            _ = cancel.notified() => bail!("Copilot login cancelled"),
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("Copilot login timed out");
        }
        let resp = client
            .post(COPILOT_ACCESS_TOKEN_URL)
            .header("Accept", "application/json")
            .json(&serde_json::json!({
                "client_id": client_id,
                "device_code": d.device_code,
                "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
            }))
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("GitHub token poll failed: {}", resp.status());
        }
        let t: TokenResp = resp.json().await?;
        if let Some(token) = t.access_token {
            break token;
        }
        match t.error.as_deref() {
            Some("authorization_pending") => {
                if let Some(i) = t.interval {
                    secs = i;
                }
            }
            Some("slow_down") => secs += 5,
            Some(err) => bail!("GitHub auth error: {err}"),
            None => bail!("unexpected empty GitHub response"),
        }
    };

    let mut store = AuthStore::load().unwrap_or_default();
    store.copilot = Some(CopilotAuth {
        github_token,
        copilot_token: None,
        copilot_expires_at: None,
    });
    store.preferred_provider = Some(LoggedProvider::Copilot);
    store.save()?;
    emit("Logged in to Copilot ✓");
    Ok(())
}

fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(target_os = "linux")]
    let mut cmd = std::process::Command::new("xdg-open");
    // Not `cmd /c start`: cmd cuts a URL at its first `&`, so the sign-in
    // page got only `?response_type=code` ("missing required parameter").
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return false;
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    {
        cmd.arg(url);
        // Detached from this terminal, so it never takes the keyboard.
        crate::ffmpeg_setup::detached(cmd).is_ok()
    }
}

pub fn try_open_browser(url: &str) -> bool {
    open_browser(url)
}
