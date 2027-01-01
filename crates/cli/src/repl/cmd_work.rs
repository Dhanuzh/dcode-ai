//! Work commands: review, verify, security review, PR comments, plan, run, web, commit.

use super::*;

/// `/video <what>`: an animated page, turned into an MP4 by `render_video`.
pub(crate) const VIDEO_PROMPT: &str = "Make the video described below with the `render_video` tool: you write an animated web page, it becomes an MP4.
1. Know the subject: read the files it is about, so that every name, number and claim on screen is true. Use the project's own colours, logo and fonts when it has them.
2. Plan the scenes: one idea each, 2 to 5 seconds, an opening that says what this is and an ending to remember. Unless asked otherwise: 1920×1080, 20 to 40 seconds.
3. Write one page, `.dcode-ai/videos/src/<name>.html`, styles and scripts inside it. Large type (40 px or more), strong contrast, few words, one thing moving at a time with easing; each scene leaves before the next one comes.
4. Call `render_video` with `stills` at the middle of every scene and at the changes between them. Look at the picture; fix text that is cut off, overlapping, too small or empty scenes; look again.
5. Only when a voice or narration is asked for: write one short spoken sentence per scene, call `render_video` with `narration` alone to learn how long each takes, set the scene times to that, keep the lowest 15% of the page free for the captions, and pass the same `narration` with every call.
6. Render it. Say where the MP4 is, how long it is and what it shows. To change something later, edit the page and render again.

The video: ";

/// `/tour`: a guided, read-only walk through the codebase; the focus follows.
pub(crate) const TOUR_PROMPT: &str = "Give me a guided tour of this codebase, as you would to a new teammate on their first day. Only read — don't change any file or run anything that changes state.
First look around: the README and docs, the build files, the entry points, the repo map, the tests. Then the tour, in this order:
1. **What it is** — what the project does and for whom, in three sentences.
2. **The map** — the main parts (folders, crates, packages, services), one line each, with how they depend on each other.
3. **Read these first** — 5–8 files in the order to read them, each with `path:line` of the place to start and why it matters.
4. **One request, end to end** — follow one typical action (a request, a command, a job) from where it enters to where it ends, naming each function on the way with `path:line`.
5. **Where things are** — tests and how to run them, configuration, how to build and run it locally, where errors and logs go.
6. **Watch out** — non-obvious conventions, generated code, sharp edges you found.
End by offering three directions to go deeper.

Focus of the tour: ";

/// The head-agent instructions for `/fleet`; the task follows.
pub(crate) fn fleet_prompt(n: usize) -> String {
    format!(
        "You are the head agent of a fleet: split the task below into parallel work and run it with sub-agents.
1. Look just enough (read, search, or a quick `spawn_subagent` with explore) to split the task into self-contained work items — each a clear deliverable that touches its own files, with what it depends on. Show them with `update_plan`. If the task is too small to split, do it yourself instead.
2. Start every item whose dependencies are done as a background sub-agent (`spawn_subagent` with run_in_background true, its own worktree), several in one turn, at most {n} running at once. Give each a complete task: the goal, the files, what done means, how to check it.
3. When one finishes: review its report. If it needs a fix, continue it with `send_message` (it keeps its history) rather than starting a new agent. When it's good, merge its branch into the current branch (`git merge --no-ff <branch>`; resolve conflicts carefully), mark it done in the plan, then start the items that were waiting on it — they branch from the merged work.
   The agents share a swarm board: they claim their piece, post findings and ask each other questions there (`swarm_read` shows it; `swarm_post` to answer a question or redirect them all at once).
4. Keep going until every item is merged or clearly blocked. Run the project's checks once at the end.
Finish with a short report: what each agent did, what was merged, what failed or is left for the user.

The task:
"
    )
}

/// `/bestof [n] [--models a,b,c] <task>` → (attempts, models, task).
pub(crate) fn bestof_args(rest: &str) -> Result<(usize, Vec<String>, String), String> {
    let mut n: Option<usize> = None;
    let mut models: Vec<String> = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut it = rest.split_whitespace().peekable();
    let mut first = true;
    while let Some(w) = it.next() {
        if let Some(list) = w.strip_prefix("--models=") {
            models.extend(
                list.split(',')
                    .filter(|m| !m.is_empty())
                    .map(str::to_string),
            );
        } else if w == "--models" {
            if let Some(list) = it.next() {
                models.extend(
                    list.split(',')
                        .filter(|m| !m.is_empty())
                        .map(str::to_string),
                );
            }
        } else if first && words.is_empty() && w.parse::<usize>().is_ok() {
            n = w.parse().ok();
        } else {
            words.push(w);
        }
        first = false;
    }
    let task = words.join(" ");
    if task.is_empty() {
        return Err("usage: /bestof [n] [--models a,b,c] <task> — n attempts (2–4) in separate worktrees, compared, one kept".into());
    }
    let n = n.unwrap_or(if models.is_empty() { 2 } else { models.len() });
    if !(2..=4).contains(&n) {
        return Err("best of 2 to 4 attempts".into());
    }
    if models.len() > n {
        return Err(format!("{} models for {n} attempts", models.len()));
    }
    Ok((n, models, task))
}

/// The instructions for `/grill`.
pub(crate) fn grill_prompt(model: &str) -> String {
    format!(
        "Test the plan below before any code is written. Change no files.\n\n\
1. If it is a task and not yet a plan, look at the code it touches and write a short plan first.\n\
2. Start one agent with spawn_subagent, `explore: true` and `model: \"{model}\"`. Give it the whole \
plan and this job: find what breaks it. Read the code the plan touches. Look for wrong assumptions \
about this code, missed callers and cases, steps in the wrong order, data or compatibility loss, \
and a much simpler way. At most seven points, worst first, each with the `file:line` that shows \
it; no praise and no style points.\n\
3. Check each point in the code yourself. Drop the ones that are wrong and say why in a few words.\n\
4. Ask me with ask_question about what only I can decide, one question at a time and only if the \
answer changes the plan.\n\
5. Show what changed in the plan and why, then the plan as it stands now (update_plan too). Stop \
there and wait for my go.\n\nThe plan:\n"
    )
}

/// What `/workflows …` comes down to.
pub(crate) enum WorkflowsDo {
    Say(String),
    Prompt(String),
    Nothing,
}

fn names(list: &[String]) -> String {
    if list.is_empty() {
        "none".into()
    } else {
        list.join(", ")
    }
}

/// `/sidekick …`: the reply; changes the list.
pub(crate) fn sidekick_command(
    list: &mut Vec<dcode_ai_cli::sidekick::Sidekick>,
    rest: &str,
) -> String {
    use dcode_ai_cli::sidekick::{MAX, Sidekick};
    let (word, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    match word {
        "" if list.is_empty() => "[sidekick] none. A sidekick stays for the session, looks at \
every turn's changes with the cheap model, and speaks only when it found something.\n  \
/sidekick reviewer · /sidekick tests · /sidekick <what to watch for>"
            .into(),
        "" => {
            let lines: Vec<String> = list.iter().map(|s| format!("  {}", s.line())).collect();
            format!("[sidekick]\n{}\n  /sidekick stop [name]", lines.join("\n"))
        }
        "stop" | "off" => {
            let name = arg.trim();
            let before = list.len();
            list.retain(|s| !name.is_empty() && s.name != name);
            match before - list.len() {
                0 if name.is_empty() => "[sidekick] none to stop".into(),
                0 => format!("[sidekick] no `{name}`; /sidekick lists them"),
                1 => "[sidekick] stopped".into(),
                n => format!("[sidekick] stopped {n}"),
            }
        }
        _ => {
            let new = Sidekick::new(rest);
            if list.iter().any(|s| s.name == new.name) {
                return format!("[sidekick] `{}` is already here", new.name);
            }
            if list.len() >= MAX {
                return format!("[sidekick] at most {MAX} at once; /sidekick stop <name> first");
            }
            let line = format!(
                "[sidekick] `{}` looks at the changes of every turn from now on. It only reads. \
What it finds shows here and goes to the agent with your next message.",
                new.name
            );
            list.push(new);
            line
        }
    }
}

/// The head agent's instructions for `/bestof`.
pub(crate) fn bestof_prompt(n: usize, models: &[String]) -> String {
    let models = if models.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = (0..n)
            .map(|i| match models.get(i) {
                Some(m) => format!("attempt {} on `{m}`", i + 1),
                None => format!("attempt {} on the default model", i + 1),
            })
            .collect();
        format!(
            " Pass `model` to `spawn_subagent` for each: {}.",
            list.join(", ")
        )
    };
    format!(
        "Best of {n}: get the task below done {n} separate ways and keep the best one.
1. Note the current branch and commit (`git rev-parse --abbrev-ref HEAD`, `git rev-parse HEAD`). Don't explore much yourself — each attempt does its own work.
2. In ONE turn start {n} background sub-agents (`spawn_subagent` with run_in_background true and use_worktree true), each given the same complete task: the goal, what done means, and to run the project's checks before reporting. Tell each to commit its work on its branch and to report its branch, what it changed and how it checked it. Do not split the task between them; each does all of it.{models}
3. Wait for all {n} (`agent_output` with wait). For each finished attempt look at its diff against the starting commit (`git diff <commit>...<branch> --stat`, then the full diff) and whether its checks passed.
4. Compare them in a short table: approach, files and lines changed, checks, risks. Recommend one and say why in two or three sentences.
5. Ask which to keep with `ask_question`: one option per attempt, plus \"none\". An attempt's option has its exact branch name as `id`, a label such as \"Attempt 1: retry loop\" and a description that starts with the check result (\"12 tests passed; …\"). The user then sees the attempts side by side, with the files each one changed. Merge the chosen branch into the starting branch (`git merge --no-ff <branch>`). Leave the other branches alone and list them so the user can delete them.
If an attempt fails, compare the rest. Finish with what was merged.

The task:
"
    )
}

