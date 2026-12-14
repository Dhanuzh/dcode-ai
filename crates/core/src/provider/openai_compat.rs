use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use dcode_ai_common::message::{ContentPart, Message, MessageContent, Role};
use dcode_ai_common::tool::{ToolCall, ToolDefinition};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::{ProviderError, StopReason, StreamChunk};

fn extract_reasoning_text(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str()
        && !text.is_empty()
    {
        return Some(text.to_string());
    }

    if let Some(obj) = value.as_object() {
        for key in [
            "text",
            "content",
            "reasoning",
            "reasoning_content",
            "thinking",
        ] {
            if let Some(v) = obj.get(key)
                && let Some(found) = extract_reasoning_text(v)
            {
                return Some(found);
            }
        }
    }

    if let Some(items) = value.as_array() {
        let merged = items
            .iter()
            .filter_map(extract_reasoning_text)
            .collect::<String>();
        if !merged.is_empty() {
            return Some(merged);
        }
    }

    None
}

const THINK_OPEN: &str = "<think>";
const THINK_CLOSE: &str = "</think>";

/// Splits a streamed `content` field into reasoning vs visible-text segments by
/// tracking `<think>…</think>` tags across chunk boundaries. Some providers
/// (e.g. DeepSeek via aggregators) inline reasoning as `<think>` tags in the
/// content instead of a separate `reasoning_content` field; without this the
/// tags leak into the assistant reply.
#[derive(Default)]
struct ThinkSplitter {
    in_think: bool,
    carry: String,
}

impl ThinkSplitter {
    /// Returns ordered `(is_reasoning, text)` segments for one content delta.
    fn feed(&mut self, input: &str) -> Vec<(bool, String)> {
        let mut work = std::mem::take(&mut self.carry);
        work.push_str(input);
        let mut out: Vec<(bool, String)> = Vec::new();
        loop {
            let marker = if self.in_think {
                THINK_CLOSE
            } else {
                THINK_OPEN
            };
            if let Some(pos) = work.find(marker) {
                let before = work[..pos].to_string();
                if !before.is_empty() {
                    out.push((self.in_think, before));
                }
                self.in_think = !self.in_think;
                work = work[pos + marker.len()..].to_string();
            } else {
                // Hold back a tail that could be the start of a split marker.
                let keep = partial_marker_tail_len(&work, marker);
                let split = work.len() - keep;
                if split > 0 {
                    out.push((self.in_think, work[..split].to_string()));
                }
                self.carry = work[split..].to_string();
                break;
            }
        }
        out
    }

    /// Drain any held-back tail (an incomplete marker that never completed) as
    /// visible text, for the end of the stream.
    fn flush(&mut self) -> Option<String> {
        if self.carry.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.carry))
        }
    }
}

/// Largest `k` such that the last `k` bytes of `s` equal the first `k` bytes of
/// `marker` (a possible split-marker prefix). Markers are ASCII, so the split
/// always lands on a char boundary.
fn partial_marker_tail_len(s: &str, marker: &str) -> usize {
    let max = marker.len().saturating_sub(1).min(s.len());
    (1..=max)
        .rev()
        .find(|&k| s.as_bytes()[s.len() - k..] == marker.as_bytes()[..k])
        .unwrap_or(0)
}

fn extract_internal_reasoning_delta(delta: &Value) -> Option<String> {
    for key in [
        "reasoning_content",
        "reasoning",
        "thinking",
        "thinking_content",
        "thinkingContent",
        "reasoning_text",
        "reasoningText",
        "reasoning_delta",
        "reasoningDelta",
        "reasoningContent",
    ] {
        let Some(value) = delta.get(key) else {
            continue;
        };
        if let Some(text) = extract_reasoning_text(value) {
            return Some(text);
        }
    }
    None
}

/// Sanitize a tool `parameters` JSON Schema for strict validators (e.g.
/// MiniMax/Xiaomi via OpenCode Zen), which reject structural keywords set to
/// `null`. Some tools — and especially MCP servers — emit `"required": null`
/// (or a null `properties`/`items`/`enum`) instead of omitting the key, which
/// fails schema meta-validation ("None is not of type 'array'"). Drops those
/// null-valued structural keywords recursively; everything else is preserved.
pub(crate) fn sanitize_tool_schema(value: &Value) -> Value {
    const STRUCTURAL_KEYS: &[&str] = &[
        "required",
        "properties",
        "items",
        "enum",
        "allOf",
        "anyOf",
        "oneOf",
    ];
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if v.is_null() && STRUCTURAL_KEYS.contains(&k.as_str()) {
                    continue;
                }
                out.insert(k.clone(), sanitize_tool_schema(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(sanitize_tool_schema).collect()),
        other => other.clone(),
    }
}

