use crate::tools::ToolExecutor;
use dcode_ai_common::config::McpServerConfig;
use dcode_ai_common::event::{AgentEvent, McpStartupStatus};
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, mpsc};

pub const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_TOOL_TIMEOUT: Duration = Duration::from_secs(300);

/// Longest tool name every provider takes (OpenAI-style APIs, Copilot: 64).
const MAX_TOOL_NAME: usize = 64;

/// A server or tool name as providers accept it: `[A-Za-z0-9_-]`, anything
/// else becomes `_`. A server named `my.server` or a tool `get user` made the
/// whole request fail before.
fn name_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `mcp__<server>__`: every tool of that server starts with it.
pub fn mcp_tool_prefix(server: &str) -> String {
    format!("mcp__{}__", name_part(server))
}

/// The name the model sees for `tool` of `server`: valid characters only and
/// at most 64 long. A longer one keeps its start and ends in a short hash of
/// the full name, so two long names stay apart (and stay the same every run).
pub fn mcp_tool_name(server: &str, tool: &str) -> String {
    let full = format!("{}{}", mcp_tool_prefix(server), name_part(tool));
    if full.len() <= MAX_TOOL_NAME {
        return full;
    }
    // FNV-1a: stable across runs and Rust versions, unlike DefaultHasher.
    let hash = full.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    format!("{}_{hash:08x}", &full[..MAX_TOOL_NAME - 9])
}

/// Aggregates and manages long-lived MCP server connections.
pub struct McpConnectionManager {
    workspace_root: PathBuf,
    clients: Mutex<HashMap<String, Arc<AsyncManagedClient>>>,
    event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
}

impl McpConnectionManager {
    pub fn new(
        workspace_root: PathBuf,
        event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Self {
        Self {
            workspace_root,
            clients: Mutex::new(HashMap::new()),
            event_tx,
        }
    }

    /// The workspace the servers run in.
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub async fn get_or_connect(
        self: &Arc<Self>,
        server_config: &McpServerConfig,
    ) -> Result<Arc<AsyncManagedClient>, String> {
        let mut clients = self.clients.lock().await;
        if let Some(client) = clients.get(&server_config.name) {
            return Ok(Arc::clone(client));
        }

        let client = Arc::new(AsyncManagedClient::new(
            server_config.clone(),
            self.workspace_root.clone(),
            self.event_tx.clone(),
        ));
        clients.insert(server_config.name.clone(), Arc::clone(&client));
        Ok(client)
    }

    /// Forget a server whose connection broke, so the next call starts it
    /// again (its tools stay registered). The old one is shut down in the
    /// background: a dead server must not hold up the retry.
    pub async fn reset(&self, name: &str) {
        let client = self.clients.lock().await.remove(name);
        if let Some(client) = client {
            tokio::spawn(async move {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(3), client.shutdown())
                    .await;
            });
        }
    }

    fn notice(&self, message: String) {
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(AgentEvent::Notice { message });
        }
    }

    /// Shut down and forget one server (its tools must be unregistered too).
    pub async fn disconnect(&self, name: &str) {
        let client = self.clients.lock().await.remove(name);
        if let Some(client) = client {
            client.shutdown().await;
        }
    }

    pub async fn shutdown_all(&self) {
        let mut clients = self.clients.lock().await;
        for (name, client) in clients.drain() {
            // A server that never finished starting, or a request still
            // holding the transport, must not block session switch or exit.
            if tokio::time::timeout(std::time::Duration::from_secs(3), client.shutdown())
                .await
                .is_err()
            {
                tracing::warn!("MCP server `{name}` did not shut down in 3s; dropping it");
            }
        }
    }
}

/// A handle to a potentially-connecting MCP client.
/// Replicates the codex `AsyncManagedClient` pattern using a shared initialization future.
pub struct AsyncManagedClient {
    #[allow(clippy::type_complexity)]
    init_future: Shared<BoxFuture<'static, Result<Arc<Mutex<Box<dyn McpTransport>>>, String>>>,
    shutdown_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

impl AsyncManagedClient {
    pub fn new(
        config: McpServerConfig,
        workspace_root: PathBuf,
        event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Self {
        let config_clone = config.clone();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel();

        let init_task = async move {
            let server_name = config_clone.name.clone();
            if let Some(ref tx) = event_tx {
                let _ = tx.send(AgentEvent::McpStartupUpdate {
                    server: server_name.clone(),
                    status: McpStartupStatus::Starting,
                });
            }

            let connect_res = async {
                let mut transport: Box<dyn McpTransport> = match &config_clone.url {
                    Some(url) if !url.trim().is_empty() => {
                        Box::new(HttpMcpClient::connect(url, &config_clone)?)
                    }
                    _ => Box::new(StdioMcpClient::spawn(&workspace_root, &config_clone)?),
                };

                if let Some(ref tx) = event_tx {
                    let _ = tx.send(AgentEvent::McpStartupUpdate {
                        server: server_name.clone(),
                        status: McpStartupStatus::Initializing,
                    });
                }

                transport.initialize().await?;

                if let Some(ref tx) = event_tx {
                    let _ = tx.send(AgentEvent::McpStartupUpdate {
                        server: server_name.clone(),
                        status: McpStartupStatus::Ready,
                    });
                }

                Ok::<_, String>(Arc::new(Mutex::new(transport)))
            };

            tokio::select! {
                res = connect_res => {
                    // Report a failed connection, not only a timeout, so the
                    // UI says which server is down and why.
                    if let Err(err) = &res
                        && let Some(ref tx) = event_tx
                    {
                        let _ = tx.send(AgentEvent::McpStartupUpdate {
                            server: server_name.clone(),
                            status: McpStartupStatus::Failed {
                                message: with_login_hint(&server_name, err),
                            },
                        });
                    }
                    res
                }
                _ = &mut shutdown_rx => Err(format!("MCP server `{}` shutdown before initialization completed", server_name)),
                _ = tokio::time::sleep(DEFAULT_STARTUP_TIMEOUT) => {
                    let err = format!("MCP server `{}` timed out during startup", server_name);
                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::McpStartupUpdate {
                            server: server_name.clone(),
                            status: McpStartupStatus::Failed { message: err.clone() },
                        });
                    }
                    Err(err)
                }
            }
        }
        .boxed()
        .shared();

