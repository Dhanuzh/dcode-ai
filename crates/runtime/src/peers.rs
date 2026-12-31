//! Sessions on this computer that can message each other. Each interactive
//! session leaves a small card in the private runtime folder; the tools
//! `list_sessions` and `message_session` read the cards and use the
//! session's socket.
//!
//! What arrives is information from another agent, never the user's word: it
//! is framed as such for the model and doesn't count for auto mode's check.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use dcode_ai_common::event::AgentCommand;
use dcode_ai_common::peer_message::MAX_TEXT;
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use dcode_ai_core::tools::ToolExecutor;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Messages one session may send before its user writes again.
const MAX_SENDS: u32 = 20;

/// One running session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub pid: u32,
    pub workspace: PathBuf,
    pub title: String,
    pub socket: PathBuf,
}

impl Card {
    /// `api (fix the login)`.
    pub fn label(&self) -> String {
        let folder = self
            .workspace
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workspace.display().to_string());
        if self.title.is_empty() {
            folder
        } else {
            format!("{folder} ({})", self.title)
        }
    }

    /// Short handle to address it by.
    pub fn handle(&self) -> String {
        crate::supervisor::short_id(&self.id)
    }
}

fn cards_dir() -> PathBuf {
    crate::ipc::runtime_ipc_dir().join("peers")
}

fn card_file(dir: &Path, socket: &Path) -> PathBuf {
    let name = socket
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.join(format!("{name}.json"))
}

/// Keeps this session's card; dropping it takes the card away.
pub struct Listed {
    file: PathBuf,
    card: Card,
}

impl Listed {
    pub fn new(card: Card) -> Option<Self> {
        Self::in_dir(&cards_dir(), card)
    }

    fn in_dir(dir: &Path, card: Card) -> Option<Self> {
        #[cfg(unix)]
        crate::ipc::ensure_private_dir(dir).ok()?;
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir).ok()?;
        let me = Self {
            file: card_file(dir, &card.socket),
            card,
        };
        me.write();
        Some(me)
    }

    fn write(&self) {
        if let Ok(text) = serde_json::to_string(&self.card) {
            // Whole or not at all: another session may be reading.
            let tmp = self.file.with_extension("tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.file);
            }
        }
    }

    /// The session's id, folder or title changed.
    pub fn update(&mut self, id: &str, workspace: &Path, title: &str) {
        let title: String = title
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(60)
            .collect();
        if self.card.id == id && self.card.workspace == workspace && self.card.title == title {
            return;
        }
        self.card.id = id.to_string();
        self.card.workspace = workspace.to_path_buf();
        self.card.title = title;
        self.write();
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// The other running sessions. Cards of processes that are gone are removed.
pub fn others() -> Vec<Card> {
    others_in(&cards_dir(), std::process::id())
}

fn others_in(dir: &Path, me: u32) -> Vec<Card> {
    let mut found: Vec<Card> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let card: Card = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
            if card.pid == me {
                return None;
            }
            if !dcode_ai_common::session::process_alive(card.pid) {
                let _ = std::fs::remove_file(&p);
                return None;
            }
            Some(card)
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// The session `to` names: its handle or id, else its folder's name when
/// only one session has it.
fn pick<'a>(cards: &'a [Card], to: &str) -> Result<&'a Card, String> {
    let to = to.trim();
    if let Some(c) = cards.iter().find(|c| c.id == to || c.handle() == to) {
        return Ok(c);
    }
    let by_folder: Vec<&Card> = cards
        .iter()
        .filter(|c| c.workspace.file_name().is_some_and(|n| n == to))
        .collect();
    match by_folder.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "no running session `{to}`; list_sessions shows them"
        )),
        _ => Err(format!(
            "more than one session works in `{to}`; use the id list_sessions shows"
        )),
    }
}

/// How many turns other sessions may start in a row without the user.
pub const MAX_TURNS: u32 = 3;

static SENT: AtomicU32 = AtomicU32::new(0);

/// The user wrote: the agent may send messages again.
pub fn user_wrote() {
    SENT.store(0, Ordering::Relaxed);
}

fn done(call: &ToolCall, r: Result<String, String>) -> ToolResult {
    let (success, output, error) = match r {
        Ok(o) => (true, o, None),
        Err(e) => (false, String::new(), Some(e)),
    };
    ToolResult {
        call_id: call.id.clone(),
        success,
        output,
        error,
    }
}

/// `list_sessions`.
pub struct ListSessionsTool;

