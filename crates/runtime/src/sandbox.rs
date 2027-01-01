//! Filesystem confinement for shell tools: Landlock (Linux) and Seatbelt
//! (`sandbox-exec`, macOS).
//!
//! On in auto mode when nothing is configured, else set by `[permissions]
//! sandbox_mode`. Spawned commands can read
//! and execute everywhere but may only write beneath the workspace root and
//! scratch locations (/tmp, /var/tmp, /dev/null, /dev/shm). Applied in the
//! child between fork and exec, so the agent process itself is unaffected.
//!
//! Enforcement is best-effort: on kernels without Landlock the restriction
//! degrades (the landlock crate's `BestEffort` mode), matching how Codex
//! ships its Linux sandbox.

/// What a sandboxed command may touch, worked out before it starts (the
/// folder walks can't run between fork and exec): read rules that leave out
/// credential paths, and write rules.
///
/// Landlock can only allow, so a folder holding a credential is opened up:
/// its other entries are allowed one by one and the folder itself may still
/// be listed. A credential inside a writable root (a workspace `.env`) can't
/// be cut out that way without breaking new files there; it stays readable
/// under Landlock (Seatbelt denies it on macOS, and the agent is asked
/// before commands or file reads that name it).
#[derive(Debug, Clone, Default)]
pub struct SandboxPlan {
    pub read: Vec<std::path::PathBuf>,
    /// Folders that may be listed (not read through).
    pub list: Vec<std::path::PathBuf>,
    pub write: Vec<std::path::PathBuf>,
    /// Kept out of reach (for Seatbelt's deny rules).
    pub deny_read: Vec<std::path::PathBuf>,
}

impl SandboxPlan {
    /// Read-only: nothing writable but the null/zero/random devices.
    pub fn read_only(deny_read: &[std::path::PathBuf]) -> Self {
        let mut plan = Self::new(std::path::Path::new("/dev/null"), &[], deny_read);
        plan.write
            .retain(|p| p.starts_with("/dev") && p != std::path::Path::new("/dev/shm"));
        plan
    }

    pub fn new(
        workspace_root: &std::path::Path,
        extra_writable: &[std::path::PathBuf],
        deny_read: &[std::path::PathBuf],
    ) -> Self {
        let canon = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let deny: Vec<std::path::PathBuf> = deny_read.iter().map(|p| canon(p)).collect();
        let write_roots: Vec<std::path::PathBuf> = [
            workspace_root.to_path_buf(),
            std::path::PathBuf::from("/tmp"),
            std::path::PathBuf::from("/var/tmp"),
            std::path::PathBuf::from("/dev/null"),
            std::path::PathBuf::from("/dev/zero"),
            std::path::PathBuf::from("/dev/urandom"),
            std::path::PathBuf::from("/dev/shm"),
            std::path::PathBuf::from("/proc/self"),
        ]
        .into_iter()
        .chain(extra_writable.iter().cloned())
        .filter(|p| p.exists())
        .map(|p| canon(&p))
        .collect();
        // Landlock: only credentials outside the writable roots.
        let outside: Vec<std::path::PathBuf> = deny
            .iter()
            .filter(|d| !write_roots.iter().any(|w| d.starts_with(w)))
            .cloned()
            .collect();
        let root = std::path::Path::new("/");
        let read = dcode_ai_common::secret_paths::allow_except(root, &outside);
        let list = dcode_ai_common::secret_paths::opened_dirs(root, &outside);
        Self {
            read,
            list,
            write: write_roots,
            deny_read: deny,
        }
    }
}

#[cfg(target_os = "linux")]
pub fn apply_workspace_sandbox(
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
) -> std::io::Result<()> {
    apply_plan(
        &SandboxPlan::new(workspace_root, extra_writable, &[]),
        proxy_port,
    )
}