        Self {
            init_future: init_task,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
        }
    }

    pub async fn execute_tool(&self, tool_name: &str, input: Value) -> Result<Value, String> {
        let transport_mutex = self.init_future.clone().await?;
        let mut transport = transport_mutex.lock().await;

        tokio::select! {
            res = transport.call_tool(tool_name, input) => res,
            _ = tokio::time::sleep(DEFAULT_TOOL_TIMEOUT) => Err(format!("MCP tool `{}` timed out after {}s", tool_name, DEFAULT_TOOL_TIMEOUT.as_secs())),
        }
    }

    /// One JSON-RPC request to the server (`prompts/list`, …).
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let transport_mutex = self.init_future.clone().await?;
        let mut transport = transport_mutex.lock().await;
        tokio::select! {
            res = transport.request(method, params) => res,
            _ = tokio::time::sleep(DEFAULT_TOOL_TIMEOUT) => Err(format!("MCP `{method}` timed out after {}s", DEFAULT_TOOL_TIMEOUT.as_secs())),
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolSchema>, String> {
        let transport_mutex = self.init_future.clone().await?;
        let mut transport = transport_mutex.lock().await;
        transport.list_tools().await
    }

    pub async fn shutdown(&self) {
        if let Some(tx) = self.shutdown_tx.lock().await.take() {
            let _ = tx.send(());
        }
        if let Ok(transport_mutex) = self.init_future.clone().await {
            let mut transport = transport_mutex.lock().await;
            transport.shutdown().await;
        }
    }
}

/// What a stdio server's closed output reads as.
const SERVER_GONE: &str = "the MCP server closed its output (it exited)";

/// A failure that starting the server again can fix: not the server's own
/// answer (`MCP error: …`) and not a tool that ran too long.
fn reconnectable(err: &str) -> bool {
    !err.starts_with("MCP error:") && !err.contains("timed out after")
}

pub struct McpTool {
    manager: Arc<McpConnectionManager>,
    server_config: McpServerConfig,
    tool_name: String,
    definition: ToolDefinition,
}

impl McpTool {
    pub fn new(
        manager: Arc<McpConnectionManager>,
        server_config: McpServerConfig,
        tool_schema: McpToolSchema,
    ) -> Self {
        let prefixed_name = mcp_tool_name(&server_config.name, &tool_schema.name);
        let definition = ToolDefinition {
            name: prefixed_name,
            description: tool_schema.description.unwrap_or_else(|| {
                format!(
                    "MCP tool `{}` from `{}`",
                    tool_schema.name, server_config.name
                )
            }),
            parameters: serde_json::json!({
                "type": "object",
                "properties": tool_schema.input_schema.properties,
                "required": tool_schema.input_schema.required,
            }),
        };

        Self {
            manager,
            server_config,
            tool_name: tool_schema.name,
            definition,
        }
    }
}

impl McpTool {
    async fn call_once(&self, call: &ToolCall) -> Result<Value, String> {
        let client = self.manager.get_or_connect(&self.server_config).await?;
        client
            .execute_tool(&self.tool_name, call.input.clone())
            .await
    }
}

#[async_trait::async_trait]
impl ToolExecutor for McpTool {
    fn definition(&self) -> ToolDefinition {
        self.definition.clone()
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let mut outcome = self.call_once(call).await;
        // The connection broke (the server exited, the network dropped, its
        // start failed earlier): start it again and retry once.
        if let Err(err) = &outcome
            && reconnectable(err)
        {
            let name = &self.server_config.name;
            tracing::info!("MCP server `{name}` dropped ({err}); reconnecting");
            self.manager.reset(name).await;
            outcome = self.call_once(call).await;
            if outcome.is_ok() {
                self.manager
                    .notice(format!("MCP server `{name}` had dropped; reconnected"));
            }
        }
        match outcome {
            Ok(output_val) => {
                let mcp_res: Result<McpCallToolResult, _> =
                    serde_json::from_value(output_val.clone());
                match mcp_res {
                    Ok(res) => ToolResult {
                        call_id: call.id.clone(),
                        success: !res.is_error,
                        output: res.format_output_saving(
                            self.manager.workspace_root(),
                            &format!("{}-{}", self.server_config.name, call.id),
                        ),
                        error: None,
                    },
                    Err(_) => {
                        // Fallback for non-spec compliant servers
                        let output = if output_val.is_string() {
                            output_val.as_str().unwrap().to_string()
                        } else {
                            serde_json::to_string(&output_val).unwrap_or_default()
                        };
                        ToolResult {
                            call_id: call.id.clone(),
                            success: true,
                            output,
                            error: None,
                        }
                    }
                }
            }
            Err(err) => ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(err),
            },
        }
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct McpToolSchema {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "inputSchema", alias = "input_schema")]
    pub input_schema: McpInputSchema,
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct McpInputSchema {
    #[serde(default)]
    pub properties: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub required: Option<Vec<String>>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCallToolResult {
    pub content: Vec<McpContent>,
    #[serde(default)]
    pub is_error: bool,
}

#[derive(Debug, serde::Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum McpContent {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType", default)]
        mime_type: String,
    },
    Audio {
        data: String,
        #[serde(rename = "mimeType", default)]
        mime_type: String,
    },
    Resource {
        resource: Value,
    },
    #[serde(rename = "resource_link")]
    ResourceLink {
        uri: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(rename = "mimeType", default)]
        mime_type: Option<String>,
    },
    /// A content type this client doesn't know: noted, not a failed call.
    #[serde(other)]
    Unknown,
}

impl McpCallToolResult {
    /// The result as text, without saving anything (images and files are
    /// only named).
    pub fn format_output(&self) -> String {
        self.render(None)
    }

