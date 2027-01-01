//! The home folder, a disk or a system folder is never deleted by the agent.
//!
//! Two checks: [`refuses`] reads a command before it runs (no allow rule gets
//! past it), and on Unix a small `rm` that comes first on the PATH of the
//! agent's commands looks again when a script runs it, with every variable
//! filled in. Both stop accidents (`rm -rf "$DIR/"` with an empty `DIR`), not
//! a program that deletes files itself.

use std::path::{Component, Path, PathBuf};

/// Folders nobody means to delete as a whole.
const SYSTEM: &[&str] = &[
    "/",
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/home",
    "/lib",
    "/lib64",
    "/media",
    "/mnt",
    "/opt",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/srv",
    "/sys",
    "/usr",
    "/var",
    "/Applications",
    "/Library",
    "/System",
    "/Users",
    "/Volumes",
];

/// Why the folder `path` (absolute, links resolved) is never deleted.
pub fn protected(path: &Path, home: Option<&Path>) -> Option<String> {
    let shown = path.display();
    if home.is_some_and(|h| h == path) {
        return Some(format!("{shown} is the home folder"));
    }
    if home.is_some_and(|h| h.starts_with(path)) {
        return Some(format!("{shown} holds the home folder"));
    }
    let drive = path.parent().is_none()
        // `C:`, also where that isn't a drive's name.
        || path.to_str().is_some_and(|p| {
            let p = p.trim_end_matches(['/', '\\']).as_bytes();
            p.len() == 2 && p[0].is_ascii_alphabetic() && p[1] == b':'
        })
        // WSL: a Windows drive.
        || path
            .strip_prefix("/mnt")
            .is_ok_and(|d| d.as_os_str().len() == 1);
    if drive {
        return Some(format!("{shown} is a whole disk"));
    }
    SYSTEM
        .iter()
        .any(|s| Path::new(s) == path)
        .then(|| format!("{shown} is a system folder"))
}

/// Whether `rm`'s words ask for folders too, and the paths they name.
fn rm_words<'a>(args: &[&'a str]) -> (bool, Vec<&'a str>) {
    let mut recursive = false;
    let mut paths = Vec::new();
    let mut options = true;
    for a in args {
        match *a {
            "--" if options => options = false,
            "--recursive" if options => recursive = true,
            a if options && a.starts_with("--") => {}
            a if options && a.len() > 1 && a.starts_with('-') => {
                recursive |= a.contains(['r', 'R']);
            }
            a => paths.push(a),
        }
    }
    (recursive, paths)
}

/// Why `rm args`, run in `cwd`, is refused: the check at run time.
pub fn rm_refused(args: &[&str], cwd: &Path, home: Option<&Path>) -> Option<String> {
    let (recursive, paths) = rm_words(args);
    if !recursive {
        return None;
    }
    let home = home.map(|h| h.canonicalize().unwrap_or_else(|_| h.to_path_buf()));
    let home = home.as_deref();
    let mut in_home = 0;
    for p in paths {
        let full = cwd.join(p);
        // A link is removed, not what it points to.
        let link = !p.ends_with('/') && full.is_symlink();
        if !link
            && let Ok(real) = full.canonicalize()
            && real.is_dir()
            && let Some(why) = protected(&real, home)
        {
            return Some(why);
        }
        let parent = full.parent().and_then(|d| d.canonicalize().ok());
        if parent.is_some() && parent.as_deref() == home && full.symlink_metadata().is_ok() {
            in_home += 1;
        }
    }
    // `~/*`, already replaced by the names.
    let all = home.and_then(|h| std::fs::read_dir(h).ok()).map(|d| {
        d.flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .count()
    });
    (in_home > 1 && all.is_some_and(|n| in_home >= n))
        .then(|| "that is everything in the home folder".into())
}

