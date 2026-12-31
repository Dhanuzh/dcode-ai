//! The text tool-call protocol: tools described in the system prompt,
//! called by writing `<tool_call>{json}</tool_call>`, results sent back as
//! `<tool_result>` text. For models that can't call tools natively: Claude
//! through the `claude` binary, and local models without tool support.

use dcode_ai_common::message::{Message, MessageContent, Role};
use dcode_ai_common::tool::{ToolCall, ToolDefinition};
use serde_json::{Value, json};

use super::StreamChunk;

pub(super) const TOOL_OPEN: &str = "<tool_call>";
pub(super) const TOOL_CLOSE: &str = "</tool_call>";
/// Start of a tool result. Only dcode-ai writes these; if the model starts one
/// itself it is inventing results, so the turn is cut there.
pub(super) const RESULT_OPEN: &str = "<tool_result";
/// Claude's native function-call markup, which it sometimes writes instead of
/// `<tool_call>` — run those calls too rather than printing them.
pub(super) const INVOKE_OPENS: [&str; 2] =
    ["<invoke name=\"", concat!("<", "antml", ":invoke name=\"")];
pub(super) const INVOKE_CLOSES: [&str; 2] = ["</invoke>", concat!("</", "antml", ":invoke>")];
/// Wrapper tags around native calls; dropped from the visible text.
pub(super) const CALL_WRAPPERS: [&str; 4] = [
    "<function_calls>",
    "</function_calls>",
    concat!("<", "antml", ":function_calls>"),
    concat!("</", "antml", ":function_calls>"),
];
/// The same call this many times in one reply means the model is looping.
pub(super) const MAX_REPEATED_CALLS: usize = 3;
/// Agents one reply may start with the same task (`/bestof` takes up to 4).
const MAX_SAME_AGENTS: usize = 4;

pub(super) enum Flow {
    Continue,
    /// Fabricated tool results began: end the turn now with what was real.
    Cut,
    /// Receiver gone or malformed tool call: the turn failed.
    Abort,
}

/// Calls already sent in this reply, to drop repeats and spot a loop.
#[derive(Default)]
pub(super) struct SeenCalls {
    calls: std::collections::HashMap<String, usize>,
    repeats: usize,
}

/// Forward splitter output to the agent.
pub(super) async fn emit_segments(
    tx: &tokio::sync::mpsc::Sender<StreamChunk>,
    segments: Vec<Segment>,
    tool_calls: &mut usize,
    seen: &mut SeenCalls,
) -> Flow {
    for segment in segments {
        let parsed = match &segment {
            Segment::ToolCall(raw) => Some(parse_tool_call(raw)),
            Segment::Invoke(raw) => Some(parse_invoke(raw)),
            _ => None,
        };
        let chunk = match (segment, parsed) {
            (Segment::FabricatedResult, _) => return Flow::Cut,
            (Segment::Text(text), _) => {
                let text = CALL_WRAPPERS.iter().fold(text, |t, w| t.replace(w, ""));
                if text.is_empty() {
                    continue;
                }
                StreamChunk::TextDelta(text)
            }
            (_, Some(Ok((name, input)))) => {
                // A call repeated word for word in the same reply is a loop:
                // run it once, and end the reply if it keeps coming.
                // Agents are the exception: `/bestof` gives several the same
                // task on purpose.
                let most = if name == "spawn_subagent" {
                    MAX_SAME_AGENTS
                } else {
                    1
                };
                let times = seen.calls.entry(format!("{name} {input}")).or_default();
                *times += 1;
                if *times > most {
                    seen.repeats += 1;
                    if seen.repeats >= MAX_REPEATED_CALLS {
                        return Flow::Cut;
                    }
                    continue;
                }
                *tool_calls += 1;
                StreamChunk::ToolUse(ToolCall {
                    id: format!("cc_{}_{}", std::process::id(), next_call_seq()),
                    name,
                    input,
                })
            }
            // Like Claude Code: hand the parse error back to the model as a
            // failed tool result so it can fix the call, instead of failing
            // the whole turn.
            (Segment::ToolCall(raw) | Segment::Invoke(raw), Some(Err(err))) => {
                *tool_calls += 1;
                StreamChunk::ToolUse(invalid_call(&err, &raw))
            }
            (Segment::ToolCall(_) | Segment::Invoke(_), None) => continue,
        };
        if tx.send(chunk).await.is_err() {
            return Flow::Abort;
        }
    }
    Flow::Continue
}

