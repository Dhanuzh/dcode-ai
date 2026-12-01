//! dsurf as dcode-ai's browser.
//!
//! When the dsurf browser is running, the `browser` tool drives it instead
//! of launching Chrome with a debug port. The connection goes through
//! `dsurf-mcp --relay` (a child process whose stdio is piped to dsurf's
//! owner-only control socket), so:
//!
//! - no unauthenticated `--remote-debugging-port` is ever opened;
//! - it works from WSL to a Windows dsurf (a Windows child's stdio crosses
//!   the boundary where the named pipe does not);
//! - dsurf asks the user before letting dcode-ai in (unless dsurf itself
//!   started this dcode-ai and handed it a one-time `DSURF_TOKEN`).
//!
//! Wire format (one JSON object per line): requests
//! `{"id", "method", "params"}`, replies `{"id", "result" | "error"}`,
//! events `{"method": "cdp.event", "params": {"tab", "method", "params"}}`.
//! Raw CDP goes through `cdp.send {tab, method, params}` after
//! `cdp.attach {tab}`; dsurf only allows page-level domains.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc, oneshot};

/// `Page.port` value that marks a dsurf page (no real port is involved).
pub const DSURF_PORT: u16 = 0;

type Pending = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;
type Routes = Arc<std::sync::Mutex<HashMap<u64, mpsc::UnboundedSender<Value>>>>;

/// One connection to a running dsurf.
pub struct DsurfLink {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    routes: Routes,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    _child: std::sync::Mutex<tokio::process::Child>,
}

/// What `running.json` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub relay: PathBuf,
}

fn output_of(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
}

/// Folders where a running dsurf leaves `dsurf/running.json`.
fn running_files() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(d));
        }
    } else {
        if let Some(d) = std::env::var_os("XDG_CONFIG_HOME") {
            dirs.push(PathBuf::from(d));
        }
        if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(h).join(".config"));
        }
        // WSL: a dsurf running on Windows.
        if is_wsl()
            && let Some(local) = output_of("cmd.exe", &["/c", "echo %LOCALAPPDATA%"])
            && let Some(unix) = output_of("wslpath", &["-u", &local])
        {
            dirs.push(PathBuf::from(unix));
        }
    }
    dirs.into_iter()
        .map(|d| d.join("dsurf").join("running.json"))
        .collect()
}

/// Parse `running.json`; a Windows relay path is converted on WSL.
pub fn parse_running(body: &str, wsl: bool) -> Option<Running> {
    let v: Value = serde_json::from_str(body).ok()?;
    let relay = v["relay"].as_str()?.to_string();
    let relay = if wsl && relay.contains('\\') {
        output_of("wslpath", &["-u", &relay])?
    } else {
        relay
    };
    Some(Running {
        relay: PathBuf::from(relay),
    })
}

/// The relay of a running dsurf: `DCODE_AI_DSURF_RELAY`, else the newest
/// `running.json`. `None` when dsurf is off, or `DCODE_AI_BROWSER_BACKEND`
/// is `chrome`.
pub fn find_running() -> Option<Running> {
    if std::env::var("DCODE_AI_BROWSER_BACKEND").is_ok_and(|b| b == "chrome") {
        return None;
    }
    if let Some(p) = std::env::var_os("DCODE_AI_DSURF_RELAY") {
        return Some(Running {
            relay: PathBuf::from(p),
        });
    }
    running_files()
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            let r = parse_running(&std::fs::read_to_string(&p).ok()?, is_wsl())?;
            r.relay.is_file().then_some((modified, r))
        })
        .max_by_key(|(m, _)| *m)
        .map(|(_, r)| r)
}

/// The shared connection (one doorbell per dcode-ai process).
fn slot() -> &'static Mutex<Option<Arc<DsurfLink>>> {
    static LINK: OnceLock<Mutex<Option<Arc<DsurfLink>>>> = OnceLock::new();
    LINK.get_or_init(|| Mutex::new(None))
}

/// The live connection, connecting first if dsurf is running.
pub async fn link() -> Option<Arc<DsurfLink>> {
    let mut slot = slot().lock().await;
    if let Some(l) = slot.as_ref()
        && l.is_alive()
    {
        return Some(Arc::clone(l));
    }
    let running = find_running()?;
    match DsurfLink::connect(&running.relay).await {
        Ok(l) => {
            let l = Arc::new(l);
            *slot = Some(Arc::clone(&l));
            Some(l)
        }
        Err(e) => {
            tracing::debug!("dsurf: {e}");
            None
        }
    }
}

/// Forget the connection (e.g. `/browser close`).
pub async fn disconnect() {
    slot().lock().await.take();
}