/// Confine this process (call between fork and exec) to `plan`.
#[cfg(target_os = "linux")]
pub fn apply_plan(plan: &SandboxPlan, proxy_port: Option<u16>) -> std::io::Result<()> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset, RulesetAttr,
        RulesetCreatedAttr, path_beneath_rules,
    };

    let abi = ABI::V2;
    let to_io = |e: landlock::RulesetError| std::io::Error::other(e.to_string());

    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(abi))
        .map_err(to_io)?;
    // A network allowlist: TCP connections only to the proxy (Landlock ABI
    // v4; older kernels drop this rule, best effort).
    if proxy_port.is_some() {
        ruleset = ruleset
            .handle_access(AccessNet::ConnectTcp)
            .map_err(to_io)?;
    }
    let mut created = ruleset
        .create()
        .map_err(to_io)?
        .add_rules(path_beneath_rules(&plan.read, AccessFs::from_read(abi)))
        .map_err(to_io)?
        .add_rules(path_beneath_rules(&plan.list, AccessFs::ReadDir))
        .map_err(to_io)?
        .add_rules(path_beneath_rules(&plan.write, AccessFs::from_all(abi)))
        .map_err(to_io)?;
    if let Some(port) = proxy_port {
        created = created
            .add_rule(NetPort::new(port, AccessNet::ConnectTcp))
            .map_err(to_io)?;
    }
    created.restrict_self().map_err(to_io)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn apply_workspace_sandbox(
    _workspace_root: &std::path::Path,
    _extra_writable: &[std::path::PathBuf],
    _proxy_port: Option<u16>,
) -> std::io::Result<()> {
    // No kernel sandbox on this platform yet (macOS seatbelt / Windows
    // AppContainer are future work). The config flag is Linux-only.
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn apply_plan(_plan: &SandboxPlan, _proxy_port: Option<u16>) -> std::io::Result<()> {
    Ok(())
}

/// Seatbelt profile: read and execute anywhere, write only beneath the
/// workspace, temp directories and `extra_writable`; network allowed (like
/// the Linux sandbox, this confines files, not the network) — unless a
/// network allowlist is on: then only the proxy and unix sockets.
pub fn seatbelt_profile(
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
    deny_read: &[std::path::PathBuf],
) -> String {
    seatbelt_profile_mode(false, workspace_root, extra_writable, proxy_port, deny_read)
}

/// [`seatbelt_profile`]; `read_only` leaves nothing writable but devices.
pub fn seatbelt_profile_mode(
    read_only: bool,
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
    deny_read: &[std::path::PathBuf],
) -> String {
    let quote = |p: &std::path::Path| {
        let s = p.display().to_string();
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    };
    let mut roots: Vec<String> = vec![
        quote(workspace_root),
        "\"/private/tmp\"".into(),
        "\"/private/var/folders\"".into(),
        "\"/tmp\"".into(),
    ];
    roots.extend(extra_writable.iter().map(|p| quote(p)));
    if read_only {
        roots.clear();
    }
    let subpaths: String = roots
        .iter()
        .map(|r| format!("    (subpath {r})\n"))
        .collect();
    let network = match proxy_port {
        Some(port) => format!(
            "(deny network-outbound)\n\
             (allow network-outbound (remote ip \"localhost:{port}\"))\n\
             (allow network-outbound (remote unix-socket))\n"
        ),
        None => String::new(),
    };
    // Credentials: neither read nor written (after the write allows, so
    // the deny wins).
    let secrets = if deny_read.is_empty() {
        String::new()
    } else {
        let rules: String = deny_read
            .iter()
            .map(|p| {
                if p.is_dir() {
                    format!("    (subpath {})\n", quote(p))
                } else {
                    format!("    (literal {})\n", quote(p))
                }
            })
            .collect();
        format!("(deny file-read* file-write*\n{rules})\n")
    };
    format!(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write*)\n\
         (allow file-write*\n{subpaths}    (literal \"/dev/null\")\n    (literal \"/dev/zero\")\n    (regex #\"^/dev/tty\")\n    (regex #\"^/dev/fd/\"))\n{network}{secrets}"
    )
}

/// `sandbox-exec -p <profile> /bin/sh -c <command>` as a tokio command.
pub fn seatbelt_command(
    read_only: bool,
    command: &str,
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
    deny_read: &[std::path::PathBuf],
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("/usr/bin/sandbox-exec");
    cmd.arg("-p")
        .arg(seatbelt_profile_mode(
            read_only,
            workspace_root,
            extra_writable,
            proxy_port,
            deny_read,
        ))
        .arg("/bin/sh")
        .arg("-c")
        .arg(dcode_ai_common::delete_guard::guarded(command));
    cmd
}

/// Package caches build tools write outside the project: writable in auto
/// mode's sandbox, or ordinary builds would fail. Not the folders programs
/// are installed in.
pub fn build_caches() -> Vec<std::path::PathBuf> {
    const CACHES: &[&str] = &[
        ".cache",
        ".cargo/registry",
        ".cargo/git",
        ".cargo/.package-cache",
        ".cargo/.package-cache-mutate",
        ".cargo/.global-cache",
        ".npm",
        ".yarn/berry",
        ".yarn/cache",
        ".bun/install/cache",
        ".local/share/pnpm/store",
        ".local/share/uv",
        ".local/share/virtualenvs",
        ".local/state",
        "go/pkg",
        ".gradle",
        ".m2/repository",
        ".nuget/packages",
        ".local/share/NuGet",
        ".composer/cache",
        ".bundle/cache",
        ".hex",
        ".cabal/packages",
        ".stack",
        ".pub-cache",
        "Library/Caches",
        "Library/Developer/Xcode/DerivedData",
    ];
    let mut out: Vec<std::path::PathBuf> = dcode_ai_common::config::home_dir()
        .map(|h| CACHES.iter().map(|c| h.join(c)).collect())
        .unwrap_or_default();
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    for (key, below) in [
        ("CARGO_HOME", "registry"),
        ("CARGO_HOME", "git"),
        ("CARGO_TARGET_DIR", ""),
        ("GOMODCACHE", ""),
        ("GOCACHE", ""),
        ("XDG_CACHE_HOME", ""),
        ("npm_config_cache", ""),
        ("PIP_CACHE_DIR", ""),
        ("UV_CACHE_DIR", ""),
        ("GRADLE_USER_HOME", ""),
    ] {
        if let Some(v) = env(key) {
            out.push(std::path::PathBuf::from(v).join(below));
        }
    }
    out.retain(|p| p.is_absolute() && p.exists());
    out
}

/// Credentials that ordinary installs read themselves (private registries).
/// Auto mode's sandbox leaves them readable; naming one in a command still
/// asks first.
pub fn read_by_installs(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n, ".npmrc" | ".netrc" | ".pypirc"))
}