/// A tool call that could not be parsed, sent through as the
/// `invalid_tool_call` tool so the model gets the error back.
pub(super) fn invalid_call(err: &str, raw: &str) -> ToolCall {
    ToolCall {
        id: format!("cc_{}_{}", std::process::id(), next_call_seq()),
        name: dcode_ai_common::tool::INVALID_TOOL_CALL.into(),
        input: json!({ "error": err, "raw": truncate(raw, 400) }),
    }
}

pub(super) fn next_call_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn parse_tool_call(raw: &str) -> Result<(String, Value), String> {
    let mut body = raw.trim();
    // Stray markup (`<br>`) around the JSON.
    while let Some((_, rest)) = stray_tag(body) {
        body = rest.trim_start();
    }
    while let Some(open) = body.rfind('<')
        && !body.starts_with("```")
        && matches!(stray_tag(&body[open..]), Some((_, "")))
    {
        body = body[..open].trim_end();
    }
    // Tolerate a fenced block inside the tags.
    let body = body
        .strip_prefix("```json")
        .or_else(|| body.strip_prefix("```"))
        .map(|b| b.trim_end().trim_end_matches("```").trim())
        .unwrap_or(body);
    let value: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let name = value["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or("missing \"name\"")?
        .to_string();
    let input = match value.get("input").or_else(|| value.get("arguments")) {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(other) => return Err(format!("\"input\" must be an object, got {other}")),
    };
    Ok((name, input))
}

/// A native `<invoke name="…">` call: the tool name and its
/// `<parameter name="…">value</parameter>` children (JSON values when they
/// parse as JSON, strings otherwise).
pub(super) fn parse_invoke(raw: &str) -> Result<(String, Value), String> {
    let raw = raw.replace(concat!("antml", ":"), "");
    let rest = raw
        .trim_start()
        .strip_prefix("<invoke name=\"")
        .ok_or("expected <invoke name=\"…\">")?;
    let end = rest.find('"').ok_or("unterminated tool name")?;
    let name = rest[..end].trim().to_string();
    if name.is_empty() {
        return Err("missing tool name".into());
    }
    let mut input = serde_json::Map::new();
    let mut body = &rest[end..];
    while let Some(p) = body.find("<parameter name=\"") {
        let after = &body[p + "<parameter name=\"".len()..];
        let q = after.find('"').ok_or("unterminated parameter name")?;
        let key = after[..q].to_string();
        let open_end = after[q..].find('>').ok_or("unterminated <parameter>")? + q + 1;
        let value_and_rest = &after[open_end..];
        let close = value_and_rest
            .find("</parameter>")
            .ok_or_else(|| format!("parameter `{key}` was never closed"))?;
        let text = &value_and_rest[..close];
        let value = match serde_json::from_str::<Value>(text.trim()) {
            Ok(v) if !v.is_string() => v,
            _ => Value::String(text.to_string()),
        };
        input.insert(key, value);
        body = &value_and_rest[close + "</parameter>".len()..];
    }
    Ok((name, Value::Object(input)))
}

/// An HTML tag with no meaning in a call, which models sometimes write between
/// `<tool_call>` and its JSON: the tag and what follows it.
fn stray_tag(s: &str) -> Option<(&str, &str)> {
    const NAMES: [&str; 8] = ["br", "p", "div", "span", "code", "pre", "json", "b"];
    let end = s.strip_prefix('<')?.find('>')? + 1;
    let name = s[1..end].trim_matches(|c: char| c == '/' || c.is_whitespace());
    NAMES
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        .then(|| s.split_at(end + 1))
}

/// Longest stray tag, as written (`</ span >` and the like).
const STRAY_MAX: usize = 10;

#[derive(Debug, PartialEq)]
pub(super) enum Segment {
    Text(String),
    ToolCall(String),
    /// A native `<invoke name="…">…` call (without the closing tag).
    Invoke(String),
    /// The model began writing a `<tool_result>` itself; everything from here
    /// on is fabricated and is dropped.
    FabricatedResult,
}

