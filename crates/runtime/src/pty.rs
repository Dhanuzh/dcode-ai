use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{Duration, timeout};

/// Manages PTY sessions for sandboxed command execution.
pub struct PtyManager {
    workspace_root: std::path::PathBuf,
    /// Landlock-confine children (Linux): writes only beneath the workspace
    /// and scratch dirs. Set from `[permissions] sandbox_bash`. Only the
    /// unix `pre_exec` path reads these; other platforms carry them unused.
    #[cfg_attr(not(unix), allow(dead_code))]
    sandbox: bool,
    /// Extra writable roots inside the sandbox (already tilde-expanded),
    /// from `[permissions] sandbox_writable_roots`.
    #[cfg_attr(not(unix), allow(dead_code))]
    sandbox_writable_roots: Vec<std::path::PathBuf>,
    /// `[permissions] sandbox_allowed_domains`: with the sandbox on,
    /// commands reach the network only through the allowlist proxy.
    allowed_domains: Option<Vec<String>>,
    /// Credential paths commands may not read (`None`: not protected).
    deny_read: Option<Vec<std::path::PathBuf>>,
    /// `sandbox_mode = "read-only"`: the sandbox allows no writes.
    #[cfg_attr(not(unix), allow(dead_code))]
    read_only: bool,
    /// The session is rooted at the process's directory, so commands follow
    /// it (`/cd`). A session rooted elsewhere (a sub-agent's worktree) always
    /// runs in its own root.
    follow_process_cwd: bool,
    /// Nothing is configured: confined while this mode is auto, if the
    /// system can do it.
    auto: Option<dcode_ai_core::approval::ModeCell>,
    /// Whether auto mode's sandbox works here, tried once per folder.
    #[cfg_attr(not(unix), allow(dead_code))]
    works: tokio::sync::Mutex<std::collections::HashMap<std::path::PathBuf, bool>>,
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

impl PtyManager {
    /// Configured writable roots plus `/add-dir` folders.
    #[cfg_attr(not(unix), allow(dead_code))]
    fn writable_roots(&self) -> Vec<std::path::PathBuf> {
        let mut roots = self.sandbox_writable_roots.clone();
        roots.extend(dcode_ai_common::workspace_scope::dirs());
        roots
    }

    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        Self::with_sandbox(workspace_root, false, Vec::new())
    }

    pub fn with_sandbox(
        workspace_root: impl AsRef<Path>,
        sandbox: bool,
        sandbox_writable_roots: Vec<std::path::PathBuf>,
    ) -> Self {
        let workspace_root = workspace_root.as_ref().to_path_buf();
        let follow_process_cwd = std::env::current_dir()
            .map(|cwd| same_dir(&cwd, &workspace_root))
            .unwrap_or(false);
        Self {
            workspace_root,
            sandbox,
            sandbox_writable_roots,
            allowed_domains: None,
            deny_read: None,
            read_only: false,
            follow_process_cwd,
            auto: None,
            works: Default::default(),
        }
    }

    /// Build from `[permissions]`: mode, writable roots, network allowlist,
    /// credential protection.
    pub fn from_permissions(
        workspace_root: impl AsRef<Path>,
        p: &dcode_ai_common::config::PermissionConfig,
    ) -> Self {
        use dcode_ai_common::config::SandboxMode;
        let mode = p.effective_sandbox();
        let mut pty = Self::with_sandbox(
            workspace_root,
            mode != SandboxMode::Off,
            crate::sandbox::expand_writable_roots(&p.sandbox_writable_roots),
        )
        .with_allowed_domains(p.sandbox_allowed_domains.clone())
        .with_secret_protection(
            p.sandbox_protect_secrets
                .then(|| crate::sandbox::expand_writable_roots(&p.sandbox_deny_read)),
        );
        pty.read_only = mode == SandboxMode::ReadOnly;
        pty
    }

    /// Confine commands while `mode` is auto (when the config says nothing
    /// about the sandbox).
    pub fn with_auto(mut self, mode: Option<dcode_ai_core::approval::ModeCell>) -> Self {
        self.auto = mode;
        self
    }

    /// Are commands confined, now or when the mode changes? (The tools'
    /// descriptions must not change with the mode: the prompt cache.)
    pub fn is_sandboxed(&self) -> bool {
        self.sandbox || self.auto.is_some()
    }

    /// Would `command` run confined now?
    pub async fn confines(&self, command: &str) -> bool {
        self.sandbox || self.auto_confines(command, &self.root()).await
    }

