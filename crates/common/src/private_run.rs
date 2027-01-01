//! `--private`: a run that keeps nothing of itself. Its session files live in
//! `~/.dcode-ai/private/<pid>/`, which is removed when it ends; files it has
//! to put in the project (long tool outputs, pasted pictures) are listed
//! there and removed with it. What a killed run left goes at the next
//! private run's start.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DIR: OnceLock<PathBuf> = OnceLock::new();
/// In the run's folder: the files and folders outside it to remove, one a line.
const LIST: &str = "outside";

/// Make this run private. Before the config loads.
pub fn start() -> Result<(), String> {
    let all = crate::config::dcode_ai_home_dir()
        .ok_or("no home folder")?
        .join("private");
    sweep(&all);
    let dir = all.join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&all, std::fs::Permissions::from_mode(0o700));
    }
    let _ = DIR.set(dir);
    Ok(())
}

/// This run's folder, when it is private.
pub fn dir() -> Option<&'static Path> {
    DIR.get().map(PathBuf::as_path)
}

/// The run wrote `path` outside its folder: it goes at the end too.
pub fn remove_later(path: &Path) {
    if let Some(dir) = dir() {
        note(dir, path);
    }
}

fn note(dir: &Path, path: &Path) {
    let Ok(path) = std::path::absolute(path) else {
        return;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LIST))
    {
        let _ = writeln!(f, "{}", path.display());
    }
}

/// The run is over: remove what it kept.
pub fn end() {
    if let Some(dir) = dir() {
        remove(dir);
    }
}

fn remove(dir: &Path) {
    for path in std::fs::read_to_string(dir.join(LIST))
        .unwrap_or_default()
        .lines()
        .map(Path::new)
    {
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Removes the folders of private runs that were killed.
fn sweep(all: &Path) {
    for e in std::fs::read_dir(all).into_iter().flatten().flatten() {
        let pid = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok());
        // Windows can't tell whether it runs: gone after a week.
        let old = !cfg!(unix)
            && e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|m| m.elapsed().is_ok_and(|a| a.as_secs() > 7 * 86_400));
        if pid.is_some_and(|p| old || !crate::session::process_alive(p)) {
            remove(&e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_killed_run_is_cleaned_up_and_a_live_one_left_alone() {
        let t = tempfile::tempdir().unwrap();
        let (all, project) = (t.path().join("private"), t.path().join("p"));
        let live = all.join(std::process::id().to_string());
        let dead = all.join(u32::MAX.to_string());
        for d in [&live, &dead, &project.join("pictures")] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in ["out.txt", "pictures/a.png", "mine.txt"] {
            std::fs::write(project.join(f), "x").unwrap();
        }
        note(&dead, &project.join("out.txt"));
        note(&dead, &project.join("pictures"));
        sweep(&all);
        assert!(live.exists() && !dead.exists());
        assert!(!project.join("out.txt").exists() && !project.join("pictures").exists());
        assert!(project.join("mine.txt").exists());
    }
}
