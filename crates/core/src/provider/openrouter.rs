//! OpenRouter: many providers' models (Claude, GPT, Gemini, DeepSeek, …)
//! through one browser sign-in. The sign-in is OpenRouter's OAuth PKCE flow
//! (no client id, no secret): the user approves in the browser, dcode-ai
//! exchanges the code for an API key that OpenRouter issues for it, and keeps
//! that key in `~/.dcode-ai/auth.json` (0600). The key lasts until the user
//! revokes it at <https://openrouter.ai/settings/keys>. Chat goes through the
//! OpenAI-compatible `/chat/completions` endpoint.

use std::path::Path;
use std::time::Duration;

use dcode_ai_common::auth::AuthStore;
use dcode_ai_common::config::{DcodeAiConfig, OpenRouterConfig, ProviderKind};
use dcode_ai_common::message::Message;
use dcode_ai_common::tool::ToolDefinition;
use serde_json::Value;

use super::openai_compat::{map_provider_error, openai_request_body, spawn_openai_stream};
use super::{Provider, ProviderCapabilities, ProviderError, StreamChunk};
use crate::mcp_oauth::Pkce;

/// Where the user approves the sign-in.
pub const AUTH_URL: &str = "https://openrouter.ai/auth";
/// Path of the local callback (`http://127.0.0.1:<port>/callback`).
pub const CALLBACK_PATH: &str = "/callback";
/// Shown on openrouter.ai for requests that carry it.
pub const APP_URL: &str = "https://dcode-ai.pages.dev";
pub const APP_TITLE: &str = "dcode-ai";
/// Where users see and revoke their keys.
pub const KEYS_URL: &str = "https://openrouter.ai/settings/keys";

/// The authorization URL. `callback_url = None` is the headless form:
/// OpenRouter shows the code on the page for the user to paste.
pub fn authorize_url(
    callback_url: Option<&str>,
    pkce: &Pkce,
    state: &str,
    key_label: &str,
) -> String {
    let mut q: Vec<(&str, &str)> = Vec::new();
    if let Some(cb) = callback_url {
        q.push(("callback_url", cb));
    }
    q.push(("code_challenge", &pkce.challenge));
    q.push(("code_challenge_method", "S256"));
    if callback_url.is_some() {
        q.push(("state", state));
    }
    q.push(("key_label", key_label));
    let query: Vec<String> = q
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
        .collect();
    format!("{AUTH_URL}?{}", query.join("&"))
}

/// Checks a callback's query: `state` must match, and an `error` stops the
/// sign-in. Returns the code.
pub fn check_callback(
    get: impl Fn(&str) -> Option<String>,
    expected_state: &str,
) -> Result<String, String> {
    if let Some(err) = get("error") {
        return Err(match err.as_str() {
            "access_denied" => "the sign-in was declined on openrouter.ai".into(),
            other => format!("OpenRouter refused the sign-in: {other}"),
        });
    }
    match get("state") {
        Some(s) if s == expected_state => {}
        _ => return Err("the sign-in reply didn't match this request (state)".into()),
    }
    get("code")
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| "the sign-in reply had no code".into())
}

/// The JSON body that trades the code for a key.
pub fn exchange_body(code: &str, pkce: &Pkce) -> Value {
    serde_json::json!({
        "code": code.trim(),
        "code_verifier": pkce.verifier,
        "code_challenge_method": "S256",
    })
}

/// Trades the sign-in code for the API key OpenRouter issues.
pub async fn exchange_code(
    http: &reqwest::Client,
    api_base: &str,
    code: &str,
    pkce: &Pkce,
) -> Result<String, String> {
    let resp = http
        .post(format!("{}/auth/keys", api_base.trim_end_matches('/')))
        .json(&exchange_body(code, pkce))
        .send()
        .await
        .map_err(|e| format!("couldn't reach OpenRouter: {}", crate::http::explain(&e)))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(match status.as_u16() {
            403 => "the sign-in code was wrong or expired (codes last 10 minutes); run the sign-in again".into(),
            _ => format!("OpenRouter answered {status}: {}", error_message(&text)),
        });
    }
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("key").and_then(Value::as_str).map(str::to_string))
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| "OpenRouter's reply had no key".into())
}

fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.chars().take(300).collect())
}

/// The key to use: `OPENROUTER_API_KEY` (CI) first, else the browser sign-in.
pub fn api_key(config: &OpenRouterConfig) -> Option<String> {
    config.env_key().or_else(|| {
        AuthStore::load()
            .ok()
            .and_then(|s| s.openrouter)
            .filter(|o| o.signed_in())
            .map(|o| o.api_key)
    })
}

/// Whether a key is available (signed in, or the CI env var).
pub fn signed_in() -> bool {
    let config = DcodeAiConfig::load().unwrap_or_default();
    api_key(&config.provider.openrouter).is_some()
}

fn not_signed_in() -> ProviderError {
    ProviderError::AuthError(
        "not signed in to OpenRouter — run `dcode-ai login openrouter` (or /login openrouter)"
            .into(),
    )
}

fn with_app_headers(req: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
    req.bearer_auth(key)
        .header("HTTP-Referer", APP_URL)
        .header("X-Title", APP_TITLE)
        .header("X-OpenRouter-Title", APP_TITLE)
}

/// What a failed request means for the user.
pub fn explain(status: reqwest::StatusCode, body: &str, model: &str) -> ProviderError {
    let msg = error_message(body);
    match status.as_u16() {
        401 => ProviderError::AuthError(format!(
            "OpenRouter key invalid or revoked ({msg}) — run `dcode-ai login openrouter` again"
        )),
        402 => ProviderError::RequestFailed(format!(
            "out of OpenRouter credits ({msg}) — add credits at https://openrouter.ai/settings/credits, or pick a `:free` model in /models"
        )),
        404 => ProviderError::ModelNotFound(format!(
            "OpenRouter has no model `{model}` ({msg}) — run /models to pick one"
        )),
        _ => map_provider_error(status, body.to_string()),
    }
}

