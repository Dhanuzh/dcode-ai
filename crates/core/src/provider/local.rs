//! A model on this machine — Ollama or LM Studio — through the
//! OpenAI-compatible chat API both serve. Free, private and offline; nothing
//! to sign in to. dcode-ai never downloads a model: it points to
//! `ollama pull …` when none is there.

use std::path::Path;
use std::time::Duration;

use dcode_ai_common::config::{
    DcodeAiConfig, LOCAL_SERVERS, LocalConfig, LocalToolCalls, ProviderKind,
};
use dcode_ai_common::message::{Message, Role};
use dcode_ai_common::tool::ToolDefinition;
use serde_json::Value;

use super::openai_compat::{openai_request_body, spawn_openai_stream};
use super::text_tools::{
    Flow, SeenCalls, ToolCallSplitter, build_system_prompt, emit_segments, invalid_call,
    render_message,
};
use super::{Provider, ProviderCapabilities, ProviderError, StopReason, StreamChunk};

/// Models good at coding with tools, suggested when none is installed.
pub const SUGGESTED: &str = "qwen3-coder, qwen2.5-coder, llama3.1, mistral-small or gpt-oss";

pub struct LocalProvider {
    config: LocalConfig,
    client: reqwest::Client,
    /// The server found on first use: (name, base URL).
    server: tokio::sync::OnceCell<(String, String)>,
    /// Models the server said can't use tools: they get text tool calls.
    text_models: std::sync::Mutex<std::collections::HashSet<String>>,
}

fn http(timeout: Duration) -> Result<reqwest::Client, ProviderError> {
    crate::http::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(timeout)
        .build()
        .map_err(|e| ProviderError::Configuration(format!("failed to build HTTP client: {e}")))
}

/// Model ids from an OpenAI-style `GET /models` answer.
pub fn model_ids(v: &Value) -> Vec<String> {
    v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_string))
                // Embedding models can't chat.
                .filter(|id| !id.to_ascii_lowercase().contains("embed"))
                .collect()
        })
        .unwrap_or_default()
}

/// The models a server at `base` has.
pub async fn list_models_at(
    client: &reqwest::Client,
    base: &str,
) -> Result<Vec<String>, ProviderError> {
    let url = format!("{}/models", base.trim_end_matches('/'));
    let resp = client.get(&url).send().await.map_err(|e| {
        ProviderError::Configuration(format!("{url}: {}", crate::http::explain(&e)))
    })?;
    if !resp.status().is_success() {
        return Err(ProviderError::Configuration(format!(
            "{url} answered {}",
            resp.status()
        )));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|e| ProviderError::Configuration(format!("{url}: {e}")))?;
    Ok(model_ids(&v))
}

/// The configured server, or the first of Ollama / LM Studio that answers.
pub async fn find_server(
    client: &reqwest::Client,
    configured: &str,
) -> Result<(String, String), ProviderError> {
    let configured = configured.trim().trim_end_matches('/');
    if !configured.is_empty() {
        list_models_at(client, configured).await?;
        return Ok(("local server".into(), configured.to_string()));
    }
    for (name, base) in LOCAL_SERVERS {
        if list_models_at(client, base).await.is_ok() {
            return Ok((name.to_string(), base.to_string()));
        }
    }
    Err(ProviderError::Configuration(
        "no local model server found — start Ollama (`ollama serve`) or LM Studio's server, \
or set [provider.local] base_url"
            .into(),
    ))
}

/// The local models available now (for `/models`): (server name, models).
pub async fn list_local_models(cfg: &LocalConfig) -> Result<(String, Vec<String>), ProviderError> {
    let client = http(Duration::from_secs(5))?;
    let (name, base) = find_server(&client, &cfg.base_url).await?;
    Ok((name, list_models_at(&client, &base).await?))
}

/// Whether a local model server answers right now (quick; for onboarding).
pub async fn local_server_running() -> bool {
    match http(Duration::from_millis(800)) {
        Ok(c) => find_server(&c, "").await.is_ok(),
        Err(_) => false,
    }
}

/// The server's answer for a model without tool support.
fn no_tool_support(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("does not support tools") || lower.contains("tool use is not supported")
}

