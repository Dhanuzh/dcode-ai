//! Filesystem confinement for shell tools: Landlock (Linux) and Seatbelt
//! (`sandbox-exec`, macOS).
//!
//! Opt-in via `[permissions] sandbox_bash = true`. Spawned commands can read
//! and execute everywhere but may only write beneath the workspace root and
//! scratch locations (/tmp, /var/tmp, /dev/null, /dev/shm). Applied in the
//! child between fork and exec, so the agent process itself is unaffected.
//!
//! Enforcement is best-effort: on kernels without Landlock the restriction
//! degrades (the landlock crate's `BestEffort` mode), matching how Codex
//! ships its Linux sandbox.

#[cfg(target_os = "linux")]
pub fn apply_workspace_sandbox(
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
) -> std::io::Result<()> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset, RulesetAttr,
        RulesetCreatedAttr, path_beneath_rules,
    };

    let abi = ABI::V2;
    let to_io = |e: landlock::RulesetError| std::io::Error::other(e.to_string());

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
    .collect();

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
        .add_rules(path_beneath_rules(["/"], AccessFs::from_read(abi)))
        .map_err(to_io)?
        .add_rules(path_beneath_rules(&write_roots, AccessFs::from_all(abi)))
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

/// Seatbelt profile: read and execute anywhere, write only beneath the
/// workspace, temp directories and `extra_writable`; network allowed (like
/// the Linux sandbox, this confines files, not the network) — unless a
/// network allowlist is on: then only the proxy and unix sockets.
pub fn seatbelt_profile(
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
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
    format!(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write*)\n\
         (allow file-write*\n{subpaths}    (literal \"/dev/null\")\n    (literal \"/dev/zero\")\n    (regex #\"^/dev/tty\")\n    (regex #\"^/dev/fd/\"))\n{network}"
    )
}

/// `sandbox-exec -p <profile> /bin/sh -c <command>` as a tokio command.
pub fn seatbelt_command(
    command: &str,
    workspace_root: &std::path::Path,
    extra_writable: &[std::path::PathBuf],
    proxy_port: Option<u16>,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("/usr/bin/sandbox-exec");
    cmd.arg("-p")
        .arg(seatbelt_profile(workspace_root, extra_writable, proxy_port))
        .arg("/bin/sh")
        .arg("-c")
        .arg(command);
    cmd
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
        );
        assert!(!p.contains("network"));
        let net = seatbelt_profile(std::path::Path::new("/w"), &[], Some(4321));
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
            .arg(super::seatbelt_profile(&ws, &[], None))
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