/// Splits streamed text into visible text and `<tool_call>` bodies, holding
/// back any tail that could be the start of a marker split across deltas.
#[derive(Default)]
pub(super) struct ToolCallSplitter {
    in_call: bool,
    /// The open call is a native `<invoke>` (closed by `</invoke>`).
    invoke: bool,
    carry: String,
    call: String,
    /// Set once a fabricated result was seen; all later input is ignored.
    cut: bool,
    /// Inside a ``` code block in the visible text: markers there are
    /// examples, not protocol.
    fence_open: bool,
    /// Last character of text already emitted, so a backtick that arrived
    /// in an earlier chunk still quotes a marker at the start of this one.
    last_char: Option<char>,
    /// The `<invoke>` that follows was wrapped in `<tool_call>`.
    wrapped: bool,
    /// That call ended: its `</tool_call>` is markup, not text.
    drop_close: bool,
}

/// Flip `fence` for every ``` in `s` and remember its last character.
pub(super) fn track_fences(fence: &mut bool, last: &mut Option<char>, s: &str) {
    if s.matches("```").count() % 2 == 1 {
        *fence = !*fence;
    }
    if let Some(c) = s.chars().next_back() {
        *last = Some(c);
    }
}

impl ToolCallSplitter {
    pub(super) fn feed(&mut self, input: &str) -> Vec<Segment> {
        if self.cut {
            return Vec::new();
        }
        let mut work = std::mem::take(&mut self.carry);
        work.push_str(input);
        let mut out = Vec::new();
        let mut text = String::new();
        loop {
            if self.in_call {
                let closes: &[&str] = if self.invoke {
                    &INVOKE_CLOSES
                } else {
                    &[TOOL_CLOSE]
                };
                let found = closes
                    .iter()
                    .filter_map(|c| work.find(c).map(|p| (p, c.len())))
                    .min();
                if let Some((pos, len)) = found {
                    self.call.push_str(&work[..pos]);
                    let raw = std::mem::take(&mut self.call);
                    out.push(if self.invoke {
                        Segment::Invoke(raw)
                    } else {
                        Segment::ToolCall(raw)
                    });
                    self.drop_close = self.invoke && self.wrapped;
                    self.wrapped = false;
                    self.in_call = false;
                    self.invoke = false;
                    work = work[pos + len..].to_string();
                    continue;
                }
                let tail = closes
                    .iter()
                    .map(|c| partial_marker_tail_len(&work, c))
                    .max()
                    .unwrap_or(0);
                let split = work.len() - tail;
                self.call.push_str(&work[..split]);
                self.carry = work[split..].to_string();
                break;
            }
            if self.drop_close {
                let rest = work.trim_start();
                if let Some(after) = rest.strip_prefix(TOOL_CLOSE) {
                    work = after.to_string();
                } else if TOOL_CLOSE.starts_with(rest) {
                    // Not all of it has arrived.
                    self.carry = work;
                    break;
                }
                self.drop_close = false;
            }
            match next_marker(&work, self.fence_open, self.last_char) {
                Marker::Result(pos) => {
                    text.push_str(&work[..pos]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..pos]);
                    if !text.is_empty() {
                        out.push(Segment::Text(text));
                    }
                    out.push(Segment::FabricatedResult);
                    self.cut = true;
                    return out;
                }
                Marker::Call { start, body } => {
                    text.push_str(&work[..start]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..start]);
                    if !text.is_empty() {
                        out.push(Segment::Text(std::mem::take(&mut text)));
                    }
                    self.in_call = true;
                    work = work[body..].to_string();
                }
                Marker::Wrapper { start, body } => {
                    text.push_str(&work[..start]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..start]);
                    self.wrapped = true;
                    work = work[body..].to_string();
                }
                Marker::Invoke(start) => {
                    text.push_str(&work[..start]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..start]);
                    if !text.is_empty() {
                        out.push(Segment::Text(std::mem::take(&mut text)));
                    }
                    // Keep the opening tag: it carries the tool name.
                    self.in_call = true;
                    self.invoke = true;
                    work = work[start..].to_string();
                }
                Marker::Undecided(pos) => {
                    text.push_str(&work[..pos]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..pos]);
                    self.carry = work[pos..].to_string();
                    break;
                }
                Marker::None => {
                    let keep = INVOKE_OPENS
                        .iter()
                        .map(|m| partial_marker_tail_len(&work, m))
                        .fold(
                            partial_marker_tail_len(&work, TOOL_OPEN)
                                .max(partial_marker_tail_len(&work, RESULT_OPEN)),
                            usize::max,
                        );
                    // Hold back a possible half-written ``` too, so fence
                    // tracking never splits one.
                    let keep = keep.max(work.len() - work.trim_end_matches('`').len());
                    let split = work.len() - keep;
                    text.push_str(&work[..split]);
                    track_fences(&mut self.fence_open, &mut self.last_char, &work[..split]);
                    self.carry = work[split..].to_string();
                    break;
                }
            }
        }
        if !text.is_empty() {
            out.push(Segment::Text(text));
        }
        out
    }

    /// End of stream: leftover visible text, or `Err(partial)` when a tool
    /// call was opened but never closed.
    pub(super) fn finish(&mut self) -> Result<Option<String>, String> {
        let carry = std::mem::take(&mut self.carry);
        if self.cut {
            return Ok(None);
        }
        if self.in_call {
            let mut partial = std::mem::take(&mut self.call);
            partial.push_str(&carry);
            return Err(partial);
        }
        Ok((!carry.is_empty()).then_some(carry))
    }
}

