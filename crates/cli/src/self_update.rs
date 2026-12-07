//! `dcode-ai update`: replace this binary with the latest GitHub release.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST_URL: &str = "https://api.github.com/repos/Dhanuzh/dcode-ai/releases/latest";

/// The release asset name stem for this platform (`dcode-ai-<target>`).
fn target() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("x86_64-unknown-linux-gnu")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("aarch64-unknown-linux-gnu")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("aarch64-apple-darwin")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("x86_64-apple-darwin")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else {
        None
    }
}

fn parse_ver(v: &str) -> (u64, u64, u64) {
    let mut p = v
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .filter_map(|x| x.parse::<u64>().ok());
    (
        p.next().unwrap_or(0),
        p.next().unwrap_or(0),
        p.next().unwrap_or(0),
    )
}

/// The hex digest in a `sha256sum`-style line (`<hex>  <file>`).
fn expected_digest(sha_file: &str) -> Option<String> {
    let hex = sha_file
        .trim_start_matches('\u{feff}')
        .split_whitespace()
        .next()?
        .to_ascii_lowercase();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What an update attempt did.
pub enum Outcome {
    UpToDate,
    Available(String),
    Updated {
        tag: String,
        path: PathBuf,
    },
    /// Downloaded and verified, but `target` is not writable: install
    /// `staged` with sudo ([`install_with_sudo`]), then remove `work`.
    NeedsSudo {
        tag: String,
        staged: PathBuf,
        target: PathBuf,
        work: PathBuf,
    },
}

/// `dcode-ai update`: print what happened.
pub async fn run(check_only: bool, force: bool) -> anyhow::Result<()> {
    match update(check_only, force, &|m| println!("{m}")).await? {
        Outcome::UpToDate => println!("dcode-ai v{CURRENT} is the latest version."),
        Outcome::Available(tag) => {
            println!("Update available: v{CURRENT} → {tag}. Run `dcode-ai update`.")
        }
        Outcome::Updated { tag, path } => {
            println!("Updated dcode-ai v{CURRENT} → {tag} ({}).", path.display())
        }
        Outcome::NeedsSudo {
            tag,
            staged,
            target,
            work,
        } => {
            println!(
                "{} needs administrator rights; sudo will ask for your password.",
                target.display()
            );
            let result = install_with_sudo(&staged, &target, None);
            let _ = std::fs::remove_dir_all(&work);
            result?;
            println!(
                "Updated dcode-ai v{CURRENT} → {tag} ({}).",
                target.display()
            );
        }
    }
    Ok(())
}

/// Install `staged` over `target` with `sudo install -m 755`. With a
/// `password` it is fed to `sudo -S` on stdin (never on the command line or
/// in logs) and the buffer is wiped; without one, sudo asks on the terminal.
pub fn install_with_sudo(
    staged: &Path,
    target: &Path,
    password: Option<Vec<u8>>,
) -> anyhow::Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    /// Zeroes the password on every return path.
    struct Wiped(Vec<u8>);
    impl Drop for Wiped {
        fn drop(&mut self) {
            self.0.fill(0);
        }
    }
    let password = password.map(Wiped);
    if cfg!(windows) {
        anyhow::bail!(
            "run dcode-ai as administrator to update {}",
            target.display()
        );
    }
    let mut cmd = Command::new("sudo");
    if password.is_some() {
        // -S: password from stdin; -k: don't reuse a cached ticket, so a
        // wrong password is reported instead of silently succeeding later.
        cmd.args(["-S", "-k", "-p", ""]);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
    }
    cmd.arg("install")
        .arg("-m")
        .arg("755")
        .arg(staged)
        .arg(target);
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not run sudo: {e}"))?;
    if let Some(pw) = &password
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(&pw.0);
        let _ = stdin.write_all(b"\n");
    }
    drop(password);
    let out = child.wait_with_output()?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if err.trim().is_empty() {
        anyhow::bail!("sudo did not install it ({})", out.status);
    }
    if err.contains("incorrect password")
        || err.contains("Sorry, try again")
        || err.contains("no password was provided")
    {
        anyhow::bail!(WRONG_PASSWORD);
    }
    anyhow::bail!("sudo install failed: {}", err.trim())
}

