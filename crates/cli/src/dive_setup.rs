//! `dcode-ai dive setup`: lets `/dive` work on the whole desktop through
//! DeskDive (github.com/lymvista/DeskDive, MIT/Apache-2.0), a separate Rust
//! binary that captures the screen and moves the mouse and keyboard, with
//! its own confirm card and "touch the mouse to take over". dcode-ai stays
//! the brain: it talks to DeskDive over MCP (`deskdive mcp`).
//!
//! Setup never downloads or runs an installer: it finds `deskdive`, checks
//! it with `deskdive doctor --json`, and adds it to dcode-ai's own user MCP
//! file (`~/.dcode-ai/mcp.json`). Other agents' configs are not touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dcode_ai_common::mcp_json::{McpScope, NewServer, add_server, remove_server};

/// The MCP server name DeskDive is added under.
pub const SERVER: &str = "deskdive";

/// How to install DeskDive (shown when it isn't found).
pub const INSTALL_HELP: &str = "DeskDive isn't installed. It's a separate open-source Rust app (MIT/Apache-2.0) that lets dcode-ai see and control the whole desktop; dcode-ai never installs it for you. Install it one of these ways, then run `dcode-ai dive setup` again:
  cargo install --locked --git https://github.com/lymvista/DeskDive      (Linux: add --features wayland on Wayland)
  or a release from https://github.com/lymvista/DeskDive/releases
macOS asks for Screen Recording and Accessibility the first time. In WSL, install the Windows build and run dcode-ai for Windows: WSL can't see the Windows desktop.";

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "deskdive.exe"
    } else {
        "deskdive"
    }
}

/// `deskdive` on PATH, or in `~/.cargo/bin`.
pub fn find() -> Option<PathBuf> {
    let name = exe_name();
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        })
        .or_else(|| {
            dcode_ai_common::config::home_dir()
                .map(|h| h.join(".cargo").join("bin").join(name))
                .filter(|p| p.is_file())
        })
}

/// A one-line summary of `deskdive doctor --json` (fields vary by
/// version, so only a few well-known ones are read).
fn doctor_summary(v: &serde_json::Value) -> String {
    let mut parts = Vec::new();
    for key in ["platform", "backend", "desktop", "session"] {
        if let Some(s) = v[key].as_str() {
            parts.push(format!("{key}: {s}"));
        }
    }
    if let Some(ok) = v["ok"].as_bool() {
        parts.push(if ok {
            "checks passed".into()
        } else {
            "some checks failed".into()
        });
    }
    if parts.is_empty() {
        "doctor ran".into()
    } else {
        parts.join(", ")
    }
}

/// Runs `deskdive doctor --json` (at most 20 s).
async fn doctor(bin: &Path) -> Result<String, String> {
    let run = tokio::process::Command::new(bin)
        .args(["doctor", "--json"])
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(20), run)
        .await
        .map_err(|_| "deskdive doctor took over 20 s".to_string())?
        .map_err(|e| format!("could not run {}: {e}", bin.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(v) => Ok(doctor_summary(&v)),
        Err(_) if out.status.success() => Ok("doctor ran".into()),
        Err(_) => Err(format!(
            "deskdive doctor failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// Adds DeskDive as an MCP server. Returns what to tell the user.
pub async fn setup(workspace_root: &Path) -> Result<String, String> {
    let Some(bin) = find() else {
        return Err(INSTALL_HELP.into());
    };
    let health = match doctor(&bin).await {
        Ok(s) => s,
        Err(e) => format!("{e} (added anyway; run `deskdive doctor` to see what's missing)"),
    };
    let server = NewServer {
        command: Some(bin.to_string_lossy().into_owned()),
        args: vec!["mcp".into()],
        ..Default::default()
    };
    let file = add_server(McpScope::User, workspace_root, SERVER, &server)?;
    Ok(format!(
        "DeskDive found at {} ({health}).\nAdded it as MCP server `{SERVER}` in {}.\nStart a new session, then `/dive <task>` can use the whole desktop. Touching the mouse or keyboard pauses DeskDive; pressing Esc twice stops it; risky actions wait for DeskDive's on-screen Confirm, which only you can click.",
        bin.display(),
        file.display()
    ))
}

/// Removes the DeskDive MCP server again.
pub fn remove(workspace_root: &Path) -> Result<String, String> {
    if remove_server(McpScope::User, workspace_root, SERVER)? {
        Ok(format!(
            "Removed MCP server `{SERVER}`; DeskDive itself is still installed."
        ))
    } else {
        Ok(format!("MCP server `{SERVER}` wasn't set up."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_summary_reads_known_fields() {
        let v = serde_json::json!({"platform":"linux","backend":"x11","ok":true,"extra":1});
        assert_eq!(
            doctor_summary(&v),
            "platform: linux, backend: x11, checks passed"
        );
        assert_eq!(doctor_summary(&serde_json::json!({})), "doctor ran");
    }
}
