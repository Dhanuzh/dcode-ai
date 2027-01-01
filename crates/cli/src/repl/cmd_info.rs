//! Information views: help, status, context, cost, diff.

use super::*;

impl Repl {
    #[allow(unused_variables, unused_mut)]
    pub(super) async fn cmd_info(
        &mut self,
        input: &str,
        command: &str,
        rest: &str,
        mut parts: std::str::SplitWhitespace<'_>,
        out: ReplOutput<'_>,
    ) -> anyhow::Result<bool> {
        match command {
            "/context" if rest.trim_start().starts_with("window") => {
                let arg = rest.trim_start().trim_start_matches("window").trim();
                let setting = match arg {
                    "" => None,
                    "default" | "reset" | "config" => Some(None),
                    a => dcode_ai_common::config::WindowSetting::parse(a).map(Some),
                };
                match setting {
                    None => out.eprintln(
                        "usage: /context window full|200k|<tokens>|default — full: the model's whole window (no early compaction); a number: work within it; default: back to [memory.context]",
                    ),
                    Some(w) => {
                        let label = match &w {
                            None => "default ([memory.context])".to_string(),
                            Some(s) if s.cap().is_none() => "the model's whole window, no early compaction".to_string(),
                            Some(s) => format!("{} tokens", s.cap().unwrap_or(0)),
                        };
                        self.runtime.set_window_override(w);
                        let b = self.runtime.context_breakdown();
                        out.println(&format!(
                            "[context] window for this session: {label} — window {} · compacts at {}",
                            b.window, b.compact_at
                        ));
                    }
                }
            }
            // In the TUI, bare `/diff` (or `/diff open`) opens the full-screen diff view.
            "/diff" => {
                // Working-tree diff incl. untracked files (Codex-style), rendered
                // as a colored ```diff block. Pure git + Rust so it works the
                // same on Windows (the previous POSIX one-liner did not).
                let ws = self.runtime.workspace_root().to_path_buf();
                let tracked = tokio::process::Command::new("git")
                    .args(["--no-pager", "diff", "--no-color", "HEAD"])
                    .current_dir(&ws)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()
                    .await;
                match tracked {
                    Ok(cmd_out) => {
                        let mut diff_buf = String::from_utf8_lossy(&cmd_out.stdout).into_owned();
                        // Untracked files render as synthetic new-file hunks.
                        if let Ok(untracked) = tokio::process::Command::new("git")
                            .args(["ls-files", "--others", "--exclude-standard"])
                            .current_dir(&ws)
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .output()
                            .await
                        {
                            for f in String::from_utf8_lossy(&untracked.stdout).lines() {
                                let f = f.trim();
                                if f.is_empty() {
                                    continue;
                                }
                                let Ok(content) = std::fs::read_to_string(ws.join(f)) else {
                                    continue;
                                };
                                diff_buf.push_str(&format!(
                                    "diff --git a/{f} b/{f}\nnew file\n--- /dev/null\n+++ b/{f}\n"
                                ));
                                for line in content.lines() {
                                    diff_buf.push('+');
                                    diff_buf.push_str(line);
                                    diff_buf.push('\n');
                                }
                            }
                        }
                        let diff = diff_buf.trim();
                        if diff.is_empty() {
                            out.println("[diff] No changes in the working tree.");
                        } else {
                            // Cap very large diffs so the transcript stays usable.
                            let capped: String = if diff.lines().count() > 600 {
                                let head: String =
                                    diff.lines().take(600).collect::<Vec<_>>().join("\n");
                                format!("{head}\n… (diff truncated)")
                            } else {
                                diff.to_string()
                            };
                            out.print_markdown(&format!("```diff\n{capped}\n```"));
                        }
                    }
                    Err(e) => out.eprintln(&format!("[diff] Failed: {e}")),
                }
            }
            "/term" | "/terminal" => {
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        let msg = g.split_action(crate::tui::split::SplitAction::Term);
                        g.show_toast(msg, crate::tui::state::ToastKind::Info);
                    }
                } else {
                    out.println("[term] the terminal pane is in the full-screen terminal UI");
                }
            }
            "/split" => {
                if let ReplOutput::Tui(st) = &out {
                    match crate::tui::split::SplitAction::parse(rest) {
                        Some(a) => {
                            if let Ok(mut g) = st.lock() {
                                let msg = g.split_action(a);
                                g.show_toast(msg, crate::tui::state::ToastKind::Info);
                            }
                        }
                        None => out.println("usage: /split [right|below|next|prev|show|term|close] — panes beside the conversation (keys: Alt+\\ right, Alt+- below, Alt+T terminal, Alt+O next, Alt+A change, Alt+W close)"),
                    }
                } else {
                    out.println("[split] the split workspace is in the full-screen terminal UI");
                }
            }
            "/goals" | "/todos" => {
                // Goal tracking: recall the agent's current task plan (set via
                // the update_plan tool) even after it scrolls out of view.
                let plan = if let ReplOutput::Tui(st) = &out {
                    st.lock().ok().and_then(|g| g.current_plan.clone())
                } else {
                    None
                };
                match plan {
                    Some(p) => {
                        out.println("[goals] current task plan:");
                        for line in p.lines() {
                            out.println(&format!("  {line}"));
                        }
                    }
                    None => out.println(
                        "[goals] no active plan yet — the agent sets one via update_plan on multi-step tasks",
                    ),
                }
            }
            "/insights" => {
                let this_session = matches!(rest.trim(), "session" | "this");
                let dir = self
                    .runtime
                    .workspace_root()
                    .join(&self.runtime.config().session.history_dir);
                let sid = self.runtime.session_id().to_string();
                let insights = tokio::task::spawn_blocking(move || {
                    dcode_ai_runtime::insights::Insights::from_dir(
                        &dir,
                        this_session.then_some(sid.as_str()),
                    )
                })
                .await
                .unwrap_or_default();
                let scope = if this_session {
                    "This session"
                } else {
                    "This workspace"
                };
                let mut lines = insights.lines(scope);
                if !this_session {
                    // Cost by model and cache hits, from the usage log.
                    let history = dcode_ai_runtime::usage_log::log_path()
                        .map(|p| dcode_ai_runtime::usage_log::load(&p))
                        .unwrap_or_default();
                    lines.push(String::new());
                    lines.extend(dcode_ai_runtime::usage_log::cost_lines(
                        &history,
                        jiff::ZonedDateTime::now().date(),
                        30,
                    ));
                }
                lines.push(String::new());
                lines.push(if this_session {
                    "/insights: the whole workspace".into()
                } else {
                    "/insights session: only this one".into()
                });
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("insights", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            // ── /map ──────────────────────────────────────────────────────────
            "/map" => {
                let workspace = self.runtime.workspace_root().to_path_buf();
                let files = discover_workspace_files(&workspace);
                let tree = build_file_tree(&files);
                let n = files.len();
                out.println(&format!("[map] {n} files"));
                out.println(&tree);
            }

            // ── /feedback ─────────────────────────────────────────────────────
            "/recap" => {
                let ws = self.runtime.workspace_root().to_path_buf();
                let lines = tokio::task::spawn_blocking(move || {
                    use dcode_ai_cli::recap;
                    recap::lines(&recap::today(&ws), &recap::totals(&ws))
                })
                .await?;
                for l in lines {
                    out.println(&format!("[recap] {l}"));
                }
            }
            "/pin" | "/pins" | "/unpin" => {
                let mut pins = self.runtime.pins();
                match command {
                    "/pin" if !rest.trim().is_empty() => {
                        pins.push(rest.trim().to_string());
                        self.runtime.set_pins(&pins);
                        out.println(&format!(
                            "[pin] {} — kept word for word through compaction ({} pinned)",
                            rest.trim(),
                            pins.len()
                        ));
                    }
                    "/unpin" => match rest.trim().parse::<usize>() {
                        Ok(n) if (1..=pins.len()).contains(&n) => {
                            let gone = pins.remove(n - 1);
                            self.runtime.set_pins(&pins);
                            out.println(&format!("[pin] unpinned: {gone}"));
                        }
                        _ => out.println("usage: /unpin <n> (/pins lists them)"),
                    },
                    _ => {
                        if pins.is_empty() {
                            out.println("[pin] nothing pinned — /pin <fact> keeps it through every compaction");
                        }
                        for (i, p) in pins.iter().enumerate() {
                            out.println(&format!("[pin] {}. {p}", i + 1));
                        }
                    }
                }
            }
            "/budget" => {
                let (.., spent) = self.runtime.usage_breakdown();
                let arg = rest.trim().trim_start_matches('$');
                let fmt = |v: f64| {
                    if v < 1.0 {
                        format!("${v:.4}")
                    } else {
                        format!("${v:.2}")
                    }
                };
                match arg {
                    "" => {
                        let b = self.runtime.cost_budget();
                        if b > 0.0 {
                            out.println(&format!(
                                "[budget] {} of {} spent ({:.0}%) — /budget <usd> changes it, /budget off removes it",
                                fmt(spent), fmt(b), spent / b * 100.0
                            ));
                        } else {
                            out.println(&format!("[budget] none — {} spent so far; /budget <usd> sets one (it asks before going over)", fmt(spent)));
                        }
                    }
                    "off" | "none" | "0" => {
                        self.runtime.set_cost_budget(0.0);
                        out.println("[budget] off for this session");
                    }
                    n => match n.parse::<f64>() {
                        Ok(v) if v > 0.0 => {
                            self.runtime.set_cost_budget(v);
                            out.println(&format!(
                                "[budget] {} for this session ({} spent) — a heads-up at 80%, a question at 100%",
                                fmt(v), fmt(spent)
                            ));
                        }
                        _ => out.println("usage: /budget [<usd>|off] — e.g. /budget 5"),
                    },
                }
            }
            "/bugreport" => {
                let log = self.runtime.event_log_path();
                let model = self.runtime.model().to_string();
                match dcode_ai_cli::bugreport::write_report(&dcode_ai_cli::bugreport::Inputs {
                    workspace: self.runtime.workspace_root(),
                    session_id: self.runtime.session_id(),
                    event_log: &log,
                    model: &model,
                }) {
                    Ok(p) => {
                        out.println(&format!("[bugreport] written: {}", p.display()));
                        out.println("[bugreport] secrets are masked, but read it before sharing — then attach it to https://github.com/Dhanuzh/dcode-ai/issues/new");
                    }
                    Err(e) => out.eprintln(&format!("[bugreport] {e}")),
                }
            }
            "/feedback" => {
                use dcode_ai_cli::feedback::{self, Kind};
                let arg = rest.trim();
                let (word, note) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
                let note = note.trim();
                if word.is_empty() {
                    if let ReplOutput::Tui(st) = &out
                        && let Ok(mut g) = st.lock()
                    {
                        g.choice_prompts
                            .push_front(dcode_ai_cli::tui::menus::feedback_menu());
                        g.touch_transcript();
                        return Ok(true);
                    }
                    out.println(
                        "[feedback] /feedback bug|feature [note] — opens a prefilled GitHub issue",
                    );
                    out.println("[feedback] /feedback good|bad [note] — rates the last reply (kept on this machine)");
                    out.println("[feedback] /feedback security — report a vulnerability privately");
                    out.println("[feedback] /feedback list — your ratings so far");
                    return Ok(true);
                }
                if word == "list" {
                    let ratings = feedback::ratings_path()
                        .map(|p| feedback::load(&p))
                        .unwrap_or_default();
                    for line in feedback::summary(&ratings, 10) {
                        out.println(&format!("[feedback] {line}"));
                    }
                    return Ok(true);
                }
                let Some(kind) = Kind::parse(word) else {
                    out.eprintln("usage: /feedback [bug|feature|good|bad|security|list] [note]");
                    return Ok(true);
                };
                let model = self.runtime.model().to_string();
                match kind {
                    Kind::Good | Kind::Bad => {
                        use dcode_ai_common::message::Role;
                        let msgs = self.runtime.messages();
                        let last_text = |role: Role| {
                            msgs.iter()
                                .rev()
                                .filter(|m| m.role == role && m.tool_call_id.is_none())
                                .map(|m| m.content.to_summary_text())
                                .find(|t| !t.trim().is_empty())
                                .unwrap_or_default()
                        };
                        let reply = last_text(Role::Assistant);
                        if reply.is_empty() {
                            out.println("[feedback] no reply to rate yet");
                            return Ok(true);
                        }
                        let rating = feedback::Rating::new(
                            kind == Kind::Good,
                            self.runtime.session_id(),
                            &model,
                            note,
                            &last_text(Role::User),
                            &reply,
                        );
                        match feedback::ratings_path()
                            .ok_or_else(|| std::io::Error::other("no home folder"))
                            .and_then(|p| feedback::record(&p, &rating))
                        {
                            Ok(()) => out.println(&format!(
                                "[feedback] thanks — rated {} (kept on this machine; /feedback list)",
                                kind.word()
                            )),
                            Err(e) => out.eprintln(&format!("[feedback] couldn't save: {e}")),
                        }
                    }
                    Kind::Bug | Kind::Feature | Kind::Security => {
                        if kind == Kind::Bug {
                            let log = self.runtime.event_log_path();
                            match dcode_ai_cli::bugreport::write_report(
                                &dcode_ai_cli::bugreport::Inputs {
                                    workspace: self.runtime.workspace_root(),
                                    session_id: self.runtime.session_id(),
                                    event_log: &log,
                                    model: &model,
                                },
                            ) {
                                Ok(p) => out.println(&format!(
                                    "[feedback] report written (secrets masked — read it, then attach it to the issue): {}",
                                    p.display()
                                )),
                                Err(e) => out.eprintln(&format!("[feedback] no report file: {e}")),
                            }
                        }
                        if kind == Kind::Security {
                            out.println("[feedback] please don't open a public issue for a vulnerability — use the private form:");
                        }
                        let info = feedback::EnvInfo::current(&model);
                        if let Some(url) = feedback::report_url(kind, note, &info) {
                            // Over SSH there is no browser here: show the
                            // whole (long) link only then.
                            let remote = std::env::var_os("SSH_CONNECTION").is_some();
                            if !remote && dcode_ai_cli::tui::app::open_link_in_system(&url).is_ok()
                            {
                                out.println("[feedback] opened in your browser — nothing is sent until you submit it there");
                            } else {
                                out.println("[feedback] open this link — nothing is sent until you submit it there:");
                                out.println(&format!("  {url}"));
                            }
                        }
                    }
                }
            }

            _ => {}
        }
        Ok(true)
    }
}