/// The error text [`install_with_sudo`] gives for a rejected password.
pub const WRONG_PASSWORD: &str = "sudo: wrong password";

/// Check for, and unless `check_only` install, the latest release.
/// `progress` gets short status lines.
/// Whether `exe` lives in a Homebrew keg (`…/Cellar/dcode-ai/<ver>/bin`).
fn is_homebrew_install(exe: &Path) -> bool {
    exe.components().any(|c| c.as_os_str() == "Cellar")
        && exe.to_string_lossy().contains("/dcode-ai/")
}

/// The session `/restart` asked to come back to, read by `main` once the
/// interactive session has ended (screen restored, session saved).
/// `Some(None)`: restart without a conversation to resume.
static RESTART: std::sync::Mutex<Option<Option<String>>> = std::sync::Mutex::new(None);

pub fn request_restart(session_id: Option<String>) {
    if let Ok(mut r) = RESTART.lock() {
        *r = Some(session_id);
    }
}

pub fn take_restart() -> Option<Option<String>> {
    RESTART.lock().ok().and_then(|mut r| r.take())
}

/// Start dcode-ai again — the binary now on disk, so an update installed in
/// the background is used — resuming `session` in this folder. On Unix the
/// process replaces itself (same terminal, same PID; also under `dcode-ai
/// host`); elsewhere it runs the new one and waits. Returns only on failure.
pub fn restart_into(session: Option<&str>) -> std::io::Error {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return e,
    };
    let mut cmd = std::process::Command::new(exe);
    if let Some(session) = session {
        cmd.arg("--resume").arg(session);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(0)),
            Err(e) => e,
        }
    }
}

