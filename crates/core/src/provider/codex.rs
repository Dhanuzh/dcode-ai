//! Codex: OpenAI models on the user's own ChatGPT plan, through OpenAI's
//! "Sign in with ChatGPT" for open-source apps (`dcode-ai login codex`).
//!
//! Requests go to the Responses API with the user's OAuth access token,
//! stateless and streamed, with dcode-ai's own tools. The access token lives
//! an hour; it is refreshed (the refresh token rotates) a few minutes before
//! it expires, one refresh at a time across the process.

use std::path::Path;
use std::time::Duration;

use dcode_ai_common::auth::{AuthStore, CodexAuth};
use dcode_ai_common::config::{CodexConfig, DcodeAiConfig, ProviderKind};
use dcode_ai_common::message::Message;
use dcode_ai_common::tool::ToolDefinition;
use serde_json::{Value, json};

use super::openai_compat::{
    fatal_responses_error, openai_responses_request_body, spawn_openai_responses_stream,
};
use super::{Provider, ProviderCapabilities, ProviderError, StreamChunk, retry};
use crate::codex_oauth;

/// Env var with a ready access token (CI, tests); skips the stored sign-in.
pub const TOKEN_ENV: &str = "DCODE_AI_CODEX_ACCESS_TOKEN";
/// The namespace dcode-ai's tools are grouped under (the ChatGPT-plan route
/// takes function tools in namespaces).
pub const TOOL_NAMESPACE: &str = "dcode";
/// Refresh this long before the access token expires.
const REFRESH_MARGIN_SECS: i64 = 5 * 60;

const NOT_SIGNED_IN: &str = "not signed in to ChatGPT — run `dcode-ai login codex`";

/// One token refresh at a time (refresh tokens rotate: two parallel
/// refreshes would invalidate each other).
static REFRESH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub struct CodexProvider {
    config: CodexConfig,
    client: reqwest::Client,
}

/// Whether a ChatGPT sign-in is stored (or a token is in the env).
pub fn signed_in() -> bool {
    std::env::var(TOKEN_ENV).is_ok_and(|t| !t.trim().is_empty())
        || AuthStore::load()
            .ok()
            .and_then(|s| s.codex)
            .is_some_and(|c| c.signed_in())
}

/// A usable access token, refreshing the stored one when it is (nearly)
/// expired. Terminal refresh errors clear the tokens and ask for sign-in.
pub async fn access_token(
    http: &reqwest::Client,
    config: &CodexConfig,
) -> Result<String, ProviderError> {
    if let Ok(t) = std::env::var(TOKEN_ENV) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let now = jiff::Timestamp::now().as_second();
    let fresh = |c: &CodexAuth| -> Option<String> {
        let t = c.access_token.as_deref().filter(|t| !t.is_empty())?;
        match c.expires_at {
            Some(exp) if exp - REFRESH_MARGIN_SECS <= now => None,
            _ => Some(t.to_string()),
        }
    };
    let load = || -> Result<CodexAuth, ProviderError> {
        AuthStore::load()
            .map_err(|e| ProviderError::AuthError(format!("can't read the sign-in file: {e}")))?
            .codex
            .filter(CodexAuth::signed_in)
            .ok_or_else(|| ProviderError::AuthError(NOT_SIGNED_IN.into()))
    };
    if let Some(t) = fresh(&load()?) {
        return Ok(t);
    }

    let _guard = REFRESH_LOCK.lock().await;
    // Another task may have refreshed while this one waited.
    let auth = load()?;
    if let Some(t) = fresh(&auth) {
        return Ok(t);
    }
    let refresh_token = auth
        .refresh_token
        .clone()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| ProviderError::AuthError(NOT_SIGNED_IN.into()))?;
    if auth.client_id.is_empty() {
        return Err(ProviderError::AuthError(NOT_SIGNED_IN.into()));
    }
    match codex_oauth::refresh(http, &config.auth_base(), &auth.client_id, &refresh_token).await {
        Ok(tokens) => {
            let access = tokens.access_token.clone();
            let mut store = AuthStore::load().unwrap_or_default();
            let entry = store.codex.get_or_insert_with(|| auth.clone());
            entry.access_token = Some(tokens.access_token);
            if let Some(r) = tokens.refresh_token {
                entry.refresh_token = Some(r);
            }
            if let Some(id) = tokens.id_token {
                entry.id_token = Some(id);
            }
            entry.expires_at = tokens.expires_at;
            store.save().map_err(|e| {
                ProviderError::AuthError(format!(
                    "refreshed the ChatGPT sign-in but couldn't save it: {e}"
                ))
            })?;
            Ok(access)
        }
        Err(e) if e.needs_sign_in() => {
            let mut store = AuthStore::load().unwrap_or_default();
            if let Some(c) = store.codex.as_mut() {
                c.access_token = None;
                c.refresh_token = None;
                c.expires_at = None;
            }
            let _ = store.save();
            Err(ProviderError::AuthError(format!(
                "the ChatGPT sign-in has expired ({}) — run `dcode-ai login codex`",
                e.code
            )))
        }
        Err(e) if e.code == "network" => Err(ProviderError::Transient(e.message)),
        Err(e) => Err(ProviderError::AuthError(e.message)),
    }
}