impl Repl {
    #[allow(unused_variables, unused_mut)]
    pub(super) async fn cmd_work(
        &mut self,
        input: &str,
        command: &str,
        rest: &str,
        mut parts: std::str::SplitWhitespace<'_>,
        out: ReplOutput<'_>,
    ) -> anyhow::Result<bool> {
        match command {
            "/video" => {
                let what = rest.trim();
                if what == "setup" {
                    if let Some(p) = dcode_ai_core::video::ffmpeg() {
                        out.println(&format!("[video] ffmpeg is ready: {}", p.display()));
                        return Ok(true);
                    }
                    let progress = |s: String| out.println(&format!("[video] {s}"));
                    match dcode_ai_cli::ffmpeg_setup::install(progress).await {
                        Ok(p) => {
                            out.println(&format!("[video] ffmpeg installed: {}", p.display()))
                        }
                        Err(e) => out.eprintln(&format!("[video] {e}")),
                    }
                } else if what.is_empty() {
                    out.println("usage: /video <what it should show> — the agent writes an animated page and renders it to an MP4 in .dcode-ai/videos · /video setup downloads ffmpeg");
                } else if dcode_ai_core::video::ffmpeg().is_none() {
                    out.println("[video] this needs ffmpeg — /video setup downloads it");
                } else {
                    self.runtime.activate_tool("render_video");
                    self.run_preset(VIDEO_PROMPT, what, out).await?;
                }
            }
            "/replay" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let gif = words.contains(&"--gif");
                let speed = words
                    .iter()
                    .position(|w| *w == "--speed")
                    .and_then(|i| words.get(i + 1))
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(1.0);
                let id = words
                    .iter()
                    .find(|w| !w.starts_with("--") && w.parse::<f64>().is_err())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| self.runtime.session_id().to_string());
                let ws = self.runtime.workspace_root().to_path_buf();
                let sessions = ws.join(&self.runtime.config().session.history_dir);
                let opts = dcode_ai_cli::replay::Options {
                    speed,
                    title: format!("dcode-ai · {id}"),
                    ..Default::default()
                };
                match dcode_ai_cli::replay::write(&ws, &sessions, &id, &opts, gif) {
                    Ok((cast, gif_path, note)) => {
                        out.println(&format!(
                            "[replay] {} — play it with `dcode-ai replay {id} --play` or `asciinema play`",
                            cast.display()
                        ));
                        if let Some(g) = gif_path {
                            out.println(&format!("[replay] GIF: {}", g.display()));
                        }
                        if let Some(n) = note {
                            out.println(&format!("[replay] {n}"));
                        }
                    }
                    Err(e) => out.eprintln(&format!("[replay] {e}")),
                }
            }
            "/tour" => {
                let focus = if rest.trim().is_empty() {
                    "the whole project"
                } else {
                    rest.trim()
                };
                self.run_preset(TOUR_PROMPT, focus, out).await?;
            }
            "/fleet" if rest.trim() == "board" => {
                let path = dcode_ai_common::swarm::board_path(
                    self.runtime.workspace_root(),
                    self.runtime.session_id(),
                );
                let posts = dcode_ai_common::swarm::load(&path);
                if posts.is_empty() {
                    out.println("The swarm board is empty — sub-agents post claims, findings and questions here (dashboard: Alt+8).");
                } else {
                    let open = dcode_ai_common::swarm::open_claims(&posts);
                    if !open.is_empty() {
                        out.println("Working on:");
                        for p in open {
                            out.println(&format!("  ⚑ {}: {}", p.who, p.text));
                        }
                    }
                    let skip = posts.len().saturating_sub(30);
                    out.println(&format!("Board ({} posts{}):", posts.len(), if skip > 0 { ", latest 30" } else { "" }));
                    for p in &posts[skip..] {
                        out.println(&format!("  {}", dcode_ai_common::swarm::one_line(p)));
                    }
                }
            }
            "/fleet" => {
                // `/fleet [n] <task>`: n agents at a time (default 3, max 8).
                let (n, task) = match rest.trim().split_once(char::is_whitespace) {
                    Some((first, tail)) if first.parse::<usize>().is_ok() => {
                        (first.parse::<usize>().unwrap_or(3), tail.trim())
                    }
                    _ => (3, rest.trim()),
                };
                if task.is_empty() {
                    out.println("usage: /fleet [n] <task> — split it into parallel sub-agents, n at a time (default 3)");
                    return Ok(true);
                }
                let prompt = fleet_prompt(n.clamp(1, 8));
                self.run_preset(&prompt, task, out).await?;
            }
            "/dive" => {
                use dcode_ai_core::dive::{self, Mode};
                let rest = rest.trim();
                let (first, tail) = rest
                    .split_once(char::is_whitespace)
                    .map(|(a, b)| (a, b.trim()))
                    .unwrap_or((rest, ""));
                match first {
                    "" => out.println(&format!(
                        "[dive] {} — /dive <task> looks at the screen and acts · /dive guide <task> points, you click · /dive on|off for every prompt · /dive voice talks hands-free (also while it works) · /dive panel on|off · /dive hotkey · /dive tasks (save one, run it again) · works in the browser and any desktop app (dcode-ai desktop status) · Esc stops it; on the desktop, Esc twice",
                        match dive::mode() {
                            Mode::Off => "off",
                            Mode::On => "on: every prompt dives",
                            Mode::Guide => "guide: every prompt points",
                        }
                    )),
                    "on" => {
                        dive::set_mode(Mode::On);
                        self.open_dive_panel(out);
                        out.println("[dive] on — every prompt looks at the screen and acts (typed or spoken); /dive off ends it");
                    }
                    "off" => {
                        dive::set_mode(Mode::Off);
                        dcode_ai_cli::dive_panel::close();
                        out.println("[dive] off");
                    }
                    "setup" => match dcode_ai_cli::dive_setup::setup(self.runtime.workspace_root()).await {
                        Ok(m) => out.println(&format!("[dive] {m}")),
                        Err(e) => out.println(&format!("[dive] {e}")),
                    },
                    "remove" => match dcode_ai_cli::dive_setup::remove(self.runtime.workspace_root()) {
                        Ok(m) => out.println(&format!("[dive] {m}")),
                        Err(e) => out.eprintln(&format!("[dive] {e}")),
                    },
                    "voice" => {
                        dive::set_mode(Mode::On);
                        if let ReplOutput::Tui(_) = out {
                            self.open_dive_panel(out);
                            return Box::pin(self.handle_command("/talk dive", out)).await;
                        }
                        out.println("[dive] on, hands-free: say what to do; say \"stop\" or press Esc to end talking (/dive off ends dive mode)");
                        return Box::pin(self.handle_command("/talk loop", out)).await;
                    }
                    "panel" if tail != "off" => {
                        dcode_ai_cli::dive_panel::set_enabled(true);
                        self.open_dive_panel(out);
                        out.println("[dive] panel on — it opens with /dive (/dive panel off turns it off)");
                    }
                    "panel" => {
                        dcode_ai_cli::dive_panel::set_enabled(false);
                        dcode_ai_cli::dive_panel::close();
                        out.println("[dive] panel off — /dive shows its progress here only");
                    }
                    "hotkey" => out.println(&format!("[dive] {}", dcode_ai_cli::dive_panel::set_hotkey(tail))),
                    "tasks" => {
                        use dcode_ai_cli::dive_panel;
                        use dcode_ai_core::desktop::tasks;
                        let (what, name) = tail
                            .split_once(char::is_whitespace)
                            .map(|(a, b)| (a, b.trim()))
                            .unwrap_or((tail, ""));
                        let said = match what {
                            "save" => tasks::save(name).map(|(name, n)| {
                                dive_panel::saved(&name);
                                format!("saved {n} steps as \"{name}\" — /dive tasks run {name} does them again, or just ask for it")
                            }),
                            "show" => tasks::load(name)
                                .map(|s| format!("{}\n{}", tasks::slug(name), tasks::describe_all(&s))),
                            "remove" => tasks::remove(name).map(|n| {
                                dive_panel::send_tasks();
                                format!("removed \"{n}\"")
                            }),
                            "clear" => {
                                dive_panel::clear_recent();
                                Ok("forgot the recent tasks (saved ones stay)".into())
                            }
                            "run" => match tasks::load(name) {
                                Ok(_) => {
                                    self.open_dive_panel(out);
                                    let before = dive::mode();
                                    dive::set_mode(Mode::Off);
                                    let prompt = dive_panel::run_prompt(&tasks::slug(name));
                                    let r = self.run_preset(dive::DIVE_PROMPT, &prompt, out).await;
                                    dive::set_mode(before);
                                    r?;
                                    return Ok(true);
                                }
                                Err(e) => Err(e),
                            },
                            _ => {
                                let all = tasks::list();
                                Ok(if all.is_empty() {
                                    "no saved tasks yet: do something on the desktop with /dive, then /dive tasks save <name>".into()
                                } else {
                                    format!("saved tasks: {} — /dive tasks run|show|remove <name>, save <name>, clear (forget recent ones)", all.join(", "))
                                })
                            }
                        };
                        match said {
                            Ok(m) => out.println(&format!("[dive] {m}")),
                            Err(e) => out.eprintln(&format!("[dive] {e}")),
                        }
                    }
                    "guide" if tail.is_empty() => {
                        dive::set_mode(Mode::Guide);
                        self.open_dive_panel(out);
                        out.println("[dive] guide — every prompt points at what to click instead of clicking; /dive off ends it");
                    }
                    "guide" => {
                        self.open_dive_panel(out);
                        let before = dive::mode();
                        dive::set_mode(Mode::Guide);
                        let r = self.run_preset(dive::GUIDE_PROMPT, tail, out).await;
                        dive::set_mode(before);
                        r?;
                    }
                    _ => {
                        self.open_dive_panel(out);
                        let before = dive::mode();
                        dive::set_mode(Mode::Off);
                        let r = self.run_preset(dive::DIVE_PROMPT, rest, out).await;
                        dive::set_mode(before);
                        r?;
                    }
                }
            }
            "/bestof" => match bestof_args(rest) {
                Ok((n, models, task)) => {
                    let prompt = bestof_prompt(n, &models);
                    self.run_preset(&prompt, &task, out).await?;
                }
                Err(e) => out.println(&e),
            },
            "/schedule" => {
                use dcode_ai_cli::schedule::Schedules;
                let ws = self.runtime.workspace_root().to_path_buf();
                let mut words = rest.split_whitespace();
                let sub = words.next().unwrap_or("list");
                let mut list = Schedules::load(&ws);
                let id = |w: Option<&str>| w.and_then(|n| n.trim_start_matches('#').parse::<u32>().ok());
                let msg: Result<String, String> = match sub {
                    "add" => {
                        // `/schedule add "<when>" [--auto] <prompt>` — when in
                        // quotes, or the first two words (`weekdays 09:00`).
                        let after = rest.trim_start().trim_start_matches("add").trim();
                        let (when, tail) = if let Some(r) = after.strip_prefix('"') {
                            match r.split_once('"') {
                                Some((w, t)) => (w.to_string(), t.trim().to_string()),
                                None => (String::new(), String::new()),
                            }
                        } else {
                            let mut it = after.splitn(3, char::is_whitespace);
                            let (a, b) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                            (format!("{a} {b}"), it.next().unwrap_or("").trim().to_string())
                        };
                        let auto = tail.split_whitespace().any(|w| w == "--auto");
                        let prompt: String = tail
                            .split_whitespace()
                            .filter(|w| *w != "--auto")
                            .collect::<Vec<_>>()
                            .join(" ");
                        if prompt.is_empty() {
                            Err("usage: /schedule add \"weekdays 09:00\" [--auto] <what to do> — when: daily 9am · weekdays 09:00 · mon 18:30 · every 2h · cron (0 9 * * 1-5); --auto lets it run commands and edit files".into())
                        } else {
                            list.add(&when, &prompt, if auto { "auto" } else { "plan" }, &jiff::ZonedDateTime::now())
                                .map(|n| {
                                    let next = list.items.iter().find(|s| s.id == n).and_then(|s| s.next_run);
                                    format!(
                                        "#{n} added — {}{}",
                                        when.trim(),
                                        next.map(|t| format!(", next {}", dcode_ai_cli::schedule::local_time(t))).unwrap_or_default()
                                    )
                                })
                        }
                    }
                    "rm" | "remove" | "delete" => match id(words.next()) {
                        Some(n) if list.items.iter().any(|s| s.id == n) => {
                            list.items.retain(|s| s.id != n);
                            Ok(format!("#{n} removed"))
                        }
                        _ => Err("usage: /schedule rm <n>".into()),
                    },
                    "pause" | "resume" => {
                        let pause = sub == "pause";
                        match id(words.next()).and_then(|n| list.items.iter_mut().find(|s| s.id == n)) {
                            Some(s) => {
                                s.paused = pause;
                                if !pause {
                                    s.next_run = dcode_ai_cli::schedule::When::parse(&s.when)
                                        .and_then(|w| w.next_after(&jiff::ZonedDateTime::now()))
                                        .map(|t| t.timestamp());
                                }
                                Ok(format!("#{} {}", s.id, if pause { "paused" } else { "resumed" }))
                            }
                            None => Err(format!("usage: /schedule {sub} <n>")),
                        }
                    }
                    "run" => match id(words.next()).and_then(|n| list.items.iter_mut().find(|s| s.id == n)) {
                        Some(s) => {
                            s.next_run = Some(jiff::Timestamp::now());
                            Ok(format!("#{} runs now", s.id))
                        }
                        None => Err("usage: /schedule run <n>".into()),
                    },
                    _ => {
                        if list.items.is_empty() {
                            out.println("[schedule] nothing scheduled — /schedule add \"weekdays 09:00\" draft my stand-up from /board jira today");
                        }
                        for s in &list.items {
                            out.println(&format!(
                                "[schedule] #{} {}{} · {} · next {} · {}",
                                s.id,
                                s.when,
                                if s.paused { " (paused)" } else { "" },
                                if s.mode == "auto" { "auto" } else { "read-only" },
                                s.next_run.map(dcode_ai_cli::schedule::local_time).unwrap_or_else(|| "—".into()),
                                s.prompt.chars().take(60).collect::<String>()
                            ));
                        }
                        return Ok(true);
                    }
                };
                match msg {
                    Ok(m) => {
                        if let Err(e) = list.save(&ws) {
                            out.eprintln(&format!("[schedule] could not save: {e}"));
                        } else {
                            out.println(&format!("[schedule] {m} · runs while dcode-ai is open here; a missed run happens once at the next start"));
                        }
                        // `run` should start now, not in up to a minute.
                        self.schedules_checked = None;
                    }
                    Err(e) => out.eprintln(&format!("[schedule] {e}")),
                }
            }
            "/verify" => {
                self.run_verifier(rest.trim(), &out).await?;
            }
            "/second-opinion" => {
                self.run_review(rest.trim(), &out, ReviewKind::SecondOpinion)
                    .await?;
            }
            "/security-review" => {
                self.run_review(rest.trim(), &out, ReviewKind::Security)
                    .await?;
            }
            "/board" => {
                use dcode_ai_common::board::{Board, NewCard};
                let ws = self.runtime.workspace_root().to_path_buf();
                let (sub, arg) = rest
                    .trim()
                    .split_once(char::is_whitespace)
                    .map(|(a, b)| (a, b.trim()))
                    .unwrap_or((rest.trim(), ""));
                match sub {
                    "" | "open" => match &out {
                        ReplOutput::Tui(st) => {
                            if let Ok(mut g) = st.lock() {
                                g.board_open = true;
                            }
                        }
                        _ => out.println(&Board::load(&ws).render_text()),
                    },
                    "list" | "ls" => {
                        for l in Board::load(&ws).render_text().lines() {
                            out.println(&format!("[board] {l}"));
                        }
                    }
                    "add" if !arg.is_empty() => {
                        use dcode_ai_common::board::Space;
                        // `/board add jira <title>` makes a ticket; plain is personal.
                        let (space, title) = match arg.split_once(' ') {
                            Some((w, t)) if Space::parse(w).is_some() => {
                                (Space::parse(w).unwrap_or_default(), t.trim())
                            }
                            _ => (Space::Personal, arg),
                        };
                        let by = dcode_ai_cli::people::my_name(&ws);
                        let linked = Board::load(&ws).jira.is_some();
                        if space == Space::Jira && !linked {
                            out.eprintln("[board] link Jira first: /board jira <PROJECT-KEY>");
                            return Ok(true);
                        }
                        match Board::update(&ws, |b| {
                            b.add(
                                NewCard {
                                    title: title.to_string(),
                                    space,
                                    ..Default::default()
                                },
                                &by,
                            )
                        }) {
                            Ok(k) if space == Space::Jira => {
                                self.kick_board_sync(&out);
                                out.println(&format!("[board] added {k} — its Jira ticket is being made"))
                            }
                            Ok(k) => out.println(&format!("[board] added {k} (personal) — /board to see it")),
                            Err(e) => out.eprintln(&format!("[board] could not save: {e}")),
                        }
                    }
                    "jira" if arg == "off" || arg == "unlink" => {
                        let _ = Board::update(&ws, |b| b.jira = None);
                        if let ReplOutput::Tui(st) = &out
                            && let Ok(mut g) = st.lock()
                        {
                            g.board_syncer = None;
                        }
                        out.println("[board] unlinked from Jira — the Jira cards stay on the board, nothing syncs any more");
                    }
                    "jira" if matches!(arg.split_whitespace().next(), Some("field" | "fields")) => {
                        // `/board jira field Task Type = Build and Development`
                        // sets a value new tickets get for a field the project
                        // requires; `… field Task Type =` forgets it.
                        let rest = arg.split_once(char::is_whitespace).map(|(_, r)| r.trim()).unwrap_or("");
                        let Some(mut link) = Board::load(&ws).jira else {
                            out.eprintln("[board] link Jira first: /board jira <PROJECT-KEY>");
                            return Ok(true);
                        };
                        if rest.is_empty() {
                            if link.fields.is_empty() {
                                out.println("[board] no field values set — new tickets take the project's required fields from your latest ticket of the same type (dates from today). Set one: /board jira field <name> = <value>");
                            } else {
                                for (k, v) in &link.fields {
                                    out.println(&format!("[board] {k} = {v}"));
                                }
                            }
                            return Ok(true);
                        }
                        let Some((name, value)) = rest.split_once('=') else {
                            out.eprintln("[board] /board jira field <name> = <value> (e.g. Task Type = Build and Development)");
                            return Ok(true);
                        };
                        let (name, value) = (name.trim().trim_matches('"').to_string(), value.trim().trim_matches('"').to_string());
                        if value.is_empty() {
                            link.fields.remove(&name);
                        } else {
                            link.fields.insert(name.clone(), value.clone());
                        }
                        let saved = Board::update(&ws, |b| {
                            if let Some(l) = b.jira.as_mut() {
                                l.fields = link.fields.clone();
                            }
                        });
                        match saved {
                            Err(e) => out.eprintln(&format!("[board] could not save: {e}")),
                            Ok(()) if value.is_empty() => out.println(&format!("[board] new tickets no longer set {name}")),
                            Ok(()) => out.println(&format!("[board] new Jira tickets get {name} = {value}")),
                        }
                    }
                    "jira" if matches!(
                        arg.split_whitespace().next(),
                        Some("assignee" | "for" | "all")
                    ) => {
                        let (word, name) = arg
                            .split_once(char::is_whitespace)
                            .map(|(w, n)| (w, n.trim().trim_matches('"').trim()))
                            .unwrap_or((arg, ""));
                        if word != "all" && name.is_empty() {
                            out.eprintln("[board] whose tickets? /board jira assignee <name or email as in Jira>, or `me`");
                            return Ok(true);
                        }
                        let Some(link) = Board::load(&ws).jira else {
                            out.eprintln("[board] link Jira first: /board jira <PROJECT-KEY>");
                            return Ok(true);
                        };
                        let manager = self.runtime.mcp_manager().clone();
                        let Some(server) = self.runtime.config().mcp.servers.iter().find(|s| s.name == link.server).cloned() else {
                            out.eprintln(&format!("[board] the MCP server `{}` isn't configured any more", link.server));
                            return Ok(true);
                        };
                        let mcp = dcode_ai_cli::jira_sync::ServerMcp::new(manager, server);
                        // `me` stays `me`: the pull asks Jira for
                        // `assignee = currentUser()`, whoever is signed in.
                        let assignee = if word == "all" {
                            None
                        } else if dcode_ai_cli::jira_sync::is_me(name) {
                            Some("me".to_string())
                        } else {
                            Some(name.to_string())
                        };
                        // Tickets pulled under the old filter go; the sync
                        // below brings back the ones that still match.
                        let mut dropped = 0;
                        if let Err(e) = Board::update(&ws, |b| {
                            if let Some(l) = b.jira.as_mut() {
                                l.assignee = assignee.clone();
                            }
                            dropped = b.drop_synced();
                        }) {
                            out.eprintln(&format!("[board] could not save: {e}"));
                            return Ok(true);
                        }
                        out.println(&format!(
                            "[board] Jira {}: {} (cleared {dropped} synced tickets, re-syncing…)",
                            link.project,
                            match &assignee {
                                Some(n) => format!("only tickets assigned to {n}"),
                                None => "all the project's open and recent tickets".into(),
                            }
                        ));
                        match dcode_ai_cli::jira_sync::sync(&mcp, &ws).await {
                            Ok(r) => out.println(&format!("[board] {}", r.summary())),
                            Err(e) => out.eprintln(&format!("[board] {e}")),
                        }
                    }
                    "jira" if matches!(arg.split_whitespace().next(), Some("today")) => {
                        // `/board jira today [on|off]`: the day from the board
                        // as last synced — no model, no credits.
                        let rest = arg.trim_start_matches("today").trim();
                        if matches!(rest, "on" | "off") {
                            let on = rest == "on";
                            let _ = Board::update(&ws, |b| {
                                if let Some(l) = b.jira.as_mut() {
                                    l.daily_summary = on;
                                }
                            });
                            out.println(&format!(
                                "[board] daily summary at session start: {}",
                                if on { "on" } else { "off" }
                            ));
                            return Ok(true);
                        }
                        let b = Board::load(&ws);
                        if b.jira.is_none() {
                            out.eprintln("[board] link Jira first: /board jira <PROJECT-KEY>");
                            return Ok(true);
                        }
                        let lines = dcode_ai_cli::jira_sync::today_lines(&b, jiff::ZonedDateTime::now().date());
                        match &out {
                            ReplOutput::Tui(st) => {
                                if let Ok(mut g) = st.lock() {
                                    g.open_info_modal("Jira today", lines);
                                }
                            }
                            _ => {
                                for l in lines {
                                    out.println(&l);
                                }
                            }
                        }
                    }
                    "jira" if matches!(arg.split_whitespace().next(), Some("sprint" | "move" | "comment" | "note" | "log" | "get" | "view" | "views" | "doctor")) => {
                        let (word, rest) = arg
                            .split_once(char::is_whitespace)
                            .map(|(w, r)| (w, r.trim()))
                            .unwrap_or((arg, ""));
                        let Some(link) = Board::load(&ws).jira else {
                            out.eprintln("[board] link Jira first: /board jira <PROJECT-KEY>");
                            return Ok(true);
                        };
                        let Some(server) = self.runtime.config().mcp.servers.iter().find(|s| s.name == link.server).cloned() else {
                            out.eprintln(&format!("[board] the MCP server `{}` isn't configured any more", link.server));
                            return Ok(true);
                        };
                        let mcp = dcode_ai_cli::jira_sync::ServerMcp::new(self.runtime.mcp_manager().clone(), server);
                        let (key, text) = rest
                            .split_once(char::is_whitespace)
                            .map(|(k, t)| (k.trim(), t.trim()))
                            .unwrap_or((rest, ""));
                        let key = key.to_ascii_uppercase();
                        let queued: Result<String, String> = match word {
                            "doctor" => {
                                out.println(&format!("[board] checking Jira {} live (read-only)…", link.project));
                                let checks = dcode_ai_cli::jira_sync::doctor(&mcp, &link).await;
                                let bad = checks.iter().filter(|c| c.mark == '✗').count();
                                for c in &checks {
                                    out.println(&format!("[board] {}", c.line()));
                                }
                                out.println(&format!(
                                    "[board] {}",
                                    if bad == 0 { "all good".to_string() } else { format!("{bad} problem(s) above") }
                                ));
                                return Ok(true);
                            }
                            "sprint" => {
                                let on = !matches!(rest, "off" | "no" | "false" | "all");
                                Board::update(&ws, |b| {
                                    if let Some(l) = b.jira.as_mut() {
                                        l.sprint = on;
                                    }
                                    b.drop_synced();
                                })
                                .map(|_| {
                                    if on {
                                        format!("Jira {}: open sprints only (re-syncing…)", link.project)
                                    } else {
                                        format!("Jira {}: open and recent tickets, any sprint (re-syncing…)", link.project)
                                    }
                                })
                                .map_err(|e| format!("could not save: {e}"))
                            }
                            "view" | "views" => {
                                // `view` lists · `view add <name> <JQL>` · `view rm <name>`
                                // · `view <name>|default` switches.
                                let (sub, more) = rest
                                    .split_once(char::is_whitespace)
                                    .map(|(a, b)| (a, b.trim()))
                                    .unwrap_or((rest, ""));
                                match sub {
                                    "" => {
                                        if link.views.is_empty() {
                                            out.println("[board] no saved views — /board jira view add <name> <JQL> (e.g. mine project in (BSI, OPS) AND assignee = currentUser())");
                                        }
                                        for v in &link.views {
                                            let on = link.view.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&v.name));
                                            out.println(&format!("[board] {} {}: {}", if on { "●" } else { " " }, v.name, v.jql));
                                        }
                                        return Ok(true);
                                    }
                                    "add" | "save" => match more.split_once(char::is_whitespace) {
                                        Some((name, jql)) if !jql.trim().is_empty() => {
                                            let (name, jql) = (name.to_string(), jql.trim().to_string());
                                            Board::update(&ws, |b| {
                                                if let Some(l) = b.jira.as_mut() {
                                                    l.views.retain(|v| !v.name.eq_ignore_ascii_case(&name));
                                                    l.views.push(dcode_ai_common::board::JiraView { name: name.clone(), jql: jql.clone() });
                                                    l.view = Some(name.clone());
                                                }
                                                b.drop_synced();
                                            })
                                            .map(|_| format!("view {name} saved and shown (re-syncing…) · v on the board switches views"))
                                            .map_err(|e| format!("could not save: {e}"))
                                        }
                                        _ => Err("/board jira view add <name> <JQL>".into()),
                                    },
                                    "rm" | "remove" | "delete" => Board::update(&ws, |b| {
                                        let l = b.jira.as_mut()?;
                                        let before = l.views.len();
                                        l.views.retain(|v| !v.name.eq_ignore_ascii_case(more));
                                        if l.view.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(more)) {
                                            l.view = None;
                                            b.drop_synced();
                                        }
                                        Some(before)
                                    })
                                    .map_err(|e| format!("could not save: {e}"))
                                    .and_then(|n| match n {
                                        Some(n) if n > Board::load(&ws).jira.map_or(0, |l| l.views.len()) => Ok(format!("view {more} removed")),
                                        _ => Err(format!("no view {more}")),
                                    }),
                                    name => {
                                        let default = matches!(name, "default" | "none" | "off");
                                        if !default && !link.views.iter().any(|v| v.name.eq_ignore_ascii_case(name)) {
                                            Err(format!("no view {name} — /board jira view lists them"))
                                        } else {
                                            Board::update(&ws, |b| {
                                                if let Some(l) = b.jira.as_mut() {
                                                    l.view = (!default).then(|| name.to_string());
                                                }
                                                b.drop_synced();
                                            })
                                            .map(|_| format!("view: {} (re-syncing…)", if default { "default" } else { name }))
                                            .map_err(|e| format!("could not save: {e}"))
                                        }
                                    }
                                }
                            }
                            _ if key.is_empty() => Err(format!(
                                "/board jira {word} <KEY> {}",
                                match word {
                                    "move" => "[transition or status name]",
                                    "log" => "<time like 2h 30m> [what you did]",
                                    "get" => "[number|all]",
                                    _ => "[internal] <text>",
                                }
                            )),
                            "log" => match dcode_ai_cli::jira_sync::parse_worklog(text) {
                                None => Err(format!("/board jira log {key} <time like 2h 30m> [what you did]")),
                                Some(w) => {
                                    let shown = format!("{} {}", w.time, w.comment).trim().to_string();
                                    Board::update(&ws, |b| {
                                        let r = b.card_mut(&key).and_then(|c| c.remote.as_mut())?;
                                        r.worklogs.push(w);
                                        Some(())
                                    })
                                    .map_err(|e| format!("could not save: {e}"))
                                    .and_then(|r| r.ok_or(format!("{key} isn't a Jira ticket on the board")))
                                    .map(|_| format!("{key}: logging {shown}…"))
                                }
                            },
                            "get" => {
                                let b = Board::load(&ws);
                                match b.card(&key).and_then(|c| c.remote.as_ref()) {
                                    None => Err(format!("{key} isn't a Jira ticket on the board")),
                                    Some(r) if r.attachments.is_empty() => Err(format!("{key} has no attachments (that the board has read — /board sync)")),
                                    Some(r) if text.is_empty() && r.attachments.len() > 1 => {
                                        for (i, a) in r.attachments.iter().enumerate() {
                                            out.println(&format!("[board] {key} {}: {}", i + 1, a.filename));
                                        }
                                        out.println(&format!("[board] /board jira get {key} <number|all>"));
                                        return Ok(true);
                                    }
                                    Some(_) => Board::update(&ws, |b| {
                                        let r = b.card_mut(&key).and_then(|c| c.remote.as_mut())?;
                                        let ids: Vec<String> = if text.is_empty() || text.eq_ignore_ascii_case("all") {
                                            r.attachments.iter().map(|a| a.id.clone()).collect()
                                        } else {
                                            text.split([',', ' '])
                                                .filter_map(|n| n.trim().parse::<usize>().ok())
                                                .filter_map(|n| r.attachments.get(n.wrapping_sub(1)))
                                                .map(|a| a.id.clone())
                                                .collect()
                                        };
                                        let n = ids.len();
                                        for id in ids {
                                            if !r.downloads.contains(&id) {
                                                r.downloads.push(id);
                                            }
                                        }
                                        Some(n)
                                    })
                                    .map_err(|e| format!("could not save: {e}"))
                                    .and_then(|n| match n {
                                        Some(0) | None => Err("no such attachment".to_string()),
                                        Some(n) => Ok(format!("{key}: downloading {n} attachment(s) to .dcode-ai/attachments/{key}/…")),
                                    }),
                                }
                            }
                            "move" if text.is_empty() => {
                                // List where it can go.
                                let b = Board::load(&ws);
                                match b.card(&key).and_then(|c| c.remote.as_ref()) {
                                    None => Err(format!("{key} isn't a Jira ticket on the board")),
                                    Some(r) if r.transitions.is_empty() => Err(format!(
                                        "{key}: its moves aren't read yet — /board sync, then try again"
                                    )),
                                    Some(r) => {
                                        for (i, t) in r.transitions.iter().enumerate() {
                                            out.println(&format!("[board] {key} {}: {}", i + 1, t.label()));
                                        }
                                        out.println(&format!("[board] /board jira move {key} <number or name>"));
                                        return Ok(true);
                                    }
                                }
                            }
                            "move" => Board::update(&ws, |b| {
                                let r = b.card_mut(&key).and_then(|c| c.remote.as_mut())?;
                                let want = match text.parse::<usize>() {
                                    Ok(n) if n >= 1 && n <= r.transitions.len() => r.transitions[n - 1].id.clone(),
                                    _ => text.to_string(),
                                };
                                r.want_transition = want;
                                Some(())
                            })
                            .map_err(|e| format!("could not save: {e}"))
                            .and_then(|r| r.ok_or(format!("{key} isn't a Jira ticket on the board")))
                            .map(|_| format!("{key}: {text} — sending to Jira…")),
                            _ => {
                                // comment / note
                                let (internal, body) = match text.split_once(char::is_whitespace) {
                                    Some(("internal", b)) => (true, b.trim()),
                                    _ => (word == "note", text),
                                };
                                if body.is_empty() {
                                    Err(format!("/board jira {word} {key} [internal] <text>"))
                                } else {
                                    Board::update(&ws, |b| {
                                        let r = b.card_mut(&key).and_then(|c| c.remote.as_mut())?;
                                        r.outbox.push(dcode_ai_common::board::OutComment {
                                            body: body.to_string(),
                                            internal,
                                        });
                                        Some(())
                                    })
                                    .map_err(|e| format!("could not save: {e}"))
                                    .and_then(|r| r.ok_or(format!("{key} isn't a Jira ticket on the board")))
                                    .map(|_| format!("{key}: {} sending…", if internal { "internal note" } else { "comment" }))
                                }
                            }
                        };
                        match queued {
                            Err(e) => out.eprintln(&format!("[board] {e}")),
                            Ok(m) => {
                                out.println(&format!("[board] {m}"));
                                match dcode_ai_cli::jira_sync::sync(&mcp, &ws).await {
                                    Ok(r) => {
                                        out.println(&format!("[board] {}", r.summary()));
                                        for p in &r.downloaded {
                                            out.println(&format!("[board] saved {}", p.display()));
                                        }
                                    }
                                    Err(e) => out.eprintln(&format!("[board] {e}")),
                                }
                            }
                        }
                    }
                    "jira" if !arg.is_empty() => {
                        let mut words = arg.split_whitespace();
                        let project = words.next().unwrap_or_default().to_string();
                        let rest: Vec<&str> = words.collect();
                        let mut site = None;
                                let mut assignee_spec: Option<String> = None;
                        let mut sprint = false;
                        let mut i = 0;
                        while i < rest.len() {
                            match rest[i] {
                                "sprint" => {
                                    sprint = true;
                                    i += 1;
                                }
                                "me" => {
                                    assignee_spec = Some("me".into());
                                    i += 1;
                                }
                                "assignee" | "for" => {
                                    assignee_spec = Some(rest.get(i + 1).copied().unwrap_or("").to_string());
                                    i += 2;
                                }
                                other => {
                                    if site.is_none() {
                                        site = Some(other.to_string());
                                    }
                                    i += 1;
                                }
                            }
                        }
                        out.println(&format!("[board] linking Jira project {project}…"));
                        let manager = self.runtime.mcp_manager().clone();
                        let servers = self.runtime.config().mcp.servers.clone();
                        let server = match dcode_ai_cli::jira_sync::find_server(&manager, &servers).await {
                            Ok(s) => s,
                            Err(e) => {
                                out.eprintln(&format!("[board] {e}"));
                                return Ok(true);
                            }
                        };
                        let mcp = dcode_ai_cli::jira_sync::ServerMcp::new(manager.clone(), server.clone());
                        match dcode_ai_cli::jira_sync::connect(&mcp, &server.name, &project, site.as_deref()).await {
                            Ok(mut link) => {
                                let assignee = match assignee_spec.as_deref() {
                                    None => None,
                                    Some("") => {
                                        out.eprintln("[board] whose tickets? /board jira <PROJECT> assignee <name>|me");
                                        return Ok(true);
                                    }
                                    Some(n) if dcode_ai_cli::jira_sync::is_me(n) => Some("me".to_string()),
                                    Some(n) => Some(n.to_string()),
                                };
                                link.assignee = assignee.clone();
                                link.sprint = sprint;
                                // Keep the field values set before (a relink
                                // to change the filter shouldn't lose them).
                                let (p, s) = (link.project.clone(), link.site.clone());
                                if let Err(e) = Board::update(&ws, |b| {
                                    if let Some(old) = &b.jira
                                        && old.project == link.project
                                    {
                                        link.fields = old.fields.clone();
                                    }
                                    // Tickets pulled under another filter go
                                    // now; the sync below brings back yours.
                                    b.drop_synced();
                                    b.jira = Some(link);
                                }) {
                                    out.eprintln(&format!("[board] could not save: {e}"));
                                    return Ok(true);
                                }
                                out.println(&format!(
                                    "[board] linked to Jira {p} ({s}){}{} through `{}` — its tickets are coming in",
                                    assignee.map(|n| format!(", only tickets assigned to {n}")).unwrap_or_default(),
                                    if sprint { ", open sprints only" } else { "" },
                                    server.name
                                ));
                                match dcode_ai_cli::jira_sync::sync(&mcp, &ws).await {
                                    Ok(r) => out.println(&format!("[board] {}", r.summary())),
                                    Err(e) => out.eprintln(&format!("[board] {e}")),
                                }
                                self.start_board_sync(&out);
                                out.println("[board] /board shows them under Jira (t switches between Personal and Jira) · /board jira assignee <name>|me keeps only one person's tickets");
                            }
                            Err(e) => out.eprintln(&format!("[board] {e}")),
                        }
                    }
                    "jira" => {
                        let b = Board::load(&ws);
                        match &b.jira {
                            Some(l) => out.println(&format!(
                                "[board] linked to Jira {} ({}){}{} through `{}` · last sync {} · /board sync · /board jira assignee <name>|me|all · /board jira sprint on|off · /board jira move <KEY> [name] · /board jira comment <KEY> [internal] <text> · /board jira field <name> = <value> · /board jira off",
                                l.project,
                                l.site,
                                l.assignee.as_deref().map(|n| format!(", only tickets assigned to {n}")).unwrap_or_default(),
                                if l.sprint { ", open sprints only" } else { "" },
                                l.server,
                                l.last_sync.map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string()).unwrap_or_else(|| "never".into())
                            )),
                            None => out.println("[board] /board jira <PROJECT-KEY> [site] [me|assignee <name>] [sprint] links the board's Jira space to a project, through Atlassian's MCP server (dcode-ai mcp add atlassian --transport http https://mcp.atlassian.com/v1/mcp, then dcode-ai mcp login atlassian)"),
                        }
                    }
                    "sync" => {
                        let b = Board::load(&ws);
                        let Some(link) = b.jira.clone() else {
                            out.eprintln("[board] not linked to Jira — /board jira <PROJECT-KEY>");
                            return Ok(true);
                        };
                        let manager = self.runtime.mcp_manager().clone();
                        let Some(server) = self.runtime.config().mcp.servers.iter().find(|s| s.name == link.server).cloned() else {
                            out.eprintln(&format!("[board] the MCP server `{}` isn't configured any more", link.server));
                            return Ok(true);
                        };
                        let mcp = dcode_ai_cli::jira_sync::ServerMcp::new(manager, server);
                        match dcode_ai_cli::jira_sync::sync(&mcp, &ws).await {
                            Ok(r) => out.println(&format!("[board] synced with Jira {}: {}", link.project, r.summary())),
                            Err(e) => out.eprintln(&format!("[board] {e}")),
                        }
                    }
                    "plan" if !arg.is_empty() => {
                        self.run_preset(
                            "Plan this work on the project's task board (the kanban the user sees with /board). First read it with `board_view` so you don't duplicate cards. Then break the goal into milestones and cards with `board_add` (send them in one call): small, testable cards with clear titles and a short description of what done means; `blocked_by` for real ordering (#n for cards in the same call); priorities; and `gate: true` on cards a person should check before they count as done (risky changes, releases, anything user-facing). Don't start the work. End with a short summary of the milestones and which cards are ready to start.

Goal:
",
                            arg,
                            out,
                        )
                        .await?
                    }
                    "wip" => {
                        // `/board wip <column> <n>` (0 clears); bare: list.
                        use dcode_ai_common::board::Status;
                        let mut w = arg.split_whitespace();
                        match (w.next().and_then(Status::parse), w.next().and_then(|n| n.parse::<u32>().ok())) {
                            (Some(st), Some(n)) => {
                                let _ = Board::update(&ws, |b| {
                                    if n == 0 {
                                        b.wip.remove(st.id());
                                    } else {
                                        b.wip.insert(st.id().to_string(), n);
                                    }
                                });
                                out.println(&if n == 0 {
                                    format!("[board] {}: no work-in-progress limit", st.label())
                                } else {
                                    format!("[board] {}: at most {n} cards (the column turns red past it)", st.label())
                                });
                            }
                            _ => {
                                let b = Board::load(&ws);
                                if b.wip.is_empty() {
                                    out.println("[board] no work-in-progress limits — /board wip <column> <n>, e.g. /board wip in_progress 3");
                                }
                                for st in Status::ALL {
                                    if let Some(n) = b.wip_limit(st) {
                                        out.println(&format!("[board] {}: {} / {n}", st.label(), b.column(st).len()));
                                    }
                                }
                            }
                        }
                    }
                    "work" if !arg.is_empty() => {
                        use dcode_ai_common::board::Status;
                        let mut words = arg.split_whitespace();
                        let want = words.next().unwrap_or_default();
                        let worktree = words.any(|w| matches!(w, "worktree" | "isolated" | "wt"));
                        let b = Board::load(&ws);
                        let Some(card) = b.resolve_key(want).and_then(|k| b.card(&k).cloned()) else {
                            out.eprintln(&format!("[board] no card {want} on the board"));
                            return Ok(true);
                        };
                        let key = card.shown_key().to_string();
                        let branch = dcode_ai_cli::board_work::branch_name(&card);
                        if !worktree {
                            match dcode_ai_cli::board_work::switch_branch(&ws, &branch) {
                                Ok(m) => out.println(&format!("[board] {m}")),
                                Err(e) => {
                                    out.eprintln(&format!("[board] {e}"));
                                    return Ok(true);
                                }
                            }
                        }
                        // In progress (its ticket follows), on its branch.
                        let _ = Board::update(&ws, |b| {
                            if let Some(c) = b.card_mut(&card.key) {
                                if c.status != Status::InProgress {
                                    c.set_status(Status::InProgress, "you");
                                }
                                c.branch = Some(branch.clone());
                            }
                        });
                        self.kick_board_sync(&out);
                        let b = Board::load(&ws);
                        let full = b.card(&card.key).map(|c| b.render_card(c)).unwrap_or_default();
                        let prompt = dcode_ai_cli::board_work::work_prompt(
                            &key,
                            &branch,
                            worktree,
                            card.remote.is_some(),
                        );
                        out.println(&format!("[board] working {key} on {branch}…"));
                        self.run_preset(&prompt, &full, out).await?
                    }
                    "run" => {
                        let n: usize = arg.parse().unwrap_or(3).clamp(1, 8);
                        let prompt = format!(
                            "You are the head agent for the project's task board (/board). Run it:
1. `board_view` to see the board and which cards are ready (To do, every blocker done).
2. Take up to {n} ready cards, highest priority first. For each: `board_update` it to in_progress with assignee `agent`, then start a sub-agent with `spawn_subagent` (its own worktree) with the card's key, title and description as the task, and what done means. Start them in parallel (several spawn calls in one turn).
3. When a sub-agent finishes: note what it did on the card (`board_update` with `note` and its `branch`), and move the card to review. Cards without a review gate whose work is merged or verified can go to done; a card with a gate stays in review for a person.
4. Repeat with the cards that became ready, until nothing is ready or everything left waits for a person.
Stop and tell the user plainly what waits for them: cards in review behind a gate, branches to merge, and blocked cards. Don't take cards from Backlog.

Extra instructions from the user:
"
                        );
                        let extra = if arg.is_empty() || arg.parse::<usize>().is_ok() {
                            "none"
                        } else {
                            arg
                        };
                        self.run_preset(&prompt, extra, out).await?
                    }
                    _ => out.println(
                        "[board] /board opens the board · /board add [jira] <title> · /board list · /board work <KEY> [worktree] (branch, ticket in progress, the agent works it to a PR) · /board plan <goal> (the agent lays out cards) · /board run [n] (the head agent works the ready cards, n at a time) · /board jira <PROJECT> links Jira · /board jira assignee <name>|all · /board sync",
                    ),
                }
            }
            "/plan" if rest.trim().is_empty() => {
                self.set_mode_and_profile(PermissionMode::Plan);
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.set_agent_profile(&self.current_agent_label);
                    g.set_permission_mode("Plan");
                }
                out.println("Plan mode on — dcode-ai will plan without editing (shift+tab to leave)");
            }
            "/plan" => {
                self.set_mode_and_profile(PermissionMode::Plan);
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.set_agent_profile(&self.current_agent_label);
                    g.set_permission_mode("Plan");
                }
                self.run_preset(
                    "Create a step-by-step implementation plan before coding. Call the `update_plan` \
tool with the ordered steps (status pending/in_progress/completed) and keep it updated as you \
work. Focus on concrete steps, risks, and validation.\n\nTask:\n",
                    rest,
                    out,
                )
                .await?
            }
            "/grill" => {
                self.set_mode_and_profile(PermissionMode::Plan);
                if let ReplOutput::Tui(st) = &out
                    && let Ok(mut g) = st.lock()
                {
                    g.set_agent_profile(&self.current_agent_label);
                    g.set_permission_mode("Plan");
                }
                let prompt = grill_prompt(&self.runtime.config().model.default_model);
                let plan = if rest.trim().is_empty() {
                    "the plan you made last in this conversation"
                } else {
                    rest.trim()
                };
                self.run_preset(&prompt, plan, out).await?
            }
            "/workflows" => {
                let msg = self.workflows_command(rest.trim(), &out);
                match msg {
                    Ok(WorkflowsDo::Say(m)) => out.println(&m),
                    Ok(WorkflowsDo::Nothing) => {}
                    Ok(WorkflowsDo::Prompt(p)) => self.run_preset(" ", &p, out).await?,
                    Err(e) => out.eprintln(&e),
                }
            }
            "/sidekick" => {
                let ReplOutput::Tui(st) = &out else {
                    out.println("[sidekick] sidekicks need the terminal UI");
                    return Ok(true);
                };
                if let Ok(mut g) = st.lock() {
                    let before = g.sidekicks.clone();
                    let msg = sidekick_command(&mut g.sidekicks, rest.trim());
                    // One that was looking stops at once.
                    for s in before.iter().filter(|s| s.busy) {
                        if !g.sidekicks.iter().any(|k| k.name == s.name)
                            && let Some(id) = &s.agent
                        {
                            dcode_ai_core::tools::spawn_subagent::stop_agent(
                                &self.runtime.background_agents(),
                                id,
                                "stopped by the user",
                            );
                        }
                    }
                    g.push_block(DisplayBlock::System(msg));
                    g.touch_transcript();
                }
            }
            "/goal" => {
                use dcode_ai_runtime::goal::{self as goal, Goal, GoalStatus};
                let cell = self.runtime.goal_cell();
                let arg = rest.trim();
                // `--budget <tokens>` anywhere in the arguments.
                let mut budget: Option<u64> = None;
                let mut words: Vec<&str> = Vec::new();
                let mut it = arg.split_whitespace();
                while let Some(w) = it.next() {
                    if w == "--budget" {
                        budget = it.next().and_then(|b| b.replace(['_', ','], "").parse().ok());
                    } else {
                        words.push(w);
                    }
                }
                let text = words.join(" ");
                let say = |s: String| {
                    if let ReplOutput::Tui(st) = &out
                        && let Ok(mut g) = st.lock()
                    {
                        g.push_block(DisplayBlock::System(s));
                        g.goal_label = goal_footer_label(&cell);
                        g.touch_transcript();
                    } else {
                        out.println(&s);
                    }
                };
                let tokens_now = self.runtime.tokens_used();
                match text.as_str() {
                    "" => {
                        let line = match cell.lock().ok().and_then(|g| g.clone()) {
                            Some(g) => format!(
                                "◎ goal ({}): {}\n  turns {} · tokens {}{}\n  /goal pause · resume · clear",
                                g.status.label(),
                                g.objective,
                                g.turns,
                                tokens_now.saturating_sub(g.tokens_at_start),
                                g.budget.map(|b| format!(" of {b}")).unwrap_or_default()
                            ),
                            None => "No goal. /goal <objective> [--budget <tokens>] keeps dcode-ai working across turns until it is done.".into(),
                        };
                        say(line);
                        return Ok(true);
                    }
                    "clear" => {
                        *cell.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        say("◎ goal cleared".into());
                        return Ok(true);
                    }
                    "pause" => {
                        let line = goal::pause_active(&cell, "by you")
                            .unwrap_or_else(|| "No active goal to pause.".into());
                        say(line);
                        return Ok(true);
                    }
                    "resume" => {
                        let resumed = {
                            let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
                            match guard.as_mut() {
                                Some(g) if g.status != GoalStatus::Active && g.status != GoalStatus::Complete => {
                                    g.status = GoalStatus::Active;
                                    g.announced = false;
                                    g.turns = 0;
                                    if budget.is_some() {
                                        g.budget = budget;
                                        g.tokens_at_start = tokens_now;
                                    }
                                    true
                                }
                                _ => false,
                            }
                        };
                        if !resumed {
                            say("No paused, blocked or budget-limited goal to resume.".into());
                            return Ok(true);
                        }
                        say("◎ goal resumed".into());
                    }
                    objective => {
                        if cell
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|g| g.status == GoalStatus::Active))
                            .unwrap_or(false)
                        {
                            say("A goal is already active — /goal clear first, or /goal to see it.".into());
                            return Ok(true);
                        }
                        let new = Goal::new(objective, budget, tokens_now);
                        let prompt = goal::start_prompt(&new);
                        *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(new);
                        say(format!(
                            "◎ goal set{}: {objective}",
                            budget.map(|b| format!(" (budget {b} tokens)")).unwrap_or_default()
                        ));
                        // The TUI's idle loop continues the goal after each
                        // turn; the plain prompt runs the loop here.
                        if let Some(tx) = &self.self_cmd_tx {
                            if let ReplOutput::Tui(st) = &out
                                && let Ok(mut g) = st.lock()
                            {
                                g.suppress_next_user_block = true;
                            }
                            let _ = tx.send(TuiCmd::Submit(prompt));
                            return Ok(true);
                        }
                        let mut prompt = prompt;
                        loop {
                            match self.runtime.run_turn(&prompt).await {
                                Ok(o) => println!("{o}"),
                                Err(e) => {
                                    eprintln!("error: {e}");
                                    if let Some(n) = goal::pause_active(&cell, "the turn failed") {
                                        println!("{n}");
                                    }
                                    break;
                                }
                            }
                            let (next, note) = goal::next_step(&cell, self.runtime.tokens_used());
                            if let Some(n) = note {
                                println!("{n}");
                            }
                            match next {
                                Some(p) => prompt = p,
                                None => break,
                            }
                        }
                        return Ok(true);
                    }
                }
            }
            "/pr-comments" => {
                let ws = self.runtime.workspace_root().to_path_buf();
                let pr = rest.trim().trim_start_matches('#').to_string();
                out.println("[pr-comments] fetching comments with gh…");
                let fetched = tokio::task::spawn_blocking(move || pr_comments(&ws, &pr))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                match fetched {
                    Ok(text) => {
                        self.run_preset(
                            "Here are the comments on this pull request. Show them grouped by \
file (with the line or code each refers to), then list the changes reviewers ask for, \
most important first, and say which ones you think are already addressed. Do not edit \
anything until I ask.\n\n",
                            &text,
                            out,
                        )
                        .await?
                    }
                    Err(e) => out.eprintln(&format!("[pr-comments] {e}")),
                }
            }
            "/review" => {
                self.run_preset(
                    "Review the requested code or changes. Prioritize bugs, regressions, risks, and missing tests.\n\nReview target:\n",
                    rest,
                    out,
                )
                .await?
            }
            "/fix" => {
                self.run_preset(
                    "Diagnose and fix the issue below. Prefer a minimal verified change.\n\nIssue:\n",
                    rest,
                    out,
                )
                .await?
            }
            "/test" => {
                self.run_preset(
                    "Validate the requested area. Run tests or checks if tools allow, and report what passed or failed.\n\nTarget:\n",
                    rest,
                    out,
                )
                .await?
            }
            "/image" => {
                let st = match &out {
                    ReplOutput::Tui(st) => st,
                    ReplOutput::Stdio => {
                        out.eprintln(
                            "[image] stage images from the full-screen TUI (Ctrl+V, /image paste, /image <path>)",
                        );
                        return Ok(true);
                    }
                };
                let workspace = self.runtime.workspace_root().to_path_buf();
                let sid = self.runtime.session_id().to_string();
                let rest_trim = rest.trim();
                if rest_trim.is_empty() || rest_trim.eq_ignore_ascii_case("paste") {
                    match crate::image_attach::paste_clipboard_image(&workspace, &sid) {
                        Ok(att) => {
                            if let Ok(mut g) = st.lock() {
                                g.attach_image_inline(att);
                            }
                        }
                        Err(e) => out.eprintln(&format!("[image] {e}")),
                    }
                } else if rest_trim.eq_ignore_ascii_case("clear") {
                    if let Ok(mut g) = st.lock() {
                        g.staged_image_attachments.clear();
                    }
                    out.println("[image] cleared staged images");
                } else {
                    let path_text = rest_trim
                        .trim()
                        .trim_matches(|c| matches!(c, '\'' | '"' | '`'));
                    let p = std::path::Path::new(path_text);
                    match crate::image_attach::import_image_file(&workspace, &sid, p) {
                        Ok(att) => {
                            if let Ok(mut g) = st.lock() {
                                g.attach_image_inline(att);
                            }
                        }
                        Err(e) => out.eprintln(&format!("[image] {e}")),
                    }
                }
            }
            // ── /run <shell cmd> ──────────────────────────────────────────────
            "/run" => {
                if rest.trim().is_empty() {
                    out.eprintln("[run] usage: /run <shell command>");
                    return Ok(true);
                }
                let shell_cmd = rest.trim().to_string();
                out.println(&format!("[run] $ {shell_cmd}"));
                let result = Command::new(if cfg!(windows) { "cmd" } else { "sh" })
                    .args(if cfg!(windows) {
                        vec!["/C", &shell_cmd]
                    } else {
                        vec!["-c", &shell_cmd]
                    })
                    .current_dir(self.runtime.workspace_root())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()
                    .await;
                match result {
                    Ok(cmd_out) => {
                        let stdout = String::from_utf8_lossy(&cmd_out.stdout).to_string();
                        let stderr = String::from_utf8_lossy(&cmd_out.stderr).to_string();
                        let combined = if stderr.is_empty() {
                            stdout
                        } else if stdout.is_empty() {
                            stderr
                        } else {
                            format!("{stdout}{stderr}")
                        };
                        const MAX_SHOW: usize = 8_000;
                        let truncated = if combined.len() > MAX_SHOW {
                            let mut end = MAX_SHOW;
                            while end > 0 && !combined.is_char_boundary(end) {
                                end -= 1;
                            }
                            format!("{}…\n[output truncated]", &combined[..end])
                        } else {
                            combined.clone()
                        };
                        if truncated.is_empty() {
                            out.println("[run] (no output)");
                        } else {
                            out.print(&truncated);
                        }
                        let exit_label = if cmd_out.status.success() {
                            "[exit 0]".to_string()
                        } else {
                            format!("[exit {}]", cmd_out.status.code().unwrap_or(-1))
                        };
                        out.println(&format!("[run] {exit_label} — output staged (send a message to use it)"));
                        // Stage the output so the user's next message carries it.
                        if let ReplOutput::Tui(st) = &out
                            && let Ok(mut g) = st.lock()
                        {
                            g.pending_context.push(format!(
                                "Output of `{shell_cmd}` ({exit_label}):\n```\n{truncated}\n```"
                            ));
                        }
                    }
                    Err(e) => out.eprintln(&format!("[run] error: {e}")),
                }
            }

            // ── /web <url> ────────────────────────────────────────────────────
            "/web" => {
                let arg = rest.trim();
                if arg.is_empty() {
                    out.eprintln("[web] usage: /web <url | search query>");
                    return Ok(true);
                }
                // Treat the argument as a URL when it has a scheme, or looks like
                // a bare domain (no spaces, has a dot). Otherwise it's a search
                // query → fetch DuckDuckGo results and stage them as context.
                let is_url = arg.starts_with("http://")
                    || arg.starts_with("https://")
                    || (!arg.contains(char::is_whitespace)
                        && arg.contains('.')
                        && !arg.ends_with('.'));

                let (source_url, fetch_url, label) = if is_url {
                    let url = if arg.starts_with("http") {
                        arg.to_string()
                    } else {
                        format!("https://{arg}")
                    };
                    out.println(&format!("[web] Fetching {url}…"));
                    (url.clone(), url, format!("Content fetched from <{arg}>"))
                } else {
                    out.println(&format!("[web] Searching the web for: {arg}…"));
                    let search_url = match reqwest::Url::parse_with_params(
                        "https://html.duckduckgo.com/html/",
                        &[("q", arg)],
                    ) {
                        Ok(u) => u.to_string(),
                        Err(_) => {
                            out.eprintln("[web] could not build search URL");
                            return Ok(true);
                        }
                    };
                    (
                        arg.to_string(),
                        search_url,
                        format!("Web search results for \"{arg}\""),
                    )
                };

                match fetch_url_as_text(&fetch_url).await {
                    Ok(text) => {
                        let preview: String = text.lines().take(3).collect::<Vec<_>>().join(" ");
                        let preview = truncate_str_bytes(&preview, 80);
                        out.println(&format!("[web] {} lines: {preview}…", text.lines().count()));
                        out.println("[web] Staged — send a message to use this context");
                        let block = format!("{label}:\n```text\n{text}\n```");
                        if let ReplOutput::Tui(st) = &out {
                            if let Ok(mut g) = st.lock() {
                                g.pending_context.push(block);
                            }
                        } else {
                            // In stdio mode: run a turn that uses the fetched text.
                            let prompt = format!(
                                "{label} <{source_url}>:\n\n```\n{text}\n```\n\nSummarize the most relevant findings."
                            );
                            let _ = self.runtime.run_turn(&prompt).await;
                        }
                    }
                    Err(e) => out.eprintln(&format!("[web] failed: {e}")),
                }
            }

            // ── /commit ───────────────────────────────────────────────────────
            "/commit" => {
                // Check for staged changes.
                let diff_out = Command::new("git")
                    .args(["diff", "--staged"])
                    .current_dir(self.runtime.workspace_root())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .await;
                let diff = match diff_out {
                    Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
                    Err(e) => {
                        out.eprintln(&format!("[commit] git error: {e}"));
                        return Ok(true);
                    }
                };
                if diff.trim().is_empty() {
                    out.eprintln("[commit] No staged changes — run `git add` first");
                    return Ok(true);
                }
                out.println("[commit] Generating commit message…");
                let prompt = format!(
                    "Write a git commit message for the following staged diff.\n\
                     Use Conventional Commits format (feat/fix/chore/docs/…).\n\
                     Output ONLY the commit message text — no code fences, no extra commentary.\n\
                     Keep the subject line ≤72 chars.\n\
                     \n\
                     ```diff\n{diff}\n```"
                );
                let msg = match self.runtime.run_turn(&prompt).await {
                    Ok(m) => m,
                    Err(e) => {
                        out.eprintln(&format!("[commit] model error: {e}"));
                        return Ok(true);
                    }
                };
                // Strip fences if model wrapped the message anyway.
                let msg = msg
                    .trim()
                    .trim_start_matches("```")
                    .trim_end_matches("```")
                    .trim()
                    .to_string();
                if msg.is_empty() {
                    out.eprintln("[commit] Model returned an empty message — aborting");
                    return Ok(true);
                }
                let commit_out = Command::new("git")
                    .args(["commit", "-m", &msg])
                    .current_dir(self.runtime.workspace_root())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()
                    .await;
                match commit_out {
                    Ok(o) if o.status.success() => {
                        let first_line = msg.lines().next().unwrap_or(&msg);
                        out.println(&format!("[commit] ✓ {first_line}"));
                    }
                    Ok(o) => {
                        let stderr = String::from_utf8_lossy(&o.stderr);
                        out.eprintln(&format!("[commit] git commit failed: {stderr}"));
                    }
                    Err(e) => out.eprintln(&format!("[commit] error: {e}")),
                }
            }

            _ => {}
        }
        Ok(true)
    }
}