/// `word` as a path when it is written out or starts at the home folder;
/// a trailing `/*` counts as the folder.
fn written_out(word: &str, home: Option<&Path>) -> Option<PathBuf> {
    let w = word.replace('\\', "/");
    let w = w.strip_suffix("/*").map_or(w.clone(), |w| format!("{w}/"));
    let lower = w.to_ascii_lowercase();
    for name in ["~", "$home", "${home}", "$env:userprofile", "%userprofile%"] {
        if let Some(rest) = lower.strip_prefix(name) {
            if !rest.is_empty() && !rest.starts_with('/') {
                return None;
            }
            // As written, for the letters after it.
            let rest = w[name.len()..].trim_start_matches('/');
            return Some(tidy(&home?.join(rest)));
        }
    }
    let b = w.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        return Some(tidy(Path::new(&if b.len() == 2 {
            format!("{w}/")
        } else {
            w
        })));
    }
    w.starts_with('/').then(|| tidy(Path::new(&w)))
}

/// `path` without `.`, `..` and trailing slashes.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A whole drive or its partition.
fn disk_device(word: &str) -> bool {
    let w = word.strip_prefix("of=").unwrap_or(word);
    w.strip_prefix("/dev/").is_some_and(|d| {
        ["sd", "hd", "vd", "xvd", "nvme", "mmcblk", "disk", "rdisk"]
            .iter()
            .any(|k| d.starts_with(k))
    })
}