    /// The result as text; images, audio and binary resources are saved
    /// under `<workspace>/.dcode-ai/mcp-files/` and named by path, so the
    /// agent can read them (`Saved an image to …` lets a model that sees
    /// images look at it).
    pub fn format_output_saving(&self, workspace_root: &Path, prefix: &str) -> String {
        self.render(Some((workspace_root, prefix)))
    }

    fn render(&self, save: Option<(&Path, &str)>) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (i, item) in self.content.iter().enumerate() {
            let saved = |data: &str, mime: &str, uri: Option<&str>, kind: &str| -> String {
                let Some((root, prefix)) = save else {
                    return format!(
                        "[{kind}: {}]",
                        if mime.is_empty() {
                            "unknown type"
                        } else {
                            mime
                        }
                    );
                };
                match save_blob(root, &format!("{prefix}-{i}"), data, mime, uri) {
                    Ok((rel, mime, len)) if kind == "Image" => {
                        format!("Saved an image to {rel} ({mime}, {})", human_size(len))
                    }
                    Ok((rel, mime, len)) => format!(
                        "Saved a file to {rel} ({mime}, {}) — read it with read_file",
                        human_size(len)
                    ),
                    Err(e) => format!("[{kind} not saved: {e}]"),
                }
            };
            parts.push(match item {
                McpContent::Text { text } => text.clone(),
                McpContent::Image { data, mime_type } => saved(data, mime_type, None, "Image"),
                McpContent::Audio { data, mime_type } => saved(data, mime_type, None, "Audio"),
                McpContent::Resource { resource } => {
                    let uri = resource["uri"].as_str();
                    let mime = resource["mimeType"].as_str().unwrap_or_default();
                    if let Some(text) = resource["text"].as_str() {
                        match uri {
                            Some(u) => format!("[Resource {u}]\n{text}"),
                            None => text.to_string(),
                        }
                    } else if let Some(blob) = resource["blob"].as_str() {
                        let kind = if mime.starts_with("image/") {
                            "Image"
                        } else {
                            "File"
                        };
                        saved(blob, mime, uri, kind)
                    } else {
                        format!("[Resource {}]", uri.unwrap_or("(no uri)"))
                    }
                }
                McpContent::ResourceLink {
                    uri,
                    name,
                    mime_type,
                } => {
                    let mut s = format!("[Resource link: {uri}");
                    if let Some(n) = name {
                        s.push_str(&format!(" — {n}"));
                    }
                    if let Some(m) = mime_type {
                        s.push_str(&format!(" ({m})"));
                    }
                    s.push(']');
                    s
                }
                McpContent::Unknown => "[content of a type dcode-ai doesn't show]".to_string(),
            });
        }
        parts.join("\n\n")
    }
}

fn human_size(len: usize) -> String {
    match len {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", n >> 10),
        n => format!("{n} B"),
    }
}

/// Decodes base64 `data` and saves it as `.dcode-ai/mcp-files/<stem>.<ext>`;
/// returns the path (relative to the workspace), the type and the size.
fn save_blob(
    root: &Path,
    stem: &str,
    data: &str,
    mime: &str,
    uri: Option<&str>,
) -> Result<(String, String, usize), String> {
    use base64::Engine as _;
    let cleaned: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(cleaned.as_bytes()))
        .map_err(|e| format!("bad base64: {e}"))?;
    let (ext, mime) = file_kind(&bytes, mime, uri);
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let rel = format!(".dcode-ai/mcp-files/{stem}.{ext}");
    let path = root.join(&rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok((rel, mime, bytes.len()))
}