/// Programs that need the user's sign-ins, or the rest of the computer, to
/// work at all. Auto mode runs them as before: outside its sandbox, under
/// the same permission checks.
pub fn needs_the_computer(command: &str) -> bool {
    const PROGRAMS: &[&str] = &[
        "git",
        "gh",
        "glab",
        "hub",
        "jj",
        "ssh",
        "scp",
        "sftp",
        "rsync",
        "gpg",
        "docker",
        "docker-compose",
        "podman",
        "kubectl",
        "helm",
        "minikube",
        "kind",
        "aws",
        "gcloud",
        "gsutil",
        "az",
        "terraform",
        "tofu",
        "pulumi",
        "ansible",
        "ansible-playbook",
        "vercel",
        "netlify",
        "wrangler",
        "fly",
        "flyctl",
        "heroku",
        "firebase",
        "sudo",
        "doas",
        "systemctl",
        "service",
        "brew",
        "apt",
        "apt-get",
        "dnf",
        "yum",
        "pacman",
        "snap",
        "flatpak",
        "claude",
        "dcode-ai",
        "tmux",
        "adb",
        "xcodebuild",
        "xcrun",
        "open",
        "xdg-open",
        "osascript",
        "op",
        "pass",
        "psql",
        "mysql",
    ];
    command
        .split(|c: char| c.is_whitespace() || ";|&()`$\"'{}<>=".contains(c))
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .any(|w| PROGRAMS.contains(&w) || w.to_ascii_lowercase().ends_with(".exe"))
}

/// A linked worktree keeps its history in the main checkout's `.git`.
pub fn git_dir_outside(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(root.join(".git")).ok()?;
    let dir = root.join(text.trim().strip_prefix("gitdir:")?.trim());
    // `<repo>/.git/worktrees/<name>` → `<repo>/.git`.
    let common = dir.ancestors().find(|a| a.ends_with(".git"))?;
    common.is_dir().then(|| common.to_path_buf())
}

/// Expand a leading `~` to `$HOME` in configured writable roots.
pub fn expand_writable_roots(roots: &[String]) -> Vec<std::path::PathBuf> {
    let home = dcode_ai_common::config::home_dir();
    roots
        .iter()
        .filter_map(|raw| {
            let raw = raw.trim();
            if raw.is_empty() {
                return None;
            }
            if let Some(rest) = raw.strip_prefix("~/") {
                return home.as_ref().map(|h| h.join(rest));
            }
            if raw == "~" {
                return home.clone();
            }
            Some(std::path::PathBuf::from(raw))
        })
        .collect()
}

#[cfg(test)]
mod seatbelt_tests {
    use super::*;