impl DsurfLink {
    /// Start the relay and say hello (dsurf may ask the user first; that
    /// can take up to two minutes).
    pub async fn connect(relay: &std::path::Path) -> Result<Self, String> {
        let mut child = tokio::process::Command::new(relay)
            .arg("--relay")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", relay.display()))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Default::default();
        let routes: Routes = Default::default();
        let alive = Arc::new(AtomicBool::new(true));
        tokio::spawn(async move {
            while let Some(mut line) = out_rx.recv().await {
                line.push('\n');
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        {
            let pending = pending.clone();
            let routes = routes.clone();
            let alive = alive.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if let Some(id) = v["id"].as_u64() {
                        let tx = pending.lock().ok().and_then(|mut p| p.remove(&id));
                        if let Some(tx) = tx {
                            let r = match v.get("error") {
                                Some(e) => {
                                    Err(e.as_str().map_or_else(|| e.to_string(), str::to_string))
                                }
                                None => Ok(v["result"].clone()),
                            };
                            let _ = tx.send(r);
                        }
                    } else if v["method"] == "cdp.event"
                        && let Some(tab) = v["params"]["tab"].as_u64()
                    {
                        let tx = routes.lock().ok().and_then(|r| r.get(&tab).cloned());
                        if let Some(tx) = tx {
                            // Same shape as a CDP event from a WebSocket.
                            let _ = tx.send(json!({
                                "method": v["params"]["method"],
                                "params": v["params"]["params"],
                            }));
                        }
                    }
                }
                alive.store(false, Ordering::Relaxed);
                if let Ok(mut p) = pending.lock() {
                    for (_, tx) in p.drain() {
                        let _ = tx.send(Err("dsurf closed the connection".into()));
                    }
                }
            });
        }
        let link = Self {
            out,
            pending,
            routes,
            next_id: AtomicU64::new(1),
            alive,
            _child: std::sync::Mutex::new(child),
        };
        let mut hello = json!({"client": "dcode-ai"});
        if let Ok(token) = std::env::var("DSURF_TOKEN") {
            hello["token"] = json!(token);
        }
        link.request_timeout("hello", hello, Duration::from_secs(130))
            .await
            .map_err(|e| {
                if e.contains("closed") {
                    "dsurf is not running".to_string()
                } else {
                    e
                }
            })?;
        Ok(link)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.request_timeout(method, params, Duration::from_secs(40))
            .await
    }

    async fn request_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| "lock".to_string())?
            .insert(id, tx);
        self.out
            .send(json!({"id": id, "method": method, "params": params}).to_string())
            .map_err(|_| "dsurf closed the connection".to_string())?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("dsurf closed the connection".into()),
            Err(_) => Err(format!("dsurf did not answer {method}")),
        }
    }

    /// Start receiving `tab`'s CDP events (after `cdp.attach`).
    pub fn route(&self, tab: u64) -> mpsc::UnboundedReceiver<Value> {
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut r) = self.routes.lock() {
            r.insert(tab, tx);
        }
        rx
    }

    /// Tabs dcode-ai may use: (tab, url, title, is_users_tab).
    pub async fn tabs(&self) -> Result<Vec<(u64, String, String, bool)>, String> {
        let v = self.request("tabs.list", json!({})).await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some((
                    t["tab"].as_u64()?,
                    t["url"].as_str().unwrap_or("").to_string(),
                    t["title"].as_str().unwrap_or("").to_string(),
                    t["user"].as_bool().unwrap_or(false),
                ))
            })
            .collect())
    }
}

/// Started by dsurf's agent panel (`DSURF_FOLLOW_USER=1`): the browser
/// tool works in the user's current tab.
pub fn follow_user() -> bool {
    std::env::var("DSURF_FOLLOW_USER").is_ok_and(|v| v == "1")
}

/// `ws` address used for a dsurf tab inside the browser module.
pub fn tab_address(tab: u64) -> String {
    format!("dsurf:{tab}")
}

/// The dsurf tab number of a `tab_address`.
pub fn tab_of(address: &str) -> Option<u64> {
    address.strip_prefix("dsurf:")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_file_and_addresses() {
        let r = parse_running(r#"{"pid":1,"relay":"/opt/dsurf/dsurf-mcp"}"#, false).unwrap();
        assert_eq!(r.relay, PathBuf::from("/opt/dsurf/dsurf-mcp"));
        assert!(parse_running("{}", false).is_none());
        assert_eq!(tab_of(&tab_address(42)), Some(42));
        assert_eq!(tab_of("ws://127.0.0.1:9333/devtools/page/X"), None);
    }
}
