use crate::tools::ToolExecutor;
use dcode_ai_common::config::McpServerConfig;
use dcode_ai_common::event::{AgentEvent, McpStartupStatus};
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use futures_util::future::{BoxFuture, Shared};
use futures_util::{FutureExt, StreamExt};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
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

/// The MCP revision dcode-ai speaks first (servers may answer an older one).
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Servers whose tool list changed (`notifications/tools/list_changed`),
/// re-listed before the next turn.
pub type StaleServers = Arc<std::sync::Mutex<std::collections::HashSet<String>>>;

/// Aggregates and manages long-lived MCP server connections.
pub struct McpConnectionManager {
    workspace_root: PathBuf,
    clients: Mutex<HashMap<String, Arc<AsyncManagedClient>>>,
    event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
    stale: StaleServers,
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
            stale: Default::default(),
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
            Arc::clone(&self.stale),
        ));
        clients.insert(server_config.name.clone(), Arc::clone(&client));
        Ok(client)
    }

    /// Servers that said their tool list changed since the last call (each
    /// named once).
    pub fn take_stale(&self) -> Vec<String> {
        self.stale
            .lock()
            .map(|mut s| s.drain().collect())
            .unwrap_or_default()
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

    pub fn notice(&self, message: String) {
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

/// What the server said in its `initialize` reply.
#[derive(Debug, Clone, Default)]
pub struct InitInfo {
    /// The protocol revision both sides use.
    pub protocol: String,
    pub capabilities: Value,
}

impl InitInfo {
    /// Whether the server offers `resources`.
    pub fn has_resources(&self) -> bool {
        self.capabilities
            .get("resources")
            .is_some_and(|v| !v.is_null())
    }
}

struct Connected {
    transport: Box<dyn McpTransport>,
    init: InitInfo,
}

type InitFuture = Shared<BoxFuture<'static, Result<Arc<Connected>, String>>>;

/// A handle to a potentially-connecting MCP client.
/// Replicates the codex `AsyncManagedClient` pattern using a shared initialization future.
pub struct AsyncManagedClient {
    init_future: InitFuture,
    shutdown_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    tool_timeout: Duration,
    calls: RunningCalls,
}

/// The startup and per-call time limits for `server`.
fn timeouts(server: &McpServerConfig) -> (Duration, Duration) {
    (
        server
            .startup_timeout_sec
            .filter(|s| *s > 0)
            .map_or(DEFAULT_STARTUP_TIMEOUT, Duration::from_secs),
        server
            .tool_timeout_sec
            .filter(|s| *s > 0)
            .map_or(DEFAULT_TOOL_TIMEOUT, Duration::from_secs),
    )
}

impl AsyncManagedClient {
    pub fn new(
        config: McpServerConfig,
        workspace_root: PathBuf,
        event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
        stale: StaleServers,
    ) -> Self {
        let config_clone = config.clone();
        let (startup_timeout, tool_timeout) = timeouts(&config);
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel();
        // Outlives the connect attempt, so a timeout can still say what the
        // server printed.
        let stderr: StderrTail = Default::default();
        let calls: RunningCalls = Default::default();
        let running = Arc::clone(&calls);

        let init_task = async move {
            let server_name = config_clone.name.clone();
            if let Some(ref tx) = event_tx {
                let _ = tx.send(AgentEvent::McpStartupUpdate {
                    server: server_name.clone(),
                    status: McpStartupStatus::Starting,
                });
            }
            let hooks = Hooks {
                server: server_name.clone(),
                workspace_root: workspace_root.clone(),
                stale,
                running,
                event_tx: event_tx.clone(),
            };

            let connect_res = {
                let stderr = stderr.clone();
                let event_tx = event_tx.clone();
                let server_name = server_name.clone();
                async move {
                    let transport: Box<dyn McpTransport> = match &config_clone.url {
                        Some(url) if !url.trim().is_empty() => {
                            Box::new(HttpMcpClient::connect(url, &config_clone, hooks)?)
                        }
                        _ => Box::new(StdioMcpClient::spawn(
                            &workspace_root,
                            &config_clone,
                            hooks,
                            stderr.clone(),
                        )?),
                    };

                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::McpStartupUpdate {
                            server: server_name.clone(),
                            status: McpStartupStatus::Initializing,
                        });
                    }

                    let init = initialize(&*transport, startup_timeout)
                        .await
                        .map_err(|e| with_stderr(e, &stderr))?;
                    transport.ready().await;

                    if let Some(ref tx) = event_tx {
                        let _ = tx.send(AgentEvent::McpStartupUpdate {
                            server: server_name.clone(),
                            status: McpStartupStatus::Ready,
                        });
                    }

                    Ok::<_, String>(Arc::new(Connected { transport, init }))
                }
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
                _ = tokio::time::sleep(startup_timeout) => {
                    let err = with_stderr(
                        format!(
                            "MCP server `{}` timed out during startup ({}s)",
                            server_name,
                            startup_timeout.as_secs()
                        ),
                        &stderr,
                    );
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
            tool_timeout,
            calls,
        }
    }

    /// What the server said when it started (waits for the start).
    pub async fn init_info(&self) -> Result<InitInfo, String> {
        Ok(self.init_future.clone().await?.init.clone())
    }

    /// Runs a tool for call `call_id`. The server's progress shows under the
    /// call, and the time limit counts from the last one: a long job that
    /// says it goes on isn't stopped.
    pub async fn execute_tool(
        &self,
        tool_name: &str,
        input: Value,
        call_id: &str,
    ) -> Result<Value, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let connected = self.init_future.clone().await?;
        let token = format!(
            "dcode-{}",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let call = Arc::new(RunningCall::new(call_id));
        let _listed = Listed::add(&self.calls, &token, &call);
        let request = connected.transport.request(
            "tools/call",
            serde_json::json!({
                "name": tool_name,
                "arguments": input,
                "_meta": { "progressToken": token },
            }),
            self.tool_timeout.max(LONGEST_CALL),
        );
        let quiet_too_long = async {
            loop {
                let quiet = call.quiet();
                if quiet >= self.tool_timeout {
                    break;
                }
                tokio::time::sleep(self.tool_timeout - quiet).await;
            }
        };
        let late = || {
            format!(
                "MCP tool `{tool_name}` timed out after {}s",
                self.tool_timeout.as_secs()
            )
        };
        tokio::select! {
            r = request => r.map_err(|e| if e == TIMED_OUT { late() } else { e }),
            // Dropping the request cancels it at the server.
            () = quiet_too_long => Err(late()),
        }
    }

    /// One JSON-RPC request to the server (`prompts/get`, …).
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let connected = self.init_future.clone().await?;
        connected
            .transport
            .request(method, params, self.tool_timeout)
            .await
            .map_err(|e| {
                if e == TIMED_OUT {
                    format!(
                        "MCP `{method}` timed out after {}s",
                        self.tool_timeout.as_secs()
                    )
                } else {
                    e
                }
            })
    }

    /// Every item of a paginated list (`tools/list` → `tools`, …), following
    /// `nextCursor` (at most 100 pages, against a server that loops).
    pub async fn list_all(&self, method: &str, key: &str) -> Result<Vec<Value>, String> {
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..100 {
            let params = match &cursor {
                Some(c) => serde_json::json!({ "cursor": c }),
                None => serde_json::json!({}),
            };
            let page = self.request(method, params).await?;
            if let Some(list) = page.get(key).and_then(Value::as_array) {
                items.extend(list.iter().cloned());
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(items)
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolSchema>, String> {
        let tools = self.list_all("tools/list", "tools").await?;
        serde_json::from_value(Value::Array(tools))
            .map_err(|err| format!("failed to decode MCP tool list: {err}"))
    }

    pub async fn shutdown(&self) {
        if let Some(tx) = self.shutdown_tx.lock().await.take() {
            let _ = tx.send(());
        }
        if let Ok(connected) = self.init_future.clone().await {
            connected.transport.shutdown().await;
        }
    }
}

/// What a stdio server's closed output reads as.
const SERVER_GONE: &str = "the MCP server closed its output (it exited)";

/// A request that ran out of time (the caller words it).
const TIMED_OUT: &str = "timed out";

/// A failure that starting the server again can fix: not the server's own
/// answer (`MCP error: …`) and not a tool that ran too long.
fn reconnectable(err: &str) -> bool {
    !err.starts_with("MCP error:") && !err.contains("timed out after")
}

/// Read-only / destructive hints of each MCP tool by its model-facing name
/// (`annotations` in `tools/list`).
fn hints() -> &'static std::sync::RwLock<HashMap<String, (bool, bool)>> {
    static HINTS: std::sync::OnceLock<std::sync::RwLock<HashMap<String, (bool, bool)>>> =
        std::sync::OnceLock::new();
    HINTS.get_or_init(Default::default)
}

/// The server marked this tool `readOnlyHint`: safe to run alongside other
/// read-only calls. (Never used to skip approval: it is the server's claim.)
pub fn is_read_only_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp__")
        && hints()
            .read()
            .is_ok_and(|h| h.get(name).is_some_and(|(ro, _)| *ro))
}

/// The server marked this tool `destructiveHint: true` (and not read-only):
/// approval asks even in modes that would let it run.
pub fn is_destructive_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp__")
        && hints()
            .read()
            .is_ok_and(|h| h.get(name).is_some_and(|(ro, d)| *d && !*ro))
}

#[cfg(test)]
pub(crate) fn mark_destructive_for_test(name: &str) {
    note_hints(name, Some(&serde_json::json!({"destructiveHint": true})));
}

fn note_hints(name: &str, annotations: Option<&Value>) {
    let read_only = annotations
        .and_then(|a| a.get("readOnlyHint"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Only an explicit `true`: the spec's default (true) would make every
    // unannotated tool ask.
    let destructive = annotations
        .and_then(|a| a.get("destructiveHint"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Ok(mut h) = hints().write() {
        if read_only || destructive {
            h.insert(name.to_string(), (read_only, destructive));
        } else {
            h.remove(name);
        }
    }
}

/// A tool's `inputSchema` as the model gets it: everything the server sent
/// (`$defs`, `$ref`, `oneOf` in properties, `additionalProperties`, …),
/// minus `$schema`, as an object with `properties`. Top-level `oneOf` /
/// `anyOf` / `allOf` are dropped: the Claude API refuses them there.
pub fn tool_parameters(schema: &Value) -> Value {
    let mut map = match schema {
        Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    for key in ["$schema", "oneOf", "anyOf", "allOf"] {
        map.remove(key);
    }
    map.insert("type".into(), Value::String("object".into()));
    if !map.get("properties").is_some_and(Value::is_object) {
        map.insert("properties".into(), Value::Object(Default::default()));
    }
    if map.get("required").is_some_and(|r| !r.is_array()) {
        map.remove("required");
    }
    Value::Object(map)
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
        note_hints(&prefixed_name, tool_schema.annotations.as_ref());
        let definition = ToolDefinition {
            name: prefixed_name,
            description: tool_schema.description.unwrap_or_else(|| {
                format!(
                    "MCP tool `{}` from `{}`",
                    tool_schema.name, server_config.name
                )
            }),
            parameters: tool_parameters(&tool_schema.input_schema),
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
            .execute_tool(&self.tool_name, call.input.clone(), &call.id)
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
    /// The whole JSON Schema, as sent (see [`tool_parameters`]).
    #[serde(default, rename = "inputSchema", alias = "input_schema")]
    pub input_schema: Value,
    /// `readOnlyHint`, `destructiveHint`, … (hints, not guarantees).
    #[serde(default)]
    pub annotations: Option<Value>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCallToolResult {
    #[serde(default)]
    pub content: Vec<McpContent>,
    #[serde(default)]
    pub is_error: bool,
    /// Typed result (MCP 2025-06-18); shown when there is no `content`.
    #[serde(default)]
    pub structured_content: Option<Value>,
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
        if parts.is_empty()
            && let Some(structured) = &self.structured_content
        {
            parts.push(
                serde_json::to_string_pretty(structured).unwrap_or_else(|_| structured.to_string()),
            );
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
    dcode_ai_common::private_run::remove_later(&path);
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

/// The last lines a stdio server wrote to stderr.
type StderrTail = Arc<std::sync::Mutex<VecDeque<String>>>;
const STDERR_KEEP: usize = 40;

/// `err`, plus the server's last stderr lines when it printed any.
fn with_stderr(err: String, tail: &StderrTail) -> String {
    let lines: Vec<String> = tail
        .lock()
        .map(|t| t.iter().rev().take(5).rev().cloned().collect())
        .unwrap_or_default();
    if lines.is_empty() {
        err
    } else {
        format!("{err}\nserver stderr:\n  {}", lines.join("\n  "))
    }
}

/// `path` as a `file://` URI (MCP roots).
fn file_uri(path: &Path) -> String {
    let s = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(' ', "%20");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// The longest a call may take while the server reports progress.
const LONGEST_CALL: Duration = Duration::from_secs(6 * 3600);

/// A tool call that waits for its result.
struct RunningCall {
    id: String,
    /// When the server last said something about it, and when that was shown.
    heard: std::sync::Mutex<(std::time::Instant, Option<std::time::Instant>)>,
}

/// Running calls by progress token.
type RunningCalls = Arc<std::sync::Mutex<HashMap<String, Arc<RunningCall>>>>;

impl RunningCall {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            heard: std::sync::Mutex::new((std::time::Instant::now(), None)),
        }
    }

    fn quiet(&self) -> Duration {
        self.heard.lock().map(|h| h.0.elapsed()).unwrap_or_default()
    }

    /// Notes a sign of life. Whether to show it: at most four a second.
    fn hear(&self) -> bool {
        let Ok(mut h) = self.heard.lock() else {
            return false;
        };
        let now = std::time::Instant::now();
        h.0 = now;
        let show =
            h.1.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(250));
        if show {
            h.1 = Some(now);
        }
        show
    }
}

/// Takes the call off the list when it ends, however it ends.
struct Listed<'a>(&'a RunningCalls, String);

impl<'a> Listed<'a> {
    fn add(calls: &'a RunningCalls, token: &str, call: &Arc<RunningCall>) -> Self {
        if let Ok(mut c) = calls.lock() {
            c.insert(token.to_string(), Arc::clone(call));
        }
        Self(calls, token.to_string())
    }
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        if let Ok(mut c) = self.0.lock() {
            c.remove(&self.1);
        }
    }
}

/// `3/10 · Reading orders` from a progress notification.
fn progress_line(params: &Value) -> Option<String> {
    let n = |v: &Value| v.as_f64().map(|n| ((n * 10.0).round() / 10.0).to_string());
    let done = n(&params["progress"]);
    let amount = match (done, n(&params["total"])) {
        (Some(d), Some(t)) => Some(format!("{d}/{t}")),
        (d, _) => d,
    };
    let message = params["message"]
        .as_str()
        .map(|m| crate::approval::one_line(m, 160))
        .filter(|m| !m.is_empty());
    match (amount, message) {
        (Some(a), Some(m)) => Some(format!("{a} · {m}")),
        (a, m) => m.or(a),
    }
}

/// What a client does for messages the server starts: requests it answers
/// (`ping`, `roots/list`) and notifications it notes.
#[derive(Clone)]
struct Hooks {
    server: String,
    workspace_root: PathBuf,
    stale: StaleServers,
    running: RunningCalls,
    event_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
}

impl Hooks {
    /// The reply to server request `method`.
    fn answer(&self, method: &str) -> Result<Value, (i64, String)> {
        match method {
            "ping" => Ok(serde_json::json!({})),
            "roots/list" => Ok(serde_json::json!({
                "roots": [{
                    "uri": file_uri(&self.workspace_root),
                    "name": self
                        .workspace_root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "workspace".into()),
                }]
            })),
            other => Err((-32601, format!("dcode-ai does not support {other}"))),
        }
    }

    /// A whole JSON-RPC reply to server request `msg`.
    fn reply_to(&self, msg: &Value) -> Value {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        match self.answer(method) {
            Ok(result) => serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => serde_json::json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": code, "message": message}
            }),
        }
    }

    fn notified(&self, method: &str, params: &Value) {
        let server = &self.server;
        match method {
            "notifications/tools/list_changed" => {
                tracing::info!("MCP server `{server}`: tool list changed");
                if let Ok(mut s) = self.stale.lock() {
                    s.insert(server.clone());
                }
            }
            "notifications/message" => {
                let data = params.get("data").map_or_else(String::new, |d| match d {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
                match params
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("info")
                {
                    "debug" => tracing::debug!("MCP `{server}`: {data}"),
                    "info" | "notice" => tracing::info!("MCP `{server}`: {data}"),
                    _ => tracing::warn!("MCP `{server}`: {data}"),
                }
            }
            "notifications/progress" => {
                let call = params["progressToken"]
                    .as_str()
                    .and_then(|t| self.running.lock().ok()?.get(t).cloned());
                let Some(call) = call else {
                    tracing::debug!("MCP `{server}` progress: {params}");
                    return;
                };
                if call.hear()
                    && let Some(line) = progress_line(params)
                    && let Some(tx) = &self.event_tx
                {
                    let _ = tx.send(AgentEvent::ToolOutputDelta {
                        call_id: call.id.clone(),
                        delta: format!("{line}\n"),
                    });
                }
            }
            _ => {}
        }
    }
}

/// What one incoming JSON-RPC message is.
enum Incoming {
    Response(u64, Result<Value, String>),
    Request(Value),
    Notification(String, Value),
    Other,
}

fn classify(v: Value) -> Incoming {
    let method = v.get("method").and_then(Value::as_str).map(str::to_string);
    match (method, v.get("id")) {
        (Some(_), Some(id)) if !id.is_null() => Incoming::Request(v),
        (Some(m), _) => {
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            Incoming::Notification(m, params)
        }
        (None, Some(id)) => match id.as_u64() {
            Some(id) => Incoming::Response(
                id,
                match v.get("error") {
                    Some(e) => Err(format!("MCP error: {}", rpc_error_text(e))),
                    None => Ok(v
                        .get("result")
                        .cloned()
                        .unwrap_or(Value::Object(Default::default()))),
                },
            ),
            None => Incoming::Other,
        },
        _ => Incoming::Other,
    }
}

type Pending =
    Arc<std::sync::Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value, String>>>>>;

#[async_trait::async_trait]
trait McpTransport: Send + Sync {
    /// One request; `TIMED_OUT` after `timeout`. A request that is dropped
    /// or times out is cancelled at the server (`notifications/cancelled`).
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String>;
    async fn notify(&self, method: &str, params: Value) -> Result<(), String>;
    /// The protocol revision agreed in `initialize`.
    async fn set_protocol(&self, _version: &str) {}
    /// Initialized: start anything that needs a session (HTTP's stream).
    async fn ready(&self) {}
    async fn shutdown(&self);
}

/// `initialize`, then `notifications/initialized`.
async fn initialize(t: &dyn McpTransport, timeout: Duration) -> Result<InitInfo, String> {
    let r = t
        .request(
            "initialize",
            serde_json::json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "roots": { "listChanged": false } },
                "clientInfo": {
                    "name": "dcode-ai",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
            timeout,
        )
        .await
        .map_err(|e| {
            if e == TIMED_OUT {
                "the server did not answer initialize".to_string()
            } else {
                e
            }
        })?;
    // An old server answers its own (older) revision, or nothing.
    let protocol = r
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("2024-11-05")
        .to_string();
    t.set_protocol(&protocol).await;
    t.notify(
        "notifications/initialized",
        Value::Object(Default::default()),
    )
    .await?;
    Ok(InitInfo {
        protocol,
        capabilities: r.get("capabilities").cloned().unwrap_or(Value::Null),
    })
}

/// Sends `notifications/cancelled` for a request that never got its reply
/// (timed out, or its caller gave up — the user interrupted the turn).
struct CancelGuard<F: FnOnce(u64) + Send> {
    id: u64,
    on_cancel: Option<F>,
}

impl<F: FnOnce(u64) + Send> CancelGuard<F> {
    fn disarm(&mut self) {
        self.on_cancel = None;
    }
}

impl<F: FnOnce(u64) + Send> Drop for CancelGuard<F> {
    fn drop(&mut self) {
        if let Some(f) = self.on_cancel.take() {
            f(self.id);
        }
    }
}

fn cancelled_message(id: u64) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": id, "reason": "dcode-ai stopped waiting" }
    })
}

/// A stdio server. One reader task routes replies by id (so calls run
/// concurrently) and answers what the server asks; one writer task sends.
struct StdioMcpClient {
    /// Taken on shutdown: the writer ends and the server's stdin closes.
    out: std::sync::Mutex<Option<mpsc::UnboundedSender<String>>>,
    pending: Pending,
    next_id: std::sync::atomic::AtomicU64,
    alive: Arc<std::sync::atomic::AtomicBool>,
    child: Mutex<Child>,
    stderr: StderrTail,
}

impl StdioMcpClient {
    fn spawn(
        workspace_root: &Path,
        server: &McpServerConfig,
        hooks: Hooks,
        stderr_tail: StderrTail,
    ) -> Result<Self, String> {
        let mut command = Command::new(&server.command);
        command
            .args(&server.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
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
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("missing stdin for MCP server `{}`", server.name))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("missing stdout for MCP server `{}`", server.name))?;
        if let Some(stderr) = child.stderr.take() {
            let tail = stderr_tail.clone();
            let name = server.name.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.trim().is_empty() {
                        continue;
                    }
                    tracing::debug!("MCP `{name}` stderr: {line}");
                    if let Ok(mut t) = tail.lock() {
                        if t.len() >= STDERR_KEEP {
                            t.pop_front();
                        }
                        t.push_back(line);
                    }
                }
            });
        }

        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut line) = out_rx.recv().await {
                line.push('\n');
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
            let _ = stdin.shutdown().await;
        });

        let pending: Pending = Default::default();
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        {
            let pending = pending.clone();
            let alive = alive.clone();
            let out = out.clone();
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    // Not JSON (a server logging to stdout): skip it.
                    let Ok(v) = serde_json::from_str::<Value>(line) else {
                        tracing::debug!("MCP `{}` wrote non-JSON: {line}", hooks.server);
                        continue;
                    };
                    match classify(v) {
                        Incoming::Response(id, r) => {
                            let tx = pending.lock().ok().and_then(|mut p| p.remove(&id));
                            if let Some(tx) = tx {
                                let _ = tx.send(r);
                            }
                        }
                        Incoming::Request(msg) => {
                            let _ = out.send(hooks.reply_to(&msg).to_string());
                        }
                        Incoming::Notification(m, params) => hooks.notified(&m, &params),
                        Incoming::Other => {}
                    }
                }
                alive.store(false, std::sync::atomic::Ordering::Relaxed);
                // End of output: the server exited. Fail everything waiting.
                let gone = with_stderr(SERVER_GONE.into(), &tail);
                if let Ok(mut p) = pending.lock() {
                    for (_, tx) in p.drain() {
                        let _ = tx.send(Err(gone.clone()));
                    }
                }
            });
        }

        Ok(Self {
            out: std::sync::Mutex::new(Some(out)),
            pending,
            next_id: std::sync::atomic::AtomicU64::new(1),
            alive,
            child: Mutex::new(child),
            stderr: stderr_tail,
        })
    }

    fn sender(&self) -> Option<mpsc::UnboundedSender<String>> {
        self.out.lock().ok().and_then(|o| o.clone())
    }

    fn gone(&self) -> String {
        with_stderr(SERVER_GONE.into(), &self.stderr)
    }
}

