//! `context_archive`: search and read the conversation a compaction
//! replaced with a summary. Each compaction archives the history it
//! shortened (`<session>.checkpoints/epoch-N.json`); the model can look
//! back at the exact words, error text or decision instead of guessing from
//! the summary. Read-only, redacted, bounded.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dcode_ai_common::message::{Message, Role};
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};

use super::ToolExecutor;

/// The session's checkpoint folder, once known.
pub type ArchiveDir = Arc<Mutex<Option<PathBuf>>>;

/// Most matches a search returns.
const MAX_HITS: usize = 20;
/// Characters around a match.
const SNIPPET: usize = 160;
/// Most characters `read` returns.
const MAX_READ: usize = 12_000;

pub struct ContextArchiveTool {
    dir: ArchiveDir,
}

impl ContextArchiveTool {
    pub fn new(dir: ArchiveDir) -> Self {
        Self { dir }
    }
}

/// Archived epochs in `dir`, oldest first: (epoch, messages).
fn epochs(dir: &std::path::Path) -> Vec<(u32, Vec<Message>)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(n) = name
            .to_str()
            .and_then(|n| n.strip_prefix("epoch-"))
            .and_then(|n| n.strip_suffix(".json"))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let Some(messages) = std::fs::read(e.path())
            .ok()
            .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
            .and_then(|v| serde_json::from_value::<Vec<Message>>(v.get("messages")?.clone()).ok())
        else {
            continue;
        };
        out.push((n, messages));
    }
    out.sort_by_key(|(n, _)| *n);
    out
}

fn role(m: &Message) -> &'static str {
    match m.role {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
        Role::System => "system",
    }
}

fn text_of(m: &Message) -> String {
    let mut t = m.content.to_summary_text();
    for c in m.tool_calls.iter().flatten() {
        t.push_str(&format!("\n[called {}({})]", c.name, c.arguments));
    }
    t
}

/// Matches of every word of `query` (any order, case ignored).
pub fn search(epochs: &[(u32, Vec<Message>)], query: &str) -> Vec<String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (epoch, messages) in epochs {
        for (i, m) in messages.iter().enumerate() {
            if m.role == Role::System {
                continue;
            }
            let text = text_of(m);
            let lower = text.to_lowercase();
            if !words.iter().all(|w| lower.contains(w)) {
                continue;
            }
            let at = lower.find(&words[0]).unwrap_or(0);
            let chars: Vec<char> = text.chars().collect();
            let at_char = text[..at.min(text.len())].chars().count();
            let start = at_char.saturating_sub(SNIPPET / 2);
            let end = (start + SNIPPET).min(chars.len());
            let snippet: String = chars[start..end].iter().collect();
            hits.push(format!(
                "epoch {epoch} #{i} {}: …{}…",
                role(m),
                snippet.replace('\n', " ")
            ));
            if hits.len() >= MAX_HITS {
                return hits;
            }
        }
    }
    hits
}

/// Messages `from..from+count` of `epoch`, as text.
pub fn read(
    epochs: &[(u32, Vec<Message>)],
    epoch: u32,
    from: usize,
    count: usize,
) -> Result<String, String> {
    let Some((_, messages)) = epochs.iter().find(|(e, _)| *e == epoch) else {
        let have: Vec<String> = epochs.iter().map(|(e, _)| e.to_string()).collect();
        return Err(format!(
            "no archived epoch {epoch}; there are: {}",
            if have.is_empty() {
                "none".into()
            } else {
                have.join(", ")
            }
        ));
    };
    let mut out = String::new();
    for (i, m) in messages.iter().enumerate().skip(from).take(count.max(1)) {
        out.push_str(&format!("--- #{i} {} ---\n{}\n", role(m), text_of(m)));
        if out.len() > MAX_READ {
            out.truncate(MAX_READ);
            out.push_str(&format!(
                "\n… cut at {MAX_READ} characters; read from #{} on",
                i + 1
            ));
            break;
        }
    }
    if out.is_empty() {
        return Err(format!("epoch {epoch} has {} messages", messages.len()));
    }
    Ok(out)
}