/// The file extension (and a better type) for `bytes`: from the declared
/// type when it's specific, else from the bytes themselves — servers often
/// send PDFs, images and Office files as `application/octet-stream`.
pub fn file_kind(bytes: &[u8], mime: &str, uri: Option<&str>) -> (&'static str, String) {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let by_mime = match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/svg+xml" => Some("svg"),
        "application/pdf" => Some("pdf"),
        "application/json" => Some("json"),
        "text/plain" => Some("txt"),
        "text/csv" => Some("csv"),
        "text/html" => Some("html"),
        "text/markdown" => Some("md"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/ogg" => Some("ogg"),
        "application/zip" => Some("zip"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        _ => None,
    };
    if let Some(ext) = by_mime {
        return (ext, mime);
    }
    let sniffed: Option<(&'static str, &'static str)> = if bytes.starts_with(b"%PDF") {
        Some(("pdf", "application/pdf"))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some(("wav", "audio/wav"))
    } else if bytes.starts_with(b"OggS") {
        Some(("ogg", "audio/ogg"))
    } else if bytes.starts_with(b"ID3") {
        Some(("mp3", "audio/mpeg"))
    } else if bytes.starts_with(b"PK\x03\x04") {
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        Some(if has(b"word/") {
            (
                "docx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            )
        } else if has(b"xl/") {
            (
                "xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            )
        } else if has(b"ppt/") {
            (
                "pptx",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            )
        } else {
            ("zip", "application/zip")
        })
    } else {
        None
    };
    if let Some((ext, m)) = sniffed {
        return (ext, m.to_string());
    }
    // The resource's own name, when it has a plain extension.
    if let Some(ext) = uri
        .and_then(|u| u.rsplit('/').next())
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
    {
        for known in [
            "txt", "csv", "json", "md", "html", "xml", "yaml", "yml", "log",
        ] {
            if ext == known {
                return (
                    known,
                    if mime.is_empty() {
                        "text/plain".into()
                    } else {
                        mime
                    },
                );
            }
        }
    }
    if std::str::from_utf8(bytes).is_ok() {
        return (
            "txt",
            if mime.is_empty() {
                "text/plain".into()
            } else {
                mime
            },
        );
    }
    (
        "bin",
        if mime.is_empty() {
            "application/octet-stream".into()
        } else {
            mime
        },
    )
}

#[async_trait::async_trait]
trait McpTransport: Send + Sync {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String>;
    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String>;
    async fn shutdown(&mut self);

    async fn initialize(&mut self) -> Result<(), String> {
        self.request(
            "initialize",
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {
                    "name": "dcode-ai",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )
        .await?;
        self.notify(
            "notifications/initialized",
            Value::Object(Default::default()),
        )
        .await?;
        Ok(())
    }

    async fn list_tools(&mut self) -> Result<Vec<McpToolSchema>, String> {
        let result = self.request("tools/list", serde_json::json!({})).await?;
        serde_json::from_value(
            result
                .get("tools")
                .cloned()
                .unwrap_or_else(|| Value::Array(vec![])),
        )
        .map_err(|err| format!("failed to decode MCP tool list: {err}"))
    }

    async fn call_tool(&mut self, tool_name: &str, input: Value) -> Result<Value, String> {
        self.request(
            "tools/call",
            serde_json::json!({
                "name": tool_name,
                "arguments": input,
            }),
        )
        .await
    }
}

struct StdioMcpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl StdioMcpClient {
    fn spawn(workspace_root: &Path, server: &McpServerConfig) -> Result<Self, String> {
        let mut command = Command::new(&server.command);
        command
            .args(&server.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            // Never leave a server running after its client is gone.
            .kill_on_drop(true);

        let working_directory = server
            .cwd
            .clone()
            .unwrap_or_else(|| workspace_root.to_path_buf());
        command.current_dir(working_directory);
        for (key, value) in &server.env {
            command.env(key, value);
        }

        let mut child = command
            .spawn()
            .map_err(|err| format!("failed to start MCP server `{}`: {err}", server.name))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("missing stdin for MCP server `{}`", server.name))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("missing stdout for MCP server `{}`", server.name))?;

        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
        })
    }
}

#[async_trait::async_trait]
impl McpTransport for StdioMcpClient {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|err| err.to_string())?;
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .map_err(|err| err.to_string())?;
        self.stdin.flush().await.map_err(|err| err.to_string())?;

        loop {
            let mut response_line = String::new();
            let n = self
                .stdout
                .read_line(&mut response_line)
                .await
                .map_err(|err| err.to_string())?;
            // End of output: the server exited. (Read as an empty line, this
            // used to spin until the tool timed out.)
            if n == 0 {
                return Err(SERVER_GONE.into());
            }
            if response_line.trim().is_empty() {
                continue;
            }
            let response: Value =
                serde_json::from_str(&response_line).map_err(|err| err.to_string())?;
            if response.get("id") == Some(&Value::from(id)) {
                if let Some(error) = response.get("error") {
                    return Err(format!("MCP error: {}", error));
                }
                return Ok(response
                    .get("result")
                    .cloned()
                    .unwrap_or(Value::Object(Default::default())));
            }
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|err| err.to_string())?;
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .map_err(|err| err.to_string())?;
        self.stdin.flush().await.map_err(|err| err.to_string())
    }

    /// MCP stdio shutdown: close the server's stdin, give it a moment to
    /// exit, then kill it. (MCP has no `shutdown` request; servers that
    /// ignore unknown methods would never answer one.)
    async fn shutdown(&mut self) {
        let _ = self.stdin.shutdown().await;
        let exited = tokio::time::timeout(std::time::Duration::from_millis(500), self.child.wait())
            .await
            .is_ok();
        if !exited {
            let _ = self.child.kill().await;
            let _ = self.child.wait().await;
        }
    }
}

struct HttpMcpClient {
    client: reqwest::Client,
    url: String,
    next_id: u64,
    session_id: Option<String>,
    headers: Vec<(String, String)>,
    server_name: String,
    /// OAuth sign-in from `dcode-ai mcp login`, used when no Authorization
    /// header is configured.
    oauth: Option<dcode_ai_common::mcp_auth::McpServerLogin>,
}

impl HttpMcpClient {
    fn connect(url: &str, server: &McpServerConfig) -> Result<Self, String> {
        let client = crate::http::builder().build().map_err(|err| {
            format!(
                "failed to build HTTP client for MCP `{}`: {err}",
                server.name
            )
        })?;
        let headers = resolve_headers(server)?;
        let has_auth = headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("authorization"));
        let oauth = if has_auth {
            None
        } else {
            dcode_ai_common::mcp_auth::McpAuthStore::load()
                .login_for(url)
                .cloned()
        };
        Ok(Self {
            client,
            url: url.to_string(),
            next_id: 1,
            session_id: None,
            headers,
            server_name: server.name.clone(),
            oauth,
        })
    }

    /// The login saved for this server now (another dcode-ai session may
    /// have refreshed it since this one loaded it).
    fn stored_login(&self) -> Option<dcode_ai_common::mcp_auth::McpServerLogin> {
        dcode_ai_common::mcp_auth::McpAuthStore::load()
            .login_for(&self.url)
            .cloned()
    }

    /// Refresh the stored OAuth tokens and save them. `false` = no login or
    /// refresh failed.
    async fn refresh_login(&mut self) -> bool {
        let Some(mine) = self.oauth.clone() else {
            return false;
        };
        let now = jiff::Timestamp::now().as_second();
        // Servers rotate refresh tokens: when another session already
        // refreshed, use its tokens instead of spending our stale one.
        let stored = self.stored_login();
        if let Some(s) = &stored
            && s.access_token != mine.access_token
            && !s.is_expired(now)
        {
            self.oauth = stored;
            return true;
        }
        let login = stored.unwrap_or(mine);
        match crate::mcp_oauth::refresh(&self.client, &login, &self.url).await {
            Ok(t) => {
                let mut updated = login;
                updated.access_token = t.access_token;
                updated.refresh_token = t.refresh_token;
                updated.expires_at = t.expires_at;
                let mut store = dcode_ai_common::mcp_auth::McpAuthStore::load();
                store
                    .servers
                    .insert(dcode_ai_common::mcp_auth::key(&self.url), updated.clone());
                let _ = store.save();
                self.oauth = Some(updated);
                true
            }
            Err(e) => {
                // Lost a race with another session's refresh: take its result.
                if let Some(s) = self.stored_login()
                    && s.access_token != login.access_token
                {
                    self.oauth = Some(s);
                    return true;
                }
                tracing::warn!("MCP `{}`: token refresh failed: {e}", self.server_name);
                false
            }
        }
    }

    fn sign_in_error(&self) -> String {
        format!(
            "MCP server `{0}` needs sign-in: open `/mcp` and choose Authenticate (or run `dcode-ai mcp login {0}`)",
            self.server_name
        )
    }

    async fn post(&mut self, payload: &Value) -> Result<reqwest::Response, String> {
        if self
            .oauth
            .as_ref()
            .is_some_and(|l| l.is_expired(jiff::Timestamp::now().as_second()))
        {
            self.refresh_login().await;
        }
        let mut retried = false;
        let resp = loop {
            let mut req = self
                .client
                .post(&self.url)
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream");
            for (key, value) in &self.headers {
                req = req.header(key, value);
            }
            if let Some(login) = &self.oauth {
                req = req.bearer_auth(&login.access_token);
            }
            if let Some(sid) = &self.session_id {
                req = req.header("mcp-session-id", sid.clone());
            }
            let resp = req
                .json(payload)
                .send()
                .await
                .map_err(|err| format!("MCP HTTP request failed: {err}"))?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                let oauth_server = resp
                    .headers()
                    .get("www-authenticate")
                    .and_then(|v| v.to_str().ok())
                    .and_then(crate::mcp_oauth::parse_www_authenticate)
                    .is_some();
                if !retried && self.oauth.is_some() && self.refresh_login().await {
                    retried = true;
                    continue;
                }
                if oauth_server || self.oauth.is_some() {
                    return Err(self.sign_in_error());
                }
            }
            break resp;
        };

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.session_id = Some(sid.to_string());
        }

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(http_error_text(status, &body));
        }
        Ok(resp)
    }
}