/// Why a command is refused whatever the rules say. `steps` are its simple
/// commands, as words.
pub fn refuses(steps: &[Vec<String>], home: Option<&Path>) -> Option<String> {
    // Windows doesn't tell `C:\Users` from `c:\users`.
    let same = |p: PathBuf| {
        if cfg!(windows) {
            PathBuf::from(p.to_string_lossy().to_lowercase().replace('\\', "/"))
        } else {
            p
        }
    };
    let shown = home;
    let home = home.map(|h| same(h.to_path_buf()));
    let stop = |w: &str| written_out(w, shown).and_then(|p| protected(&same(p), home.as_deref()));
    // Where a `cd` led, when that is a protected folder.
    let mut here: Option<String> = None;
    for words in steps {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        // `sudo`, `env A=b`, `xargs` … start the program after them.
        let at = words.iter().position(|w| {
            !matches!(
                *w,
                "sudo"
                    | "cmd"
                    | "cmd.exe"
                    | "/c"
                    | "powershell"
                    | "powershell.exe"
                    | "pwsh"
                    | "doas"
                    | "command"
                    | "exec"
                    | "nohup"
                    | "env"
                    | "time"
                    | "then"
                    | "do"
                    | "else"
                    | "{"
                    | "("
                    | "!"
            ) && !w.starts_with('-')
                && !w.split_once('=').is_some_and(|(k, _)| {
                    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
        });
        let Some(at) = at else { continue };
        let (program, args) = (words[at], &words[at + 1..]);
        let name = program
            .trim_start_matches('(')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(program)
            .to_ascii_lowercase();
        let why = match name.trim_end_matches(".exe") {
            "cd" | "pushd" | "set-location" => {
                here = match args.iter().find(|a| !a.starts_with('-')) {
                    Some(dir) => stop(dir),
                    None => stop("~"),
                };
                None
            }
            "rm" => {
                let (recursive, paths) = rm_words(args);
                // PowerShell's `rm` takes `-Recurse` too: an `r` as well.
                recursive
                    .then(|| {
                        paths.iter().find_map(|p| match *p {
                            "*" | "." | "./" | "./*" => here.clone(),
                            p => stop(p),
                        })
                    })
                    .flatten()
            }
            "remove-item" | "ri" | "rd" | "rmdir" | "del" | "erase"
                if args.iter().any(|a| {
                    let a = a.to_ascii_lowercase();
                    a == "/s" || (a.len() > 1 && "-recurse".starts_with(&a))
                }) =>
            {
                args.iter()
                    .filter(|a| !matches!(a.to_ascii_lowercase().as_str(), "/s" | "/q" | "/f"))
                    .find_map(|a| stop(a))
            }
            "find"
                if args.contains(&"-delete")
                    || args
                        .windows(2)
                        .any(|w| w[0].starts_with("-exec") && w[1].ends_with("rm")) =>
            {
                // With a test (`-name '*.tmp'`) it isn't everything.
                let tests = args.iter().any(|a| {
                    [
                        "-name", "-iname", "-path", "-regex", "-mtime", "-newer", "-size", "-empty",
                    ]
                    .contains(a)
                });
                args.iter()
                    .take_while(|a| !a.starts_with('-'))
                    .find_map(|a| stop(a))
                    .filter(|_| !tests)
            }
            n if n.starts_with("mkfs") || matches!(n, "dd" | "shred" | "wipefs") => args
                .iter()
                .find(|a| disk_device(a) && (n != "dd" || a.starts_with("of=")))
                .map(|a| format!("{} is a disk", a.trim_start_matches("of="))),
            _ => None,
        };
        if why.is_some() {
            return why;
        }
    }
    None
}

/// The exit code with which the check at run time says no.
pub const REFUSED: i32 = 97;

/// What is said, to the agent and in a script's output.
pub fn message(why: &str) -> String {
    format!(
        "dcode-ai refuses to delete this: {why}. Nothing was deleted. If it is really meant, \
         the user does it in their own terminal."
    )
}

#[cfg(unix)]
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// The `rm` that looks before it deletes. `None` when it can't be set up
/// (then only the check before the command stands).
#[cfg(unix)]
fn install() -> Option<PathBuf> {
    let home = crate::config::home_dir()?;
    let dir = crate::config::dcode_ai_home_dir()?.join("guard");
    let real = std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|d| *d != dir)
        .map(|d| d.join("rm"))
        .find(|p| p.is_file())?;
    install_in(&dir, &std::env::current_exe().ok()?, &real, &home)
}

#[cfg(unix)]
fn install_in(dir: &Path, exe: &Path, real: &Path, home: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    // An update replaced the running program: its path comes back.
    let exe = exe
        .to_string_lossy()
        .trim_end_matches(" (deleted)")
        .to_string();
    let (exe, real, home) = (quoted(Path::new(&exe)), quoted(real), quoted(home));
    let script = format!(
        r#"#!/bin/sh
# Written by dcode-ai: first on the PATH of the agent's commands, so that no
# script deletes the home folder or a disk by accident.
for a; do
  case $a in
    --) break ;;
    --recursive | -[!-]*[rR]* | -[rR]*)
      if [ -x {exe} ]; then
        {exe} {ARG} {home} "$@"
        [ $? -eq {REFUSED} ] && exit 1
      fi
      break ;;
  esac
done
exec {real} "$@"
"#
    );
    let file = dir.join("rm");
    let current = std::fs::read_to_string(&file).is_ok_and(|s| s == script);
    if !current {
        std::fs::create_dir_all(dir).ok()?;
        let new = dir.join(format!("rm.{}", std::process::id()));
        std::fs::write(&new, script).ok()?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).ok()?;
        std::fs::rename(&new, &file).ok()?;
    }
    Some(dir.to_path_buf())
}

/// The argument with which `rm` starts dcode-ai for the check.
pub const ARG: &str = "__rm-guard";

/// The check itself (`__rm-guard <home> <rm's arguments>`): says why and
/// exits with [`REFUSED`] when the delete must not happen.
pub fn check_main() -> ! {
    let mut args = std::env::args_os().skip(2);
    let home = args.next().map(PathBuf::from);
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    if let Some(why) = rm_refused(&args, &cwd, home.as_deref()) {
        eprintln!("{}", message(&why));
        std::process::exit(REFUSED);
    }
    std::process::exit(0)
}