/// The conversation for text tool calls: the tools described in the system
/// message, earlier calls and their results written out as text, no native
/// tool messages (a server without tool support rejects them).
fn text_mode_messages(messages: &[Message], tools: &[ToolDefinition]) -> Vec<Message> {
    let base = messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.to_summary_text())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut out = vec![Message::system(build_system_prompt(&base, tools))];
    for m in messages {
        match m.role {
            Role::System => {}
            // Images and attachments stay as they are.
            Role::User => out.push(m.clone()),
            Role::Assistant | Role::Tool => {
                let mut text = String::new();
                render_message(m, messages, &mut text, false);
                let text = text.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                out.push(if m.role == Role::Assistant {
                    Message::assistant(text)
                } else {
                    Message::user(text)
                });
            }
        }
    }
    out
}

/// Turn a text reply's `<tool_call>` blocks into tool calls.
fn text_tool_stream(
    mut inner: tokio::sync::mpsc::Receiver<StreamChunk>,
) -> tokio::sync::mpsc::Receiver<StreamChunk> {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        let mut splitter = ToolCallSplitter::default();
        let mut seen = SeenCalls::default();
        let mut tool_calls = 0usize;
        let mut stop = None;
        let mut cut = false;
        while let Some(chunk) = inner.recv().await {
            match chunk {
                StreamChunk::TextDelta(t) => {
                    if cut {
                        continue;
                    }
                    match emit_segments(&tx, splitter.feed(&t), &mut tool_calls, &mut seen).await {
                        Flow::Continue => {}
                        Flow::Cut => cut = true,
                        Flow::Abort => return,
                    }
                }
                // Decided below, once the calls are known.
                StreamChunk::Stop(reason) => stop = Some(reason),
                StreamChunk::Done => {
                    if !cut {
                        match splitter.finish() {
                            Ok(Some(rest)) => {
                                let _ = tx.send(StreamChunk::TextDelta(rest)).await;
                            }
                            Ok(None) => {}
                            Err(partial) => {
                                tool_calls += 1;
                                let _ = tx
                                    .send(StreamChunk::ToolUse(invalid_call(
                                        "the call was never closed with </tool_call>",
                                        &partial,
                                    )))
                                    .await;
                            }
                        }
                    }
                    let stop = match stop.take() {
                        Some(StopReason::MaxTokens) => Some(StopReason::MaxTokens),
                        _ if tool_calls > 0 => Some(StopReason::ToolUse),
                        other => other,
                    };
                    if let Some(reason) = stop {
                        let _ = tx.send(StreamChunk::Stop(reason)).await;
                    }
                    let _ = tx.send(StreamChunk::Done).await;
                    return;
                }
                other => {
                    if tx.send(other).await.is_err() {
                        return;
                    }
                }
            }
        }
    });
    rx
}

/// A clearer error for what local servers commonly answer.
fn explain(status: reqwest::StatusCode, body: &str, model: &str) -> ProviderError {
    let lower = body.to_ascii_lowercase();
    if no_tool_support(body) {
        return ProviderError::Configuration(format!(
            "`{model}` can't call tools natively — set `[provider.local] tool_calls = \"auto\"` (or \"text\") to describe them in the prompt, or pick one that can ({SUGGESTED})"
        ));
    }
    if status == reqwest::StatusCode::NOT_FOUND
        || (lower.contains("model") && lower.contains("not found"))
    {
        return ProviderError::Configuration(format!(
            "the local server has no model `{model}` — `ollama pull {model}`, or /models to pick one"
        ));
    }
    super::openai_compat::map_provider_error(status, body.to_string())
}

impl LocalProvider {
    pub fn from_config(config: &DcodeAiConfig) -> Result<Self, ProviderError> {
        Ok(Self {
            config: config.provider.local.clone(),
            // Local models can be slow to start; the stream has its own
            // no-data timeout.
            client: http(Duration::from_secs(60 * 30))?,
            server: tokio::sync::OnceCell::new(),
            text_models: Default::default(),
        })
    }

    fn uses_text_calls(&self, model: &str) -> bool {
        self.config.tool_calls == LocalToolCalls::Text
            || self
                .text_models
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(model)
    }

    async fn send(&self, url: &str, body: &Value) -> Result<reqwest::Response, ProviderError> {
        self.client
            .post(url)
            .json(body)
            .send()
            .await
            .map_err(ProviderError::from_reqwest_send)
    }

    async fn server(&self) -> Result<&(String, String), ProviderError> {
        self.server
            .get_or_try_init(|| async {
                let probe = http(Duration::from_secs(5))?;
                find_server(&probe, &self.config.base_url).await
            })
            .await
    }