pub fn openai_request_body(
    messages: &[Message],
    tools: &[ToolDefinition],
    model: &str,
    max_tokens: u32,
    temperature: f32,
    workspace_root: &Path,
) -> Result<Value, ProviderError> {
    let tools = if tools.is_empty() {
        None
    } else {
        Some(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": sanitize_tool_schema(&tool.parameters),
                        }
                    })
                })
                .collect::<Vec<_>>(),
        )
    };

    let mut body = json!({
        "model": crate::provider::api_model_id(model),
        "messages": to_openai_messages(messages, workspace_root, model_supports_vision(model))?,
        "stream": true,
        "stream_options": {
            "include_usage": true
        },
        "max_tokens": max_tokens,
        "temperature": temperature,
    });
    // No `"tools": null` for tool-less requests (compaction summaries):
    // strict endpoints reject it.
    if let Some(tools) = tools {
        body["tools"] = json!(tools);
    }
    Ok(body)
}

/// Request body for the OpenAI Responses API (`POST /responses`), always
/// streamed and stateless (`store: false`). Reasoning models (gpt-5, o-series)
/// reject `temperature`, so it is never sent; a reasoning summary is requested
/// so the TUI can show what the model is thinking.
pub fn openai_responses_request_body(
    messages: &[Message],
    tools: &[ToolDefinition],
    model: &str,
    max_tokens: u32,
    workspace_root: &Path,
) -> Result<Value, ProviderError> {
    let mut instructions = Vec::new();
    let mut input_items = Vec::new();

    for message in messages {
        match message.role {
            Role::System => instructions.push(tool_content_string(&message.content)),
            _ => input_items.extend(message_to_responses_input_items(message, workspace_root)?),
        }
    }

    let mut body = json!({
        "model": crate::provider::api_model_id(model),
        "input": input_items,
        "stream": true,
        "store": false,
        "max_output_tokens": max_tokens,
    });
    if responses_model_reasons(model) {
        body["reasoning"] = json!({ "summary": "auto" });
    }

    if !instructions.is_empty() {
        body["instructions"] = json!(instructions.join("\n\n"));
    }

    if !tools.is_empty() {
        body["tools"] = Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": sanitize_tool_schema(&tool.parameters),
                    })
                })
                .collect(),
        );
        body["tool_choice"] = json!("auto");
    }

    Ok(body)
}

fn responses_model_reasons(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.contains("gpt-5")
        || m.contains("gpt-6")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
}

const STREAM_CHUNK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

