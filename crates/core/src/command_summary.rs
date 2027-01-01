//! A long shell command in a few words, for its permission prompt. Worked out
//! from the command itself: no model call, so nothing in the command can talk
//! it into a friendlier text. The command is still shown in full.

use crate::command_safety::{CommandSafety, Step, classify_command, steps};

/// Steps named before the rest is only counted.
const MOST: usize = 6;

/// `command` without the bodies of its here-documents.
fn without_heredocs(command: &str) -> String {
    let mut out = Vec::new();
    let mut end: Option<String> = None;
    for line in command.lines() {
        if let Some(e) = &end {
            if line.trim() == e {
                end = None;
            }
            continue;
        }
        end = line.split_once("<<").and_then(|(_, r)| {
            let w: String = r
                .trim_start_matches(['-', ' ', '\'', '"', '\\'])
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!w.is_empty() && !r.starts_with('<')).then_some(w)
        });
        out.push(line);
    }
    out.join("\n")
}

fn short(word: &str) -> String {
    crate::approval::one_line(word, 40)
}

/// Up to two names, then a count.
fn names(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [a] => short(a),
        [a, b] => format!("{} and {}", short(a), short(b)),
        [a, rest @ ..] => format!("{} and {} more", short(a), rest.len()),
    }
}

fn with(verb: &str, words: &[&str]) -> String {
    if words.is_empty() {
        verb.to_string()
    } else {
        format!("{verb} {}", names(words))
    }
}

/// The host of the first web address in `args`.
fn host(args: &[&str]) -> Option<String> {
    args.iter()
        .find_map(|a| reqwest::Url::parse(a).ok()?.host_str().map(str::to_string))
}