pub async fn update(
    check_only: bool,
    force: bool,
    progress: &(dyn Fn(&str) + Send + Sync),
) -> anyhow::Result<Outcome> {
    let client = dcode_ai_core::http::builder()
        .user_agent(concat!("dcode-ai/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let release: serde_json::Value = client
        .get(LATEST_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let tag = release["tag_name"].as_str().unwrap_or_default().to_string();
    if tag.is_empty() {
        anyhow::bail!("could not read the latest release");
    }
    let newer = parse_ver(&tag) > parse_ver(CURRENT);
    if !newer && !force {
        return Ok(Outcome::UpToDate);
    }
    if check_only {
        return Ok(Outcome::Available(tag));
    }
    // Homebrew owns its copy; replacing it would confuse `brew`.
    if let Ok(exe) = std::env::current_exe()
        && is_homebrew_install(&exe.canonicalize().unwrap_or(exe))
    {
        anyhow::bail!(
            "{tag} is available — this copy came from Homebrew: run `brew upgrade dcode-ai`"
        );
    }
    let target = target().ok_or_else(|| {
        anyhow::anyhow!("no prebuilt binary for this platform; build from source instead")
    })?;
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let archive_name = format!("dcode-ai-{target}.{ext}");
    let url_of = |name: &str| {
        release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(String::from)
    };
    let archive_url = url_of(&archive_name)
        .ok_or_else(|| anyhow::anyhow!("release {tag} has no {archive_name}"))?;
    let sha_url = url_of(&format!("{archive_name}.sha256"))
        .ok_or_else(|| anyhow::anyhow!("release {tag} has no checksum for {archive_name}"))?;

    progress(&format!("Downloading {archive_name} ({tag})…"));
    let bytes = fetch(&client, &archive_url).await?;
    let sha_text = String::from_utf8_lossy(&fetch(&client, &sha_url).await?).into_owned();
    let want =
        expected_digest(&sha_text).ok_or_else(|| anyhow::anyhow!("unreadable checksum file"))?;
    let got = hex(&Sha256::digest(&bytes));
    if got != want {
        anyhow::bail!(
            "checksum mismatch for {archive_name} (expected {want}, got {got}); not installing"
        );
    }

    // Folders left by earlier updates that stopped half way.
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            if e.file_name()
                .to_string_lossy()
                .starts_with("dcode-ai-update-")
            {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let work = std::env::temp_dir().join(format!("dcode-ai-update-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let archive = work.join(&archive_name);
    std::fs::write(&archive, &bytes)?;
    let status = std::process::Command::new("tar")
        .arg(if cfg!(windows) { "-xf" } else { "-xzf" })
        .arg(&archive)
        .arg("-C")
        .arg(&work)
        .status()
        .map_err(|e| anyhow::anyhow!("could not run tar: {e}"))?;
    if !status.success() {
        anyhow::bail!("could not unpack {archive_name}");
    }
    let bin_name = if cfg!(windows) {
        "dcode-ai.exe"
    } else {
        "dcode-ai"
    };
    let new_bin = find_file(&work, bin_name)
        .ok_or_else(|| anyhow::anyhow!("{archive_name} does not contain {bin_name}"))?;

    let exe = std::env::current_exe()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    match replace_binary(&new_bin, &exe) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&work);
            Ok(Outcome::Updated { tag, path: exe })
        }
        // A system folder (/usr/local/bin): keep the verified binary for a
        // sudo install.
        Err(e)
            if cfg!(unix)
                && e.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied) =>
        {
            Ok(Outcome::NeedsSudo {
                tag,
                staged: new_bin,
                target: exe,
                work,
            })
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

/// GET with a few retries: a freshly published release asset can fail once
/// while the CDN catches up.
async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut last = None;
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(2 * attempt)).await;
        }
        let result = async {
            let resp = client.get(url).send().await?.error_for_status()?;
            Ok::<_, reqwest::Error>(resp.bytes().await?.to_vec())
        }
        .await;
        match result {
            Ok(b) => return Ok(b),
            Err(e) => last = Some(e),
        }
    }
    Err(anyhow::anyhow!(
        "download failed: {}",
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file(&p, name) {
                return Some(found);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
}

/// Swap `new` in for the running binary at `exe`.
fn replace_binary(new: &Path, exe: &Path) -> anyhow::Result<()> {
    let staged = exe.with_extension("new");
    std::fs::copy(new, &staged).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            // Kept as the io error so the caller can offer sudo.
            anyhow::Error::from(e)
        } else {
            anyhow::anyhow!("could not write {}: {e}", staged.display())
        }
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    // Windows can't overwrite a running exe, but it can rename it.
    if cfg!(windows) {
        let old = exe.with_extension("old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old)?;
    }
    std::fs::rename(&staged, exe)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn homebrew_copies_are_left_to_brew() {
        assert!(super::is_homebrew_install(Path::new(
            "/opt/homebrew/Cellar/dcode-ai/1.0.21/bin/dcode-ai"
        )));
        assert!(!super::is_homebrew_install(Path::new(
            "/usr/local/bin/dcode-ai"
        )));
    }

    use super::*;

    #[test]
    fn reads_sha256sum_and_powershell_checksums() {
        let h = "a".repeat(64);
        assert_eq!(
            expected_digest(&format!("{h}  dcode-ai.tar.gz\n")),
            Some(h.clone())
        );
        assert_eq!(
            expected_digest(&format!("\u{feff}{}  dcode-ai.zip\r\n", h.to_uppercase())),
            Some(h)
        );
        assert_eq!(expected_digest("nope"), None);
        assert!(parse_ver("v1.0.12") > parse_ver("1.0.9"));
    }

    #[test]
    fn replaces_a_binary_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("dcode-ai");
        let new = dir.path().join("fresh");
        std::fs::write(&exe, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        replace_binary(&new, &exe).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert!(!exe.with_extension("new").exists());
    }
}
