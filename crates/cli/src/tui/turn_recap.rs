//! The line that ends a turn: how long it took, what it changed, and whether
//! the tests it ran passed.
//!
//! It says only what the turn's own tool calls show. "No files changed" needs
//! a turn where nothing ran that could have changed one, and "tests passed" a
//! command whose exit status is the test runner's.

use std::collections::BTreeSet;
use std::time::Duration;

use crate::tui::render::tool_detail::{diff_change_counts, tool_input_path};
use crate::tui::state::DisplayBlock;

/// How the turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Done,
    Stopped,
    Failed,
}

/// What a turn's tool calls did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TurnWork {
    pub files: usize,
    pub adds: usize,
    pub dels: usize,
    /// Something ran that may have changed files in ways not counted here (a
    /// shell command, a sub-agent, an MCP tool).
    pub maybe_more: bool,
    /// The last test run: did it pass?
    pub tests: Option<bool>,
}

/// Tools that only look.
pub(crate) fn only_reads(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "list_directory"
            | "search"
            | "search_code"
            | "code_intel"
            | "code_intel_tool"
            | "git_status"
            | "git_diff"
            | "fetch_url"
            | "web_search"
            | "tool_search"
            | "inspect_binary"
            | "update_plan"
            | "ask_question"
            | "invalid_tool_call"
    )
}

impl TurnWork {
    pub fn of(blocks: &[DisplayBlock]) -> Self {
        let mut work = Self::default();
        let mut files = BTreeSet::new();
        for b in blocks {
            let DisplayBlock::ToolDone {
                name,
                input,
                ok,
                detail,
                ..
            } = b
            else {
                continue;
            };
            let family = crate::tool_ui::metadata(name).family;
            if family == "edit" {
                if !*ok {
                    continue;
                }
                let (a, d) = match detail
                    .lines()
                    .position(|l| l.starts_with("@@ ") || l.starts_with("--- "))
                {
                    Some(at) => {
                        let diff: Vec<&str> = detail.lines().skip(at).collect();
                        diff_change_counts(&diff.join("\n"))
                    }
                    None => (0, 0),
                };
                work.adds += a;
                work.dels += d;
                match tool_input_path(name, input) {
                    Some(p) => {
                        files.insert(p);
                    }
                    // A patch names its files in the diff.
                    None => {
                        let named: Vec<String> = detail
                            .lines()
                            .filter_map(|l| l.strip_prefix("+++ "))
                            .map(|p| p.trim_start_matches("b/").trim().to_string())
                            .collect();
                        work.maybe_more |= named.is_empty();
                        files.extend(named);
                    }
                }
                continue;
            }
            if family == "shell" || name == "run_validation" {
                work.maybe_more = true;
                let command = serde_json::from_str::<serde_json::Value>(input)
                    .ok()
                    .and_then(|v| v["command"].as_str().map(str::to_string));
                let Some(c) = command.filter(|_| name != "run_background") else {
                    continue;
                };
                // The runner itself missing says nothing about the tests.
                let moved = detail.starts_with("The user moved this command");
                let ran =
                    !moved && !detail.contains("not found") && !detail.contains("No module named");
                if is_plain_test_run(&c) {
                    work.tests = (ran || (*ok && !moved)).then_some(*ok);
                } else if TEST_WORDS.iter().any(|w| c.contains(w)) {
                    // Tests ran again in a way that can't be judged here, so
                    // an earlier result may be out of date.
                    work.tests = None;
                }
                continue;
            }
            work.maybe_more |= !only_reads(name);
        }
        work.files = files.len();
        work
    }
}

const TEST_WORDS: [&str; 7] = [
    "test", "jest", "vitest", "rspec", "phpunit", "nextest", "check",
];

/// Whether `command` is one test run and nothing else, so its exit status is
/// the tests' own: `cd x && cargo test`, not `cargo test | tail` or
/// `npm test; echo done`.
fn is_plain_test_run(command: &str) -> bool {
    let c = command.trim();
    if c.contains(['|', ';', '\n', '`']) || c.contains("$(") {
        return false;
    }
    let c = match c.split_once("&&") {
        Some((cd, rest)) if cd.trim_start().starts_with("cd ") => rest.trim(),
        Some(_) => return false,
        None => c,
    };
    // `&&` again, or `&` at the end: not only the tests.
    if c.replace("2>&1", "").contains('&') {
        return false;
    }
    let words: Vec<&str> = c
        .split_whitespace()
        // `RUST_LOG=debug cargo test`
        .skip_while(|w| w.contains('=') && !w.starts_with('-'))
        .collect();
    if words
        .iter()
        .any(|w| matches!(*w, "--no-run" | "--help" | "--list" | "--collect-only"))
    {
        return false;
    }
    matches!(
        words.as_slice(),
        ["cargo", "test" | "nextest", ..]
            | ["go", "test", ..]
            | ["pytest" | "jest" | "vitest" | "rspec" | "phpunit", ..]
            | ["python" | "python3", "-m", "pytest" | "unittest", ..]
            | [
                "npx" | "bunx" | "pnpm" | "yarn",
                "jest" | "vitest" | "test",
                ..,
            ]
            | [
                "npm"
                    | "bun"
                    | "deno"
                    | "dotnet"
                    | "mix"
                    | "swift"
                    | "make"
                    | "gradle"
                    | "./gradlew"
                    | "mvn",
                "test",
                ..,
            ]
            | ["npm" | "pnpm" | "yarn", "run", "test", ..]
    )
}