/// The open PR's conversation and inline review comments, as text for the
/// model. `pr` is a number, or empty for the current branch's PR.
fn pr_comments(ws: &std::path::Path, pr: &str) -> Result<String, String> {
    let gh = |args: &[&str]| -> Result<String, String> {
        let o = std::process::Command::new("gh")
            .args(args)
            .current_dir(ws)
            .output()
            .map_err(|e| {
                format!("gh not found ({e}); install GitHub CLI and run `gh auth login`")
            })?;
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&o.stdout).to_string())
    };
    let mut view = vec!["pr", "view"];
    if !pr.is_empty() {
        view.push(pr);
    }
    view.extend(["--json", "number,title,url,body,comments,reviews"]);
    let info: serde_json::Value =
        serde_json::from_str(&gh(&view)?).map_err(|e| format!("unexpected gh output: {e}"))?;
    let number = info["number"].as_u64().ok_or("no pull request found")?;
    let repo = gh(&[
        "repo",
        "view",
        "--json",
        "nameWithOwner",
        "-q",
        ".nameWithOwner",
    ])?;
    let inline: serde_json::Value = serde_json::from_str(&gh(&[
        "api",
        "--paginate",
        &format!("repos/{}/pulls/{number}/comments", repo.trim()),
    ])?)
    .unwrap_or_default();

    let mut out = format!(
        "PR #{number}: {}\n{}\n",
        info["title"].as_str().unwrap_or(""),
        info["url"].as_str().unwrap_or("")
    );
    let author = |v: &serde_json::Value| v["author"]["login"].as_str().unwrap_or("?").to_string();
    for r in info["reviews"].as_array().into_iter().flatten() {
        let body = r["body"].as_str().unwrap_or("").trim();
        if !body.is_empty() {
            out.push_str(&format!(
                "\n[review by @{} — {}]\n{body}\n",
                author(r),
                r["state"].as_str().unwrap_or("")
            ));
        }
    }
    for c in info["comments"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "\n[comment by @{}]\n{}\n",
            author(c),
            c["body"].as_str().unwrap_or("").trim()
        ));
    }
    let mut n_inline = 0;
    for c in inline.as_array().into_iter().flatten() {
        n_inline += 1;
        let line = c["line"].as_u64().or_else(|| c["original_line"].as_u64());
        out.push_str(&format!(
            "\n[inline by @{} on {}{}]\n```diff\n{}\n```\n{}\n",
            c["user"]["login"].as_str().unwrap_or("?"),
            c["path"].as_str().unwrap_or("?"),
            line.map(|l| format!(":{l}")).unwrap_or_default(),
            c["diff_hunk"]
                .as_str()
                .unwrap_or("")
                .lines()
                .rev()
                .take(6)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n"),
            c["body"].as_str().unwrap_or("").trim()
        ));
    }
    if n_inline == 0
        && info["comments"].as_array().is_none_or(|a| a.is_empty())
        && info["reviews"].as_array().is_none_or(|a| a.is_empty())
    {
        return Err(format!("PR #{number} has no comments yet"));
    }
    Ok(out)
}