pub fn spawn_openai_stream(
    response: reqwest::Response,
    provider_name: &'static str,
) -> tokio::sync::mpsc::Receiver<StreamChunk> {
    let mut byte_stream = response.bytes_stream();
    let (tx, rx) = tokio::sync::mpsc::channel(64);

    tokio::spawn(async move {
        let mut buffer = String::new();
        let mut tool_calls: BTreeMap<u64, ToolCallAccumulator> = BTreeMap::new();
        let mut think = ThinkSplitter::default();

        loop {
            let item = match tokio::time::timeout(STREAM_CHUNK_TIMEOUT, byte_stream.next()).await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(_elapsed) => {
                    let _ = tx
                        .send(StreamChunk::Error(format!(
                            "{provider_name} stream timed out (no data for {}s)",
                            STREAM_CHUNK_TIMEOUT.as_secs()
                        )))
                        .await;
                    break;
                }
            };
            let chunk = match item {
                Ok(chunk) => chunk,
                Err(err) => {
                    let _ = tx
                        .send(StreamChunk::Error(format!(
                            "{provider_name} stream error: {err}"
                        )))
                        .await;
                    break;
                }
            };

            buffer.push_str(&String::from_utf8_lossy(&chunk));

            while let Some(nl) = buffer.find('\n') {
                let raw = buffer[..nl].to_string();
                buffer.drain(..=nl);
                let line = raw.trim_end_matches('\r').trim();

                if line.is_empty() || line.starts_with(':') {
                    continue;
                }

                if !line.starts_with("data:") {
                    continue;
                }

                let data = line["data:".len()..].trim();
                if data == "[DONE]" {
                    if let Some(tail) = think.flush() {
                        let _ = tx.send(StreamChunk::TextDelta(tail)).await;
                    }
                    flush_openai_tool_calls(&tx, &mut tool_calls).await;
                    let _ = tx.send(StreamChunk::Done).await;
                    return;
                }

                let Ok(event) = serde_json::from_str::<Value>(data) else {
                    continue;
                };

                if let Some(usage) = event.get("usage") {
                    let input_tokens = usage["prompt_tokens"].as_u64().unwrap_or(0);
                    let output_tokens = usage["completion_tokens"].as_u64().unwrap_or(0);
                    if input_tokens > 0 || output_tokens > 0 {
                        let _ = tx
                            .send(StreamChunk::Usage {
                                input_tokens,
                                output_tokens,
                            })
                            .await;
                    }
                }

                let Some(choices) = event["choices"].as_array() else {
                    continue;
                };

                for choice in choices {
                    let delta = &choice["delta"];
                    let reasoning = extract_internal_reasoning_delta(delta)
                        .or_else(|| extract_internal_reasoning_delta(choice));
                    if let Some(text) = reasoning {
                        let _ = tx.send(StreamChunk::InternalDelta(text)).await;
                    }
                    if let Some(text) = delta["content"].as_str()
                        && !text.is_empty()
                    {
                        for (is_reasoning, seg) in think.feed(text) {
                            let chunk = if is_reasoning {
                                StreamChunk::InternalDelta(seg)
                            } else {
                                StreamChunk::TextDelta(seg)
                            };
                            let _ = tx.send(chunk).await;
                        }
                    }

                    if let Some(tool_deltas) = delta["tool_calls"].as_array() {
                        for tool_delta in tool_deltas {
                            let index = tool_delta["index"].as_u64().unwrap_or(0);
                            let entry = tool_calls.entry(index).or_default();
                            if let Some(id) = tool_delta["id"].as_str() {
                                entry.id = id.to_string();
                            }
                            if let Some(name) = tool_delta["function"]["name"].as_str() {
                                entry.name.push_str(name);
                            }
                            if let Some(arguments) = tool_delta["function"]["arguments"].as_str() {
                                entry.arguments.push_str(arguments);
                            }
                        }
                    }
                    if let Some(function_call) = delta.get("function_call") {
                        let entry = tool_calls.entry(0).or_default();
                        if let Some(name) = function_call["name"].as_str() {
                            entry.name.push_str(name);
                        }
                        if let Some(arguments) = function_call["arguments"].as_str() {
                            entry.arguments.push_str(arguments);
                        }
                    }

                    if choice["finish_reason"].as_str() == Some("tool_calls") {
                        flush_openai_tool_calls(&tx, &mut tool_calls).await;
                    }
                }
            }
        }

        if let Some(tail) = think.flush() {
            let _ = tx.send(StreamChunk::TextDelta(tail)).await;
        }
        flush_openai_tool_calls(&tx, &mut tool_calls).await;
        let _ = tx.send(StreamChunk::Done).await;
    });

    rx
}