/// The recap, or `None` for a quick turn with nothing to say. A second line
/// says how to look at the changes and how to take them back.
pub fn turn_recap(
    end: TurnEnd,
    elapsed: Duration,
    shells: usize,
    tokens: u64,
    work: &TurnWork,
) -> Option<String> {
    let secs = elapsed.as_secs();
    if secs < 5 && shells == 0 && work.files == 0 {
        return None;
    }
    let took = if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    let mut parts = vec![match end {
        TurnEnd::Done => format!("Done in {took}"),
        TurnEnd::Stopped => format!("Stopped after {took}"),
        TurnEnd::Failed => format!("Failed after {took}"),
    }];
    if work.files > 0 {
        let mut s = format!(
            "{} file{} changed",
            work.files,
            if work.files == 1 { "" } else { "s" }
        );
        if work.adds > 0 {
            s.push_str(&format!(" +{}", work.adds));
        }
        if work.dels > 0 {
            s.push_str(&format!(" −{}", work.dels));
        }
        parts.push(s);
    } else if !work.maybe_more {
        parts.push("no files changed".into());
    }
    match work.tests {
        Some(true) => parts.push("tests passed".into()),
        Some(false) => parts.push("tests failed".into()),
        None => {}
    }
    // What the turn cost, so heavy turns are visible.
    if tokens >= 1_000 {
        parts.push(format!("{:.1}k tokens", tokens as f64 / 1_000.0));
    } else if tokens > 0 {
        parts.push(format!("{tokens} tokens"));
    }
    match shells {
        0 => {}
        1 => parts.push("1 shell still running".into()),
        n => parts.push(format!("{n} shells still running")),
    }
    let mut text = parts.join(" · ");
    if work.files > 0 {
        text.push_str("\n/diff to review · Esc Esc to undo");
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(name: &str, input: &str, ok: bool, detail: &str) -> DisplayBlock {
        DisplayBlock::ToolDone {
            name: name.into(),
            call_id: "c".into(),
            input: input.into(),
            ok,
            detail: detail.into(),
        }
    }

    fn sh(cmd: &str, ok: bool) -> DisplayBlock {
        done(
            "execute_bash",
            &serde_json::json!({ "command": cmd }).to_string(),
            ok,
            "",
        )
    }

    #[test]
    fn counts_files_once_and_adds_up_their_lines() {
        let diff = "Edited a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,2 @@\n-x\n+y\n+z";
        let work = TurnWork::of(&[
            done("read_file", r#"{"path":"b.rs"}"#, true, "x"),
            done("edit_file", r#"{"path":"a.rs"}"#, true, diff),
            done("edit_file", r#"{"path":"a.rs"}"#, true, diff),
            done("edit_file", r#"{"path":"no.rs"}"#, false, "no match"),
        ]);
        assert_eq!((work.files, work.adds, work.dels), (1, 4, 2));
        assert!(!work.maybe_more);
        let text = turn_recap(TurnEnd::Done, Duration::from_secs(224), 0, 0, &work).unwrap();
        assert_eq!(
            text,
            "Done in 3m 44s · 1 file changed +4 −2\n/diff to review · Esc Esc to undo"
        );
    }

    #[test]
    fn says_nothing_changed_only_when_that_is_sure() {
        let ten = Duration::from_secs(10);
        let read = TurnWork::of(&[done("read_file", "{}", true, "x")]);
        assert_eq!(
            turn_recap(TurnEnd::Done, ten, 0, 48_300, &read).unwrap(),
            "Done in 10s · no files changed · 48.3k tokens"
        );
        for b in [
            sh("sed -i s/a/b/ x", true),
            done("spawn_subagent", "{}", true, ""),
            done("mcp__x__y", "{}", true, ""),
            done("delete_path", "{}", true, ""),
        ] {
            let text = turn_recap(TurnEnd::Done, ten, 0, 0, &TurnWork::of(&[b])).unwrap();
            assert_eq!(text, "Done in 10s");
        }
    }

    #[test]
    fn tests_count_only_when_the_exit_status_is_theirs() {
        for c in [
            "cargo test",
            "cd app && npm test",
            "RUST_LOG=x cargo test -p a 2>&1",
            "python3 -m pytest -q",
        ] {
            assert_eq!(TurnWork::of(&[sh(c, true)]).tests, Some(true), "{c}");
            assert_eq!(TurnWork::of(&[sh(c, false)]).tests, Some(false), "{c}");
        }
        for c in [
            "cargo test | tail -5",
            "cargo test; echo ok",
            "cargo test || true",
            "cargo test --no-run",
            "cargo build && cargo test",
            "cargo test &",
            "grep 'cargo test' README.md",
        ] {
            assert_eq!(TurnWork::of(&[sh(c, true)]).tests, None, "{c}");
        }
        // The runner is missing, or a later run can't be judged: no claim.
        let w = TurnWork::of(&[done(
            "run_validation",
            r#"{"command":"pytest -q"}"#,
            false,
            "sh: line 1: pytest: command not found",
        )]);
        assert_eq!(w.tests, None);
        let w = TurnWork::of(&[
            sh("cargo test", false),
            sh("cargo test 2>&1 | tail -3", true),
        ]);
        assert_eq!(w.tests, None);
        // The last run is the one that counts.
        let w = TurnWork::of(&[sh("go test ./...", false), sh("go test ./...", true)]);
        assert_eq!(w.tests, Some(true));
    }

    #[test]
    fn quick_turns_say_nothing_and_stopped_ones_are_not_done() {
        let none = TurnWork::default();
        let s = Duration::from_secs;
        assert_eq!(turn_recap(TurnEnd::Done, s(2), 0, 0, &none), None);
        assert!(
            turn_recap(TurnEnd::Done, s(1), 2, 0, &none)
                .unwrap()
                .contains("2 shells still running")
        );
        assert!(
            turn_recap(TurnEnd::Stopped, s(9), 0, 0, &none)
                .unwrap()
                .starts_with("Stopped after 9s")
        );
    }
}
