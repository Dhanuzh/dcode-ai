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
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc, oneshot};

/// `Page.port` value that marks a dsurf page (no real port is involved).
pub const DSURF_PORT: u16 = 0;

type Pending = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;
/// Per tab: (route generation, event sender).
type Routes = Arc<std::sync::Mutex<HashMap<u64, (u64, mpsc::UnboundedSender<Value>)>>>;
/// A request's reply, once it comes.
pub type Reply = oneshot::Receiver<Result<Value, String>>;

/// One connection to a running dsurf.
pub struct DsurfLink {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    routes: Routes,
    route_gen: AtomicU64,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    /// The relay (killed on drop, or when a ping goes unanswered).
    child: std::sync::Mutex<Option<tokio::process::Child>>,
    info: std::sync::Mutex<HelloInfo>,
    /// `version` from `running.json` (older dsurf says nothing in `hello`).
    file_version: Option<String>,
    stderr_tail: Arc<std::sync::Mutex<Option<String>>>,
}

/// What dsurf handed this process at launch: its token and whether to
/// follow the user's tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Launch {
    token: Option<String>,
    follow_user: bool,
}

static LAUNCH: OnceLock<Launch> = OnceLock::new();

/// Read `DSURF_TOKEN` / `DSURF_FOLLOW_USER` once and remove them from the
/// environment, so commands the agent runs (bash, hooks, MCP servers,
/// package scripts) never inherit the token: it lets its holder act in
/// the user's dsurf tab without a prompt.
///
/// Call at the very start of `main`, before any thread starts. Later calls
/// return what the first one saw.
pub fn capture_launch_env() {
    LAUNCH.get_or_init(|| {
        let token = std::env::var("DSURF_TOKEN").ok().filter(|t| !t.is_empty());
        let follow_user = std::env::var("DSURF_FOLLOW_USER").is_ok_and(|v| v == "1");
        // SAFETY: called from `main` before other threads exist (and in
        // tests, nothing else reads these variables).
        unsafe {
            std::env::remove_var("DSURF_TOKEN");
            std::env::remove_var("DSURF_FOLLOW_USER");
        }
        Launch { token, follow_user }
    });
}

fn launch() -> &'static Launch {
    capture_launch_env();
    LAUNCH.get().expect("set above")
}

/// What `running.json` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub relay: PathBuf,
    /// dsurf's process id (a Windows pid when `windows`).
    pub pid: Option<u32>,
    /// dsurf's version, as it wrote it.
    pub version: Option<String>,
    /// A Windows dsurf (its pid is checked with `tasklist`).
    pub windows: bool,
    /// The `running.json` this came from (empty for `DCODE_AI_DSURF_RELAY`).
    pub file: PathBuf,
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
        if let Some(d) = windows_local_app_data() {
            dirs.push(d.clone());
        }
    }
    let mut files: Vec<PathBuf> = dirs
        .into_iter()
        .map(|d| d.join("dsurf").join("running.json"))
        .collect();
    files.dedup();
    files
}

/// Windows' `%LOCALAPPDATA%` as a WSL path (asked once: `cmd.exe` across
/// the WSL boundary is slow).
fn windows_local_app_data() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        if !is_wsl() {
            return None;
        }
        let local = output_of("cmd.exe", &["/c", "echo %LOCALAPPDATA%"])?;
        output_of("wslpath", &["-u", &local]).map(PathBuf::from)
    })
    .as_ref()
}