/// A JSON-RPC error object as one line: `message (code N)`.
fn rpc_error_text(error: &Value) -> String {
    match error.get("message").and_then(|m| m.as_str()) {
        Some(msg) => match error.get("code").and_then(|c| c.as_i64()) {
            Some(code) => format!("{msg} (code {code})"),
            None => msg.to_string(),
        },
        None => error.to_string(),
    }
}

/// What a refusing HTTP MCP server said: its JSON-RPC error message when it
/// sent one (the "Server message"), else the start of the body as text.
fn http_error_text(status: reqwest::StatusCode, body: &str) -> String {
    let body = body.trim();
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let message = v
            .get("error")
            .map(|e| match e {
                Value::String(s) => s.clone(),
                other => rpc_error_text(other),
            })
            .or_else(|| v.get("message").and_then(|m| m.as_str()).map(String::from));
        if let Some(m) = message {
            return format!("HTTP {status} — server message: {m}");
        }
    }
    // HTML error pages: drop the tags, keep a readable start.
    let mut text = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        format!("HTTP {status}")
    } else {
        let short: String = text.chars().take(200).collect();
        let more = if text.chars().count() > 200 {
            "…"
        } else {
            ""
        };
        format!("HTTP {status}: {short}{more}")
    }
}

#[async_trait::async_trait]
impl McpTransport for HttpMcpClient {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let resp = self.post(&payload).await?;
        let body = resp
            .text()
            .await
            .map_err(|err| format!("failed to read MCP HTTP response: {err}"))?;

        // Direct JSON body.
        if let Ok(value) = serde_json::from_str::<Value>(body.trim()) {
            return self.result_from(&value);
        }

        // SSE body: scan `data:` lines for the matching response.
        for line in body.lines() {
            let Some(data) = line.trim().strip_prefix("data:") else {
                continue;
            };
            if let Ok(value) = serde_json::from_str::<Value>(data.trim())
                && value.get("id") == Some(&Value::from(id))
            {
                return self.result_from(&value);
            }
        }
        Err("MCP HTTP response contained no matching JSON-RPC result".to_string())
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.post(&payload).await.map(|_| ())
    }

    /// Nothing to tear down for streamable HTTP: the server owns its
    /// lifetime, and MCP defines no `shutdown` request.
    async fn shutdown(&mut self) {}
}

impl HttpMcpClient {
    fn result_from(&self, value: &Value) -> Result<Value, String> {
        if let Some(error) = value.get("error") {
            return Err(format!("MCP error: {}", rpc_error_text(error)));
        }
        Ok(value
            .get("result")
            .cloned()
            .unwrap_or(Value::Object(Default::default())))
    }
}

/// Expand `${VAR}`s in a server's HTTP headers. An unset variable is an
/// error naming the server, header and variable: sending e.g.
/// `Authorization: Basic ` would only come back as an unexplained 401.
fn resolve_headers(server: &McpServerConfig) -> Result<Vec<(String, String)>, String> {
    let no_extra = std::collections::BTreeMap::new();
    server
        .headers
        .iter()
        .map(|(key, value)| {
            dcode_ai_common::mcp_json::expand_vars_strict(value, &no_extra)
                .map(|v| (key.clone(), v))
                .map_err(|var| {
                    format!(
                        "MCP server `{}`: header `{key}` uses ${{{var}}}, which is not set; \
                         export {var} before starting dcode-ai",
                        server.name
                    )
                })
        })
        .collect()
}

/// A prompt an MCP server offers (`prompts/list`), run as `/server:name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPrompt {
    pub server: String,
    pub name: String,
    pub description: Option<String>,
    /// Declared arguments, in order: (name, required).
    pub arguments: Vec<(String, bool)>,
}

impl McpPrompt {
    /// The slash command: `server:name`.
    pub fn command(&self) -> String {
        format!("{}:{}", self.server, self.name)
    }