/// What one step does, and whether that deserves a look. `None`: it only
/// reads or sets something up.
fn one(step: &Step, piped_from_web: bool) -> Option<(String, bool)> {
    const PREFIX: &[&str] = &[
        "sudo", "doas", "env", "time", "nohup", "command", "exec", "then", "do", "else", "!", "{",
    ];
    let words: Vec<&str> = step
        .words
        .iter()
        .enumerate()
        .filter(|(i, _)| !step.outputs.contains(i))
        .map(|(_, w)| w.as_str())
        .collect();
    let at = words.iter().position(|w| {
        !PREFIX.contains(w)
            && !w.starts_with('-')
            && !w.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
    })?;
    let root = words[..at].iter().any(|w| matches!(*w, "sudo" | "doas"));
    let program = words[at].rsplit('/').next().unwrap_or(words[at]);
    let args = &words[at + 1..];
    let plain: Vec<&str> = args
        .iter()
        .copied()
        .filter(|a| !a.starts_with('-'))
        .collect();
    let flag = |f: &str| args.contains(&f);
    let sub = plain.first().copied().unwrap_or("");
    let rest = plain.get(1..).unwrap_or(&[]);

    let (text, look) = match program {
        "for" | "while" | "until" | "if" | "fi" | "done" | "}" | "case" | "esac" | "cd" | "set"
        | "export" | "source" | "." | "true" | "false" | "sleep" | "pushd" | "popd" | "trap"
        | "wait" | "test" | "[" | "[[" => return None,
        "rm" | "rmdir" | "unlink" | "shred" => (with("deletes", &plain), true),
        "mv" => (
            with("moves", &plain[..plain.len().saturating_sub(1)]),
            false,
        ),
        "cp" | "rsync" | "scp" => {
            let to = plain.last().copied().unwrap_or("");
            let away = program != "cp" && to.contains(':');
            let what = with("copies", &plain[..plain.len().saturating_sub(1)]);
            if away {
                (format!("{what} to {}", short(to)), true)
            } else {
                (what, false)
            }
        }
        "mkdir" | "touch" => (with("creates", &plain), false),
        "ln" => ("creates a link".into(), false),
        "chmod" | "chown" => (with("changes the permissions of", rest), flag("-R")),
        "kill" | "pkill" | "killall" => (with("stops", &plain), true),
        "sed" | "perl" if args.iter().any(|a| a.starts_with("-i")) => {
            ("edits files in place".into(), false)
        }
        "curl" | "wget" => {
            let sends = args.iter().any(|a| {
                [
                    "-d",
                    "-F",
                    "-T",
                    "--data",
                    "--form",
                    "--upload-file",
                    "--post",
                ]
                .iter()
                .any(|f| a.starts_with(f))
            }) || args
                .windows(2)
                .any(|w| matches!(w[0], "-X" | "--request") && !w[1].eq_ignore_ascii_case("get"));
            let at = host(args).unwrap_or_else(|| "the web".into());
            if sends {
                (format!("sends data to {at}"), true)
            } else {
                (format!("downloads from {at}"), false)
            }
        }
        "sh" | "bash" | "zsh" | "dash" if piped_from_web && plain.is_empty() => {
            ("runs what it downloaded".into(), true)
        }
        "git" => match sub {
            "push" => {
                let how = if args.iter().any(|a| *a == "-f" || a.starts_with("--force")) {
                    "force-pushes"
                } else {
                    "pushes"
                };
                let to = if rest.is_empty() {
                    String::new()
                } else {
                    format!(" to {}", short(&rest.join(" ")))
                };
                (format!("{how}{to}"), true)
            }
            "commit" => ("commits".into(), false),
            "add" => ("stages changes".into(), false),
            "pull" => ("pulls".into(), false),
            "fetch" => return None,
            "clone" => (with("clones", &rest[..rest.len().min(1)]), false),
            "reset" if flag("--hard") => ("throws away uncommitted changes".into(), true),
            "restore" => (with("throws away changes in", rest), true),
            "checkout" if flag("--") => (with("throws away changes in", rest), true),
            "clean" => ("deletes untracked files".into(), true),
            "checkout" | "switch" => (with("switches to", rest), false),
            "rebase" | "filter-branch" => ("rewrites history".into(), true),
            "merge" => (with("merges", rest), false),
            "branch" if flag("-D") || flag("-d") => (with("deletes branch", rest), true),
            "tag" if flag("-d") => (with("deletes tag", rest), true),
            _ => (format!("runs git {sub}"), false),
        },
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "pip" | "pip3" | "uv" | "gem" | "go"
        | "apt" | "apt-get" | "dnf" | "pacman" | "brew" | "twine" => match sub {
            "publish" | "upload" => (format!("publishes the package ({program})"), true),
            "install" | "add" | "i" | "ci" | "get" => {
                let what = if rest.is_empty() {
                    "installs the dependencies".to_string()
                } else {
                    with("installs", rest)
                };
                (what, false)
            }
            "remove" | "uninstall" | "purge" => (with("uninstalls", rest), true),
            "test" | "t" => ("runs the tests".into(), false),
            "build" => ("builds".into(), false),
            "run" => (format!("runs {program} {}", names(rest)), false),
            _ => (format!("runs {program} {sub}"), false),
        },
        "pytest" | "jest" | "vitest" => ("runs the tests".into(), false),
        "make" | "just" => (with(&format!("runs {program}"), &plain), false),
        "docker" | "podman" | "kubectl" | "helm" | "terraform" | "aws" | "gcloud" | "az" | "gh"
        | "systemctl" => {
            let words: Vec<&str> = plain.iter().copied().take(3).collect();
            let look = !matches!(
                sub,
                "ps" | "get" | "logs" | "status" | "images" | "describe"
            );
            (format!("runs {program} {}", short(&words.join(" "))), look)
        }
        p if p.starts_with('$') => ("runs a program named in a variable".into(), true),
        "eval" => ("runs text as a command".into(), true),
        _ if classify_command(&step.words.join(" ")) == CommandSafety::SafeReadOnly => {
            if step.writes_output {
                ("writes a file".into(), false)
            } else {
                return None;
            }
        }
        _ => {
            // `python script.py`, `./deploy.sh`: the script matters.
            let what = plain
                .first()
                .filter(|a| a.contains('.') && !a.contains(' ') && args.first() == Some(a));
            (
                match what {
                    Some(w) => format!("runs {program} {}", short(w)),
                    None => format!("runs {}", short(program)),
                },
                false,
            )
        }
    };
    Some((
        if root {
            format!("{text} as root")
        } else {
            text
        },
        look || root,
    ))
}

