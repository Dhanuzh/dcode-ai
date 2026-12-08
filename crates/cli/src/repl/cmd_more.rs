//! Commands from Claude Code's set: `/focus` (`/brief`), `/color`,
//! `/subtask`, `/advisor`, `/autofix-pr`, `/auto-mode-setup`,
//! `/team-onboarding`, `/skill-doctor`.

use super::*;

/// `/subtask`: a background sub-agent with the whole conversation.
pub(crate) const SUBTASK_PROMPT: &str = "Hand the task below to a background sub-agent and don't do it yourself: call `spawn_subagent` with `fork: true` (it gets this whole conversation), `run_in_background: true`, and the task written out so it stands on its own (what to do, where, what done looks like). Then say in one line that it started and end your turn — its result comes back as a notification; when it does, tell me what it found or changed.

The task: ";

/// `/autofix-pr`: what each run of the loop does.
pub(crate) fn autofix_pr_prompt(pr: Option<&str>) -> String {
    let which = match pr {
        Some(n) => format!("pull request #{n}"),
        None => "the pull request of the current branch".into(),
    };
    format!(
        "Look after {which} until it's green and its review comments are answered.
1. `gh pr view {n} --json number,title,headRefName,state,mergeable,reviewDecision` and `gh pr checks {n}`. If it is merged or closed, or there is none, say so and end with `loop done`.
2. A failing check: read its log (`gh run view <id> --log-failed`), find the cause, fix it in the code, run the same check locally when you can.
3. Review comments not answered yet (`gh api repos/{{owner}}/{{repo}}/pulls/<n>/comments`, and `gh pr view {n} --comments`): make the change asked for when it is right; when it isn't, reply on the thread saying why. Don't resolve threads others opened.
4. A conflict with the base branch: merge the base in and fix the conflict.
5. Commit what you changed with a short message and push to the PR's branch. Never force-push, never merge the PR, never touch other branches.
End with `next check: <duration>` (a few minutes while checks run, longer when waiting on reviewers), or `loop done` when every check passes and nothing is left to answer.",
        n = pr.unwrap_or("")
    )
}