/// Models the signed-in account's plan lists (`slug`, `display_name`).
/// A catalog, not an entitlement check: a finished turn proves access.
pub async fn list_models(config: &CodexConfig) -> Result<Vec<(String, String)>, ProviderError> {
    let http = http_client()?;
    let token = access_token(&http, config).await?;
    let url = format!("{}/models", config.api_base());
    let resp = http
        .get(&url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(ProviderError::from_reqwest_send)?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(explain(status, &text, ""));
    }
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| ProviderError::Other(format!("ChatGPT model list is not JSON: {e}")))?;
    Ok(parse_models(&v))
}

/// `models[]` entries with `visibility == "list"` (or the OpenAI `data[]`
/// shape, for proxies).
pub fn parse_models(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(models) = v["models"].as_array() {
        for m in models {
            if m["visibility"].as_str().is_some_and(|vis| vis != "list") {
                continue;
            }
            if let Some(slug) = m["slug"].as_str().filter(|s| !s.is_empty()) {
                let name = m["display_name"].as_str().unwrap_or(slug);
                out.push((slug.to_string(), name.to_string()));
            }
        }
    } else if let Some(data) = v["data"].as_array() {
        for m in data {
            if let Some(id) = m["id"].as_str().filter(|s| !s.is_empty()) {
                out.push((id.to_string(), id.to_string()));
            }
        }
    }
    out
}

fn http_client() -> Result<reqwest::Client, ProviderError> {
    crate::http::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60 * 30))
        .build()
        .map_err(|e| ProviderError::Configuration(e.to_string()))
}

/// What a refused request means, from the structured `error.code` or the
/// pre-stream `{"detail": …}` body.
fn explain(status: reqwest::StatusCode, body: &str, model: &str) -> ProviderError {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("");
    let message = v
        .pointer("/error/message")
        .or_else(|| v.get("detail"))
        .and_then(Value::as_str)
        .unwrap_or(body)
        .trim();
    if let Some(why) = fatal_responses_error(code) {
        let detail = match v.pointer("/error/param").and_then(Value::as_str) {
            Some(param) => format!(" (`{param}`)"),
            None => String::new(),
        };
        return if code == "subscription_sharing_usage_limit_exceeded"
            || code == "subscription_sharing_unsupported_capability"
        {
            ProviderError::Other(format!("Codex: {why}{detail}"))
        } else {
            ProviderError::AuthError(format!("Codex: {why}{detail}"))
        };
    }
    match status.as_u16() {
        401 => ProviderError::AuthError(format!(
            "ChatGPT didn't accept the sign-in ({message}) — run `dcode-ai login codex`"
        )),
        403 => ProviderError::AuthError(format!("ChatGPT plan usage was refused: {message}")),
        404 if !model.is_empty() => ProviderError::ModelNotFound(format!(
            "`{model}` isn't available on this ChatGPT plan — pick one with /models"
        )),
        // `*_usage_unavailable`, direct routing briefly off: retry.
        503 => ProviderError::Transient(format!("ChatGPT plan usage unavailable: {message}")),
        _ => super::openai_compat::map_provider_error(
            status,
            format!("{message} {code}").trim().into(),
        ),
    }
}