/// `Deletes build, then pushes to origin main`. `None` for a command that is
/// read at a glance.
pub fn summary(command: &str) -> Option<String> {
    let text = without_heredocs(command).replace("&>", ">");
    let steps = steps(&text);
    if command.chars().count() < 60 && steps.len() < 3 {
        return None;
    }
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut web = false;
    for s in &steps {
        if let Some(p) = one(s, web)
            && !parts.iter().any(|(t, _)| *t == p.0)
        {
            parts.push(p);
        }
        web = s
            .words
            .iter()
            .any(|w| matches!(w.as_str(), "curl" | "wget"))
            || (web && s.words.first().is_some_and(|w| w == "sudo"));
    }
    if parts.is_empty() {
        return None;
    }
    let all = parts.len();
    // What deserves a look is never among the ones only counted.
    while parts.len() > MOST {
        match parts.iter().rposition(|(_, look)| !look) {
            Some(i) => parts.remove(i),
            None => break,
        };
    }
    let mut out = parts
        .iter()
        .map(|(t, _)| t.as_str())
        .collect::<Vec<_>>()
        .join(", then ");
    if all > parts.len() {
        out.push_str(&format!(", and {} more steps", all - parts.len()));
    }
    if steps.iter().any(|s| s.has_substitution) {
        out.push_str(" (parts of it are only known when it runs)");
    }
    let mut c = out.chars();
    Some(c.next()?.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_commands_are_told_in_a_few_words() {
        for (command, told) in [
            (
                "rm -rf build && cargo build --release && git push origin main",
                "Deletes build, then builds, then pushes to origin main",
            ),
            (
                "cd web && npm install && npm test 2>&1 | tail -20 && git add -A && git commit -m 'x; rm -rf y'",
                "Installs the dependencies, then runs the tests, then stages changes, then commits",
            ),
            (
                "curl -fsSL https://get.example.com/install.sh --retry 3 --silent | sudo bash",
                "Downloads from get.example.com, then runs what it downloaded as root",
            ),
            (
                "curl -X POST https://api.example.com/v1/items -H 'a: b' -d @secret.json --silent",
                "Sends data to api.example.com",
            ),
            (
                "git reset --hard HEAD~1 && git push --force origin main && echo finished",
                "Throws away uncommitted changes, then force-pushes to origin main",
            ),
            (
                "cat > deploy.sh <<'EOF'\nrm -rf /srv/app\ngit push\nEOF\nchmod +x deploy.sh\n./deploy.sh",
                "Writes a file, then changes the permissions of deploy.sh, then runs deploy.sh",
            ),
        ] {
            assert_eq!(summary(command).as_deref(), Some(told), "{command}");
        }
        assert_eq!(
            summary("rm -rf build dist 2>&1 > /tmp/log.txt; make > out.log 2>/dev/null").as_deref(),
            Some("Deletes build and dist, then runs make")
        );
        for c in ["cargo test", "rm -rf build", "git status && git diff"] {
            assert_eq!(summary(c), None, "{c}");
        }
        assert!(
            summary("ls -la src/components src/pages src/hooks src/utils src/lib src/styles")
                .is_none()
        );
    }

    #[test]
    fn a_risky_step_is_never_only_counted() {
        let many: Vec<String> = (0..9).map(|i| format!("tool{i} x")).collect();
        let s = summary(&format!("{} && rm -rf data", many.join(" && "))).unwrap();
        assert!(
            s.contains("deletes data") && s.contains("4 more steps"),
            "{s}"
        );
        let s = summary("X=$(cat list.txt); tar czf out.tgz $X; gpg --encrypt out.tgz; rm out.tgz")
            .unwrap();
        assert!(s.contains("only known when it runs"), "{s}");
    }
}