/// `/auto-mode-setup`: rules that let auto mode run without asking.
pub(crate) const AUTO_MODE_SETUP_PROMPT: &str = "Set up permission rules for this project so auto mode can work without asking for routine things. Look at the project first (build files, package manifests, scripts, Makefile/justfile, CI config, README) to learn the commands used here: build, test, lint, format, run, and the git commands work needs. Find what must stay protected: secrets and credentials (.env*, keys, *.pem, cloud config), deploy and release commands, anything that publishes, deletes data or touches production.
Then propose a `[permissions]` block for `.dcode.toml`: `allow` rules for the safe routine commands (shell rules look like `bash(cargo test*)`, tool rules like `edit_file(src/**)`), `deny` rules for the secrets and dangerous commands, `ask` rules for things that need a person (deploys, pushes, publishing). Show it with one line of reason per rule, and ask me with `ask_question` whether to write it (Write it / Change something / Don't). Only on yes, merge it into `.dcode.toml` (keep what is there; add to existing lists without duplicates) and say that `/permissions` shows the result.

Project notes: ";

/// `/team-onboarding`: a guide for teammates from how this project is used.
pub(crate) const TEAM_ONBOARDING_PROMPT: &str = "Write an onboarding guide for teammates starting to use dcode-ai on this project, saved as `docs/dcode-ai-onboarding.md`. Base it on what is really set up and used here, not on general advice:
- usage: the summary below (tools used most, slow or failing ones);
- project config: `.dcode.toml` (permissions, model, hooks), `.mcp.json`, `AGENTS.md` / `CLAUDE.md`, `.dcode-ai/commands/`, `.dcode-ai/skills/` and `.claude/skills/`, `.dcode-ai/agents/` and `.claude/agents/`, the hooks;
- the project itself: how to build, test and run it.
Sections: what dcode-ai does here and how to start it; the project's own commands, skills and agents with when to use each; the permission rules and why; hooks and MCP servers; workflows that work well (from the usage); pitfalls. Short, concrete, with the exact commands. Show me the outline before writing if the project has none of this set up.

Usage summary:
";

/// A colour for `/color`: a name (`red`, `light-blue`, …) or `#rrggbb`.
pub(crate) fn parse_color(s: &str) -> Option<ratatui::style::Color> {
    use ratatui::style::Color;
    let s = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
    {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    }
    Some(match s.as_str() {
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" | "purple" => Color::Magenta,
        "cyan" => Color::Cyan,
        "white" => Color::White,
        "gray" | "grey" => Color::Gray,
        "light-red" | "pink" => Color::LightRed,
        "light-green" => Color::LightGreen,
        "light-yellow" => Color::LightYellow,
        "light-blue" => Color::LightBlue,
        "light-magenta" => Color::LightMagenta,
        "light-cyan" => Color::LightCyan,
        "orange" => Color::Rgb(0xd7, 0x77, 0x57),
        _ => return None,
    })
}

/// How often each skill was loaded, from `invoke_skill` calls in the
/// event logs under `sessions_dir`.
pub(crate) fn skill_uses(sessions_dir: &std::path::Path) -> std::collections::HashMap<String, u32> {
    let mut uses = std::collections::HashMap::new();
    let Ok(dir) = std::fs::read_dir(sessions_dir) else {
        return uses;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if !path.to_string_lossy().ends_with(".events.jsonl") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        count_skill_uses(&text, &mut uses);
    }
    uses
}

fn count_skill_uses(log: &str, uses: &mut std::collections::HashMap<String, u32>) {
    for line in log.lines() {
        if !line.contains("\"invoke_skill\"") || !line.contains("ToolCallStarted") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let found = find_key(&v, "skill_name").and_then(|s| s.as_str().map(str::to_string));
        if let Some(name) = found {
            *uses.entry(name).or_default() += 1;
        }
    }
}

fn find_key<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match v {
        serde_json::Value::Object(m) => m
            .get(key)
            .or_else(|| m.values().find_map(|x| find_key(x, key))),
        serde_json::Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

impl Repl {
    pub(super) async fn cmd_more(
        &mut self,
        command: &str,
        rest: &str,
        out: ReplOutput<'_>,
    ) -> anyhow::Result<bool> {
        let say = |out: &ReplOutput<'_>, s: String| match out {
            ReplOutput::Tui(st) => {
                if let Ok(mut g) = st.lock() {
                    g.push_block(DisplayBlock::System(s));
                    g.touch_transcript();
                }
            }
            _ => out.println(&s),
        };
        match command {
            "/focus" | "/brief" => {
                let ReplOutput::Tui(st) = &out else {
                    out.eprintln("/focus needs the interactive TUI");
                    return Ok(true);
                };
                if let Ok(mut g) = st.lock() {
                    g.focus_view = match rest.trim() {
                        "on" => true,
                        "off" => false,
                        _ => !g.focus_view,
                    };
                    let on = g.focus_view;
                    g.flushed_block_count = 0;
                    g.request_clear = true;
                    g.push_block(DisplayBlock::System(if on {
                        "Focus: your prompts and the replies only · /focus shows everything again"
                            .into()
                    } else {
                        "Focus off: tool calls, thinking and notes are shown".into()
                    }));
                    g.touch_transcript();
                }
            }
            "/motion" => {
                let on = match rest.trim() {
                    "on" => true,
                    "off" => false,
                    _ => crate::tui::motion::reduced(),
                };
                crate::tui::motion::set_reduced(!on);
                say(
                    &out,
                    if on {
                        "Animations on: spinners, and replies line by line".into()
                    } else {
                        "Animations off (reduced motion): still markers, replies shown at once · keep it with [ui] animations = false".into()
                    },
                );
            }
            "/color" => {
                let ReplOutput::Tui(st) = &out else {
                    out.eprintln("/color needs the interactive TUI");
                    return Ok(true);
                };
                let arg = rest.trim();
                let line = match arg {
                    "" => "usage: /color <red|green|blue|cyan|magenta|yellow|orange|pink|gray|#rrggbb|off> — the prompt box border for this session".to_string(),
                    "off" | "default" | "reset" => {
                        if let Ok(mut g) = st.lock() {
                            g.prompt_color = None;
                        }
                        "Prompt colour back to the theme's".into()
                    }
                    name => match parse_color(name) {
                        Some(c) => {
                            if let Ok(mut g) = st.lock() {
                                g.prompt_color = Some(c);
                            }
                            format!("Prompt colour: {name}")
                        }
                        None => format!("Unknown colour “{name}” — a name (red, light-blue, orange…) or #rrggbb"),
                    },
                };
                say(&out, line);
            }
            "/subtask" => {
                if rest.trim().is_empty() {
                    out.println("usage: /subtask <task> — a background agent with this conversation does it; you keep working");
                    return Ok(true);
                }
                self.run_preset(SUBTASK_PROMPT, rest, out).await?;
            }
            "/advisor" => {
                let arg = rest.trim();
                let line = match arg {
                    "" => match &self.runtime.config().model.advisor_model {
                        Some(m) => format!("Advisor: {m} · /advisor off turns it off"),
                        None => "No advisor. /advisor <model> (e.g. opus) lets the agent ask a stronger model for advice at hard moments.".into(),
                    },
                    "off" | "none" => {
                        self.runtime.config_mut().model.advisor_model = None;
                        self.runtime.refresh_system_prompt();
                        "Advisor off".into()
                    }
                    model => {
                        self.runtime.config_mut().model.advisor_model = Some(model.to_string());
                        self.runtime.refresh_system_prompt();
                        format!(
                            "Advisor: {model} for this session — the agent asks it before big or hard-to-undo changes and when stuck. Keep it with `advisor_model = \"{model}\"` under [model] in config."
                        )
                    }
                };
                say(&out, line);
            }
            "/autofix-pr" => {
                let arg = rest.trim().trim_start_matches('#');
                if matches!(arg, "stop" | "off") {
                    return self.cmd_more_loop_stop(&out);
                }
                let ReplOutput::Tui(_) = &out else {
                    out.eprintln("/autofix-pr needs the interactive TUI");
                    return Ok(true);
                };
                let pr = (!arg.is_empty()).then_some(arg);
                if pr.is_some_and(|n| n.parse::<u64>().is_err()) {
                    say(&out, "usage: /autofix-pr [number|stop]".into());
                    return Ok(true);
                }
                self.loop_task = Some(dcode_ai_cli::loop_task::LoopTask::new(
                    autofix_pr_prompt(pr),
                    None,
                ));
                say(
                    &out,
                    format!(
                        "↻ watching {} — fixes failing checks and review comments, pushes, stops when green · /autofix-pr stop",
                        pr.map(|n| format!("PR #{n}"))
                            .unwrap_or_else(|| "this branch's PR".into())
                    ),
                );
            }
            "/auto-mode-setup" => {
                let notes = if rest.trim().is_empty() {
                    "(none)"
                } else {
                    rest
                };
                self.run_preset(AUTO_MODE_SETUP_PROMPT, notes, out).await?;
            }
            "/team-onboarding" => {
                let sessions = self.runtime.workspace_root().join(".dcode-ai/sessions");
                let summary = dcode_ai_runtime::insights::Insights::from_dir(&sessions, None)
                    .lines("this workspace")
                    .join("\n");
                let summary = if summary.trim().is_empty() {
                    "(no sessions yet)".to_string()
                } else {
                    summary
                };
                self.run_preset(TEAM_ONBOARDING_PROMPT, &summary, out)
                    .await?;
            }
            "/skill-doctor" => {
                let skills = SkillCatalog::discover(
                    self.runtime.workspace_root(),
                    &self.runtime.config().harness.skill_directories,
                )
                .map_err(anyhow::Error::msg)?;
                let uses = skill_uses(&self.runtime.workspace_root().join(".dcode-ai/sessions"));
                let mut lines = Vec::new();
                let model_skills: Vec<_> = skills
                    .iter()
                    .filter(|s| s.source != dcode_ai_core::skills::SkillSource::CommandFile)
                    .collect();
                let total: usize = model_skills.iter().map(|s| s.prompt_line(250).len()).sum();
                lines.push(format!(
                    "{} skill{} in every prompt, ~{} tokens · uses from this workspace's sessions",
                    model_skills.len(),
                    if model_skills.len() == 1 { "" } else { "s" },
                    total / 4
                ));
                lines.push(String::new());
                let mut rows: Vec<_> = model_skills
                    .iter()
                    .map(|s| {
                        let n = uses
                            .get(&s.name)
                            .or_else(|| uses.get(&s.command))
                            .copied()
                            .unwrap_or(0);
                        (n, s)
                    })
                    .collect();
                rows.sort_by_key(|(n, s)| (std::cmp::Reverse(*n), s.command.clone()));
                for (n, s) in &rows {
                    let desc = s.description.as_deref().unwrap_or("").len();
                    let mut notes = Vec::new();
                    if desc == 0 {
                        notes.push("no description: the model can't tell when to use it");
                    } else if desc > 250 {
                        notes.push("description cut at 250 chars");
                    }
                    lines.push(format!(
                        "  /{:<20} {:>4} use{}  {:>4} chars{}",
                        s.command,
                        n,
                        if *n == 1 { " " } else { "s" },
                        desc,
                        if notes.is_empty() {
                            String::new()
                        } else {
                            format!("  ⚠ {}", notes.join("; "))
                        }
                    ));
                }
                let unused: Vec<_> = rows
                    .iter()
                    .filter(|(n, _)| *n == 0)
                    .map(|(_, s)| s)
                    .collect();
                if !unused.is_empty() && !uses.is_empty() {
                    lines.push(String::new());
                    lines.push(format!(
                        "Never used here ({}): each still costs prompt space. Remove or move its folder out of the skill directories:",
                        unused.len()
                    ));
                    for s in unused.iter().take(20) {
                        lines.push(format!("  {}", s.directory.display()));
                    }
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("Skill doctor", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn cmd_more_loop_stop(&mut self, out: &ReplOutput<'_>) -> anyhow::Result<bool> {
        self.cmd_loop("stop", out);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_read() {
        use ratatui::style::Color;
        assert_eq!(parse_color("Light Blue"), Some(Color::LightBlue));
        assert_eq!(parse_color("#ff8000"), Some(Color::Rgb(255, 128, 0)));
        assert_eq!(parse_color("chartreuse"), None);
        assert_eq!(parse_color("#ff80"), None);
    }

    #[test]
    fn skill_uses_counted_from_logs() {
        let log = concat!(
            r#"{"event":{"type":"ToolCallStarted","call_id":"1","tool":"invoke_skill","input":{"skill_name":"pdf"}}}"#,
            "\n",
            r#"{"event":{"type":"ToolCallStarted","call_id":"2","tool":"read_file","input":{"path":"x"}}}"#,
            "\n",
            r#"{"event":{"type":"ToolCallStarted","call_id":"3","tool":"invoke_skill","input":{"skill_name":"pdf"}}}"#,
        );
        let mut uses = std::collections::HashMap::new();
        count_skill_uses(log, &mut uses);
        assert_eq!(uses.get("pdf"), Some(&2));
        assert_eq!(uses.len(), 1);
    }

    #[test]
    fn autofix_prompt_names_the_pr() {
        assert!(autofix_pr_prompt(Some("42")).contains("pull request #42"));
        assert!(autofix_pr_prompt(Some("42")).contains("gh pr checks 42"));
        assert!(autofix_pr_prompt(None).contains("loop done"));
    }
}