impl Repl {
    /// `/workflows`: open the screen, or `save <name> [#id]`, `run <name>
    /// [changes]`.
    fn workflows_command(&self, rest: &str, out: &ReplOutput<'_>) -> Result<WorkflowsDo, String> {
        use dcode_ai_core::tools::workflow_runs::{load, save, saved};
        let root = self.runtime.workspace_root();
        let (word, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let arg = arg.trim();
        match word {
            "" => {
                if let ReplOutput::Tui(st) = out
                    && let Ok(mut g) = st.lock()
                {
                    g.workflows_open = true;
                    return Ok(WorkflowsDo::Nothing);
                }
                Ok(WorkflowsDo::Say(format!(
                    "[workflows] saved here: {}",
                    names(&saved(root))
                )))
            }
            "list" => Ok(WorkflowsDo::Say(format!(
                "[workflows] saved here: {}\n  /workflows run <name> [changes]",
                names(&saved(root))
            ))),
            "save" => {
                let runs = self.runtime.workflow_runs().list();
                let (name, id) = match arg.rsplit_once('#') {
                    Some((n, id)) if id.trim().parse::<u32>().is_ok() => {
                        (n.trim(), id.trim().parse::<u32>().ok())
                    }
                    _ => (arg, None),
                };
                let run = match id {
                    Some(id) => runs.iter().find(|r| r.id == id),
                    None => runs.first(),
                }
                .ok_or("[workflows] no such workflow in this session")?;
                let path = save(root, name, &run.input)?;
                Ok(WorkflowsDo::Say(format!(
                    "[workflows] saved to {} · /workflows run {}",
                    path.strip_prefix(root).unwrap_or(&path).display(),
                    path.file_stem().unwrap_or_default().to_string_lossy()
                )))
            }
            "run" => {
                let (name, changes) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
                if name.is_empty() {
                    return Err("usage: /workflows run <name> [changes]".into());
                }
                Ok(WorkflowsDo::Prompt(
                    crate::tui::workflows_overlay::run_again_prompt(&load(root, name)?, changes),
                ))
            }
            _ => Err("usage: /workflows · list · save <name> [#id] · run <name> [changes]".into()),
        }
    }

    /// A syncer for the board's Jira link, when it's linked and its MCP
    /// server is configured.
    pub(super) fn board_syncer(&self) -> Option<std::sync::Arc<dcode_ai_cli::jira_sync::Syncer>> {
        let ws = self.runtime.workspace_root().to_path_buf();
        let link = dcode_ai_common::board::Board::load(&ws).jira?;
        let server = self
            .runtime
            .config()
            .mcp
            .servers
            .iter()
            .find(|s| s.name == link.server && s.enabled)
            .cloned()?;
        let mcp =
            dcode_ai_cli::jira_sync::ServerMcp::new(self.runtime.mcp_manager().clone(), server);
        Some(dcode_ai_cli::jira_sync::Syncer::spawn(
            std::sync::Arc::new(mcp),
            ws,
        ))
    }

    /// Starts (or restarts) the background Jira sync for the TUI.
    pub(super) fn start_board_sync(&self, out: &ReplOutput<'_>) {
        if let ReplOutput::Tui(st) = out
            && let Ok(mut g) = st.lock()
        {
            g.board_syncer = self.board_syncer();
        }
    }

    /// Sync now (a Jira card was made or moved).
    pub(super) fn kick_board_sync(&self, out: &ReplOutput<'_>) {
        if let ReplOutput::Tui(st) = out
            && let Ok(g) = st.lock()
            && let Some(s) = &g.board_syncer
        {
            s.kick();
        }
    }
}

impl Repl {
    /// Start the scheduled runs that are due (each at most once at a time)
    /// and report the ones that finished. Looks every 30 seconds.
    pub(super) fn tick_schedules(
        &mut self,
        tui_state: &std::sync::Arc<std::sync::Mutex<crate::tui::state::TuiSessionState>>,
    ) {
        use dcode_ai_cli::schedule::{Schedules, launch};
        if self
            .schedules_checked
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30))
        {
            return;
        }
        self.schedules_checked = Some(std::time::Instant::now());
        let ws = self.runtime.workspace_root().to_path_buf();
        let mut notes: Vec<String> = Vec::new();
        // Finished runs.
        self.schedule_runs
            .retain_mut(|(id, session, child, branch)| match child.try_wait() {
                Ok(Some(status)) => {
                    let changes = branch
                        .as_ref()
                        .map(|b| format!(" · its changes are on branch {b} (`dcode-ai worktrees merge {session}`)"))
                        .unwrap_or_default();
                    notes.push(format!(
                        "Scheduled run #{id} {} — /resume {session} to read it{changes}",
                        if status.success() {
                            "finished"
                        } else {
                            "ended with an error"
                        }
                    ));
                    false
                }
                Ok(None) => true,
                Err(_) => false,
            });
        // Due runs.
        let mut list = Schedules::load(&ws);
        let now = jiff::ZonedDateTime::now();
        let due = list.due(&now);
        let mut changed = false;
        for id in due {
            if self.schedule_runs.iter().any(|(i, _, _, _)| *i == id) {
                continue; // never overlaps itself
            }
            let Some(s) = list.items.iter().find(|s| s.id == id).cloned() else {
                continue;
            };
            // A lapsed sign-in would only fail the run: skip it and say why.
            if let Some(problem) = dcode_ai_cli::signin::known_problem() {
                notes.push(format!("Scheduled run #{id} skipped: {problem}"));
                list.started(id, "", &now);
                changed = true;
                continue;
            }
            match launch(&ws, &s) {
                Ok((session, child, branch)) => {
                    notes.push(format!(
                        "Scheduled run #{id} started: {}",
                        s.prompt.chars().take(60).collect::<String>()
                    ));
                    list.started(id, &session, &now);
                    self.schedule_runs.push((id, session, child, branch));
                }
                Err(e) => {
                    notes.push(format!("Scheduled run #{id} couldn't start: {e}"));
                    list.started(id, "", &now);
                }
            }
            changed = true;
        }
        if changed {
            let _ = list.save(&ws);
        }
        if notes.is_empty() {
            return;
        }
        if let Ok(mut g) = tui_state.lock() {
            for n in &notes {
                g.push_block(crate::tui::state::DisplayBlock::System(n.clone()));
            }
            g.touch_transcript();
            if g.notifications_enabled {
                crate::tui::notify::desktop_notify("dcode-ai", &notes.join(" · "));
            }
        }
    }
}