/// Parse a streamed Responses API reply into [`StreamChunk`]s.
pub fn spawn_openai_responses_stream(
    response: reqwest::Response,
    provider_name: &'static str,
) -> tokio::sync::mpsc::Receiver<StreamChunk> {
    let (tx, rx) = tokio::sync::mpsc::channel(64);

    tokio::spawn(async move {
        let mut byte_stream = response.bytes_stream();
        let mut buffer = String::new();
        let mut current_event = String::new();
        // Keyed by `output_index`: Copilot obfuscates `item_id` differently on
        // every event, so it cannot correlate deltas with their item.
        let mut tool_calls: BTreeMap<u64, ToolCallAccumulator> = BTreeMap::new();
        // `output_text.done` repeats the whole text; only use it when no
        // deltas arrived for that item.
        let mut text_items_streamed: std::collections::HashSet<u64> =
            std::collections::HashSet::new();

        loop {
            let item = match tokio::time::timeout(STREAM_CHUNK_TIMEOUT, byte_stream.next()).await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(_elapsed) => {
                    let _ = tx
                        .send(StreamChunk::Error(format!(
                            "{provider_name} stream timed out (no data for {}s)",
                            STREAM_CHUNK_TIMEOUT.as_secs()
                        )))
                        .await;
                    let _ = tx.send(StreamChunk::Done).await;
                    return;
                }
            };
            let chunk = match item {
                Ok(chunk) => chunk,
                Err(err) => {
                    let _ = tx
                        .send(StreamChunk::Error(format!(
                            "{provider_name} stream error: {err}"
                        )))
                        .await;
                    let _ = tx.send(StreamChunk::Done).await;
                    return;
                }
            };

            buffer.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(nl) = buffer.find('\n') {
                let raw = buffer[..nl].to_string();
                buffer.drain(..=nl);
                let line = raw.trim_end_matches('\r').trim();

                if line.is_empty() || line.starts_with(':') {
                    continue;
                }
                if let Some(ev) = line.strip_prefix("event:") {
                    current_event = ev.trim().to_string();
                    continue;
                }
                if !line.starts_with("data:") {
                    continue;
                }
                let data = line["data:".len()..].trim();
                if data == "[DONE]" {
                    flush_openai_tool_calls(&tx, &mut tool_calls).await;
                    let _ = tx.send(StreamChunk::Done).await;
                    return;
                }

                let Ok(event) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                let event_type = match event.get("type").and_then(|v| v.as_str()) {
                    Some(t) => t.to_string(),
                    None => current_event.clone(),
                };
                let index = event
                    .get("output_index")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                match event_type.as_str() {
                    "response.output_text.delta" => {
                        if let Some(delta) = event.get("delta").and_then(|v| v.as_str())
                            && !delta.is_empty()
                        {
                            text_items_streamed.insert(index);
                            let _ = tx.send(StreamChunk::TextDelta(delta.to_string())).await;
                        }
                    }
                    "response.output_text.done" => {
                        if !text_items_streamed.contains(&index)
                            && let Some(text) = event.get("text").and_then(|v| v.as_str())
                            && !text.is_empty()
                        {
                            let _ = tx.send(StreamChunk::TextDelta(text.to_string())).await;
                        }
                    }
                    "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                        if let Some(delta) = event.get("delta").and_then(|v| v.as_str())
                            && !delta.is_empty()
                        {
                            let _ = tx.send(StreamChunk::InternalDelta(delta.to_string())).await;
                        }
                    }
                    "response.output_item.added" | "response.output_item.done" => {
                        let item = event.get("item").unwrap_or(&event);
                        if item.get("type").and_then(|v| v.as_str()) == Some("function_call") {
                            let acc = tool_calls.entry(index).or_default();
                            let field = |k: &str| item.get(k).and_then(|v| v.as_str());
                            if let Some(call_id) = field("call_id") {
                                acc.id = call_id.to_string();
                            }
                            if let Some(name) = field("name") {
                                acc.name = name.to_string();
                            }
                            // The finished item carries the complete arguments.
                            if let Some(args) = field("arguments")
                                && !args.is_empty()
                            {
                                acc.arguments = args.to_string();
                            }
                        }
                    }
                    "response.function_call_arguments.delta" => {
                        if let Some(acc) = tool_calls.get_mut(&index)
                            && let Some(delta) = event.get("delta").and_then(|v| v.as_str())
                        {
                            acc.arguments.push_str(delta);
                        }
                    }
                    "response.function_call_arguments.done" => {
                        if let Some(acc) = tool_calls.get_mut(&index) {
                            if let Some(args) = event.get("arguments").and_then(|v| v.as_str()) {
                                acc.arguments = args.to_string();
                            }
                            if acc.name.is_empty()
                                && let Some(name) = event.get("name").and_then(|v| v.as_str())
                            {
                                acc.name = name.to_string();
                            }
                        }
                    }
                    "response.completed" | "response.incomplete" => {
                        if let Some(usage) = event.pointer("/response/usage") {
                            let input_tokens = usage["input_tokens"].as_u64().unwrap_or(0);
                            let output_tokens = usage["output_tokens"].as_u64().unwrap_or(0);
                            if input_tokens > 0 || output_tokens > 0 {
                                let _ = tx
                                    .send(StreamChunk::Usage {
                                        input_tokens,
                                        output_tokens,
                                    })
                                    .await;
                            }
                        }
                        if event_type == "response.incomplete" {
                            let reason = event
                                .pointer("/response/incomplete_details/reason")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown");
                            if reason == "max_output_tokens" {
                                let _ = tx.send(StreamChunk::Stop(StopReason::MaxTokens)).await;
                            } else {
                                let _ = tx
                                    .send(StreamChunk::Error(format!(
                                        "{provider_name} response incomplete: {reason}"
                                    )))
                                    .await;
                            }
                        }
                        flush_openai_tool_calls(&tx, &mut tool_calls).await;
                        let _ = tx.send(StreamChunk::Done).await;
                        return;
                    }
                    "response.failed" | "error" => {
                        let msg = event
                            .pointer("/response/error/message")
                            .or_else(|| event.pointer("/error/message"))
                            .or_else(|| event.get("message"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("responses stream error");
                        let code = event
                            .pointer("/response/error/code")
                            .or_else(|| event.pointer("/error/code"))
                            .or_else(|| event.get("code"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let chunk = match fatal_responses_error(code) {
                            Some(why) => StreamChunk::FatalError(format!("{provider_name}: {why}")),
                            None if code.is_empty() => {
                                StreamChunk::Error(format!("{provider_name}: {msg}"))
                            }
                            None => StreamChunk::Error(format!("{provider_name}: {msg} ({code})")),
                        };
                        let _ = tx.send(chunk).await;
                        let _ = tx.send(StreamChunk::Done).await;
                        return;
                    }
                    _ => {}
                }
            }
        }
        // The connection closed before `response.completed`: whatever
        // arrived may be cut short, so it is not a finished reply.
        let _ = tx
            .send(StreamChunk::Error(format!(
                "{provider_name} stream ended before the response completed"
            )))
            .await;
        let _ = tx.send(StreamChunk::Done).await;
    });

    rx
}

/// Responses-API error codes that retrying cannot fix, with what to do.
/// (ChatGPT plan usage: OpenAI never moves such a request to other billing.)
pub fn fatal_responses_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "subscription_sharing_usage_limit_exceeded" => {
            "your ChatGPT plan's usage limit is reached — see ChatGPT settings → Usage, \
             or switch provider with /provider"
        }
        "subscription_sharing_user_not_eligible" => {
            "this ChatGPT account's plan can't be used by other apps"
        }
        "subscription_sharing_invalid_user" => {
            "the ChatGPT sign-in is no longer valid — run `dcode-ai login codex`"
        }
        "subscription_sharing_route_not_supported"
        | "chatpass_v2_scope_not_authorized"
        | "chatpass_v2_invalid_authorization_context" => {
            "the ChatGPT sign-in doesn't allow this request — run `dcode-ai login codex` and allow plan usage"
        }
        "subscription_sharing_unsupported_capability" => {
            "the ChatGPT plan route doesn't support part of this request"
        }
        _ => return None,
    })
}