/// Parse `running.json`; a Windows relay path is converted on WSL.
pub fn parse_running(body: &str, wsl: bool) -> Option<Running> {
    let v: Value = serde_json::from_str(body).ok()?;
    let relay = v["relay"].as_str()?.to_string();
    let windows = cfg!(windows) || relay.contains('\\');
    let relay = if wsl && relay.contains('\\') {
        output_of("wslpath", &["-u", &relay])?
    } else {
        relay
    };
    Some(Running {
        relay: PathBuf::from(relay),
        pid: v["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
        version: v["version"].as_str().map(str::to_string),
        windows,
        file: PathBuf::new(),
    })
}

/// Whether process `pid` exists. `None` when that can't be told (then the
/// file is trusted, as before).
fn pid_alive(pid: u32, windows: bool) -> Option<bool> {
    if windows {
        let exe = if cfg!(windows) {
            "tasklist"
        } else {
            "tasklist.exe"
        };
        let filter = format!("PID eq {pid}");
        let out = std::process::Command::new(exe)
            .args(["/FI", &filter, "/NH", "/FO", "CSV"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        return Some(text.contains(&format!("\"{pid}\"")));
    }
    local_pid_alive(pid)
}

#[cfg(unix)]
fn local_pid_alive(pid: u32) -> Option<bool> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    if r == 0 {
        return Some(true);
    }
    // EPERM: it exists but belongs to someone else.
    Some(std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
}

#[cfg(not(unix))]
fn local_pid_alive(_pid: u32) -> Option<bool> {
    None
}

/// Liveness per `running.json` (path, mtime): asking Windows is slow, and a
/// new dsurf start rewrites the file (new mtime), so one check per file
/// version is enough. A failed connect forgets the entry.
fn alive_cache() -> &'static std::sync::Mutex<HashMap<PathBuf, (SystemTime, bool)>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<PathBuf, (SystemTime, bool)>>> =
        OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn running_alive(r: &Running, modified: SystemTime) -> bool {
    if let Ok(c) = alive_cache().lock()
        && let Some((m, alive)) = c.get(&r.file)
        && *m == modified
    {
        return *alive;
    }
    let alive = r.pid.and_then(|p| pid_alive(p, r.windows)).unwrap_or(true);
    if let Ok(mut c) = alive_cache().lock() {
        c.insert(r.file.clone(), (modified, alive));
    }
    alive
}

fn forget_alive(file: &std::path::Path) {
    if let Ok(mut c) = alive_cache().lock() {
        c.remove(file);
    }
}

/// One `running.json` candidate, for `/browser doctor`.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub file: PathBuf,
    pub running: Option<Running>,
    /// `Some(false)`: the pid in the file is gone (dsurf crashed or was
    /// killed without cleaning up).
    pub alive: Option<bool>,
}

/// Every place dsurf may have left `running.json`, and what is there.
pub fn candidates() -> Vec<Candidate> {
    running_files()
        .into_iter()
        .filter(|p| p.is_file())
        .map(|file| {
            let running = std::fs::read_to_string(&file)
                .ok()
                .and_then(|b| parse_running(&b, is_wsl()))
                .map(|mut r| {
                    r.file = file.clone();
                    r
                });
            let alive = running
                .as_ref()
                .and_then(|r| r.pid.and_then(|p| pid_alive(p, r.windows)));
            Candidate {
                file,
                running,
                alive,
            }
        })
        .collect()
}

/// The relay of a running dsurf: `DCODE_AI_DSURF_RELAY`, else the newest
/// `running.json` whose dsurf is still alive. `None` when dsurf is off, or
/// `DCODE_AI_BROWSER_BACKEND` is `chrome`.
pub fn find_running() -> Option<Running> {
    if std::env::var("DCODE_AI_BROWSER_BACKEND").is_ok_and(|b| b == "chrome") {
        return None;
    }
    if let Some(p) = std::env::var_os("DCODE_AI_DSURF_RELAY") {
        return Some(Running {
            relay: PathBuf::from(p),
            pid: None,
            version: None,
            windows: false,
            file: PathBuf::new(),
        });
    }
    running_files()
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            let mut r = parse_running(&std::fs::read_to_string(&p).ok()?, is_wsl())?;
            r.file = p;
            (r.relay.is_file() && running_alive(&r, modified)).then_some((modified, r))
        })
        .max_by_key(|(m, _)| *m)
        .map(|(_, r)| r)
}