#[async_trait::async_trait]
impl McpTransport for StdioMcpClient {
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        use std::sync::atomic::Ordering;
        if !self.alive.load(Ordering::Relaxed) {
            return Err(self.gone());
        }
        let out = self.sender().ok_or_else(|| self.gone())?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| "lock".to_string())?
            .insert(id, tx);
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        // `initialize` is never cancelled (the spec forbids it).
        let mut guard = CancelGuard {
            id,
            on_cancel: (method != "initialize").then(|| {
                let out = out.clone();
                let pending = self.pending.clone();
                move |id: u64| {
                    if let Ok(mut p) = pending.lock() {
                        p.remove(&id);
                    }
                    let _ = out.send(cancelled_message(id).to_string());
                }
            }),
        };
        if out.send(payload.to_string()).is_err() {
            guard.disarm();
            return Err(self.gone());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => {
                guard.disarm();
                r
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(self.gone())
            }
            // The guard cancels it at the server.
            Err(_) => Err(TIMED_OUT.into()),
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.sender()
            .ok_or_else(|| self.gone())?
            .send(payload.to_string())
            .map_err(|_| self.gone())
    }

    /// MCP stdio shutdown: close the server's stdin, give it a moment to
    /// exit, then kill it. (MCP has no `shutdown` request; servers that
    /// ignore unknown methods would never answer one.)
    async fn shutdown(&self) {
        if let Ok(mut o) = self.out.lock() {
            o.take();
        }
        let mut child = self.child.lock().await;
        let exited = tokio::time::timeout(std::time::Duration::from_millis(500), child.wait())
            .await
            .is_ok();
        if !exited {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

/// A Streamable-HTTP session's changing state.
#[derive(Default)]
struct HttpState {
    session_id: Option<String>,
    /// OAuth sign-in from `dcode-ai mcp login`, used when no Authorization
    /// header is configured.
    oauth: Option<dcode_ai_common::mcp_auth::McpServerLogin>,
    /// The revision agreed in `initialize` (sent as `MCP-Protocol-Version`).
    protocol: Option<String>,
}

/// What every request of an HTTP server needs; shared with the background
/// stream and with cancellations sent after a caller gave up.
struct HttpCore {
    client: reqwest::Client,
    url: String,
    headers: Vec<(String, String)>,
    server_name: String,
    hooks: Hooks,
    state: Mutex<HttpState>,
}

/// The server forgot the session (HTTP 404 with a session id): start a new
/// one and try again.
const SESSION_GONE: &str = "the MCP server ended the session";

struct HttpMcpClient {
    core: Arc<HttpCore>,
    next_id: std::sync::atomic::AtomicU64,
    closed: Arc<std::sync::atomic::AtomicBool>,
}

impl HttpMcpClient {
    fn connect(url: &str, server: &McpServerConfig, hooks: Hooks) -> Result<Self, String> {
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
            core: Arc::new(HttpCore {
                client,
                url: url.to_string(),
                headers,
                server_name: server.name.clone(),
                hooks,
                state: Mutex::new(HttpState {
                    oauth,
                    ..Default::default()
                }),
            }),
            next_id: std::sync::atomic::AtomicU64::new(1),
            closed: Default::default(),
        })
    }

    /// One request, no session recovery.
    async fn rpc(&self, method: &str, params: &Value, timeout: Duration) -> Result<Value, String> {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut guard = CancelGuard {
            id,
            on_cancel: (method != "initialize").then(|| {
                let core = Arc::clone(&self.core);
                move |id: u64| {
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        rt.spawn(async move {
                            let _ = core.post(&cancelled_message(id)).await;
                        });
                    }
                }
            }),
        };
        let result = tokio::time::timeout(timeout, async {
            let resp = self.core.post(&payload).await?;
            self.core.read_reply(resp, id).await
        })
        .await;
        match result {
            Ok(r) => {
                guard.disarm();
                r
            }
            Err(_) => Err(TIMED_OUT.into()),
        }
    }
}