#[async_trait::async_trait]
impl ToolExecutor for ListSessionsTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "list_sessions".into(),
            description: "List the user's other dcode-ai sessions running on this computer now: \
id, folder and what each works on. Use it before message_session."
                .into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let cards = others();
        if cards.is_empty() {
            return done(call, Ok("No other session is running.".into()));
        }
        let lines: Vec<String> = cards
            .iter()
            .map(|c| {
                format!(
                    "- {} · {} · {}",
                    c.handle(),
                    c.workspace.display(),
                    if c.title.is_empty() {
                        "no task yet"
                    } else {
                        &c.title
                    }
                )
            })
            .collect();
        done(call, Ok(lines.join("\n")))
    }
}

/// `message_session`.
pub struct MessageSessionTool {
    /// Where this session works, for the sender's name.
    pub workspace: PathBuf,
}

#[async_trait::async_trait]
impl ToolExecutor for MessageSessionTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "message_session".into(),
            description: "Send a message to another dcode-ai session of the user on this computer \
(see list_sessions): warn it when your change affects what it works on, answer what it asked, or \
ask what only it knows. It can't see this conversation, so say what changed, where, and what it \
means for them. It reads the message at its next step. Don't send thanks or progress reports, and \
never secrets."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "to": {"type": "string", "description": "The session's id from list_sessions"},
                    "text": {"type": "string", "description": "The message, complete in itself"}
                },
                "required": ["to", "text"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        done(call, self.send(&call.input).await)
    }
}

impl MessageSessionTool {
    async fn send(&self, input: &serde_json::Value) -> Result<String, String> {
        let text = input["text"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            return Err("message_session needs `text`".into());
        }
        if text.chars().count() > MAX_TEXT {
            return Err(format!("the message is longer than {MAX_TEXT} characters"));
        }
        let cards = others();
        let to = pick(&cards, input["to"].as_str().unwrap_or(""))?;
        if SENT.fetch_add(1, Ordering::Relaxed) >= MAX_SENDS {
            return Err(format!(
                "{MAX_SENDS} messages sent since the user last wrote; that is the limit"
            ));
        }
        // Its own card says who this is; without one, the folder.
        let me = std::process::id();
        let from = own_card(&cards_dir(), me)
            .map(|c| format!("{} · {}", c.handle(), c.label()))
            .unwrap_or_else(|| self.workspace.display().to_string());
        crate::ipc::IpcClient::new(to.socket.clone())
            .send_command(&AgentCommand::PeerMessage {
                from,
                text: text.to_string(),
            })
            .await
            .map_err(|e| format!("{} didn't take the message: {e}", to.label()))?;
        Ok(format!(
            "Sent to {}. It reads it at its next step; an answer, if any, arrives by itself.",
            to.label()
        ))
    }
}

fn own_card(dir: &Path, me: u32) -> Option<Card> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| serde_json::from_str::<Card>(&std::fs::read_to_string(e.path()).ok()?).ok())
        .find(|c| c.pid == me)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, pid: u32, ws: &str) -> Card {
        Card {
            id: id.into(),
            pid,
            workspace: ws.into(),
            title: "fix the login".into(),
            socket: format!("/run/x/{id}.sock").into(),
        }
    }

    #[test]
    fn cards_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let me = std::process::id();
        let mut a = Listed::in_dir(dir.path(), card("session-1111111111-0", me, "/w/api")).unwrap();
        // Seen by another process, not by its own.
        assert!(others_in(dir.path(), me).is_empty());
        let seen = others_in(dir.path(), me + 1);
        assert_eq!(seen[0].label(), "api (fix the login)");
        assert_eq!(seen[0].handle(), "11111111");
        a.update("session-2222222222-0", Path::new("/w/web"), "new\ntask");
        let seen = others_in(dir.path(), me + 1);
        assert_eq!((seen.len(), seen[0].label()), (1, "web (new)".to_string()));
        drop(a);
        assert!(others_in(dir.path(), me + 1).is_empty());
        // A card whose process is gone is cleaned up (Windows can't tell).
        #[cfg(unix)]
        {
            let gone =
                Listed::in_dir(dir.path(), card("session-3-0", 0x7fff_fff0, "/w/x")).unwrap();
            assert!(others_in(dir.path(), me).is_empty());
            assert!(!gone.file.exists());
        }
    }

    #[test]
    fn sessions_are_named_by_id_or_folder() {
        let cards = [
            card("session-1111111111-0", 1, "/w/api"),
            card("session-2222222222-0", 2, "/w/web"),
            card("session-3333333333-0", 3, "/x/web"),
        ];
        assert_eq!(pick(&cards, "11111111").unwrap().pid, 1);
        assert_eq!(pick(&cards, "api").unwrap().pid, 1);
        assert!(pick(&cards, "web").unwrap_err().contains("more than one"));
        assert!(pick(&cards, "nope").is_err());
    }
}