/// The shared connection (one doorbell per dcode-ai process). A plain
/// mutex: it is only held to read or swap the pointer, never while
/// connecting, so `/browser` status never waits on a doorbell prompt.
fn slot() -> &'static std::sync::Mutex<Option<Arc<DsurfLink>>> {
    static LINK: OnceLock<std::sync::Mutex<Option<Arc<DsurfLink>>>> = OnceLock::new();
    LINK.get_or_init(Default::default)
}

/// Held while connecting, so two callers never ring the doorbell twice.
fn connect_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// The user turned dcode-ai away at dsurf's door: don't ask again this
/// session unless they ask for dsurf (`/browser dsurf`, `/browser use`).
static DECLINED: AtomicBool = AtomicBool::new(false);
/// A connect (maybe a doorbell prompt) is in progress.
static CONNECTING: AtomicBool = AtomicBool::new(false);

fn last_error_cell() -> &'static std::sync::Mutex<Option<String>> {
    static E: OnceLock<std::sync::Mutex<Option<String>>> = OnceLock::new();
    E.get_or_init(Default::default)
}

fn set_last_error(e: Option<String>) {
    if let Ok(mut c) = last_error_cell().lock() {
        *c = e;
    }
}

/// Why the last connect failed (cleared by a successful one).
pub fn last_error() -> Option<String> {
    last_error_cell().lock().ok().and_then(|c| c.clone())
}

/// The user declined dcode-ai in dsurf this session.
pub fn declined() -> bool {
    DECLINED.load(Ordering::Relaxed)
}

/// Ask dsurf again on the next connect.
pub fn clear_declined() {
    DECLINED.store(false, Ordering::Relaxed);
}

/// A connect is waiting (usually on the user's answer in dsurf).
pub fn connecting() -> bool {
    CONNECTING.load(Ordering::Relaxed)
}

/// An error that means the user said no (or let the prompt run out).
fn is_refusal(e: &str) -> bool {
    e.contains("did not allow") || e.contains("declined")
}

/// The live connection, without connecting.
pub fn current() -> Option<Arc<DsurfLink>> {
    let slot = slot().lock().ok()?;
    slot.as_ref().filter(|l| l.is_alive()).cloned()
}

/// The live connection, connecting first if dsurf is running. After the
/// user declined, `None` without asking again (see [`link_asking`]).
pub async fn link() -> Option<Arc<DsurfLink>> {
    if let Some(l) = current() {
        return Some(l);
    }
    if declined() {
        return None;
    }
    connect_shared().await
}

/// Like [`link`], but asks dsurf again even after a refusal: the user
/// asked for dsurf by name.
pub async fn link_asking() -> Option<Arc<DsurfLink>> {
    clear_declined();
    link().await
}

async fn connect_shared() -> Option<Arc<DsurfLink>> {
    let _guard = connect_lock().lock().await;
    // Someone else may have connected (or been declined) meanwhile.
    if let Some(l) = current() {
        return Some(l);
    }
    if declined() {
        return None;
    }
    let Some(running) = find_running() else {
        set_last_error(Some("dsurf is not running".into()));
        return None;
    };
    CONNECTING.store(true, Ordering::Relaxed);
    let r = DsurfLink::connect(&running).await;
    CONNECTING.store(false, Ordering::Relaxed);
    match r {
        Ok(l) => {
            set_last_error(None);
            if let Ok(mut s) = slot().lock() {
                *s = Some(Arc::clone(&l));
            }
            Some(l)
        }
        Err(e) => {
            tracing::debug!("dsurf: {e}");
            if is_refusal(&e) {
                DECLINED.store(true, Ordering::Relaxed);
            } else {
                // Maybe a stale file: look at the pid again next time.
                forget_alive(&running.file);
            }
            set_last_error(Some(e));
            None
        }
    }
}

/// Forget the connection (e.g. `/browser close`).
pub async fn disconnect() {
    let old = slot().lock().ok().and_then(|mut s| s.take());
    drop(old);
}