    /// The main session follows the process directory (after /cd); sessions
    /// rooted elsewhere stay in their root.
    fn root(&self) -> std::path::PathBuf {
        if self.follow_process_cwd {
            std::env::current_dir().unwrap_or_else(|_| self.workspace_root.clone())
        } else {
            self.workspace_root.clone()
        }
    }

    /// Is `command` confined by auto mode's own sandbox?
    async fn auto_confines(&self, command: &str, root: &Path) -> bool {
        use dcode_ai_common::config::PermissionMode;
        let on = !self.sandbox
            && self
                .auto
                .as_ref()
                .is_some_and(|m| m.read().is_ok_and(|m| *m == PermissionMode::Auto));
        on && !crate::sandbox::needs_the_computer(command) && self.works_in(root).await
    }

    #[cfg(not(unix))]
    async fn works_in(&self, _root: &Path) -> bool {
        false
    }

    /// Try the sandbox once in `root`: a command must be able to write there
    /// and must not be able to write to dcode-ai's own folder. Some kernels
    /// have no sandbox, and some file systems (network and Windows drives)
    /// don't get along with it.
    #[cfg(unix)]
    async fn works_in(&self, root: &Path) -> bool {
        let mut known = self.works.lock().await;
        if let Some(w) = known.get(root) {
            return *w;
        }
        let inside = root.join(format!(".dcode-ai-try-{}", std::process::id()));
        let outside = dcode_ai_common::config::home_dir()
            .map(|h| h.join(".dcode-ai"))
            .filter(|d| d.is_dir())
            .map(|d| d.join(format!(".sandbox-try-{}", std::process::id())));
        let mut works = false;
        if let Some(outside) = &outside {
            let q = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
            let script = format!(
                "echo ok > {i} && [ \"$(cat {i})\" = ok ] && rm {i} && ! ( : > {o} ) 2>/dev/null",
                i = q(&inside),
                o = q(outside),
            );
            let secrets = self.auto_secrets(root);
            let mut cmd = self.confined_command(&script, root, None, &secrets, true);
            cmd.current_dir(root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            works = matches!(
                timeout(Duration::from_secs(10), cmd.status()).await,
                Ok(Ok(s)) if s.success()
            );
            let _ = std::fs::remove_file(&inside);
            let _ = std::fs::remove_file(outside);
        }
        if !works {
            tracing::info!("auto mode's sandbox doesn't work in {}", root.display());
        }
        known.insert(root.to_path_buf(), works);
        works
    }

    /// Credentials auto mode's sandbox hides.
    #[cfg_attr(not(unix), allow(dead_code))]
    fn auto_secrets(&self, root: &Path) -> Vec<std::path::PathBuf> {
        let mut s = self.secrets(root);
        s.retain(|p| !crate::sandbox::read_by_installs(p));
        s
    }

    /// A shell running `command` in the sandbox. `auto`: auto mode's own,
    /// which can also write package caches.
    #[cfg(unix)]
    fn confined_command(
        &self,
        command: &str,
        root: &Path,
        proxy_port: Option<u16>,
        secrets: &[std::path::PathBuf],
        auto: bool,
    ) -> tokio::process::Command {
        let mut writable = self.writable_roots();
        if auto {
            writable.extend(crate::sandbox::build_caches());
            writable.extend(crate::sandbox::git_dir_outside(root));
        }
        let mut cmd = if cfg!(target_os = "macos") {
            crate::sandbox::seatbelt_command(
                self.read_only,
                command,
                root,
                &writable,
                proxy_port,
                secrets,
            )
        } else {
            shell_command(command)
        };
        // Worked out here: no folder walks between fork and exec.
        let plan = if self.read_only {
            crate::sandbox::SandboxPlan::read_only(secrets)
        } else {
            crate::sandbox::SandboxPlan::new(root, &writable, secrets)
        };
        // Applied between fork and exec: confines only the child.
        unsafe {
            cmd.pre_exec(move || crate::sandbox::apply_plan(&plan, proxy_port));
        }
        cmd
    }

    /// Keep credentials out of sandboxed commands' reach: the usual ones
    /// plus `extra` (`None`: don't).
    pub fn with_secret_protection(mut self, extra: Option<Vec<std::path::PathBuf>>) -> Self {
        self.deny_read = extra;
        self
    }

    /// Credential paths for a command run in `root`.
    #[cfg_attr(not(unix), allow(dead_code))]
    fn secrets(&self, root: &Path) -> Vec<std::path::PathBuf> {
        match &self.deny_read {
            Some(extra) => dcode_ai_common::secret_paths::existing(
                dcode_ai_common::config::home_dir().as_deref(),
                root,
                extra,
            ),
            None => Vec::new(),
        }
    }

    /// Only these hosts for sandboxed commands (`None`: network as is).
    pub fn with_allowed_domains(mut self, domains: Option<Vec<String>>) -> Self {
        self.allowed_domains = domains;
        self
    }

    /// A shell set up to run `command` in the session's folder, confined as
    /// configured; stdio is the caller's. Also a note for the model, if any.
    pub async fn prepare(
        &self,
        command: &str,
        sandboxed: bool,
    ) -> Result<(tokio::process::Command, Option<String>), PtyError> {
        let root = self.root();
        let auto = sandboxed && self.auto_confines(command, &root).await;
        let sandbox = (self.sandbox && sandboxed) || auto;
        // A network allowlist: the proxy, and the sandbox keeps commands to it.
        let mut note = None;
        let proxy_port = match (&self.allowed_domains, sandbox) {
            (Some(domains), true) => match crate::net_proxy::ensure(domains).await {
                Ok(port) => {
                    static NOTED: std::sync::Once = std::sync::Once::new();
                    if !crate::net_proxy::kernel_enforces() {
                        NOTED.call_once(|| {
                            note = Some(
                                "[sandbox] this system can't block direct connections (Linux 6.7+ or macOS can); the domain allowlist covers programs that use HTTP(S)_PROXY".to_string(),
                            );
                        });
                    }
                    Some(port)
                }
                Err(e) => return Err(PtyError::SpawnFailed(format!("network proxy: {e}"))),
            },
            _ => None,
        };
        #[cfg(unix)]
        let mut cmd = if sandbox {
            let secrets = if auto {
                self.auto_secrets(&root)
            } else {
                self.secrets(&root)
            };
            self.confined_command(command, &root, proxy_port, &secrets, auto)
        } else {
            shell_command(command)
        };
        #[cfg(not(unix))]
        let mut cmd = shell_command(command);
        if let Some(port) = proxy_port {
            cmd.envs(crate::net_proxy::proxy_env(port));
        }
        dcode_ai_common::shell::prepare_agent_command(&mut cmd);
        cmd.current_dir(&root);
        Ok((cmd, note))
    }

    /// Spawn a command, capture output, and return it (non-streaming).
    pub async fn exec(&self, command: &str, timeout_secs: u64) -> Result<PtyOutput, PtyError> {
        self.exec_streaming(command, timeout_secs, None).await
    }

    /// Spawn a command with optional line-by-line streaming.
    /// Each line of stdout/stderr is sent through `line_tx` as it arrives.
    /// The full output is still collected for the ToolResult.
    pub async fn exec_streaming(
        &self,
        command: &str,
        timeout_secs: u64,
        line_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<PtyOutput, PtyError> {
        self.exec_streaming_with(command, timeout_secs, line_tx, true)
            .await
    }

    /// [`Self::exec_streaming`]; `sandboxed = false` runs outside the
    /// sandbox (an approved retry).
    pub async fn exec_streaming_with(
        &self,
        command: &str,
        timeout_secs: u64,
        line_tx: Option<tokio::sync::mpsc::Sender<String>>,
        sandboxed: bool,
    ) -> Result<PtyOutput, PtyError> {
        let (mut cmd, note) = self.prepare(command, sandboxed).await?;
        cmd
            // Detach stdin so an interactive command (e.g. `sudo`) fails fast
            // instead of inheriting the TUI's terminal and hanging until timeout.
            // Truly interactive commands should use the `interactive_exec` tool.
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Kill the child if this future is dropped (turn cancelled) so the
            // command doesn't keep running orphaned.
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| PtyError::SpawnFailed(e.to_string()))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        // Create a cancel token so we can abort the reader tasks on timeout.
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_stdout = cancel.clone();
        let cancel_stderr = cancel.clone();

        let stdout_tx = line_tx.clone();
        let mut stdout_task = tokio::spawn(async move {
            let mut lines = Vec::new();
            if let Some(stdout) = stdout {
                let reader = BufReader::new(stdout);
                let mut line_reader = reader.lines();
                loop {
                    tokio::select! {
                        result = line_reader.next_line() => {
                            match result {
                                Ok(Some(line)) => {
                                    if let Some(ref tx) = stdout_tx {
                                        let _ = tx.try_send(line.clone());
                                    }
                                    lines.push(line);
                                }
                                _ => break,
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {
                            if cancel_stdout.load(std::sync::atomic::Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
            }
            lines
        });

        let stderr_tx = line_tx;
        let mut stderr_task = tokio::spawn(async move {
            let mut lines = Vec::new();
            if let Some(stderr) = stderr {
                let reader = BufReader::new(stderr);
                let mut line_reader = reader.lines();
                loop {
                    tokio::select! {
                        result = line_reader.next_line() => {
                            match result {
                                Ok(Some(line)) => {
                                    if let Some(ref tx) = stderr_tx {
                                        let _ = tx.try_send(line.clone());
                                    }
                                    lines.push(line);
                                }
                                _ => break,
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {
                            if cancel_stderr.load(std::sync::atomic::Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
            }
            lines
        });

        let result = timeout(Duration::from_secs(timeout_secs), async {
            let (stdout_lines, stderr_lines) = tokio::join!(&mut stdout_task, &mut stderr_task);
            let stdout_lines = stdout_lines.unwrap_or_default();
            let stderr_lines = stderr_lines.unwrap_or_default();
            let status = child.wait().await;
            (stdout_lines, stderr_lines, status)
        })
        .await;

        match result {
            Ok(inner) => {
                let (stdout_lines, stderr_lines, status) = inner;
                let exit_code = status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);

                let mut text = note.map(|n| n + "\n").unwrap_or_default();
                text.push_str(&stdout_lines.join("\n"));
                if !stderr_lines.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&stderr_lines.join("\n"));
                }

                Ok(PtyOutput {
                    stdout: text,
                    exit_code,
                })
            }
            Err(_elapsed) => {
                // Signal reader tasks to abort.
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);

                // Kill the child process group aggressively.
                if let Some(pid) = child.id() {
                    kill_process_group(pid);
                }

                // Wait for the child so it doesn't become a zombie.
                let _ = child.wait().await;

                // Abort the spawned reader tasks so they don't leak.
                stdout_task.abort();
                stderr_task.abort();

                Err(PtyError::Timeout(timeout_secs))
            }
        }
    }
}

#[cfg(windows)]
fn shell_command(command: &str) -> tokio::process::Command {
    // Git Bash → PowerShell → cmd, matching what the system prompt tells the
    // model (see dcode_ai_common::shell).
    dcode_ai_common::shell::shell_command(command)
}

#[cfg(not(windows))]
fn shell_command(command: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-lc")
        .arg(dcode_ai_common::delete_guard::guarded(command));
    cmd
}

/// Kill a process and its entire process group. Used when a command times out.
#[cfg(unix)]
fn kill_process_group(pid: u32) {
    // Send SIGKILL to the process group (negative PID = PGID).
    // This ensures sudo and its children are killed, not just the outer shell.
    unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
    // Also try the process itself in case process-group kill didn't work.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

#[cfg(not(unix))]
fn kill_process_group(pid: u32) {
    // On non-Unix, use taskkill with /T to kill the process tree.
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .output();
}

#[derive(Debug)]
pub struct PtyOutput {
    pub stdout: String,
    pub exit_code: i32,
}

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("Command timed out after {0}s")]
    Timeout(u64),
    #[error("Spawn failed: {0}")]
    SpawnFailed(String),
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_session_rooted_elsewhere_runs_commands_in_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let pty = PtyManager::new(dir.path());
        let out = pty.exec("pwd", 10).await.unwrap();
        let got = std::path::PathBuf::from(out.stdout.trim());
        assert!(same_dir(&got, dir.path()), "ran in {}", got.display());
    }

    /// Auto mode confines commands by itself, other modes don't. Skipped
    /// where the system has no sandbox.
    #[cfg(unix)]
    #[tokio::test]
    async fn auto_mode_brings_its_own_sandbox() {
        use dcode_ai_common::config::PermissionMode;
        let dir = tempfile::tempdir().unwrap();
        let cell: dcode_ai_core::approval::ModeCell =
            Arc::new(std::sync::RwLock::new(PermissionMode::Auto));
        let pty = PtyManager::new(dir.path()).with_auto(Some(cell.clone()));
        assert!(pty.is_sandboxed());
        if !pty.works_in(dir.path()).await {
            return;
        }
        let home = dcode_ai_common::config::home_dir().unwrap();
        let probe = home.join(format!(".dcode-ai/.auto-try-{}", std::process::id()));
        let cmd = format!("echo in > here; : > '{}'", probe.display());
        let out = pty.exec(&cmd, 10).await.unwrap();
        assert_ne!(out.exit_code, 0, "{}", out.stdout);
        assert!(dir.path().join("here").exists() && !probe.exists());
        *cell.write().unwrap() = PermissionMode::Default;
        assert!(!pty.confines(&cmd).await);
        *cell.write().unwrap() = PermissionMode::Auto;
        assert!(pty.confines("cargo test").await);
        assert!(!pty.confines("git push").await);
    }
}