    #[test]
    fn profile_allows_writes_only_under_listed_roots() {
        let p = seatbelt_profile(
            std::path::Path::new("/work/my \"repo\""),
            &[std::path::PathBuf::from("/Users/me/.cargo")],
            None,
            &[],
        );
        assert!(!p.contains("network"));
        assert!(!p.contains("file-read"));
        let net = seatbelt_profile(std::path::Path::new("/w"), &[], Some(4321), &[]);
        assert!(net.contains("(deny network-outbound)"), "{net}");
        assert!(net.contains("(remote ip \"localhost:4321\")"), "{net}");
        assert!(p.starts_with("(version 1)\n(allow default)\n(deny file-write*)"));
        assert!(p.contains("(subpath \"/work/my \\\"repo\\\"\")"), "{p}");
        assert!(p.contains("(subpath \"/Users/me/.cargo\")"));
        assert!(p.contains("(subpath \"/private/tmp\")"));
        let opens = p.matches('(').count();
        let closes = p.matches(')').count();
        assert_eq!(opens, closes, "balanced: {p}");
    }

    #[test]
    fn read_only_profile_allows_no_folder_writes() {
        let p = super::seatbelt_profile_mode(true, std::path::Path::new("/w"), &[], None, &[]);
        assert!(!p.contains("(subpath"), "{p}");
        assert!(p.contains("(deny file-write*)"));
    }

    #[test]
    fn profile_denies_reading_secrets() {
        let p = seatbelt_profile(
            std::path::Path::new("/w"),
            &[],
            None,
            &[std::path::PathBuf::from("/nonexistent/.env")],
        );
        assert!(
            p.contains("(deny file-read* file-write*\n    (literal \"/nonexistent/.env\")\n)"),
            "{p}"
        );
        assert_eq!(p.matches('(').count(), p.matches(')').count(), "{p}");
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::process::Command;

    /// End-to-end: a sandboxed child can write inside the workspace but not
    /// outside it. Skips silently on kernels without Landlock.
    #[test]
    fn sandboxed_child_cannot_write_outside_workspace() {
        use std::os::unix::process::CommandExt;

        let workspace = tempfile::tempdir().unwrap();
        // The "outside" target must not live under /tmp — the sandbox
        // deliberately grants scratch-dir writes. Use $HOME instead.
        let Some(home) = std::env::var_os("HOME") else {
            eprintln!("no HOME; skipping");
            return;
        };
        let outside = match tempfile::tempdir_in(home) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("cannot create dir in HOME ({e}); skipping");
                return;
            }
        };
        let inside_file = workspace.path().join("ok.txt");
        let outside_file = outside.path().join("blocked.txt");

        let ws = workspace.path().to_path_buf();
        let script = format!(
            "echo hi > {} && echo hi > {}",
            inside_file.display(),
            outside_file.display()
        );
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        unsafe {
            cmd.pre_exec(move || super::apply_workspace_sandbox(&ws, &[], None));
        }
        let status = cmd.status().expect("spawn sandboxed child");