/// What dsurf said in reply to `hello` (a newer dsurf sends an object;
/// an older one a plain string).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelloInfo {
    pub protocol: u64,
    pub version: Option<String>,
    pub features: Vec<String>,
}

impl HelloInfo {
    pub fn parse(v: &Value) -> Self {
        if !v.is_object() {
            return Self::default();
        }
        Self {
            protocol: v["protocol"].as_u64().unwrap_or(0),
            version: v["version"].as_str().map(str::to_string),
            features: v["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect(),
        }
    }
}

/// The protocol version dcode-ai speaks (sent in `hello`).
pub const PROTOCOL: u64 = 1;
/// How often a link whose dsurf answers `ping` is checked.
const PING_EVERY: Duration = Duration::from_secs(15);
const PING_TIMEOUT: Duration = Duration::from_secs(8);

/// Enqueue one request (in order) and return its reply receiver.
fn start_on(
    out: &mpsc::UnboundedSender<String>,
    pending: &Pending,
    next_id: &AtomicU64,
    method: &str,
    params: Value,
) -> Result<(u64, Reply), String> {
    let id = next_id.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    pending
        .lock()
        .map_err(|_| "lock".to_string())?
        .insert(id, tx);
    if out
        .send(json!({"id": id, "method": method, "params": params}).to_string())
        .is_err()
    {
        if let Ok(mut p) = pending.lock() {
            p.remove(&id);
        }
        return Err("dsurf closed the connection".into());
    }
    Ok((id, rx))
}

async fn wait_on(
    pending: &Pending,
    id: u64,
    rx: Reply,
    timeout: Duration,
    method: &str,
) -> Result<Value, String> {
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("dsurf closed the connection".into()),
        Err(_) => {
            if let Ok(mut p) = pending.lock() {
                p.remove(&id);
            }
            Err(format!("dsurf did not answer {method}"))
        }
    }
}