/// `(id, context_length)` for every text model OpenRouter lists.
pub fn parse_models(v: &Value) -> Vec<(String, Option<u64>)> {
    v.get("data")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|m| {
                    let id = m.get("id")?.as_str()?.to_string();
                    let ctx = m.get("context_length").and_then(Value::as_u64);
                    Some((id, ctx))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The models OpenRouter offers (the list is public; the key is sent when
/// there is one so account-specific models show too).
pub async fn list_models(
    config: &OpenRouterConfig,
) -> Result<Vec<(String, Option<u64>)>, ProviderError> {
    let http = crate::http::client();
    let mut req = http
        .get(format!("{}/models", config.api_base()))
        .timeout(Duration::from_secs(30));
    if let Some(key) = api_key(config) {
        req = with_app_headers(req, &key);
    }
    let resp = req.send().await.map_err(ProviderError::from_reqwest_send)?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(explain(status, &body, ""));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| {
        ProviderError::RequestFailed(format!("OpenRouter's model list didn't parse: {e}"))
    })?;
    let models = parse_models(&v);
    if models.is_empty() {
        return Err(ProviderError::RequestFailed(
            "OpenRouter listed no models".into(),
        ));
    }
    Ok(models)
}

pub struct OpenRouterProvider {
    config: OpenRouterConfig,
    client: reqwest::Client,
}

impl OpenRouterProvider {
    pub fn from_config(config: &DcodeAiConfig) -> Result<Self, ProviderError> {
        let client = crate::http::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| ProviderError::Configuration(e.to_string()))?;
        Ok(Self {
            config: config.provider.openrouter.clone(),
            client,
        })
    }

    fn model<'a>(&'a self, asked: &'a str) -> &'a str {
        let asked = asked.trim().trim_start_matches("openrouter:");
        if asked.is_empty() {
            self.config.model.trim()
        } else {
            asked
        }
    }
}

#[async_trait::async_trait]
impl Provider for OpenRouterProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        let m = self.config.model.to_ascii_lowercase();
        ProviderCapabilities {
            supports_thinking_stream: m.contains("deepseek-r1")
                || m.contains("qwen3")
                || m.contains("gpt-oss"),
            supports_native_images: dcode_ai_common::model_caps::model_accepts_native_images(
                ProviderKind::OpenRouter,
                &m,
            ),
            supports_video: false,
        }
    }

    async fn chat(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        model: &str,
        workspace_root: &Path,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, ProviderError> {
        let key = api_key(&self.config).ok_or_else(not_signed_in)?;
        let model = self.model(model).to_string();
        let mut body = openai_request_body(
            messages,
            tools,
            &model,
            self.config.max_tokens,
            self.config.temperature,
            workspace_root,
        )?;
        // Real cost per request in the usage block.
        body["usage"] = serde_json::json!({ "include": true });
        let url = format!("{}/chat/completions", self.config.api_base());
        let resp = with_app_headers(self.client.post(&url), &key)
            .json(&body)
            .send()
            .await
            .map_err(ProviderError::from_reqwest_send)?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(explain(status, &text, &model));
        }
        Ok(spawn_openai_stream(resp, "openrouter"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(url: &str) -> Vec<(String, String)> {
        url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    #[test]
    fn authorize_url_carries_pkce_state_and_callback() {
        let pkce = Pkce::from_verifier("verifier-123");
        let url = authorize_url(
            Some("http://127.0.0.1:5000/callback"),
            &pkce,
            "st",
            "dcode-ai (box)",
        );
        assert!(url.starts_with(AUTH_URL));
        let q = query(&url);
        let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("callback_url"), Some("http://127.0.0.1:5000/callback"));
        assert_eq!(get("code_challenge"), Some(pkce.challenge.as_str()));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        assert_eq!(get("state"), Some("st"));
        assert_eq!(get("key_label"), Some("dcode-ai (box)"));
    }

    #[test]
    fn headless_url_has_no_callback() {
        let pkce = Pkce::from_verifier("v");
        let q = query(&authorize_url(None, &pkce, "st", "x"));
        assert!(q.iter().all(|(k, _)| k != "callback_url" && k != "state"));
        assert!(q.iter().any(|(k, _)| k == "code_challenge"));
    }

    #[test]
    fn callback_checks_state_and_errors() {
        let ok = |k: &str| match k {
            "state" => Some("s".to_string()),
            "code" => Some("abc".to_string()),
            _ => None,
        };
        assert_eq!(check_callback(ok, "s").unwrap(), "abc");
        assert!(check_callback(ok, "other").is_err());
        let denied = |k: &str| (k == "error").then(|| "access_denied".to_string());
        assert!(
            check_callback(denied, "s")
                .unwrap_err()
                .contains("declined")
        );
    }

    #[test]
    fn exchange_body_sends_the_verifier() {
        let pkce = Pkce::from_verifier("ver");
        let b = exchange_body(" c1 ", &pkce);
        assert_eq!(b["code"], "c1");
        assert_eq!(b["code_verifier"], "ver");
        assert_eq!(b["code_challenge_method"], "S256");
    }

    #[test]
    fn errors_say_what_to_do() {
        use reqwest::StatusCode;
        let e = explain(
            StatusCode::UNAUTHORIZED,
            r#"{"error":{"message":"User not found."}}"#,
            "m",
        );
        assert!(matches!(e, ProviderError::AuthError(_)));
        assert!(e.to_string().contains("login openrouter"), "{e}");
        let e = explain(
            StatusCode::PAYMENT_REQUIRED,
            r#"{"error":{"message":"Insufficient credits"}}"#,
            "m",
        );
        assert!(e.to_string().contains("credits"), "{e}");
        let e = explain(StatusCode::NOT_FOUND, "{}", "x/y");
        assert!(matches!(e, ProviderError::ModelNotFound(_)));
        assert!(matches!(
            explain(StatusCode::BAD_GATEWAY, "", "m"),
            ProviderError::Transient(_)
        ));
    }

    #[test]
    fn model_list_is_parsed() {
        let v = serde_json::json!({"data": [
            {"id": "anthropic/claude-sonnet-5", "context_length": 1000000},
            {"id": "deepseek/deepseek-chat:free"},
            {"name": "no id"}
        ]});
        assert_eq!(
            parse_models(&v),
            vec![
                ("anthropic/claude-sonnet-5".to_string(), Some(1_000_000)),
                ("deepseek/deepseek-chat:free".to_string(), None)
            ]
        );
    }
}