/// The request body for the ChatGPT-plan route: stateless and streamed,
/// without the fields it rejects (`max_output_tokens`, `temperature` …),
/// tools grouped in a namespace unless `plain_tools`.
pub fn request_body(
    messages: &[Message],
    tools: &[ToolDefinition],
    model: &str,
    workspace_root: &Path,
    plain_tools: bool,
) -> Result<Value, ProviderError> {
    let mut body = openai_responses_request_body(messages, tools, model, 0, workspace_root)?;
    if let Some(obj) = body.as_object_mut() {
        for k in [
            "max_output_tokens",
            "temperature",
            "top_p",
            "metadata",
            "user",
            "truncation",
            "previous_response_id",
        ] {
            obj.remove(k);
        }
    }
    body["store"] = json!(false);
    body["stream"] = json!(true);
    if !plain_tools && let Some(list) = body.get_mut("tools").and_then(Value::as_array_mut) {
        let functions = std::mem::take(list);
        *list = vec![json!({
            "type": "namespace",
            "name": TOOL_NAMESPACE,
            "description": "dcode-ai's coding tools (files, shell, search, …)",
            "tools": functions,
        })];
        // Calls replayed from history name their namespace too.
        if let Some(items) = body.get_mut("input").and_then(Value::as_array_mut) {
            for item in items {
                if item["type"] == "function_call" {
                    item["namespace"] = json!(TOOL_NAMESPACE);
                }
            }
        }
    }
    Ok(body)
}

/// Tool names may come back qualified (`dcode.read_file`).
fn unqualify(name: &str) -> &str {
    name.strip_prefix(TOOL_NAMESPACE)
        .and_then(|rest| rest.strip_prefix(['.', ':', '/']))
        .unwrap_or(name)
}

impl CodexProvider {
    pub fn from_config(config: &DcodeAiConfig) -> Result<Self, ProviderError> {
        Ok(Self {
            config: config.provider.codex.clone(),
            client: http_client()?,
        })
    }
}