    /// The model to use: the one asked for, else the configured one, else
    /// the server's first.
    async fn pick_model(&self, base: &str, asked: &str) -> Result<String, ProviderError> {
        let asked = asked.trim().trim_start_matches("local:");
        if !asked.is_empty() {
            return Ok(asked.to_string());
        }
        if !self.config.model.trim().is_empty() {
            return Ok(self.config.model.trim().to_string());
        }
        let probe = http(Duration::from_secs(5))?;
        list_models_at(&probe, base)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| {
                ProviderError::Configuration(format!(
                    "the local server has no models yet — `ollama pull qwen3-coder` (or another: {SUGGESTED})"
                ))
            })
    }
}

#[async_trait::async_trait]
impl Provider for LocalProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        let m = self.config.model.to_ascii_lowercase();
        ProviderCapabilities {
            // `<think>` tags (qwen3, deepseek-r1) are split out by the stream.
            supports_thinking_stream: m.contains("qwen3")
                || m.contains("deepseek-r1")
                || m.contains("gpt-oss"),
            supports_native_images: dcode_ai_common::model_caps::model_accepts_native_images(
                ProviderKind::Local,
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
        let (_, base) = self.server().await?;
        let model = self.pick_model(base, model).await?;
        let url = format!("{}/chat/completions", base.trim_end_matches('/'));
        let body_for = |text: bool| {
            if text {
                openai_request_body(
                    &text_mode_messages(messages, tools),
                    &[],
                    &model,
                    self.config.max_tokens,
                    self.config.temperature,
                    workspace_root,
                )
            } else {
                openai_request_body(
                    messages,
                    tools,
                    &model,
                    self.config.max_tokens,
                    self.config.temperature,
                    workspace_root,
                )
            }
        };
        let mut text = !tools.is_empty() && self.uses_text_calls(&model);
        let mut resp = self.send(&url, &body_for(text)?).await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            // No native tools: describe them in the prompt instead, and
            // remember that for this model.
            if !text
                && !tools.is_empty()
                && self.config.tool_calls == LocalToolCalls::Auto
                && no_tool_support(&body)
            {
                tracing::info!("local model {model} has no tool support: text tool calls");
                self.text_models
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(model.clone());
                text = true;
                resp = self.send(&url, &body_for(true)?).await?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(explain(status, &body, &model));
                }
            } else {
                return Err(explain(status, &body, &model));
            }
        }
        let stream = spawn_openai_stream(resp, "local");
        Ok(if text {
            text_tool_stream(stream)
        } else {
            stream
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_listed_without_embedding_ones() {
        let v = serde_json::json!({"data": [
            {"id": "qwen3-coder:30b"}, {"id": "nomic-embed-text"}, {"id": "llama3.1"}
        ]});
        assert_eq!(model_ids(&v), vec!["qwen3-coder:30b", "llama3.1"]);
        assert!(model_ids(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn common_server_errors_say_what_to_do() {
        let e = explain(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"registry.ollama.ai/library/gemma:2b does not support tools"}}"#,
            "gemma:2b",
        );
        assert!(e.to_string().contains("can't call tools"), "{e}");
        let e = explain(
            reqwest::StatusCode::NOT_FOUND,
            r#"{"error":{"message":"model \"x\" not found, try pulling it first"}}"#,
            "x",
        );
        assert!(e.to_string().contains("ollama pull x"), "{e}");
    }

    #[test]
    fn text_mode_writes_tools_calls_and_results_as_text() {
        use dcode_ai_common::message::MessageToolCall;
        let tools = vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: serde_json::json!({"type": "object"}),
        }];
        let msgs = vec![
            Message::system("You are dcode-ai."),
            Message::user("open a.rs"),
            Message::assistant_with_tool_calls(
                "",
                vec![MessageToolCall {
                    id: "c1".into(),
                    name: "read_file".into(),
                    arguments: serde_json::json!({"path": "a.rs"}),
                }],
            ),
            Message::tool("c1", "fn main() {}"),
        ];
        let out = text_mode_messages(&msgs, &tools);
        let roles: Vec<Role> = out.iter().map(|m| m.role.clone()).collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::User]
        );
        let sys = out[0].content.to_summary_text();
        assert!(sys.starts_with("You are dcode-ai."));
        assert!(sys.contains("### read_file"), "{sys}");
        assert!(out[2].content.to_summary_text().contains("<tool_call>"));
        assert!(out[2].tool_calls.is_none());
        let result = out[3].content.to_summary_text();
        assert!(
            result.contains(r#"<tool_result id="c1" name="read_file">"#),
            "{result}"
        );
        assert!(out.iter().all(|m| m.tool_call_id.is_none()));
    }

    /// A model without tool support: the server refuses `tools`, dcode-ai
    /// retries with text calls, turns `<tool_call>` into a tool call, and
    /// goes straight to text the next time.
    #[tokio::test]
    async fn a_model_without_tools_falls_back_to_text_calls() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let posts = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let posts2 = posts.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut req = Vec::new();
                let mut buf = vec![0u8; 65536];
                // Read the headers and the whole body.
                loop {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    let Some(end) = text.find("\r\n\r\n") else {
                        if n == 0 { break } else { continue }
                    };
                    let len = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if n == 0 || req.len() >= end + 4 + len {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&req).to_string();
                let (status, body) = if req.starts_with("POST") {
                    posts2.lock().unwrap().push(req.clone());
                    if req.contains("\"tools\"") {
                        (
                            "400 Bad Request",
                            r#"{"error":{"message":"tiny does not support tools"}}"#.to_string(),
                        )
                    } else {
                        let d = |t: &str| {
                            format!(
                                "data: {}\n\n",
                                serde_json::json!({"choices":[{"delta":{"content":t}}]})
                            )
                        };
                        (
                            "200 OK",
                            format!(
                                "{}{}{}data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n",
                                d("Reading it. <tool_"),
                                d(
                                    "call>\n{\"name\": \"read_file\", \"input\": {\"path\": \"a.rs\"}}\n</tool_call>"
                                ),
                                d("\n"),
                            ),
                        )
                    }
                } else {
                    ("200 OK", r#"{"data":[{"id":"tiny"}]}"#.to_string())
                };
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        let mut cfg = DcodeAiConfig::default();
        cfg.provider.local.base_url = base;
        let p = LocalProvider::from_config(&cfg).unwrap();
        let tools = vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: serde_json::json!({"type": "object"}),
        }];
        for round in 0..2 {
            let mut rx = p
                .chat(
                    &[Message::user("open a.rs")],
                    &tools,
                    "",
                    std::path::Path::new("."),
                )
                .await
                .unwrap();
            let (mut text, mut calls, mut stop) = (String::new(), Vec::new(), None);
            while let Some(c) = rx.recv().await {
                match c {
                    StreamChunk::TextDelta(t) => text.push_str(&t),
                    StreamChunk::ToolUse(c) => calls.push(c),
                    StreamChunk::Stop(r) => stop = Some(r),
                    _ => {}
                }
            }
            assert_eq!(text.trim(), "Reading it.", "round {round}");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].name, "read_file");
            assert_eq!(calls[0].input["path"], "a.rs");
            assert!(matches!(stop, Some(StopReason::ToolUse)));
        }
        let posts = posts.lock().unwrap();
        // Refused once, then text mode (remembered for the second round).
        assert_eq!(posts.len(), 3, "{posts:?}");
        assert!(posts[1].contains("Available tools") && !posts[1].contains("\"tools\""));
    }

    /// A tiny OpenAI-compatible server: `/models` and a streamed reply.
    #[tokio::test]
    async fn chats_with_a_server_and_picks_its_first_model() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"data":[{"id":"tiny-coder"}]}"#.to_string()
                } else {
                    *seen2.lock().unwrap() = req.clone();
                    "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string()
                };
                let ctype = if req.starts_with("GET") {
                    "application/json"
                } else {
                    "text/event-stream"
                };
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        let mut cfg = DcodeAiConfig::default();
        cfg.provider.local.base_url = base;
        let p = LocalProvider::from_config(&cfg).unwrap();
        let mut rx = p
            .chat(&[Message::user("hi")], &[], "", std::path::Path::new("."))
            .await
            .unwrap();
        let mut text = String::new();
        while let Some(c) = rx.recv().await {
            if let StreamChunk::TextDelta(t) = c {
                text.push_str(&t);
            }
        }
        assert_eq!(text, "hello");
        assert!(seen.lock().unwrap().contains("\"model\":\"tiny-coder\""));
    }
}