impl HttpCore {
    /// The login saved for this server now (another dcode-ai session may
    /// have refreshed it since this one loaded it).
    fn stored_login(&self) -> Option<dcode_ai_common::mcp_auth::McpServerLogin> {
        dcode_ai_common::mcp_auth::McpAuthStore::load()
            .login_for(&self.url)
            .cloned()
    }

    /// Refresh the stored OAuth tokens and save them. `false` = no login or
    /// refresh failed.
    async fn refresh_login(&self, state: &mut HttpState) -> bool {
        let Some(mine) = state.oauth.clone() else {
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
            state.oauth = stored;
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
                state.oauth = Some(updated);
                true
            }
            Err(e) => {
                // Lost a race with another session's refresh: take its result.
                if let Some(s) = self.stored_login()
                    && s.access_token != login.access_token
                {
                    state.oauth = Some(s);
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

    /// A request with the configured headers, sign-in, session and
    /// protocol version.
    async fn build(&self, method: reqwest::Method, accept: &str) -> reqwest::RequestBuilder {
        let (token, session, protocol) = {
            let mut state = self.state.lock().await;
            if state
                .oauth
                .as_ref()
                .is_some_and(|l| l.is_expired(jiff::Timestamp::now().as_second()))
            {
                self.refresh_login(&mut state).await;
            }
            (
                state.oauth.as_ref().map(|l| l.access_token.clone()),
                state.session_id.clone(),
                state.protocol.clone(),
            )
        };
        let mut req = self
            .client
            .request(method, &self.url)
            .header("accept", accept);
        for (key, value) in &self.headers {
            req = req.header(key, value);
        }
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if let Some(sid) = session {
            req = req.header("mcp-session-id", sid);
        }
        if let Some(v) = protocol {
            req = req.header("mcp-protocol-version", v);
        }
        req
    }

    async fn post(&self, payload: &Value) -> Result<reqwest::Response, String> {
        let mut retried = false;
        let resp = loop {
            let had_session = self.state.lock().await.session_id.is_some();
            let resp = self
                .build(reqwest::Method::POST, "application/json, text/event-stream")
                .await
                .header("content-type", "application/json")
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
                let mut state = self.state.lock().await;
                if !retried && state.oauth.is_some() && self.refresh_login(&mut state).await {
                    retried = true;
                    continue;
                }
                if oauth_server || state.oauth.is_some() {
                    return Err(self.sign_in_error());
                }
            }
            if resp.status() == reqwest::StatusCode::NOT_FOUND && had_session {
                self.state.lock().await.session_id = None;
                return Err(SESSION_GONE.into());
            }
            break resp;
        };

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.state.lock().await.session_id = Some(sid.to_string());
        }

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(http_error_text(status, &body));
        }
        Ok(resp)
    }

