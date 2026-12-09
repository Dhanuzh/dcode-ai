//! Files that hold credentials: SSH and cloud keys in the home folder,
//! dcode-ai's own sign-in files, and `.env` files in the project. The
//! sandbox keeps commands from reading them, and the file tools ask before
//! they do.

use std::path::{Component, Path, PathBuf};

/// Under the home folder.
const HOME_SECRETS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker/config.json",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".config/gcloud",
    ".config/gh",
    ".azure",
    ".claude/.credentials.json",
    ".dcode-ai/auth.json",
    ".dcode-ai/mcp-auth.json",
    ".dcode-ai/credentials.toml",
];

/// Folders not searched for `.env` files (dependencies, build output).
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".dcode-ai",
];

/// How deep below the workspace `.env` files are looked for.
const ENV_SEARCH_DEPTH: usize = 4;
/// Most folders looked at while searching (a huge tree isn't walked).
const ENV_SEARCH_DIRS: usize = 2_000;

/// Is `name` an env file with secrets (`.env`, `.env.local`, `.env.prod`)?
/// Templates (`.env.example`, `.env.sample`, `.env.template`) are not.
pub fn is_env_file(name: &str) -> bool {
    if name == ".env" {
        return true;
    }
    let Some(rest) = name.strip_prefix(".env.") else {
        return false;
    };
    !matches!(
        rest.to_ascii_lowercase().as_str(),
        "example" | "sample" | "template" | "dist" | "defaults" | "schema"
    )
}

/// Does `path` hold credentials? (`home`: the home folder.)
pub fn is_secret_path(path: &Path, home: Option<&Path>) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_env_file)
    {
        return true;
    }
    let Some(home) = home else {
        return false;
    };
    let path = normalize(path);
    HOME_SECRETS.iter().any(|s| path.starts_with(home.join(s)))
}

/// The credential paths that exist: the home folder's, `extra` (from
/// config, `~` expanded), and `.env` files in `workspace` (a few levels down).
pub fn existing(home: Option<&Path>, workspace: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        out.extend(HOME_SECRETS.iter().map(|s| home.join(s)));
    }
    out.extend(extra.iter().cloned());
    let mut budget = ENV_SEARCH_DIRS;
    env_files(workspace, 0, &mut budget, &mut out);
    out.retain(|p| p.exists());
    out.sort();
    out.dedup();
    out
}

fn env_files(dir: &Path, depth: usize, budget: &mut usize, out: &mut Vec<PathBuf>) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Ok(kind) = e.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth < ENV_SEARCH_DEPTH && !SKIP_DIRS.contains(&name) {
                env_files(&e.path(), depth + 1, budget, out);
            }
        } else if is_env_file(name) {
            out.push(e.path());
        }
    }
}

/// `path` with `.` and `..` resolved lexically (the file may not exist).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Paths covering everything under `root` except `deny` (and what is under
/// them), for a sandbox whose rules can only allow: a folder with no denied
/// path inside is one rule; one with a denied path inside is opened up and
/// its entries are handled the same way.
pub fn allow_except(root: &Path, deny: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    allow_except_into(root, deny, &mut out);
    out
}

fn allow_except_into(path: &Path, deny: &[PathBuf], out: &mut Vec<PathBuf>) {
    if deny.iter().any(|d| d == path) {
        return;
    }
    let inside = deny.iter().any(|d| d.starts_with(path) && d != path);
    if !inside || !path.is_dir() {
        out.push(path.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for e in entries.flatten() {
        allow_except_into(&e.path(), deny, out);
    }
}

/// The folders `allow_except` opened up (those with a denied path below):
/// a sandbox still lets them be listed, though not everything in them read.
pub fn opened_dirs(root: &Path, deny: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in deny {
        if d == root || !d.starts_with(root) {
            continue;
        }
        let mut a = d.parent();
        while let Some(dir) = a {
            if !dir.starts_with(root) {
                break;
            }
            if !out.iter().any(|o| o == dir) {
                out.push(dir.to_path_buf());
            }
            a = dir.parent();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn env_files_but_not_templates() {
        for n in [".env", ".env.local", ".env.production", ".env.test"] {
            assert!(is_env_file(n), "{n}");
        }
        for n in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".envrc",
            "env",
            "x.env",
        ] {
            assert!(!is_env_file(n), "{n}");
        }
    }

    #[test]
    fn home_secrets_are_recognised() {
        let home = Path::new("/home/u");
        assert!(is_secret_path(
            Path::new("/home/u/.ssh/id_ed25519"),
            Some(home)
        ));
        assert!(is_secret_path(
            Path::new("/home/u/.aws/credentials"),
            Some(home)
        ));
        assert!(is_secret_path(Path::new("/home/u/x/../.netrc"), Some(home)));
        assert!(is_secret_path(Path::new("/srv/app/.env"), Some(home)));
        assert!(!is_secret_path(Path::new("/home/u/.sshconfig"), Some(home)));
        assert!(!is_secret_path(
            Path::new("/home/u/project/main.rs"),
            Some(home)
        ));
        assert!(!is_secret_path(
            Path::new("/srv/app/.env.example"),
            Some(home)
        ));
    }

    #[test]
    fn existing_finds_env_files_but_skips_dependencies() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(ws.join("api")).unwrap();
        fs::create_dir_all(ws.join("node_modules/pkg")).unwrap();
        fs::write(ws.join(".env"), "A=1").unwrap();
        fs::write(ws.join(".env.example"), "A=").unwrap();
        fs::write(ws.join("api/.env.local"), "B=2").unwrap();
        fs::write(ws.join("node_modules/pkg/.env"), "C=3").unwrap();
        let found = existing(Some(&home), &ws, &[]);
        assert!(found.contains(&home.join(".ssh")));
        assert!(found.contains(&ws.join(".env")));
        assert!(found.contains(&ws.join("api/.env.local")));
        assert!(!found.iter().any(|p| p.ends_with(".env.example")));
        assert!(!found.iter().any(|p| p.starts_with(ws.join("node_modules"))));
        assert!(!found.contains(&home.join(".aws")), "only what exists");
    }

    #[test]
    fn allow_except_opens_only_folders_with_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("a/deep")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a/deep/key"), "k").unwrap();
        fs::write(root.join("a/deep/ok"), "o").unwrap();
        fs::write(root.join("a/file"), "f").unwrap();
        let mut rules = allow_except(root, &[root.join("a/deep/key")]);
        rules.sort();
        let mut want = vec![root.join("a/deep/ok"), root.join("a/file"), root.join("b")];
        want.sort();
        assert_eq!(rules, want);
        let mut opened = opened_dirs(root, &[root.join("a/deep/key")]);
        opened.sort();
        assert_eq!(
            opened,
            [root.to_path_buf(), root.join("a"), root.join("a/deep")]
        );
        // Nothing denied inside: the root itself.
        assert_eq!(
            allow_except(&root.join("b"), &[root.join("a")]),
            [root.join("b")]
        );
    }
}