#[cfg(test)]
mod bestof_tests {
    use super::*;

    #[test]
    fn bestof_arguments() {
        let (n, m, t) = bestof_args("fix the flaky test").unwrap();
        assert_eq!((n, m.len(), t.as_str()), (2, 0, "fix the flaky test"));
        let (n, m, t) = bestof_args("3 --models opus,sonnet add retries").unwrap();
        assert_eq!(
            (n, m, t.as_str()),
            (
                3,
                vec!["opus".to_string(), "sonnet".to_string()],
                "add retries"
            )
        );
        let (n, ..) = bestof_args("--models=opus,sonnet,haiku speed it up").unwrap();
        assert_eq!(n, 3);
        assert!(bestof_args("5 do it").is_err());
        assert!(bestof_args("2 --models a,b,c do it").is_err());
        assert!(bestof_args("").is_err());
        // A number later in the task is part of it.
        assert_eq!(
            bestof_args("bump to 2 workers").unwrap().2,
            "bump to 2 workers"
        );
        let p = bestof_prompt(3, &["opus".into()]);
        assert!(p.contains("attempt 1 on `opus`, attempt 2 on the default model"));
    }

    #[test]
    fn sidekicks_come_and_go() {
        let mut list = Vec::new();
        assert!(sidekick_command(&mut list, "").contains("/sidekick reviewer"));
        sidekick_command(&mut list, "reviewer");
        assert!(sidekick_command(&mut list, "review").contains("already"));
        sidekick_command(&mut list, "tests");
        assert!(sidekick_command(&mut list, "sql").contains("at most"));
        assert!(sidekick_command(&mut list, "stop nobody").contains("no `nobody`"));
        assert_eq!(
            sidekick_command(&mut list, "stop tests"),
            "[sidekick] stopped"
        );
        assert_eq!(list.len(), 1);
        sidekick_command(&mut list, "stop");
        assert!(list.is_empty());
    }
}