pub fn map_provider_error(status: reqwest::StatusCode, body_text: String) -> ProviderError {
    match status.as_u16() {
        401 | 403 => ProviderError::AuthError(body_text),
        404 => ProviderError::ModelNotFound(body_text),
        429 => ProviderError::RateLimited {
            retry_after_ms: 1000,
        },
        // 5xx ("Internal server error", 502/503/504 gateway/overload) is the
        // provider's own infrastructure failing, not a bad request — almost
        // always clears on retry (common with free/overloaded model tiers).
        500..=599 => ProviderError::Transient(body_text),
        _ => ProviderError::RequestFailed(body_text),
    }
}

#[derive(Default)]
struct ToolCallAccumulator {
    id: String,
    name: String,
    arguments: String,
}

async fn flush_openai_tool_calls(
    tx: &tokio::sync::mpsc::Sender<StreamChunk>,
    tool_calls: &mut BTreeMap<u64, ToolCallAccumulator>,
) {
    let drained = std::mem::take(tool_calls);
    for (index, call) in drained {
        if call.name.is_empty() {
            continue;
        }

        let input = if call.arguments.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&call.arguments) {
                Ok(v) => v,
                Err(err) => {
                    // A truncated/garbled tool call must never run or vanish.
                    let _ = tx
                        .send(StreamChunk::Error(format!(
                            "tool call `{}` arrived with invalid JSON input ({err}); the response was likely truncated",
                            call.name
                        )))
                        .await;
                    continue;
                }
            }
        };
        let _ = tx
            .send(StreamChunk::ToolUse(ToolCall {
                id: if call.id.is_empty() {
                    format!("tool-call-{index}")
                } else {
                    call.id
                },
                name: call.name,
                input,
            }))
            .await;
    }
}

fn tool_content_string(content: &MessageContent) -> String {
    match content {
        MessageContent::Text(t) => t.clone(),
        MessageContent::Parts(_) => content.to_summary_text(),
    }
}

/// Whether a model accepts image content parts. Defaults to true; known
/// text-only models (the DeepSeek family) are excluded so we don't send
/// `image_url` blocks they reject with a deserialize error.
fn model_supports_vision(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    !m.contains("deepseek")
}