impl DsurfLink {
    /// Start the relay and say hello (dsurf may ask the user first; that
    /// can take up to two minutes).
    pub async fn connect(running: &Running) -> Result<Arc<Self>, String> {
        let relay = &running.relay;
        let mut child = tokio::process::Command::new(relay)
            .arg("--relay")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", relay.display()))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr_tail: Arc<std::sync::Mutex<Option<String>>> = Default::default();
        if let Some(stderr) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    tracing::debug!("dsurf-mcp: {line}");
                    if let Ok(mut t) = tail.lock() {
                        *t = Some(line);
                    }
                }
            });
        }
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
                        let tx = routes
                            .lock()
                            .ok()
                            .and_then(|r| r.get(&tab).map(|(_, tx)| tx.clone()));
                        if let Some(tx) = tx {
                            // Same shape as a CDP event from a WebSocket.
                            let _ = tx.send(json!({
                                "method": v["params"]["method"],
                                "params": v["params"]["params"],
                            }));
                        }
                    } else if v["method"] == "tab.closed"
                        && let Some(tab) = v["params"]["tab"].as_u64()
                    {
                        // Dropping the route ends that page's event loop,
                        // which marks it dead: the next browser step moves
                        // on without polling the tab list.
                        if let Ok(mut r) = routes.lock() {
                            r.remove(&tab);
                        }
                    }
                }
                alive.store(false, Ordering::Relaxed);
                if let Ok(mut p) = pending.lock() {
                    for (_, tx) in p.drain() {
                        let _ = tx.send(Err("dsurf closed the connection".into()));
                    }
                }
                // Every attached page sees its events end and goes dead.
                if let Ok(mut r) = routes.lock() {
                    r.clear();
                }
            });
        }
        let link = Self {
            out,
            pending,
            routes,
            route_gen: AtomicU64::new(1),
            next_id: AtomicU64::new(1),
            alive,
            child: std::sync::Mutex::new(Some(child)),
            info: std::sync::Mutex::new(HelloInfo::default()),
            file_version: running.version.clone(),
            stderr_tail,
        };
        let mut hello = json!({"client": "dcode-ai", "protocol": PROTOCOL});
        if let Some(token) = &launch().token {
            hello["token"] = json!(token);
        }
        let reply = link
            .request_timeout("hello", hello, Duration::from_secs(130))
            .await
            .map_err(|e| {
                let e = if e.contains("closed") {
                    "dsurf is not running (its relay closed the connection)".to_string()
                } else {
                    e
                };
                match link.stderr_tail() {
                    Some(t) => format!("{e} — dsurf-mcp: {t}"),
                    None => e,
                }
            })?;
        if let Ok(mut i) = link.info.lock() {
            *i = HelloInfo::parse(&reply);
        }
        let link = Arc::new(link);
        if link.has_feature("ping") {
            spawn_keepalive(Arc::downgrade(&link));
        }
        Ok(link)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// What dsurf said about itself in its `hello` reply.
    pub fn info(&self) -> HelloInfo {
        self.info.lock().map(|i| i.clone()).unwrap_or_default()
    }

    /// Whether this dsurf offers `feature` (`ping`, `tab.closed`, …).
    pub fn has_feature(&self, feature: &str) -> bool {
        self.info
            .lock()
            .is_ok_and(|i| i.features.iter().any(|f| f == feature))
    }

    /// dsurf's version: from `hello`, else from `running.json`.
    pub fn version(&self) -> Option<String> {
        self.info().version.or_else(|| self.file_version.clone())
    }

    /// The last line the relay wrote to stderr.
    pub fn stderr_tail(&self) -> Option<String> {
        self.stderr_tail.lock().ok().and_then(|t| t.clone())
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
        let (id, rx) = self.start_request(method, params)?;
        self.wait_reply(id, rx, timeout, method).await
    }

    /// Send a request now, in call order; wait for it with [`Self::wait_reply`].
    /// Lets a caller keep the order of messages while waiting elsewhere.
    pub fn start_request(&self, method: &str, params: Value) -> Result<(u64, Reply), String> {
        start_on(&self.out, &self.pending, &self.next_id, method, params)
    }

    pub async fn wait_reply(
        &self,
        id: u64,
        rx: Reply,
        timeout: Duration,
        method: &str,
    ) -> Result<Value, String> {
        wait_on(&self.pending, id, rx, timeout, method)
            .await
            .map_err(|e| {
                if e.starts_with("unknown method") {
                    format!(
                        "{e} — dsurf {} does not offer it; update dsurf",
                        self.version().unwrap_or_else(|| "(old)".into())
                    )
                } else {
                    e
                }
            })
    }

    /// Start receiving `tab`'s CDP events (after `cdp.attach`). Returns the
    /// route's generation, for [`Self::unroute`].
    pub fn route(&self, tab: u64) -> (u64, mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let generation = self.route_gen.fetch_add(1, Ordering::Relaxed);
        if self.is_alive()
            && let Ok(mut r) = self.routes.lock()
        {
            r.insert(tab, (generation, tx));
        }
        (generation, rx)
    }

    /// Stop routing `tab`'s events, if the route is still generation `generation`
    /// (a newer page on the same tab keeps its own).
    pub fn unroute(&self, tab: u64, generation: u64) {
        if let Ok(mut r) = self.routes.lock()
            && r.get(&tab).is_some_and(|(g, _)| *g == generation)
        {
            r.remove(&tab);
        }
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

    /// Kill the relay: its output ends and the link goes dead.
    fn kill(&self) {
        self.alive.store(false, Ordering::Relaxed);
        if let Ok(mut c) = self.child.lock()
            && let Some(child) = c.as_mut()
        {
            let _ = child.start_kill();
        }
    }
}