static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Commands get the checking `rm` from now on. For the dcode-ai program: it
/// is what `rm` starts.
pub fn enable() {
    ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// `command` with the checking `rm` first on its PATH. Set inside the
/// command: a login shell makes its own PATH before it.
#[cfg(unix)]
pub fn guarded(command: &str) -> String {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    if !ON.load(std::sync::atomic::Ordering::Relaxed) {
        return command.to_string();
    }
    match DIR.get_or_init(install) {
        Some(dir) => format!("PATH={}:\"$PATH\"; export PATH; {command}", quoted(dir)),
        None => command.to_string(),
    }
}

#[cfg(not(unix))]
pub fn guarded(command: &str) -> String {
    command.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(command: &str) -> Vec<Vec<String>> {
        command
            .split("&&")
            .map(|s| s.split_whitespace().map(str::to_string).collect())
            .collect()
    }

    #[test]
    fn whole_folders_nobody_means_are_refused() {
        let home = Some(Path::new("/home/ann"));
        for c in [
            "rm -rf ~",
            "rm -rf ~/",
            "rm -fr $HOME/*",
            "rm -rf ${HOME}",
            "rm -r /home/ann",
            "rm -rf /home/ann/app/../",
            "rm -rf /",
            "rm -rf /*",
            "rm --recursive /home",
            "rm -rf -- /usr",
            "rm -rf build ~",
            "sudo rm -rf /etc",
            "/bin/rm -rf /mnt/c",
            "cd ~ && rm -rf *",
            "cd && rm -rf .",
            "find ~ -delete",
            "find / -exec rm {} ;",
            "Remove-Item -Recurse -Force $env:USERPROFILE",
            "rd /s /q C:\\",
            "mkfs.ext4 /dev/sda1",
            "dd if=/dev/zero of=/dev/nvme0n1",
        ] {
            assert!(refuses(&steps(c), home).is_some(), "{c}");
        }
        for c in [
            "rm -rf build",
            "rm -rf ~/app/target",
            "rm -rf /tmp/x",
            "rm ~",
            "rm -rf $HOMEBREW",
            "cd ~/app && rm -rf *",
            "cd ~ && cd app && ls",
            "find ~ -name *.tmp -delete",
            "find . -delete",
            "rm -rf /var/lib/apt/lists/*",
            "dd if=/dev/sda of=disk.img",
            "mkfs.ext4 disk.img",
            "echo rm -rf /",
        ] {
            assert_eq!(refuses(&steps(c), home), None, "{c}");
        }
    }

    #[test]
    fn rm_looks_at_what_it_really_gets() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("ann");
        for d in ["app/target", "notes", ".config"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let cwd = home.join("app");
        let no = |args: &[&str]| rm_refused(args, &cwd, Some(&home));
        assert!(no(&["-rf", ".."]).is_some());
        assert!(no(&["-rf", "../"]).is_some());
        assert!(no(&["-rf", "../.."]).is_some());
        assert!(no(&["-rf", "/"]).is_some());
        assert!(no(&["-rf", "../app", "../notes"]).is_some());
        assert_eq!(no(&["-rf", "../notes"]), None);
        assert_eq!(no(&["-rf", "target", "missing"]), None);
        assert_eq!(no(&["-f", ".."]), None);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&home, cwd.join("link")).unwrap();
            assert_eq!(no(&["-rf", "link"]), None);
            assert!(no(&["-rf", "link/"]).is_some());
        }
    }

    /// The `rm` itself, with a stand-in for dcode-ai that always says no.
    #[cfg(unix)]
    #[test]
    fn the_script_asks_first_and_hands_on_the_rest() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("it's dcode");
        std::fs::write(&exe, format!("#!/bin/sh\nexit {REFUSED}\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let guard = install_in(
            &dir.path().join("guard"),
            &exe,
            Path::new("/bin/rm"),
            dir.path(),
        )
        .expect("installed");
        let rm = |args: &[&str]| {
            std::process::Command::new(guard.join("rm"))
                .args(args)
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        };
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("f"), "").unwrap();
        for recursive in ["-rf", "-fr", "-R", "--recursive"] {
            assert!(!rm(&[recursive, "d"]), "{recursive}");
        }
        assert!(dir.path().join("d").exists());
        assert!(rm(&["-f", "f"]) && !dir.path().join("f").exists());
        // dcode-ai was removed: `rm` still works.
        std::fs::remove_file(&exe).unwrap();
        assert!(rm(&["-rf", "d"]) && !dir.path().join("d").exists());
    }
}