fn openai_user_content_value(
    content: &MessageContent,
    workspace_root: &Path,
    supports_vision: bool,
) -> Result<Value, ProviderError> {
    match content {
        MessageContent::Text(s) => Ok(json!(s)),
        MessageContent::Parts(parts) => {
            let mut blocks = Vec::new();
            for p in parts {
                match p {
                    ContentPart::Text { text } => {
                        blocks.push(json!({
                            "type": "text",
                            "text": text,
                        }));
                    }
                    ContentPart::Image { .. } if !supports_vision => {
                        blocks.push(json!({
                            "type": "text",
                            "text": "[image attached, but the current model does not support image input]",
                        }));
                    }
                    ContentPart::Image { media_type, path } => {
                        let full = workspace_root.join(path);
                        // Sized for the model (no bigger than it uses).
                        let (bytes, media_type) = crate::image_shrink::read_for_model(
                            &full, media_type,
                        )
                        .map_err(|e| {
                            ProviderError::RequestFailed(format!(
                                "failed to read image {}: {e}",
                                full.display()
                            ))
                        })?;
                        let b64 = B64.encode(bytes);
                        let url = format!("data:{media_type};base64,{b64}");
                        blocks.push(json!({
                            "type": "image_url",
                            "image_url": { "url": url }
                        }));
                    }
                }
            }
            Ok(Value::Array(blocks))
        }
    }
}

fn responses_user_content(
    content: &MessageContent,
    workspace_root: &Path,
) -> Result<Vec<Value>, ProviderError> {
    match content {
        MessageContent::Text(s) => Ok(vec![json!({
            "type": "input_text",
            "text": s,
        })]),
        MessageContent::Parts(parts) => {
            let mut out = Vec::new();
            for p in parts {
                match p {
                    ContentPart::Text { text } => out.push(json!({
                        "type": "input_text",
                        "text": text,
                    })),
                    ContentPart::Image { media_type, path } => {
                        let full = workspace_root.join(path);
                        // Sized for the model (no bigger than it uses).
                        let (bytes, media_type) = crate::image_shrink::read_for_model(
                            &full, media_type,
                        )
                        .map_err(|e| {
                            ProviderError::RequestFailed(format!(
                                "failed to read image {}: {e}",
                                full.display()
                            ))
                        })?;
                        let b64 = B64.encode(bytes);
                        let url = format!("data:{media_type};base64,{b64}");
                        out.push(json!({
                            "type": "input_image",
                            "image_url": url,
                        }));
                    }
                }
            }
            Ok(out)
        }
    }
}

fn message_to_responses_input_items(
    message: &Message,
    workspace_root: &Path,
) -> Result<Vec<Value>, ProviderError> {
    let mut items = Vec::new();

    match message.role {
        Role::User => {
            items.push(json!({
                "type": "message",
                "role": "user",
                "content": responses_user_content(&message.content, workspace_root)?,
            }));
        }
        Role::Assistant => {
            if let Some(calls) = &message.tool_calls {
                if !message.content.is_empty() {
                    items.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{
                            "type": "output_text",
                            "text": tool_content_string(&message.content),
                        }],
                    }));
                }
                for call in calls {
                    items.push(json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.name,
                        "arguments": serde_json::to_string(&call.arguments).unwrap_or_else(|_| "{}".into()),
                    }));
                }
            } else {
                items.push(json!({
                    "type": "message",
                    "role": "assistant",
                    "content": [{
                        "type": "output_text",
                        "text": tool_content_string(&message.content),
                    }],
                }));
            }
        }
        Role::Tool => {
            items.push(json!({
                "type": "function_call_output",
                "call_id": message.tool_call_id.clone().unwrap_or_default(),
                "output": tool_content_string(&message.content),
            }));
        }
        Role::System => {}
    }

    Ok(items)
}