/// Ping a dsurf that offers it; two missed pings in a row end the link (a
/// hung relay is noticed in seconds, not at the next 40 s request timeout).
/// dsurf answers a connection's requests in turn, so a round with other
/// requests in flight is skipped: those already test the link, and a ping
/// queued behind a slow one would look missed.
fn spawn_keepalive(link: std::sync::Weak<DsurfLink>) {
    tokio::spawn(async move {
        let mut missed = 0;
        loop {
            tokio::time::sleep(PING_EVERY).await;
            let Some(l) = link.upgrade() else { return };
            if !l.is_alive() {
                return;
            }
            if l.pending.lock().is_ok_and(|p| !p.is_empty()) {
                continue;
            }
            match l.request_timeout("ping", json!({}), PING_TIMEOUT).await {
                Ok(_) => missed = 0,
                Err(e) => {
                    missed += 1;
                    if missed >= 2 {
                        tracing::debug!("dsurf: ping failed twice ({e}); dropping the link");
                        l.kill();
                        return;
                    }
                }
            }
        }
    });
}

/// Started by dsurf's agent panel (`DSURF_FOLLOW_USER=1`): the browser
/// tool works in the user's current tab.
pub fn follow_user() -> bool {
    launch().follow_user
}

/// The URL dsurf will open for `url` (already given a scheme): dsurf only
/// navigates to http(s) and `about:blank`, so anything else gets a clear
/// error instead of a blank tab.
pub fn checked_url(url: &str) -> Result<&str, String> {
    if url.starts_with("http://") || url.starts_with("https://") || url == "about:blank" {
        return Ok(url);
    }
    if url.starts_with("file:") {
        return Err(format!(
            "dsurf only opens http(s) pages, not {url}. Serve the folder (e.g. \
             `python3 -m http.server`) and open http://localhost:8000/, or use \
             Chrome for local files: DCODE_AI_BROWSER_BACKEND=chrome"
        ));
    }
    Err(format!("dsurf only opens http(s) pages, not {url}"))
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
        let r = parse_running(
            r#"{"pid":1,"relay":"/opt/dsurf/dsurf-mcp","version":"0.0.13"}"#,
            false,
        )
        .unwrap();
        assert_eq!(r.relay, PathBuf::from("/opt/dsurf/dsurf-mcp"));
        assert_eq!(r.pid, Some(1));
        assert_eq!(r.version.as_deref(), Some("0.0.13"));
        assert_eq!(r.windows, cfg!(windows));
        assert!(parse_running("{}", false).is_none());
        assert_eq!(tab_of(&tab_address(42)), Some(42));
        assert_eq!(tab_of("ws://127.0.0.1:9333/devtools/page/X"), None);
    }

    #[test]
    fn only_web_urls_go_to_dsurf() {
        assert_eq!(checked_url("https://a.test/"), Ok("https://a.test/"));
        assert_eq!(
            checked_url("http://localhost:3000"),
            Ok("http://localhost:3000")
        );
        assert_eq!(checked_url("about:blank"), Ok("about:blank"));
        let e = checked_url("file:///tmp/index.html").unwrap_err();
        assert!(e.contains("http.server") && e.contains("DCODE_AI_BROWSER_BACKEND"));
        assert!(checked_url("data:text/html,hi").is_err());
    }

    #[test]
    fn hello_replies_old_and_new() {
        assert_eq!(HelloInfo::parse(&json!("welcome")), HelloInfo::default());
        let i = HelloInfo::parse(&json!({
            "protocol": 1, "version": "0.0.14", "features": ["ping", "tab.closed"]
        }));
        assert_eq!(i.protocol, 1);
        assert_eq!(i.version.as_deref(), Some("0.0.14"));
        assert_eq!(i.features, vec!["ping", "tab.closed"]);
    }

    #[test]
    fn refusals_are_told_apart_from_failures() {
        assert!(is_refusal(
            "the user did not allow \"dcode-ai\" to control dsurf"
        ));
        assert!(is_refusal("the user declined"));
        assert!(!is_refusal("dsurf is not running"));
        assert!(!is_refusal("dsurf did not answer hello"));
    }

    #[cfg(unix)]
    #[test]
    fn own_pid_is_alive() {
        assert_eq!(pid_alive(std::process::id(), false), Some(true));
    }
}