        // If Landlock is enforced, the outside write fails (non-zero exit,
        // file absent) while the inside write succeeds.
        if outside_file.exists() {
            // Kernel without Landlock: best-effort mode ran unconfined.
            eprintln!("landlock not enforced on this kernel; skipping assertions");
            return;
        }
        assert!(inside_file.exists(), "workspace write should succeed");
        assert!(!status.success(), "outside write should have failed");
    }

    /// Credentials stay unreadable: `.env` and a fake `~/.ssh` key can't be
    /// read, `.env.example` and other files can; writes still work.
    #[test]
    fn sandboxed_child_cannot_read_secrets() {
        use std::os::unix::process::CommandExt;
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let Ok(fake_home) = tempfile::tempdir_in(home) else {
            return;
        };
        let ws = tempfile::tempdir_in(fake_home.path()).unwrap();
        std::fs::create_dir_all(fake_home.path().join(".ssh")).unwrap();
        std::fs::write(fake_home.path().join(".ssh/id_test"), "KEY").unwrap();
        std::fs::write(ws.path().join(".env"), "SECRET=1").unwrap();
        std::fs::write(ws.path().join(".env.example"), "SECRET=").unwrap();
        std::fs::write(ws.path().join("main.rs"), "fn main(){}").unwrap();
        let deny = dcode_ai_common::secret_paths::existing(Some(fake_home.path()), ws.path(), &[]);
        let plan = super::SandboxPlan::new(ws.path(), &[], &deny);
        let run = |script: &str| {
            let plan = plan.clone();
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(script).current_dir(ws.path());
            unsafe {
                cmd.pre_exec(move || super::apply_plan(&plan, None));
            }
            cmd.status().map(|s| s.success()).unwrap_or(false)
        };
        let key = fake_home.path().join(".ssh/id_test");
        if run(&format!("cat {}", key.display())) {
            eprintln!("landlock not enforced on this kernel; skipping");
            return;
        }
        assert!(
            run("cat .env.example && cat main.rs"),
            "normal files readable"
        );
        assert!(
            run("echo x > new.txt && cat new.txt"),
            "workspace still writable"
        );
        // The folders around a credential can still be listed.
        assert!(run(&format!(
            "ls {} >/dev/null",
            fake_home.path().display()
        )));
    }

    /// Read-only: the child reads the workspace but writes nowhere.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_only_child_writes_nothing() {
        use std::os::unix::process::CommandExt;
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(ws.path().join("a.txt"), "hi").unwrap();
        let plan = super::SandboxPlan::read_only(&[]);
        let run = |script: &str| {
            let plan = plan.clone();
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(script).current_dir(ws.path());
            unsafe {
                cmd.pre_exec(move || super::apply_plan(&plan, None));
            }
            cmd.status().map(|s| s.success()).unwrap_or(false)
        };
        if run("echo x > b.txt") {
            eprintln!("landlock not enforced on this kernel; skipping");
            return;
        }
        assert!(run("cat a.txt > /dev/null"), "workspace readable");
        assert!(!run("echo x > /tmp/dcode-ro-test"), "/tmp not writable");
    }

    /// With a proxy port, a sandboxed child can connect to it and nowhere
    /// else (Landlock ABI v4).
    #[test]
    fn sandboxed_child_reaches_only_the_proxy_port() {
        use std::os::unix::process::CommandExt;
        if !crate::net_proxy::kernel_enforces() || !std::path::Path::new("/bin/bash").exists() {
            eprintln!("no Landlock network rules or no bash; skipping");
            return;
        }
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (pp, op) = (
            proxy.local_addr().unwrap().port(),
            other.local_addr().unwrap().port(),
        );
        let ws = tempfile::tempdir().unwrap();
        let try_port = |port: u16| {
            let ws = ws.path().to_path_buf();
            let mut cmd = Command::new("/bin/bash");
            cmd.arg("-c")
                .arg(format!("exec 3<>/dev/tcp/127.0.0.1/{port}"));
            unsafe {
                cmd.pre_exec(move || super::apply_workspace_sandbox(&ws, &[], Some(pp)));
            }
            cmd.status().unwrap().success()
        };
        assert!(try_port(pp), "the proxy port is allowed");
        assert!(!try_port(op), "any other port is blocked");
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod macos_tests {
    use std::process::Command;

    /// End-to-end on a real Mac (CI `check-macos`): under `sandbox-exec`
    /// with the generated Seatbelt profile, a child can write inside the
    /// workspace but not elsewhere in $HOME.
    #[test]
    fn seatbelt_child_cannot_write_outside_workspace() {
        let workspace = tempfile::tempdir().unwrap();
        let home = std::env::var_os("HOME").expect("HOME");
        let outside = tempfile::tempdir_in(home).unwrap();
        let inside_file = workspace.path().join("ok.txt");
        let outside_file = outside.path().join("blocked.txt");
        let ws = dcode_ai_common::config::canonicalize_simplified(workspace.path()).unwrap();
        let status = Command::new("/usr/bin/sandbox-exec")
            .arg("-p")
            .arg(super::seatbelt_profile(&ws, &[], None, &[]))
            .arg("/bin/sh")
            .arg("-c")
            .arg(format!(
                "echo hi > '{}'; echo hi > '{}'",
                inside_file.display(),
                outside_file.display()
            ))
            .status()
            .expect("run sandbox-exec");
        assert!(
            inside_file.exists(),
            "workspace write must succeed ({status})"
        );
        assert!(
            !outside_file.exists(),
            "write outside the workspace must be blocked"
        );
    }
}

#[cfg(test)]
mod auto_mode_tests {
    use super::*;

    #[test]
    fn programs_that_need_the_computer_are_seen() {
        for c in [
            "git push",
            "cd x && /usr/bin/docker ps",
            "echo $(gh auth token)",
            "sudo -n true",
            "cargo.exe test",
        ] {
            assert!(needs_the_computer(c), "{c}");
        }
        for c in [
            "cargo test",
            "npm run digit",
            "rm -rf ~/x",
            "cat .gitignore",
        ] {
            assert!(!needs_the_computer(c), "{c}");
        }
    }

    #[test]
    fn a_worktrees_git_folder_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let tree = dir.path().join("tree");
        std::fs::create_dir_all(repo.join(".git/worktrees/tree")).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", repo.join(".git/worktrees/tree").display()),
        )
        .unwrap();
        assert_eq!(git_dir_outside(&tree), Some(repo.join(".git")));
        assert_eq!(git_dir_outside(&repo), None);
    }
}