/// The first protocol marker in visible text.
#[derive(Debug, PartialEq)]
pub(super) enum Marker {
    /// No marker (a partial one may still be forming at the end).
    None,
    /// A real `<tool_call>` at `start`; its body begins at `body`.
    Call { start: usize, body: usize },
    /// A fabricated `<tool_result>` at this offset.
    Result(usize),
    /// A `<tool_call>` whose following text has not arrived yet.
    Undecided(usize),
    /// A native `<invoke name="…">` call at this offset.
    Invoke(usize),
    /// A `<tool_call>` that only wraps the native call at `body`.
    Wrapper { start: usize, body: usize },
}

/// Find the first marker that is protocol, not prose. A marker written in
/// backticks (`` `<tool_call>` ``) is a mention, and so is a `<tool_call>` in
/// running text not followed by its JSON body (`{` or a fenced block) — the
/// model talking *about* the protocol must not open a call. Alone on its line
/// it is a call whatever follows: one that can't be read goes back to the
/// model instead of ending the turn as text.
pub(super) fn next_marker(work: &str, fence_open: bool, before: Option<char>) -> Marker {
    let mut from = 0;
    loop {
        let call = work[from..].find(TOOL_OPEN).map(|p| p + from);
        let result = work[from..].find(RESULT_OPEN).map(|p| p + from);
        let invoke = INVOKE_OPENS
            .iter()
            .filter_map(|m| work[from..].find(m).map(|p| (p + from, m.len())))
            .min();
        let (pos, is_call) = match (call, result) {
            (None, None) => match invoke {
                None => return Marker::None,
                Some((p, _)) => (p, false),
            },
            (Some(c), Some(r)) if r < c => (r, false),
            (Some(c), _) => (c, true),
            (None, Some(r)) => (r, false),
        };
        // A native call that comes first.
        if let Some((ipos, ilen)) = invoke
            && ipos <= pos
        {
            let quoted = if ipos == 0 {
                before == Some('`')
            } else {
                work[..ipos].ends_with('`')
            };
            let in_fence = fence_open ^ (work[..ipos].matches("```").count() % 2 == 1);
            if quoted || in_fence {
                from = ipos + ilen;
                continue;
            }
            return Marker::Invoke(ipos);
        }
        let len = if is_call {
            TOOL_OPEN.len()
        } else {
            RESULT_OPEN.len()
        };
        let quoted = if pos == 0 {
            before == Some('`')
        } else {
            work[..pos].ends_with('`')
        };
        let in_fence = fence_open ^ (work[..pos].matches("```").count() % 2 == 1);
        if quoted || in_fence {
            from = pos + len;
            continue;
        }
        if !is_call {
            return Marker::Result(pos);
        }
        let after = &work[pos + len..];
        let mut rest = after.trim_start();
        while let Some((_, r)) = stray_tag(rest) {
            rest = r.trim_start();
        }
        let body = work.len() - rest.len();
        if INVOKE_OPENS.iter().any(|m| rest.starts_with(m)) {
            return Marker::Wrapper { start: pos, body };
        }
        // Could still become one of the above.
        let forming = INVOKE_OPENS.iter().any(|m| m.starts_with(rest))
            || (rest.starts_with('<') && rest.len() < STRAY_MAX && !rest.contains('>'));
        if forming {
            return Marker::Undecided(pos);
        }
        if rest.is_empty() || (rest.starts_with('`') && rest.len() < 3) {
            return Marker::Undecided(pos);
        }
        if rest.starts_with("```") {
            return Marker::Call { start: pos, body };
        }
        // A JSON body: `{` then a key or `}` — not `{json}` in prose.
        if let Some(obj) = rest.strip_prefix('{') {
            match obj.trim_start().chars().next() {
                None => return Marker::Undecided(pos),
                Some('"') | Some('}') => {
                    return Marker::Call { start: pos, body };
                }
                Some(_) => {}
            }
        }
        let line_start = match work[..pos]
            .trim_end_matches([' ', '\t'])
            .chars()
            .next_back()
        {
            Some(c) => c == '\n',
            None => pos > 0 || before.is_none_or(|c| c == '\n'),
        };
        if line_start
            && after
                .trim_start_matches([' ', '\t', '\r'])
                .starts_with('\n')
        {
            return Marker::Call { start: pos, body };
        }
        from = pos + len;
    }
}