#[async_trait::async_trait]
impl Provider for CodexProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        let m = self.config.model.to_ascii_lowercase();
        ProviderCapabilities {
            supports_thinking_stream: m.contains("gpt-5")
                || m.contains("gpt-6")
                || m.starts_with('o'),
            supports_native_images: dcode_ai_common::model_caps::model_accepts_native_images(
                ProviderKind::Codex,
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
        let model = if model.trim().is_empty() {
            self.config.model.clone()
        } else {
            model.to_string()
        };
        let body = request_body(
            messages,
            tools,
            &model,
            workspace_root,
            self.config.plain_tools,
        )?;
        let url = format!("{}/responses", self.config.api_base());
        let model_ref = model.as_str();
        let response = retry::with_retry(retry::DEFAULT_MAX_ATTEMPTS, || async {
            let token = access_token(&self.client, &self.config).await?;
            let resp = self
                .client
                .post(&url)
                .bearer_auth(token)
                .header("accept", "text/event-stream")
                .json(&body)
                .send()
                .await
                .map_err(ProviderError::from_reqwest_send)?;
            let status = resp.status();
            if status.is_success() {
                Ok(resp)
            } else {
                let text = resp.text().await.unwrap_or_default();
                Err(explain(status, &text, model_ref))
            }
        })
        .await?;

        let mut inner = spawn_openai_responses_stream(response, "codex");
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            while let Some(chunk) = inner.recv().await {
                let chunk = match chunk {
                    StreamChunk::ToolUse(mut call) => {
                        call.name = unqualify(&call.name).to_string();
                        StreamChunk::ToolUse(call)
                    }
                    other => other,
                };
                if tx.send(chunk).await.is_err() {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcode_ai_common::message::MessageToolCall;

    fn tool() -> ToolDefinition {
        ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        }
    }

    #[test]
    fn body_drops_what_the_plan_route_rejects() {
        let body = request_body(
            &[Message::system("be brief"), Message::user("hi")],
            &[tool()],
            "gpt-6.2-sol",
            Path::new("."),
            false,
        )
        .unwrap();
        assert!(body.get("max_output_tokens").is_none());
        assert!(body.get("temperature").is_none());
        assert_eq!(body["store"], json!(false));
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["instructions"], json!("be brief"));
        // No system message items: instructions carry them.
        assert!(
            body["input"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["role"] != "system")
        );
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "namespace");
        assert_eq!(tools[0]["name"], TOOL_NAMESPACE);
        assert_eq!(tools[0]["tools"][0]["name"], "read_file");
    }

    #[test]
    fn plain_tools_stay_top_level() {
        let body =
            request_body(&[Message::user("hi")], &[tool()], "m", Path::new("."), true).unwrap();
        assert_eq!(body["tools"][0]["type"], "function");
    }

    #[test]
    fn replayed_calls_name_their_namespace() {
        let mut assistant = Message::assistant("");
        assistant.tool_calls = Some(vec![MessageToolCall {
            id: "c1".into(),
            name: "read_file".into(),
            arguments: json!({"path": "a"}),
        }]);
        let body = request_body(
            &[Message::user("hi"), assistant],
            &[tool()],
            "m",
            Path::new("."),
            false,
        )
        .unwrap();
        let call = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["type"] == "function_call")
            .unwrap();
        assert_eq!(call["namespace"], TOOL_NAMESPACE);
    }

    #[test]
    fn qualified_tool_names_are_unwrapped() {
        assert_eq!(unqualify("dcode.read_file"), "read_file");
        assert_eq!(unqualify("read_file"), "read_file");
        assert_eq!(unqualify("dcodex"), "dcodex");
    }

    #[test]
    fn model_list_keeps_listed_models() {
        let v = json!({"models": [
            {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "visibility": "list"},
            {"slug": "internal", "visibility": "hide"},
            {"slug": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol", "visibility": "list"}
        ]});
        assert_eq!(
            parse_models(&v),
            vec![
                ("gpt-6.2-sol".to_string(), "GPT-6.2 Sol".to_string()),
                ("gpt-6.1-sol".to_string(), "GPT-6.1 Sol".to_string())
            ]
        );
    }

    #[test]
    fn refusals_say_what_to_do() {
        let e = explain(
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":{"code":"subscription_sharing_usage_limit_exceeded","message":"limit"}}"#,
            "m",
        );
        // A plan limit is not retried (not RateLimited).
        assert!(matches!(e, ProviderError::Other(_)), "{e:?}");
        assert!(e.to_string().contains("Usage"), "{e}");
        let e = explain(
            reqwest::StatusCode::UNAUTHORIZED,
            r#"{"detail":"bad"}"#,
            "m",
        );
        assert!(e.to_string().contains("login codex"), "{e}");
        let e = explain(reqwest::StatusCode::SERVICE_UNAVAILABLE, "{}", "m");
        assert!(matches!(e, ProviderError::Transient(_)));
        let e = explain(reqwest::StatusCode::NOT_FOUND, "{}", "gpt-x");
        assert!(matches!(e, ProviderError::ModelNotFound(_)));
    }

    /// A mock Responses endpoint: path, bearer token, namespaced tools, and
    /// a namespaced tool call coming back plain.
    #[tokio::test]
    async fn chats_through_the_responses_api() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let mut req = Vec::new();
            let mut buf = vec![0u8; 65536];
            // Read until the whole JSON body is in.
            loop {
                let n = s.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                if let Some(i) = text.find("\r\n\r\n") {
                    let len = text[..i]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if req.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            *seen2.lock().unwrap() = String::from_utf8_lossy(&req).to_string();
            let body = concat!(
                "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hi\"}\n\n",
                "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"dcode.read_file\",\"arguments\":\"{\\\"path\\\":\\\"a\\\"}\"}}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}}\n\n"
            );
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        });
        let mut cfg = DcodeAiConfig::default();
        cfg.provider.codex.base_url = base;
        let p = CodexProvider::from_config(&cfg).unwrap();
        // SAFETY: tests in this module don't read the env concurrently.
        unsafe { std::env::set_var(TOKEN_ENV, "tok-123") };
        let mut rx = p
            .chat(
                &[Message::user("hi")],
                &[tool()],
                "gpt-6.2-sol",
                Path::new("."),
            )
            .await
            .unwrap();
        let mut text = String::new();
        let mut calls = Vec::new();
        let mut errors = Vec::new();
        while let Some(c) = rx.recv().await {
            match c {
                StreamChunk::TextDelta(t) => text.push_str(&t),
                StreamChunk::ToolUse(c) => calls.push(c.name),
                StreamChunk::Error(e) | StreamChunk::FatalError(e) => errors.push(e),
                _ => {}
            }
        }
        unsafe { std::env::remove_var(TOKEN_ENV) };
        assert_eq!(text, "hi");
        assert_eq!(calls, vec!["read_file".to_string()]);
        assert!(errors.is_empty(), "{errors:?}");
        let req = seen.lock().unwrap().clone();
        assert!(req.starts_with("POST /v1/responses"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer tok-123"),
            "{req}"
        );
        assert!(req.contains("\"type\":\"namespace\""), "{req}");
        assert!(!req.contains("max_output_tokens"), "{req}");
    }
}