    /// Handle one message the server sent on its own (in a response stream
    /// or the background stream). Requests are answered by POST.
    async fn handle_incoming(&self, v: Value) {
        match classify(v) {
            Incoming::Request(msg) => {
                let reply = self.hooks.reply_to(&msg);
                if let Err(e) = self.post(&reply).await {
                    tracing::debug!("MCP `{}`: could not answer: {e}", self.server_name);
                }
            }
            Incoming::Notification(m, params) => self.hooks.notified(&m, &params),
            _ => {}
        }
    }

    /// The reply to request `id`: a JSON body, or an SSE stream read event
    /// by event (answering what the server asks on the way).
    async fn read_reply(&self, resp: reqwest::Response, id: u64) -> Result<Value, String> {
        let sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.starts_with("text/event-stream"));
        if !sse {
            let body = resp
                .text()
                .await
                .map_err(|err| format!("failed to read MCP HTTP response: {err}"))?;
            let body = body.trim();
            if body.is_empty() {
                return Err("MCP HTTP response was empty".into());
            }
            if let Ok(value) = serde_json::from_str::<Value>(body) {
                return match classify(value) {
                    Incoming::Response(_, r) => r,
                    _ => Err("MCP HTTP response contained no JSON-RPC result".into()),
                };
            }
            // A server that streams without saying so.
            for data in sse_events(body) {
                if let Ok(v) = serde_json::from_str::<Value>(&data)
                    && let Incoming::Response(rid, r) = classify(v)
                    && rid == id
                {
                    return r;
                }
            }
            return Err("MCP HTTP response contained no matching JSON-RPC result".into());
        }
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("MCP stream broke: {e}"))?;
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some((event, rest)) = split_event(&buf) {
                let data = event_data(&event);
                buf = rest;
                let Some(data) = data else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&data) else {
                    continue;
                };
                match classify(v.clone()) {
                    Incoming::Response(rid, r) if rid == id => return r,
                    Incoming::Response(..) | Incoming::Other => {}
                    _ => self.handle_incoming(v).await,
                }
            }
        }
        // The stream ended mid-event: look at what is left.
        if let Some(data) = event_data(&buf)
            && let Ok(v) = serde_json::from_str::<Value>(&data)
            && let Incoming::Response(rid, r) = classify(v)
            && rid == id
        {
            return r;
        }
        Err("MCP HTTP stream ended without a result".into())
    }
}