    /// The typed text after the command as the prompt's arguments:
    /// `key=value` pairs, else words in the declared order (the last
    /// argument takes the rest).
    pub fn arguments_from(&self, text: &str) -> Result<serde_json::Map<String, Value>, String> {
        let text = text.trim();
        let mut map = serde_json::Map::new();
        let named = !text.is_empty()
            && text.split_whitespace().all(|w| {
                w.split_once('=')
                    .is_some_and(|(k, _)| self.arguments.iter().any(|(a, _)| a == k))
            });
        if named {
            for w in text.split_whitespace() {
                if let Some((k, v)) = w.split_once('=') {
                    map.insert(k.to_string(), Value::String(v.to_string()));
                }
            }
        } else if !text.is_empty() {
            let mut rest = text;
            let n = self.arguments.len();
            for (i, (arg, _)) in self.arguments.iter().enumerate() {
                if rest.is_empty() {
                    break;
                }
                let (word, after) = if i + 1 == n {
                    (rest, "")
                } else {
                    rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
                };
                map.insert(arg.clone(), Value::String(word.to_string()));
                rest = after.trim_start();
            }
        }
        let missing: Vec<&str> = self
            .arguments
            .iter()
            .filter(|(a, required)| *required && !map.contains_key(a))
            .map(|(a, _)| a.as_str())
            .collect();
        if missing.is_empty() {
            Ok(map)
        } else {
            Err(format!(
                "/{} needs {}",
                self.command(),
                missing
                    .iter()
                    .map(|a| format!("<{a}>"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ))
        }
    }
}

/// Every prompt the servers offer (a server without prompts, or one that
/// is down, offers none). In parallel, 20 s at most each.
pub async fn list_mcp_prompts(
    manager: &Arc<McpConnectionManager>,
    servers: &[McpServerConfig],
) -> Vec<McpPrompt> {
    let loads = servers
        .iter()
        .filter(|s| s.enabled)
        .map(|server| async move {
            let listed = tokio::time::timeout(std::time::Duration::from_secs(20), async {
                let client = manager.get_or_connect(server).await?;
                client
                    .request("prompts/list", Value::Object(Default::default()))
                    .await
            })
            .await;
            let Ok(Ok(value)) = listed else {
                return Vec::new();
            };
            parse_prompts(&server.name, &value)
        });
    futures_util::future::join_all(loads)
        .await
        .into_iter()
        .flatten()
        .collect()
}

fn parse_prompts(server: &str, value: &Value) -> Vec<McpPrompt> {
    value
        .get("prompts")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|p| {
                    let name = p.get("name")?.as_str()?.trim();
                    if name.is_empty() || name.contains(char::is_whitespace) {
                        return None;
                    }
                    Some(McpPrompt {
                        server: server.to_string(),
                        name: name.to_string(),
                        description: p
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        arguments: p
                            .get("arguments")
                            .and_then(Value::as_array)
                            .map(|args| {
                                args.iter()
                                    .filter_map(|a| {
                                        Some((
                                            a.get("name")?.as_str()?.to_string(),
                                            a.get("required").and_then(Value::as_bool)
                                                == Some(true),
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The text of prompt `name` from `server` with `arguments` (`prompts/get`):
/// its messages' text, joined.
pub async fn get_mcp_prompt(
    manager: &Arc<McpConnectionManager>,
    server: &McpServerConfig,
    name: &str,
    arguments: serde_json::Map<String, Value>,
) -> Result<String, String> {
    let client = manager.get_or_connect(server).await?;
    let value = client
        .request(
            "prompts/get",
            serde_json::json!({"name": name, "arguments": arguments}),
        )
        .await?;
    let text = prompt_text(&value);
    if text.trim().is_empty() {
        Err(format!("MCP prompt `{name}` came back empty"))
    } else {
        Ok(text)
    }
}

fn prompt_text(value: &Value) -> String {
    value
        .get("messages")
        .and_then(Value::as_array)
        .map(|msgs| {
            msgs.iter()
                .filter_map(|m| {
                    let c = m.get("content")?;
                    // One content block, or a list of them.
                    let blocks: Vec<&Value> = match c.as_array() {
                        Some(list) => list.iter().collect(),
                        None => vec![c],
                    };
                    let text: Vec<String> = blocks
                        .iter()
                        .filter_map(|b| match b.get("type").and_then(Value::as_str) {
                            Some("text") => b.get("text")?.as_str().map(str::to_string),
                            Some("resource") => {
                                b.get("resource")?.get("text")?.as_str().map(str::to_string)
                            }
                            _ => None,
                        })
                        .collect();
                    (!text.is_empty()).then(|| text.join("\n"))
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
}

/// Like [`load_mcp_tools`] but one failing server does not hide the others:
/// returns every tool that loaded plus `(server, error)` for each failure.
pub async fn load_mcp_tools_tolerant(
    manager: &Arc<McpConnectionManager>,
    servers: &[McpServerConfig],
) -> (Vec<Box<dyn ToolExecutor>>, Vec<(String, String)>) {
    // In parallel: one slow server must not hold up the rest.
    let loads = servers
        .iter()
        .filter(|s| s.enabled)
        .map(|server| async move {
            (
                server.name.clone(),
                load_mcp_tools(manager, std::slice::from_ref(server)).await,
            )
        });
    let mut tools = Vec::new();
    let mut errors = Vec::new();
    for (name, result) in futures_util::future::join_all(loads).await {
        match result {
            Ok(t) => tools.extend(t),
            Err(e) => errors.push((name, e)),
        }
    }
    (tools, errors)
}

pub async fn load_mcp_tools(
    manager: &Arc<McpConnectionManager>,
    servers: &[McpServerConfig],
) -> Result<Vec<Box<dyn ToolExecutor>>, String> {
    let mut tools: Vec<Box<dyn ToolExecutor>> = Vec::new();
    for server in servers.iter().filter(|server| server.enabled) {
        let client = manager.get_or_connect(server).await?;
        let server_tools = client.list_tools().await?;
        for tool_schema in server_tools {
            tools.push(Box::new(McpTool::new(
                Arc::clone(manager),
                server.clone(),
                tool_schema,
            )));
        }
    }
    Ok(tools)
}

/// Add the sign-in command to errors that mean the server wants OAuth.
pub fn with_login_hint(server: &str, err: &str) -> String {
    let lower = err.to_ascii_lowercase();
    if (lower.contains("401") || lower.contains("unauthorized") || lower.contains("sign in"))
        && !lower.contains("mcp login")
    {
        format!("{err} — run `dcode-ai mcp login {server}`")
    } else {
        err.to_string()
    }
}

#[cfg(test)]
mod tool_name_tests {
    use super::*;

    #[test]
    fn tool_names_are_valid_for_every_provider() {
        assert_eq!(
            mcp_tool_name("github", "list_issues"),
            "mcp__github__list_issues"
        );
        assert_eq!(
            mcp_tool_name("my.server", "get user"),
            "mcp__my_server__get_user"
        );
        let long = mcp_tool_name("atlassian", &"x".repeat(80));
        assert_eq!(long.len(), 64);
        assert!(long.starts_with(&mcp_tool_prefix("atlassian")));
        assert_ne!(long, mcp_tool_name("atlassian", &"x".repeat(81)));
        assert_eq!(long, mcp_tool_name("atlassian", &"x".repeat(80)));
        let ok = |n: &str| {
            n.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        assert!(ok(&mcp_tool_name("ünïcode srv", "tool/with:colons")));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sign_in_errors_get_the_login_command() {
        assert!(
            super::with_login_hint("jira", "HTTP 401 Unauthorized")
                .ends_with("dcode-ai mcp login jira`")
        );
        assert_eq!(super::with_login_hint("x", "spawn failed"), "spawn failed");
    }
    use super::*;

    // Never set anywhere; tests must not call `set_var` (edition 2024).
    const UNSET: &str = "DCODE_AI_TEST_UNSET_MCP_HEADER_4C1E";

    fn http_server(auth: &str) -> McpServerConfig {
        let doc = serde_json::json!({ "mcpServers": { "atl": {
            "type": "http",
            "url": "https://mcp.example.com/mcp",
            "headers": { "Authorization": auth },
        }}});
        // Same path as a real `.mcp.json`: parse first, then connect.
        dcode_ai_common::mcp_json::servers_from_value(&doc, "user", &Default::default())
            .expect("parse")
            .remove(0)
    }

    #[test]
    fn unset_header_variable_fails_connect_with_a_clear_error() {
        let server = http_server(&format!("Basic ${{{UNSET}}}"));
        let err = match HttpMcpClient::connect(server.url.as_deref().unwrap(), &server) {
            Ok(_) => panic!("connect must fail when a header variable is unset"),
            Err(e) => e,
        };
        assert!(err.contains("`atl`"), "{err}");
        assert!(err.contains("`Authorization`"), "{err}");
        assert!(err.contains(UNSET), "{err}");
    }

    #[test]
    fn resolved_and_defaulted_headers_connect() {
        let server = http_server(&format!("Bearer ${{{UNSET}:-fallback}}"));
        let client = HttpMcpClient::connect(server.url.as_deref().unwrap(), &server)
            .expect("a default makes the header resolvable");
        assert_eq!(
            client.headers,
            vec![("Authorization".to_string(), "Bearer fallback".to_string())]
        );
    }

    /// A stdio server that exits after answering one call: the next call
    /// starts it again and succeeds, and says so (it used to spin on the
    /// closed pipe until the tool timed out).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_that_exits_is_started_again_on_the_next_call() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *tools/call*)
      n=$(cat count 2>/dev/null || echo 0); n=$((n+1)); echo $n > count
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"call $n\"}]}}"
      [ "$n" = 1 ] && exit 0 ;;
    *) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
  esac
done
"#;
        let config: McpServerConfig = serde_json::from_value(serde_json::json!({
            "name": "flaky",
            "command": "sh",
            "args": ["-c", script],
            "cwd": dir.path(),
        }))
        .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let manager = Arc::new(McpConnectionManager::new(
            dir.path().to_path_buf(),
            Some(tx),
        ));
        let tool = McpTool::new(
            manager,
            config,
            serde_json::from_value(serde_json::json!({
                "name": "ping",
                "inputSchema": {"type": "object"}
            }))
            .unwrap(),
        );
        let call = |id: &str| ToolCall {
            id: id.into(),
            name: "flaky__ping".into(),
            input: serde_json::json!({}),
        };
        let first =
            tokio::time::timeout(std::time::Duration::from_secs(10), tool.execute(&call("1")))
                .await
                .expect("first call");
        assert!(
            first.success && first.output.contains("call 1"),
            "{first:?}"
        );
        let second =
            tokio::time::timeout(std::time::Duration::from_secs(10), tool.execute(&call("2")))
                .await
                .expect("second call answered, not spinning");
        assert!(
            second.success && second.output.contains("call 2"),
            "{second:?}"
        );
        let mut said = false;
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::Notice { message } = ev {
                said |= message.contains("`flaky` had dropped; reconnected");
            }
        }
        assert!(said);
    }

    /// A real (stdio) server's prompts: listed, then fetched with arguments.
    #[cfg(unix)]
    #[tokio::test]
    async fn prompts_are_listed_and_fetched_from_a_server() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *prompts/list*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"prompts\":[{\"name\":\"review\",\"arguments\":[{\"name\":\"pr\",\"required\":true}]}]}}" ;;
    *prompts/get*)
      pr=$(printf '%s' "$line" | sed -n 's/.*"pr":"\([^"]*\)".*/\1/p')
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"messages\":[{\"role\":\"user\",\"content\":{\"type\":\"text\",\"text\":\"Review PR $pr\"}}]}}" ;;
    *) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
  esac
done
"#;
        let config: McpServerConfig = serde_json::from_value(serde_json::json!({
            "name": "gh",
            "command": "sh",
            "args": ["-c", script],
            "cwd": dir.path(),
        }))
        .unwrap();
        let manager = Arc::new(McpConnectionManager::new(dir.path().to_path_buf(), None));
        let servers = vec![config.clone()];
        let prompts = list_mcp_prompts(&manager, &servers).await;
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].command(), "gh:review");
        let args = prompts[0].arguments_from("42").unwrap();
        let text = get_mcp_prompt(&manager, &config, "review", args)
            .await
            .unwrap();
        assert_eq!(text, "Review PR 42");
        manager.shutdown_all().await;
    }

    #[test]
    fn prompts_parse_and_take_their_arguments() {
        let listed = serde_json::json!({"prompts": [
            {"name": "review", "description": "Review a PR",
             "arguments": [{"name": "pr", "required": true}, {"name": "focus"}]},
            {"name": "bad name"},
            {"name": "summary"}
        ]});
        let prompts = parse_prompts("gh", &listed);
        assert_eq!(prompts.len(), 2);
        let review = &prompts[0];
        assert_eq!(review.command(), "gh:review");
        let args = review.arguments_from("42 security and speed").unwrap();
        assert_eq!(args["pr"], "42");
        assert_eq!(args["focus"], "security and speed");
        let args = review.arguments_from("focus=tests pr=7").unwrap();
        assert_eq!(
            (args["pr"].as_str(), args["focus"].as_str()),
            (Some("7"), Some("tests"))
        );
        assert_eq!(
            review.arguments_from("").unwrap_err(),
            "/gh:review needs <pr>"
        );
        assert!(prompts[1].arguments_from("").unwrap().is_empty());

        let got = serde_json::json!({"messages": [
            {"role": "user", "content": {"type": "text", "text": "Review PR 42"}},
            {"role": "user", "content": [{"type": "resource", "resource": {"uri": "x", "text": "diff"}}]}
        ]});
        assert_eq!(prompt_text(&got), "Review PR 42\n\ndiff");
    }

    #[tokio::test]
    async fn oauth_challenge_without_login_says_how_to_sign_in() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nwww-authenticate: Bearer resource_metadata=\"https://x/.well-known/oauth-protected-resource\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
        });
        let doc = serde_json::json!({ "mcpServers": { "remote": {
            "type": "http", "url": format!("http://{addr}/mcp") }}});
        let server =
            dcode_ai_common::mcp_json::servers_from_value(&doc, "user", &Default::default())
                .unwrap()
                .remove(0);
        let mut client = HttpMcpClient::connect(server.url.as_deref().unwrap(), &server).unwrap();
        client.oauth = None; // ignore any real login on this machine
        let err = client
            .request("initialize", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(err.contains("dcode-ai mcp login remote"), "{err}");
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;
    use base64::Engine as _;

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn file_kind_sniffs_octet_stream() {
        assert_eq!(
            file_kind(b"%PDF-1.7 ...", "application/octet-stream", None).0,
            "pdf"
        );
        assert_eq!(file_kind(b"\x89PNG\r\n\x1a\nxx", "", None).0, "png");
        assert_eq!(
            file_kind(&[0xFF, 0xD8, 0xFF, 0xE0], "application/octet-stream", None).0,
            "jpg"
        );
        assert_eq!(
            file_kind(
                b"PK\x03\x04....word/document.xml",
                "application/octet-stream",
                None
            )
            .0,
            "docx"
        );
        assert_eq!(
            file_kind(b"PK\x03\x04....xl/workbook.xml", "", None).0,
            "xlsx"
        );
        assert_eq!(file_kind(b"PK\x03\x04....ppt/slides", "", None).0, "pptx");
        assert_eq!(
            file_kind(b"a,b\n1,2", "", Some("file:///x/data.csv")).0,
            "csv"
        );
        assert_eq!(file_kind(&[0, 159, 146, 150], "", None).0, "bin");
        // A specific declared type wins.
        assert_eq!(file_kind(b"%PDF", "image/png", None).0, "png");
    }

    #[test]
    fn content_is_saved_and_unknown_types_dont_fail() {
        let dir = tempfile::tempdir().unwrap();
        let raw = serde_json::json!({
            "content": [
                {"type": "text", "text": "hello"},
                {"type": "image", "data": b64(b"\x89PNG\r\n\x1a\nimg"), "mimeType": "image/png"},
                {"type": "resource", "resource": {"uri": "file:///r/report", "mimeType": "application/octet-stream", "blob": b64(b"%PDF-1.4 body")}},
                {"type": "resource", "resource": {"uri": "file:///r/notes.md", "text": "# notes"}},
                {"type": "resource_link", "uri": "https://x/y", "name": "Y"},
                {"type": "hologram", "data": "zzz"}
            ]
        });
        let res: McpCallToolResult = serde_json::from_value(raw).expect("lenient parse");
        let out = res.format_output_saving(dir.path(), "srv-c1");
        assert!(out.starts_with("hello"), "{out}");
        assert!(
            out.contains("Saved an image to .dcode-ai/mcp-files/srv-c1-1.png (image/png"),
            "{out}"
        );
        assert!(
            out.contains("Saved a file to .dcode-ai/mcp-files/srv-c1-2.pdf (application/pdf"),
            "{out}"
        );
        assert!(
            out.contains("[Resource file:///r/notes.md]\n# notes"),
            "{out}"
        );
        assert!(out.contains("[Resource link: https://x/y — Y]"), "{out}");
        assert!(out.contains("doesn't show"), "{out}");
        let pdf = std::fs::read(dir.path().join(".dcode-ai/mcp-files/srv-c1-2.pdf")).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        // Without saving, only named.
        assert!(res.format_output().contains("[Image: image/png]"));
    }

    #[test]
    fn http_errors_show_the_server_message() {
        let s = reqwest::StatusCode::FORBIDDEN;
        assert_eq!(
            http_error_text(
                s,
                r#"{"jsonrpc":"2.0","error":{"code":-32001,"message":"Organization not allowed"},"id":1}"#
            ),
            "HTTP 403 Forbidden — server message: Organization not allowed (code -32001)"
        );
        let html = format!(
            "<html><body><h1>Bad Gateway</h1>{}</body></html>",
            "x ".repeat(300)
        );
        let t = http_error_text(reqwest::StatusCode::BAD_GATEWAY, &html);
        assert!(t.starts_with("HTTP 502 Bad Gateway: Bad Gateway x"), "{t}");
        assert!(t.ends_with('…') && t.len() < 260, "{t}");
        assert_eq!(http_error_text(s, ""), "HTTP 403 Forbidden");
    }
}