fn to_openai_messages(
    messages: &[Message],
    workspace_root: &Path,
    supports_vision: bool,
) -> Result<Vec<Value>, ProviderError> {
    let mut out = Vec::new();

    for message in messages {
        match message.role {
            Role::System => out.push(json!({
                "role": "system",
                "content": tool_content_string(&message.content),
            })),
            Role::User => {
                let c =
                    openai_user_content_value(&message.content, workspace_root, supports_vision)?;
                out.push(json!({
                    "role": "user",
                    "content": c,
                }));
            }
            Role::Assistant => {
                let mut value = json!({
                    "role": "assistant",
                    "content": if message.content.is_empty() && message.tool_calls.is_some() {
                        Value::Null
                    } else {
                        openai_user_content_value(&message.content, workspace_root, supports_vision)?
                    },
                });

                if let Some(calls) = &message.tool_calls {
                    value["tool_calls"] = Value::Array(
                        calls
                            .iter()
                            .map(|call| {
                                json!({
                                    "id": call.id,
                                    "type": "function",
                                    "function": {
                                        "name": call.name,
                                        "arguments": serde_json::to_string(&call.arguments).unwrap_or_else(|_| "{}".into()),
                                    }
                                })
                            })
                            .collect(),
                    );
                }
                if let Some(reasoning_content) = &message.reasoning_content {
                    value["reasoning_content"] = json!(reasoning_content);
                }

                out.push(value);
            }
            Role::Tool => out.push(json!({
                "role": "tool",
                "tool_call_id": message.tool_call_id,
                "content": tool_content_string(&message.content),
            })),
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::test_support::{collect_chunks, spawn_sse_server};
    use dcode_ai_common::message::MessageToolCall;
    use serde_json::json;

    fn split_all(chunks: &[&str]) -> (String, String) {
        let mut s = ThinkSplitter::default();
        let (mut reasoning, mut text) = (String::new(), String::new());
        for c in chunks {
            for (is_reasoning, seg) in s.feed(c) {
                if is_reasoning {
                    reasoning.push_str(&seg);
                } else {
                    text.push_str(&seg);
                }
            }
        }
        if let Some(tail) = s.flush() {
            text.push_str(&tail);
        }
        (reasoning, text)
    }

    #[test]
    fn think_splitter_routes_inline_tags_to_reasoning() {
        let (r, t) = split_all(&["<think>planning</think>hello world"]);
        assert_eq!(r, "planning");
        assert_eq!(t, "hello world");
    }

    #[test]
    fn think_splitter_handles_tags_split_across_chunks() {
        // Markers arrive split across delta boundaries.
        let (r, t) = split_all(&["<thi", "nk>deep ", "thought</thi", "nk>visible"]);
        assert_eq!(r, "deep thought");
        assert_eq!(t, "visible");
    }

    #[test]
    fn think_splitter_passes_plain_text_through() {
        let (r, t) = split_all(&["just ", "text"]);
        assert!(r.is_empty());
        assert_eq!(t, "just text");
    }

    #[test]
    fn model_vision_excludes_deepseek() {
        assert!(model_supports_vision("gpt-4o"));
        assert!(model_supports_vision("claude-opus-4"));
        assert!(!model_supports_vision("deepseek-chat"));
        assert!(!model_supports_vision("DeepSeek-R1"));
    }

    #[test]
    fn sanitize_tool_schema_drops_null_structural_keywords() {
        // `"required": null` (what MCP/tools sometimes emit) is dropped so strict
        // validators (MiniMax/Xiaomi) don't reject it as "None is not of type 'array'".
        let schema = json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": null
        });
        let out = sanitize_tool_schema(&schema);
        assert!(out.get("required").is_none());
        assert_eq!(out["properties"]["path"]["type"], "string");

        // Nested null keywords are dropped too.
        let nested = json!({
            "type": "object",
            "properties": { "obj": { "type": "object", "required": null } }
        });
        let out2 = sanitize_tool_schema(&nested);
        assert!(out2["properties"]["obj"].get("required").is_none());

        // A valid `required` array is preserved untouched.
        let ok = json!({ "type": "object", "required": ["a", "b"] });
        assert_eq!(sanitize_tool_schema(&ok)["required"], json!(["a", "b"]));
    }

    #[test]
    fn reasoning_delta_accepts_multiple_shapes() {
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoning_content":"r1"})),
            Some("r1".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoning":"r2"})),
            Some("r2".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"thinking":{"text":"r3"}})),
            Some("r3".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoning":[{"text":"a"},{"text":"b"}]})),
            Some("ab".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoning":{"content":"r4"}})),
            Some("r4".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoning_delta":{"content":"r5"}})),
            Some("r5".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"reasoningContent":"r6"})),
            Some("r6".into())
        );
        assert_eq!(
            extract_internal_reasoning_delta(&json!({"content":"assistant text only"})),
            None
        );
    }

    #[tokio::test]
    async fn chat_stream_parses_legacy_function_call_delta() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"function_call\":{\"name\":\"lookup\",\"arguments\":\"{\\\"path\\\":\\\"src\\\"}\"}},\"index\":0,\"finish_reason\":null}]}\n\n",
            "data: [DONE]\n\n"
        )
        .to_string();
        let base_url = spawn_sse_server(body, 200, |_| {});
        let response = crate::http::client()
            .get(base_url)
            .send()
            .await
            .expect("mock response");

        let chunks = collect_chunks(spawn_openai_stream(response, "minimax")).await;

        assert!(
            matches!(&chunks[0], StreamChunk::ToolUse(call) if call.name == "lookup" && call.input == json!({"path":"src"}))
        );
        assert!(matches!(chunks.last(), Some(StreamChunk::Done)));
    }

    #[tokio::test]
    async fn chat_stream_fails_loudly_on_malformed_tool_arguments() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{bad-json\"}}]},\"index\":0,\"finish_reason\":null}]}\n\n",
            "data: [DONE]\n\n"
        )
        .to_string();
        let base_url = spawn_sse_server(body, 200, |_| {});
        let response = crate::http::client()
            .get(base_url)
            .send()
            .await
            .expect("mock response");

        let chunks = collect_chunks(spawn_openai_stream(response, "minimax")).await;

        assert!(!chunks.iter().any(|c| matches!(c, StreamChunk::ToolUse(_))));
        assert!(chunks.iter().any(
            |c| matches!(c, StreamChunk::Error(m) if m.contains("lookup") && m.contains("invalid JSON"))
        ));
        assert!(matches!(chunks.last(), Some(StreamChunk::Done)));
    }

    #[test]
    fn responses_request_body_maps_tools_and_history() {
        let body = openai_responses_request_body(
            &[
                Message::system("sys"),
                Message::user("hello"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![MessageToolCall {
                        id: "call_1".into(),
                        name: "read_file".into(),
                        arguments: json!({"path":"Cargo.toml"}),
                    }],
                ),
                Message::tool("call_1", "ok"),
            ],
            &[ToolDefinition {
                name: "read_file".into(),
                description: "Read file".into(),
                parameters: json!({"type":"object"}),
            }],
            "gpt-5.3-codex",
            1024,
            std::path::Path::new("."),
        )
        .expect("responses body");

        assert_eq!(body["model"], "gpt-5.3-codex");
        assert_eq!(body["instructions"], "sys");
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["max_output_tokens"], json!(1024));
        assert!(body.get("temperature").is_none());
        assert_eq!(body["reasoning"]["summary"], "auto");
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["name"], "read_file");
        let input = body["input"].as_array().expect("input array");
        assert!(input.iter().any(|v| v["type"] == "function_call"));
        assert!(input.iter().any(|v| v["type"] == "function_call_output"));
    }

    #[tokio::test]
    async fn responses_stream_parses_text_reasoning_tool_and_usage_once() {
        let body = concat!(
            "event: response.reasoning_summary_text.delta\n",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"plan\"}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"Hel\"}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"lo\"}\n\n",
            "data: {\"type\":\"response.output_text.done\",\"output_index\":1,\"text\":\"Hello\"}\n\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":2,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"lookup\"}}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":2,\"delta\":\"{\\\"path\\\":\"}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":2,\"delta\":\"\\\"src\\\"}\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":12,\"output_tokens\":8}}}\n\n",
        )
        .to_string();
        let base_url = spawn_sse_server(body, 200, |_| {});
        let response = crate::http::client()
            .get(base_url)
            .send()
            .await
            .expect("mock response");

        let chunks = collect_chunks(spawn_openai_responses_stream(response, "copilot")).await;

        let text: String = chunks
            .iter()
            .filter_map(|c| match c {
                StreamChunk::TextDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello", "done event must not duplicate streamed text");
        assert!(
            chunks
                .iter()
                .any(|c| matches!(c, StreamChunk::InternalDelta(t) if t == "plan"))
        );
        assert!(chunks.iter().any(|c| matches!(c,
            StreamChunk::ToolUse(call) if call.id == "call_1"
                && call.name == "lookup"
                && call.input == json!({"path":"src"}))));
        assert!(chunks.iter().any(|c| matches!(
            c,
            StreamChunk::Usage {
                input_tokens: 12,
                output_tokens: 8
            }
        )));
        assert!(matches!(chunks.last(), Some(StreamChunk::Done)));
    }

    #[tokio::test]
    async fn responses_stream_surfaces_failed_response() {
        let body = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"boom\"}}}\n\n".to_string();
        let base_url = spawn_sse_server(body, 200, |_| {});
        let response = crate::http::client()
            .get(base_url)
            .send()
            .await
            .expect("mock response");
        let chunks = collect_chunks(spawn_openai_responses_stream(response, "copilot")).await;
        assert!(
            chunks
                .iter()
                .any(|c| matches!(c, StreamChunk::Error(m) if m.contains("boom")))
        );
    }
}