/// The first complete SSE event in `buf` (ended by a blank line) and the
/// rest.
fn split_event(buf: &str) -> Option<(String, String)> {
    let normalized_end = ["\r\n\r\n", "\n\n", "\r\r"]
        .iter()
        .filter_map(|sep| buf.find(sep).map(|i| (i, sep.len())))
        .min_by_key(|(i, _)| *i)?;
    let (i, len) = normalized_end;
    Some((buf[..i].to_string(), buf[i + len..].to_string()))
}

/// The `data:` of one SSE event (lines joined).
fn event_data(event: &str) -> Option<String> {
    let lines: Vec<&str> = event
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Every event's data in a whole SSE body.
fn sse_events(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body.to_string();
    while let Some((event, after)) = split_event(&rest) {
        out.extend(event_data(&event));
        rest = after;
    }
    out.extend(event_data(&rest));
    out
}

/// Listen for messages the server sends on its own (GET stream), until the
/// client closes. A server without one answers 405: then nothing to do.
fn spawn_listener(core: Arc<HttpCore>, closed: Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::Ordering;
    tokio::spawn(async move {
        let mut failures = 0u32;
        while !closed.load(Ordering::Relaxed) && failures < 5 {
            let resp = core
                .build(reqwest::Method::GET, "text/event-stream")
                .await
                .send()
                .await;
            let resp = match resp {
                Ok(r) if r.status().is_success() => r,
                // 405: no stream offered; 4xx: not for us. Stop.
                Ok(r) if r.status().is_client_error() => return,
                _ => {
                    failures += 1;
                    tokio::time::sleep(Duration::from_secs(3 * u64::from(failures))).await;
                    continue;
                }
            };
            failures = 0;
            let mut stream = resp.bytes_stream();
            let mut buf = String::new();
            while let Some(Ok(chunk)) = stream.next().await {
                if closed.load(Ordering::Relaxed) {
                    return;
                }
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some((event, rest)) = split_event(&buf) {
                    buf = rest;
                    if let Some(data) = event_data(&event)
                        && let Ok(v) = serde_json::from_str::<Value>(&data)
                    {
                        core.handle_incoming(v).await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

#[async_trait::async_trait]
impl McpTransport for HttpMcpClient {
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        match self.rpc(method, &params, timeout).await {
            // The server dropped the session (restarted, expired): start a
            // new one once and try again.
            Err(e) if e == SESSION_GONE && method != "initialize" => {
                tracing::info!(
                    "MCP `{}`: session ended; starting a new one",
                    self.core.server_name
                );
                self.rpc(
                    "initialize",
                    &serde_json::json!({
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": { "roots": { "listChanged": false } },
                        "clientInfo": {
                            "name": "dcode-ai",
                            "version": env!("CARGO_PKG_VERSION"),
                        }
                    }),
                    timeout,
                )
                .await?;
                self.notify(
                    "notifications/initialized",
                    Value::Object(Default::default()),
                )
                .await?;
                self.rpc(method, &params, timeout).await
            }
            other => other,
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.core.post(&payload).await.map(|_| ())
    }

    async fn set_protocol(&self, version: &str) {
        self.core.state.lock().await.protocol = Some(version.to_string());
    }

    async fn ready(&self) {
        spawn_listener(Arc::clone(&self.core), Arc::clone(&self.closed));
    }

    /// End the session (DELETE, as the spec asks); the server owns its own
    /// lifetime otherwise.
    async fn shutdown(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if self.core.state.lock().await.session_id.is_none() {
            return;
        }
        let req = self
            .core
            .build(reqwest::Method::DELETE, "application/json")
            .await;
        let _ = tokio::time::timeout(Duration::from_secs(2), req.send()).await;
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
                    .list_all("prompts/list", "prompts")
                    .await
                    .map(|prompts| serde_json::json!({ "prompts": prompts }))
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
    note_two_browsers(manager, servers);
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

/// A `dsurf-mcp` server is the user's choice and stays; but dcode-ai's own
/// `browser` tool also drives dsurf (raw CDP, screenshots, recording), so say
/// once that both exist — each one rings dsurf's doorbell.
fn note_two_browsers(manager: &Arc<McpConnectionManager>, servers: &[McpServerConfig]) {
    if crate::browser::backend() != crate::browser::Backend::Chrome
        && let Some(s) = servers.iter().find(|s| s.enabled && is_dsurf_mcp(s))
    {
        manager.notice(format!(
            "MCP server `{}` (dsurf-mcp) and the built-in browser tool both drive dsurf; \
             dsurf asks once for each. The browser tool can do more (any page action, \
             screenshots, recording) — remove `{}` to keep one.",
            s.name, s.name
        ));
    }
}

type LoadedTools = Result<Vec<Box<dyn ToolExecutor>>, String>;

/// MCP servers connecting in the background, each handed over as soon as it
/// is ready: one slow server doesn't hold back the others.
pub struct LateServers {
    rx: tokio::sync::mpsc::UnboundedReceiver<(String, LoadedTools)>,
    waiting: std::collections::BTreeSet<String>,
    ready: Vec<(String, LoadedTools)>,
}

impl LateServers {
    pub fn start(manager: &Arc<McpConnectionManager>, servers: &[McpServerConfig]) -> Self {
        note_two_browsers(manager, servers);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut waiting = std::collections::BTreeSet::new();
        for server in servers.iter().filter(|s| s.enabled) {
            waiting.insert(server.name.clone());
            let (manager, server, tx) = (Arc::clone(manager), server.clone(), tx.clone());
            tokio::spawn(async move {
                let loaded = load_mcp_tools(&manager, std::slice::from_ref(&server)).await;
                let _ = tx.send((server.name, loaded));
            });
        }
        Self {
            rx,
            waiting,
            ready: Vec::new(),
        }
    }

    /// Servers that have not answered yet.
    pub fn waiting(&self) -> Vec<String> {
        self.waiting.iter().cloned().collect()
    }

    /// The server still connecting that `tool` belongs to.
    pub fn server_of(&self, tool: &str) -> Option<String> {
        self.waiting
            .iter()
            .find(|s| tool.starts_with(&mcp_tool_prefix(s)))
            .cloned()
    }

    /// A server still connecting whose name stands in `text`.
    pub fn named_in(&self, text: &str) -> Option<String> {
        let text = text.to_lowercase();
        self.waiting
            .iter()
            .find(|s| text.contains(&s.to_lowercase()))
            .cloned()
    }

    fn arrived(&mut self, (name, loaded): (String, LoadedTools)) {
        // One that was removed meanwhile is no longer waited for.
        if self.waiting.remove(&name) {
            self.ready.push((name, loaded));
        }
    }

    /// Wait until `server` (every one when `None`) has answered, or `until`.
    pub async fn wait(&mut self, server: Option<&str>, until: tokio::time::Instant) {
        while server.map_or(!self.waiting.is_empty(), |s| self.waiting.contains(s)) {
            match tokio::time::timeout_at(until, self.rx.recv()).await {
                Ok(Some(r)) => self.arrived(r),
                _ => break,
            }
        }
    }

    /// The servers that answered since the last call.
    pub fn take_ready(&mut self) -> Vec<(String, LoadedTools)> {
        while let Ok(r) = self.rx.try_recv() {
            self.arrived(r);
        }
        std::mem::take(&mut self.ready)
    }

    /// `name` was removed or is connected another way.
    pub fn forget(&mut self, name: &str) {
        self.waiting.remove(name);
        self.ready.retain(|(n, _)| n != name);
    }
}

pub async fn load_mcp_tools(
    manager: &Arc<McpConnectionManager>,
    servers: &[McpServerConfig],
) -> Result<Vec<Box<dyn ToolExecutor>>, String> {
    let mut tools: Vec<Box<dyn ToolExecutor>> = Vec::new();
    for server in servers.iter().filter(|server| server.enabled) {
        let client = manager.get_or_connect(server).await?;
        let server_tools = client.list_tools().await?;
        let mut names = std::collections::HashSet::new();
        for tool_schema in server_tools {
            let tool = McpTool::new(Arc::clone(manager), server.clone(), tool_schema);
            names.insert(tool.definition.name.clone());
            tools.push(Box::new(tool));
        }
        // Resources: two tools per server that offers them (unless the
        // server already has tools of those names).
        if client.init_info().await.is_ok_and(|i| i.has_resources()) {
            for read in [false, true] {
                let tool = McpResourceTool::new(Arc::clone(manager), server.clone(), read);
                if !names.contains(&tool.definition.name) {
                    tools.push(Box::new(tool));
                }
            }
        }
    }
    Ok(tools)
}

/// A `dsurf-mcp` server (not its `--relay` mode, which dcode-ai runs itself).
fn is_dsurf_mcp(server: &McpServerConfig) -> bool {
    Path::new(&server.command)
        .file_stem()
        .is_some_and(|n| n.eq_ignore_ascii_case("dsurf-mcp"))
        && !server.args.iter().any(|a| a == "--relay")
}

/// `mcp__<server>__resources_list` and `mcp__<server>__resource_read`: an
/// MCP server's resources (files, records, docs it exposes by URI).
struct McpResourceTool {
    manager: Arc<McpConnectionManager>,
    server_config: McpServerConfig,
    read: bool,
    definition: ToolDefinition,
}

impl McpResourceTool {
    fn new(manager: Arc<McpConnectionManager>, server_config: McpServerConfig, read: bool) -> Self {
        let server = &server_config.name;
        let definition = if read {
            ToolDefinition {
                name: mcp_tool_name(server, "resource_read"),
                description: format!(
                    "Read one resource of MCP server `{server}` by its URI (from {}).",
                    mcp_tool_name(server, "resources_list")
                ),
                parameters: serde_json::json!({
                    "type": "object",
                    "properties": { "uri": { "type": "string", "description": "The resource URI" } },
                    "required": ["uri"],
                }),
            }
        } else {
            ToolDefinition {
                name: mcp_tool_name(server, "resources_list"),
                description: format!(
                    "List the resources (and URI templates) MCP server `{server}` offers."
                ),
                parameters: serde_json::json!({ "type": "object", "properties": {} }),
            }
        };
        note_hints(
            &definition.name,
            Some(&serde_json::json!({ "readOnlyHint": true })),
        );
        Self {
            manager,
            server_config,
            read,
            definition,
        }
    }

    async fn run(&self, call: &ToolCall) -> Result<String, String> {
        let client = self.manager.get_or_connect(&self.server_config).await?;
        if self.read {
            let uri = call.input["uri"]
                .as_str()
                .filter(|u| !u.trim().is_empty())
                .ok_or("resource_read needs `uri`")?;
            let r = client
                .request("resources/read", serde_json::json!({ "uri": uri }))
                .await?;
            let content = r
                .get("contents")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|c| McpContent::Resource {
                    resource: c.clone(),
                })
                .collect();
            let res = McpCallToolResult {
                content,
                is_error: false,
                structured_content: None,
            };
            return Ok(res.format_output_saving(
                self.manager.workspace_root(),
                &format!("{}-{}", self.server_config.name, call.id),
            ));
        }
        let mut lines = Vec::new();
        for r in client.list_all("resources/list", "resources").await? {
            let uri = r["uri"].as_str().unwrap_or("?");
            let mut line = format!("- {uri}");
            if let Some(n) = r["name"].as_str() {
                line.push_str(&format!(" — {n}"));
            }
            if let Some(m) = r["mimeType"].as_str() {
                line.push_str(&format!(" ({m})"));
            }
            if let Some(d) = r["description"].as_str() {
                line.push_str(&format!(": {d}"));
            }
            lines.push(line);
        }
        // Templates are optional; a server without them may refuse.
        if let Ok(templates) = client
            .list_all("resources/templates/list", "resourceTemplates")
            .await
        {
            for t in templates {
                if let Some(u) = t["uriTemplate"].as_str() {
                    let name = t["name"].as_str().unwrap_or("");
                    lines.push(format!("- template {u} {name}").trim_end().to_string());
                }
            }
        }
        Ok(if lines.is_empty() {
            format!(
                "MCP server `{}` lists no resources.",
                self.server_config.name
            )
        } else {
            lines.join("\n")
        })
    }
}

#[async_trait::async_trait]
impl ToolExecutor for McpResourceTool {
    fn definition(&self) -> ToolDefinition {
        self.definition.clone()
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        match self.run(call).await {
            Ok(output) => ToolResult {
                call_id: call.id.clone(),
                success: true,
                output,
                error: None,
            },
            Err(e) => ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(e),
            },
        }
    }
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

    fn hooks() -> Hooks {
        Hooks {
            server: "test".into(),
            workspace_root: std::env::temp_dir(),
            stale: Default::default(),
            running: Default::default(),
            event_tx: None,
        }
    }

    #[test]
    fn progress_shows_under_its_call() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let h = Hooks {
            event_tx: Some(tx),
            ..hooks()
        };
        let call = Arc::new(RunningCall::new("c7"));
        let listed = Listed::add(&h.running, "t1", &call);
        let say = |token: &str, n: u64| {
            h.notified(
                "notifications/progress",
                &serde_json::json!({"progressToken": token, "progress": n, "total": 10, "message": "Reading\norders"}),
            );
        };
        say("other", 1);
        say("t1", 3);
        // Right after it: heard, not shown.
        say("t1", 4);
        match rx.try_recv() {
            Ok(AgentEvent::ToolOutputDelta { call_id, delta }) => {
                assert_eq!(
                    (call_id.as_str(), delta.as_str()),
                    ("c7", "3/10 · Reading orders\n")
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(rx.try_recv().is_err());
        drop(listed);
        assert!(h.running.lock().unwrap().is_empty());
        assert_eq!(
            progress_line(&serde_json::json!({"progress": 0.5})).as_deref(),
            Some("0.5")
        );
    }

    /// The limit counts from the last progress: two seconds of work under a
    /// limit of one pass when the server reports, and not when it is silent.
    #[cfg(unix)]
    #[tokio::test]
    async fn progress_keeps_a_long_call_alive() {
        let script = r#"while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  token=$(printf '%s' "$line" | sed -n 's/.*"progressToken":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}\n' "$id" ;;
    *tools/call*)
      for i in 1 2 3 4; do
        sleep 0.5
        case "$line" in *loud*) printf '{"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":"%s","progress":%s}}\n' "$token" "$i" ;; esac
      done
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id" ;;
  esac
done
"#;
        let dir = tempfile::tempdir().unwrap();
        let config: McpServerConfig = serde_json::from_value(serde_json::json!({
            "name": "long", "command": "sh", "args": ["-c", script],
            "cwd": dir.path(), "tool_timeout_sec": 1,
        }))
        .unwrap();
        let client =
            AsyncManagedClient::new(config, dir.path().to_path_buf(), None, Default::default());
        let args = serde_json::json!({});
        assert!(client.execute_tool("loud", args.clone(), "1").await.is_ok());
        let e = client.execute_tool("silent", args, "2").await.unwrap_err();
        assert!(e.contains("timed out after 1s"), "{e}");
    }

    #[test]
    fn input_schemas_reach_the_model_whole() {
        let schema = serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": { "item": { "$ref": "#/$defs/Item" } },
            "required": ["item"],
            "additionalProperties": false,
            "$defs": { "Item": { "type": "object", "properties": { "id": { "type": "string" } } } },
            "anyOf": [{ "required": ["item"] }]
        });
        let p = tool_parameters(&schema);
        assert!(p.get("$schema").is_none());
        assert!(
            p.get("anyOf").is_none(),
            "top-level combinators are dropped"
        );
        assert_eq!(p["$defs"]["Item"]["properties"]["id"]["type"], "string");
        assert_eq!(p["additionalProperties"], false);
        assert_eq!(p["required"], serde_json::json!(["item"]));
        // Nothing sent: still a valid object schema.
        let empty = tool_parameters(&Value::Null);
        assert_eq!(empty["type"], "object");
        assert!(empty["properties"].is_object());
        assert!(empty.get("required").is_none());
    }

    #[test]
    fn annotations_mark_read_only_and_destructive_tools() {
        note_hints(
            "mcp__t__get",
            Some(&serde_json::json!({"readOnlyHint": true})),
        );
        note_hints(
            "mcp__t__drop",
            Some(&serde_json::json!({"destructiveHint": true})),
        );
        note_hints("mcp__t__plain", None);
        assert!(is_read_only_mcp_tool("mcp__t__get"));
        assert!(!is_destructive_mcp_tool("mcp__t__get"));
        assert!(is_destructive_mcp_tool("mcp__t__drop"));
        assert!(!is_read_only_mcp_tool("mcp__t__plain"));
        assert!(!is_destructive_mcp_tool("mcp__t__plain"));
    }

    #[test]
    fn sse_events_split_and_join() {
        let body = "event: message\ndata: {\"a\":1}\n\ndata: {\"b\":\ndata: 2}\r\n\r\n";
        assert_eq!(sse_events(body), vec!["{\"a\":1}", "{\"b\":\n2}"]);
        assert!(split_event("data: x").is_none());
    }

    #[test]
    fn structured_content_shows_when_there_is_no_text() {
        let r: McpCallToolResult = serde_json::from_value(serde_json::json!({
            "structuredContent": { "temp": 21 }
        }))
        .unwrap();
        assert!(r.format_output().contains("\"temp\": 21"));
    }

    #[test]
    fn server_requests_get_answers() {
        let h = hooks();
        let pong = h.reply_to(&serde_json::json!({"jsonrpc":"2.0","id":7,"method":"ping"}));
        assert_eq!(pong["id"], 7);
        assert!(pong["result"].is_object());
        let roots = h.reply_to(&serde_json::json!({"id":"r1","method":"roots/list"}));
        assert!(
            roots["result"]["roots"][0]["uri"]
                .as_str()
                .unwrap()
                .starts_with("file://")
        );
        let nope = h.reply_to(&serde_json::json!({"id":2,"method":"sampling/createMessage"}));
        assert_eq!(nope["error"]["code"], -32601);
        h.notified("notifications/tools/list_changed", &Value::Null);
        assert!(h.stale.lock().unwrap().contains("test"));
    }

    /// A server that pings dcode-ai and asks for roots in the middle of a
    /// call, and answers two calls out of order: both come back right.
    #[cfg(unix)]
    #[tokio::test]
    async fn server_requests_mid_call_and_concurrent_calls() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{}}}" ;;
    *'"name":"slow"'*)
      slow=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      echo '{"jsonrpc":"2.0","id":"s1","method":"ping"}'
      echo '{"jsonrpc":"2.0","id":"s2","method":"roots/list"}' ;;
    *'"name":"fast"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"fast\"}]}}" ;;
    *'"id":"s2"'*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$slow,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"slow\"}]}}" ;;
  esac
done
"#;
        let config: McpServerConfig = serde_json::from_value(serde_json::json!({
            "name": "chatty",
            "command": "sh",
            "args": ["-c", script],
            "cwd": dir.path(),
        }))
        .unwrap();
        let client =
            AsyncManagedClient::new(config, dir.path().to_path_buf(), None, Default::default());
        let (slow, fast) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(
                client.execute_tool("slow", serde_json::json!({}), "1"),
                async {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    client
                        .execute_tool("fast", serde_json::json!({}), "2")
                        .await
                }
            )
        })
        .await
        .expect("no hang on server requests");
        assert!(fast.unwrap().to_string().contains("fast"));
        assert!(slow.unwrap().to_string().contains("slow"));
        client.shutdown().await;
    }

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
        let err = match HttpMcpClient::connect(server.url.as_deref().unwrap(), &server, hooks()) {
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
        let client = HttpMcpClient::connect(server.url.as_deref().unwrap(), &server, hooks())
            .expect("a default makes the header resolvable");
        assert_eq!(
            client.core.headers,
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
        let client =
            HttpMcpClient::connect(server.url.as_deref().unwrap(), &server, hooks()).unwrap();
        client.core.state.lock().await.oauth = None; // ignore any real login on this machine
        let err = client
            .request(
                "initialize",
                serde_json::json!({}),
                std::time::Duration::from_secs(10),
            )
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