/// Length of the longest suffix of `text` that is a proper prefix of `marker`.
pub(super) fn partial_marker_tail_len(text: &str, marker: &str) -> usize {
    (1..marker.len())
        .rev()
        .find(|&n| {
            text.len() >= n
                && text.is_char_boundary(text.len() - n)
                && marker.starts_with(&text[text.len() - n..])
        })
        .unwrap_or(0)
}

pub(super) fn render_tool(out: &mut String, tool: &ToolDefinition) {
    out.push_str(&format!(
        "\n### {}\n{}\nInput schema: {}\n",
        tool.name,
        tool.description.trim(),
        serde_json::to_string(&tool.parameters).unwrap_or_else(|_| "{}".into())
    ));
}

pub(super) fn build_system_prompt(base: &str, tools: &[ToolDefinition]) -> String {
    let mut out = String::new();
    if !base.trim().is_empty() {
        out.push_str(base.trim());
        out.push_str("\n\n");
    }
    if tools.is_empty() {
        return out;
    }
    out.push_str(
        "# Tool use\n\
You are running inside dcode-ai. You have no built-in tools. The only way to act is the protocol below; dcode-ai executes each call and returns the result.\n\n\
To call a tool, write a block exactly like this:\n\
<tool_call>\n{\"name\": \"<tool name>\", \"input\": { <arguments matching the tool's schema> }}\n</tool_call>\n\n\
Rules:\n\
- The block must contain one valid JSON object and nothing else. Use one block per call; several blocks in one reply run in order.\n\
- After your last </tool_call>, STOP your reply immediately. You cannot see results in the same reply: they only arrive in the NEXT user message, written by dcode-ai as <tool_result id=\"…\" name=\"…\">…</tool_result>.\n\
- Never write <tool_result> yourself and never guess what a tool returned. If you need a result before deciding the next step, make the call and stop.\n\
- Write real calls as plain text, never inside a ``` code block. To mention or show the protocol in prose, wrap it in backticks (`<tool_call>`); mentions, examples and code blocks are never executed.\n\
- Use only <tool_call> blocks: no function_calls/invoke markup, and never repeat a call you already made in this reply.\n\
- When the task is complete, answer normally with no tool_call block.\n\n\
## Available tools\n",
    );
    for tool in tools {
        render_tool(&mut out, tool);
    }
    out
}

pub(super) fn render_message(
    message: &Message,
    conversation: &[Message],
    out: &mut String,
    labelled: bool,
) {
    match message.role {
        Role::User => {
            if labelled {
                out.push_str("USER:\n");
            }
            out.push_str(&message_text(&message.content));
            out.push_str("\n\n");
        }
        Role::Assistant => {
            if labelled {
                out.push_str("ASSISTANT:\n");
            }
            out.push_str(&message.content.to_summary_text());
            out.push('\n');
            for call in message.tool_calls.iter().flatten() {
                out.push_str(&format!(
                    "{TOOL_OPEN}\n{}\n{TOOL_CLOSE}\n",
                    json!({ "name": call.name, "input": call.arguments })
                ));
            }
            out.push('\n');
        }
        Role::Tool => {
            let id = message.tool_call_id.as_deref().unwrap_or("");
            let name = conversation
                .iter()
                .filter_map(|m| m.tool_calls.as_ref())
                .flatten()
                .find(|c| c.id == id)
                .map(|c| c.name.as_str())
                .unwrap_or("tool");
            out.push_str(&format!(
                "<tool_result id=\"{id}\" name=\"{name}\">\n{}\n</tool_result>\n\n",
                message.content.to_summary_text()
            ));
        }
        Role::System => {
            out.push_str(&format!(
                "[system note]\n{}\n\n",
                message.content.to_summary_text()
            ));
        }
    }
}
pub(super) fn message_text(content: &MessageContent) -> String {
    content.to_summary_text()
}

pub(super) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}