#[async_trait::async_trait]
impl ToolExecutor for ContextArchiveTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "context_archive".into(),
            description: "Look back at conversation that compaction replaced with a summary: \
`search` finds messages containing every word of `query` (returns `epoch N #i` references); \
`read` returns messages `from`..`from+count` of an `epoch`. Use it when the summary lacks an \
exact error, decision, command or file content from earlier. Read-only."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["search", "read"]},
                    "query": {"type": "string", "description": "search: words to find"},
                    "epoch": {"type": "integer", "description": "read: the epoch"},
                    "from": {"type": "integer", "description": "read: first message index (default 0)"},
                    "count": {"type": "integer", "description": "read: how many (default 10)"}
                },
                "required": ["action"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let fail = |e: String| ToolResult {
            call_id: call.id.clone(),
            success: false,
            output: String::new(),
            error: Some(e),
        };
        let Some(dir) = self.dir.lock().ok().and_then(|d| d.clone()) else {
            return fail("nothing archived in this session yet".into());
        };
        let input = call.input.clone();
        let res = tokio::task::spawn_blocking(move || {
            let all = epochs(&dir);
            if all.is_empty() {
                return Err("nothing archived yet: no compaction has happened".to_string());
            }
            match input.get("action").and_then(|a| a.as_str()) {
                Some("search") => {
                    let q = input.get("query").and_then(|q| q.as_str()).unwrap_or("");
                    let hits = search(&all, q);
                    Ok(if hits.is_empty() {
                        format!("no archived message has all of: {q}")
                    } else {
                        hits.join("\n")
                    })
                }
                Some("read") => {
                    let n = |k: &str, d: u64| input.get(k).and_then(|v| v.as_u64()).unwrap_or(d);
                    let Some(epoch) = input.get("epoch").and_then(|v| v.as_u64()) else {
                        return Err("read needs `epoch`".into());
                    };
                    read(
                        &all,
                        epoch as u32,
                        n("from", 0) as usize,
                        n("count", 10) as usize,
                    )
                }
                _ => Err("action must be `search` or `read`".into()),
            }
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match res {
            Ok(out) => ToolResult {
                call_id: call.id.clone(),
                success: true,
                output: dcode_ai_common::redact::redact_secrets(&out),
                error: None,
            },
            Err(e) => fail(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(dir: &std::path::Path, epoch: u32, msgs: Vec<Message>) {
        std::fs::write(
            dir.join(format!("epoch-{epoch}.json")),
            serde_json::to_vec(&serde_json::json!({"messages": msgs, "kept": 1})).unwrap(),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn search_then_read_an_archived_message() {
        let tmp = tempfile::tempdir().unwrap();
        archive(
            tmp.path(),
            0,
            vec![
                Message::system("sys"),
                Message::user("fix the login bug"),
                Message::assistant("The error was `E0599 no method named foo` in auth.rs"),
            ],
        );
        archive(tmp.path(), 1, vec![Message::user("now the tests")]);
        let cell: ArchiveDir = Arc::new(Mutex::new(Some(tmp.path().to_path_buf())));
        let tool = ContextArchiveTool::new(cell);
        let call = |input: serde_json::Value| ToolCall {
            id: "c".into(),
            name: "context_archive".into(),
            input,
        };
        let r = tool
            .execute(&call(
                serde_json::json!({"action": "search", "query": "e0599 AUTH"}),
            ))
            .await;
        assert!(r.success, "{r:?}");
        assert!(
            r.output.starts_with("epoch 0 #2 assistant:"),
            "{}",
            r.output
        );
        let r = tool
            .execute(&call(
                serde_json::json!({"action": "read", "epoch": 0, "from": 1, "count": 2}),
            ))
            .await;
        assert!(
            r.output.contains("--- #1 user ---\nfix the login bug"),
            "{}",
            r.output
        );
        assert!(r.output.contains("E0599"), "{}", r.output);
        let r = tool
            .execute(&call(serde_json::json!({"action": "read", "epoch": 7})))
            .await;
        assert!(r.error.unwrap().contains("there are: 0, 1"));
    }

    #[tokio::test]
    async fn nothing_archived_says_so() {
        let tool = ContextArchiveTool::new(Arc::new(Mutex::new(None)));
        let r = tool
            .execute(&ToolCall {
                id: "c".into(),
                name: "context_archive".into(),
                input: serde_json::json!({"action": "search", "query": "x"}),
            })
            .await;
        assert!(!r.success);
    }
}
