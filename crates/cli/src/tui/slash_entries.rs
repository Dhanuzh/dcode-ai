//! The slash command panel: its entries (hardcoded commands + discovered
//! skills), discovery/loading/filtering, and the small panel-visibility and
//! height helpers. Extracted from `tui::app`.

use std::path::{Path, PathBuf};

use dcode_ai_core::skills::{SkillCatalog, SkillSource};

use crate::slash_commands::SLASH_COMMANDS;

/// Max command rows shown in the slash/at panels before scrolling.
pub(crate) const SLASH_PANEL_MAX_ROWS: usize = 8;

/// A command's options: (option, needs more text after it, what it does).
type Options = &'static [(&'static str, bool, &'static str)];

/// The options of commands that take them, for the dropdown after
/// `/command `: (command, [(option, needs more text after it, what it does)]).
pub(crate) const SUBCOMMANDS: &[(&str, Options)] = &[
    (
        "/video",
        &[
            ("list", false, "your recordings"),
            (
                "open",
                false,
                "play the newest (or `open <id> contact|preview|short`)",
            ),
            (
                "preview",
                false,
                "a quick low-resolution draft to check timing",
            ),
            ("render", false, "render again from the edit list"),
            (
                "render all",
                false,
                "re-render every recording (after a style change)",
            ),
            (
                "edit",
                true,
                "change it in plain words — \"under 30 s, no music\"",
            ),
            ("short", false, "add a 9:16 version (Shorts, Reels, Status)"),
            (
                "script",
                false,
                "the narration lines and which have your voice",
            ),
            ("voice", false, "record your own narration, line by line"),
            (
                "hear",
                false,
                "check your takes against the script (Whisper)",
            ),
            ("note", true, "a review note: <line> <what to change>"),
            ("notes", false, "the open review notes"),
            ("fix", false, "the agent fixes what /video check found"),
            ("apply", false, "the agent applies the review notes"),
            ("translate", true, "another language: <language>"),
            ("status", false, "takes, renders, approval"),
            ("approve", false, "sign off on what's rendered"),
            ("publish", false, "upload folders per platform"),
            ("setup", false, "download ffmpeg (MP4 and music)"),
            (
                "setup voice",
                false,
                "download Piper, a natural draft voice (or `setup voice <name>`)",
            ),
            (
                "voices",
                false,
                "Piper voices: installed, to download, in use",
            ),
            ("voices try", true, "hear a voice: <name> [text]"),
            ("voices use", true, "draft voice from now on: <name> [id]"),
            ("steps", false, "the recording's steps, numbered"),
            (
                "check",
                false,
                "edit report: length, long narration, cut-away lines, merged zooms",
            ),
            (
                "timeline",
                false,
                "the edit as a time bar: kept parts, zooms, lines",
            ),
            (
                "timeline edit",
                false,
                "move lines and zooms with the arrow keys",
            ),
            ("nudge", true, "<line|zoom-N> <±seconds>: move one"),
            (
                "autoedit",
                false,
                "cut and zoom by where the screen changes (screen recordings)",
            ),
            (
                "doc",
                false,
                "a step-by-step how-to guide (Markdown + HTML)",
            ),
            (
                "brand",
                false,
                "the brand kit: logo, colours, font, intro/outro (`brand init`)",
            ),
            ("redo", true, "re-record one step: <step>"),
            ("frames", false, "the stills, drawn in the terminal"),
            (
                "show",
                false,
                "the contact sheet (or `show <id> <frame>`) in the terminal",
            ),
        ],
    ),
    (
        "/record",
        &[
            (
                "--stills",
                true,
                "one sharp still per step (dashboards, reports)",
            ),
            (
                "--screen",
                true,
                "the whole screen: desktop apps, the terminal",
            ),
            ("--webcam", true, "your camera in a corner bubble too"),
        ],
    ),
    (
        "/dive",
        &[
            ("<task>", true, "look at the screen and do it; Esc stops"),
            ("guide", true, "point at what to click; you do the clicking"),
            ("on", false, "every prompt dives, typed or spoken"),
            ("off", false, "back to normal prompts"),
            (
                "voice",
                false,
                "dive hands-free: talk any time, even while it works",
            ),
            (
                "panel",
                true,
                "open the side panel · panel off keeps it closed",
            ),
            (
                "setup",
                false,
                "optional: add DeskDive too (the desktop tool is built in)",
            ),
            ("remove", false, "take DeskDive out again"),
        ],
    ),
    (
        "/talk",
        &[
            ("send", false, "say it and send it"),
            (
                "loop",
                false,
                "hands-free: it answers aloud, then listens again",
            ),
            ("test", false, "check the microphone"),
            (
                "ptt",
                false,
                "push-to-talk: speak, then Enter to send (no pause detection)",
            ),
            (
                "wake",
                false,
                "hands-free: say \"hey dcode\", then what you need",
            ),
            (
                "lang",
                false,
                "any language: answers in the language you speak (`lang ta` for Tamil)",
            ),
            (
                "voice",
                false,
                "the voice replies are read in (Piper or Windows)",
            ),
            ("persona", false, "how replies sound: calm, brief, cheerful"),
            (
                "call",
                false,
                "a spoken conversation: replies read as they're written, talk over them to cut in",
            ),
            (
                "check",
                false,
                "walk through mic, pauses, wake word, push-to-talk, voice",
            ),
            (
                "model",
                false,
                "the speech model: tiny.en, base.en, small.en, tiny, base, small",
            ),
        ],
    ),
    ("/standup", &[("voice", false, "talk through your day")]),
    (
        "/slack",
        &[("on", false, "start answering"), ("off", false, "stop")],
    ),
    (
        "/teams",
        &[("on", false, "start answering"), ("off", false, "stop")],
    ),
    (
        "/sounds",
        &[("on", false, "turn on"), ("off", false, "turn off")],
    ),
    (
        "/watch",
        &[
            ("lan", false, "share on this network"),
            ("stop", false, "stop sharing"),
        ],
    ),
    (
        "/invite",
        &[
            ("web", false, "join from a browser"),
            ("relay", true, "through a relay: <host:port>"),
            ("stop", false, "close the invite"),
        ],
    ),
    ("/todo", &[("done", true, "tick one off: <n>")]),
    (
        "/board",
        &[
            ("add", true, "a card: [jira] <title>"),
            ("work", true, "work on a card: <KEY> [worktree]"),
            ("plan", true, "plan cards for a goal: <goal>"),
            ("run", false, "let agents work the board"),
            ("jira", true, "link a Jira project: <PROJECT> [me] [sprint]"),
        ],
    ),
    (
        "/schedule",
        &[
            ("add", true, "\"weekdays 09:00\" [--auto] <what to do>"),
            ("list", false, "scheduled runs"),
            ("run", true, "run one now: <n>"),
            ("pause", true, "<n>"),
            ("resume", true, "<n>"),
            ("rm", true, "<n>"),
        ],
    ),
    (
        "/app",
        &[
            ("open", true, "<name|path> [--new]"),
            ("connect", true, "<name> <port>"),
            ("list", false, "connected apps"),
            ("close", false, "close it"),
        ],
    ),
    (
        "/browser",
        &[
            ("status", false, "what it's connected to"),
            (
                "doctor",
                false,
                "check each step of reaching dsurf / Chrome",
            ),
            (
                "use",
                true,
                "<auto|chrome|dsurf>: which browser (saved as default)",
            ),
            ("open", false, "open it (optionally a url)"),
            ("connect", true, "<port>"),
            ("save", false, "save the recorded steps"),
            ("remember", false, "keep this site's sign-in for next time"),
            ("forget", true, "<site>: drop a remembered sign-in"),
            (
                "test save",
                true,
                "<name>: the saved steps as a smoke test, with a baseline",
            ),
            (
                "test run",
                false,
                "replay the smoke tests and compare screenshots",
            ),
            ("close", false, "close it"),
        ],
    ),
    (
        "/move",
        &[("import", true, "<file>: a session from another computer")],
    ),
    (
        "/files",
        &[("open", false, "the files panel full screen (Esc returns)")],
    ),
    (
        "/queue",
        &[
            ("drop", true, "<n>: remove one queued message"),
            ("clear", false, "remove all queued messages"),
        ],
    ),
    (
        "/split",
        &[
            ("right", false, "a pane to the right (Alt+\\)"),
            ("below", false, "a pane below (Alt+-)"),
            ("next", false, "write to the next pane (Alt+O)"),
            ("term", false, "a shell in a pane (Alt+T shows / hides)"),
            ("show", false, "change what the focused pane shows (Alt+A)"),
            ("close", false, "close the focused pane (Alt+W)"),
        ],
    ),
    (
        "/dashboard",
        &[
            (
                "left off",
                false,
                "hide the sessions panel (left on: show it)",
            ),
            (
                "right off",
                false,
                "hide the side panel (right on: show it)",
            ),
            ("reset", false, "panel widths and panels back to default"),
        ],
    ),
    (
        "/copy",
        &[
            (
                "code",
                false,
                "the newest code block (`code 2`: the one before)",
            ),
            ("link", false, "the newest link"),
        ],
    ),
    ("/budget", &[("off", false, "no budget (or /budget <usd>)")]),
    (
        "/feedback",
        &[
            (
                "bug",
                true,
                "[note]: a prefilled GitHub issue + report file",
            ),
            ("feature", true, "[note]: a prefilled feature request"),
            (
                "good",
                true,
                "[note]: the last reply was good (kept locally)",
            ),
            (
                "bad",
                true,
                "[note]: the last reply was wrong (kept locally)",
            ),
            ("security", false, "report a vulnerability privately"),
            ("list", false, "your ratings so far"),
        ],
    ),
    (
        "/checkpoint",
        &[
            ("list", false, "the saved checkpoints"),
            ("restore", true, "<n>: put the working tree back"),
            ("drop", true, "<n>: delete one"),
        ],
    ),
    (
        "/plugins",
        &[
            (
                "install",
                true,
                "<folder | owner/repo | git URL | name@market>: shows what it runs",
            ),
            ("enable", true, "<name>"),
            ("disable", true, "<name>"),
        ],
    ),
    (
        "/goal",
        &[
            ("pause", false, "pause the objective"),
            ("resume", false, "resume it"),
            ("clear", false, "drop it"),
        ],
    ),
    (
        "/cost",
        &[
            ("today", false, "today's spend"),
            ("week", false, "this week"),
            ("month", false, "this month"),
        ],
    ),
    ("/replay", &[("--gif", false, "as a GIF too")]),
    (
        "/effort",
        &[
            ("low", false, "quick answers"),
            ("medium", false, "balanced"),
            ("high", false, "think harder"),
            ("xhigh", false, "think much harder"),
            ("max", false, "the most thinking"),
        ],
    ),
    (
        "/permission-bypass",
        &[
            ("on", false, "skip approval prompts"),
            ("off", false, "ask again"),
            ("toggle", false, "switch"),
        ],
    ),
    (
        "/transcript",
        &[
            ("today", false, "today's conversations"),
            ("week", false, "this week"),
            ("month", false, "this month"),
        ],
    ),
    ("/bashes", &[("kill", true, "stop one: <id>")]),
    (
        "/tasks",
        &[("stop", true, "stop one: sh<N> · job<N> · #<N> · goal")],
    ),
    (
        "/memory",
        &[
            ("forget", true, "remove a note: <id>"),
            ("tidy", false, "show duplicates to drop"),
            ("tidy apply", false, "drop the duplicates"),
            ("auto on", false, "the agent saves notes by itself"),
            ("auto off", false, "only when you ask"),
        ],
    ),
    (
        "/permissions",
        &[
            ("mode", false, "pick the permission mode"),
            ("allow", true, "always allow: <rule> [--user|--project]"),
            ("ask", true, "always ask: <rule> [--user|--project]"),
            ("deny", true, "never allow: <rule> [--user|--project]"),
            ("remove", true, "drop a rule: <rule>"),
            ("default", false, "ask before edits and commands"),
            ("plan", false, "read-only planning"),
            ("accept-edits", false, "edits without asking"),
            ("auto", false, "a model checks each action"),
            ("dont-ask", false, "deny what isn't allowed, never prompt"),
            ("bypass-permissions", false, "no checks at all"),
        ],
    ),
    (
        "/hooks",
        &[
            (
                "add",
                true,
                "<event> [--matcher <tool>] [--blocking] [--user] <command>",
            ),
            ("remove", true, "<event> <n> [--user]"),
        ],
    ),
    (
        "/mcp",
        &[("test", false, "check the servers answer (or `test <name>`)")],
    ),
    (
        "/project-config",
        &[
            ("model", false, "save the current model for the team"),
            ("mode", false, "save the current mode for the team"),
        ],
    ),
    ("/export", &[("copy", false, "to the clipboard")]),
    ("/share", &[("copy", false, "to the clipboard")]),
    ("/side", &[("end", false, "back to the main conversation")]),
    ("/stop", &[("all", false, "every background job")]),
    (
        "/provider",
        &[
            ("anthropic", false, "Claude"),
            ("copilot", false, "GitHub Copilot"),
            ("codex", false, "Codex (ChatGPT plan)"),
            ("openrouter", false, "OpenRouter (many providers' models)"),
        ],
    ),
    (
        "/update",
        &[
            ("--check", false, "only check for a new version"),
            ("--force", false, "reinstall even if up to date"),
        ],
    ),
    (
        "/context",
        &[("config", false, "back to the configured context size")],
    ),
];

fn options_of(cmd: &str) -> Option<Options> {
    SUBCOMMANDS
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(cmd))
        .map(|(_, o)| *o)
}

/// Commands listed with their option (`/compact --preview`,
/// `/project add`): (command, option).
fn listed_options() -> impl Iterator<Item = (&'static str, &'static str)> {
    SLASH_COMMANDS.iter().filter_map(|c| c.split_once(' '))
}

/// Commands whose values come from the session (`SlashEntry::Value`).
const VALUE_COMMANDS: &[&str] = &["/models", "/theme", "/mcp", "/agents"];

fn value_command(cmd: &str) -> Option<&'static str> {
    VALUE_COMMANDS
        .iter()
        .find(|c| c.eq_ignore_ascii_case(cmd))
        .copied()
}

/// Whether `cmd` has options to drop down.
fn has_options(cmd: &str) -> bool {
    options_of(cmd).is_some()
        || value_command(cmd).is_some()
        || listed_options().any(|(c, _)| c.eq_ignore_ascii_case(cmd))
}

/// `/command partial` with a command that has options: (command, partial).
fn option_query(buffer: &str) -> Option<(&str, &str)> {
    let (cmd, rest) = buffer.split_once(' ')?;
    if !cmd.starts_with('/') || !has_options(cmd) {
        return None;
    }
    // One level: "setup voice" is a single option, so allow its space.
    let opts = options_of(cmd).unwrap_or(&[]);
    if rest.contains(' ')
        && value_command(cmd).is_none()
        && !opts
            .iter()
            .any(|o| o.0.starts_with(rest) && o.0.contains(' '))
    {
        return None;
    }
    Some((cmd, rest))
}

/// The slash panel shows while the buffer is a bare `/command` token, or a
/// command with options followed by a space (its options drop down).
pub(crate) fn slash_panel_visible(buffer: &str) -> bool {
    buffer.starts_with('/') && (!buffer.contains(' ') || option_query(buffer).is_some())
}

/// Rows of the `/` panel, card included. `extra` is what the selected entry's
/// description takes beyond its first row; a long list scrolls instead.
pub(crate) fn slash_panel_height(filtered_len: usize, extra: usize) -> u16 {
    if filtered_len == 0 {
        return 0;
    }
    (filtered_len + extra).min(SLASH_PANEL_MAX_ROWS + 1) as u16 + crate::tui::popup::FRAME_H
}

/// Entry for the slash panel: either a hardcoded command or a discovered skill.
#[derive(Clone)]
pub enum SlashEntry {
    Command(&'static str),
    /// One option of a command (`/video render`).
    Option {
        command: &'static str,
        option: &'static str,
        /// Needs more text after it (the prompt waits for it).
        more: bool,
        what: &'static str,
    },
    Skill {
        command: String,
        description: Option<String>,
        source: SkillSource,
    },
    /// A prompt an MCP server offers: `/server:name [arguments]`.
    McpPrompt {
        command: String,
        description: String,
        /// It has a required argument: picking it waits for the text.
        needs_args: bool,
    },
    /// A value of a command that comes from the session (`/models <name>`,
    /// `/theme <name>`, `/mcp test <server>`). Picking it runs it.
    Value {
        command: &'static str,
        value: String,
        what: String,
    },
}

impl SlashEntry {
    /// What picking it puts in the prompt: a command with options ends in a
    /// space (its options drop down), an option needing more text too.
    pub(crate) fn completion(&self) -> String {
        match self {
            SlashEntry::Command(c) if has_options(c) => format!("{c} "),
            SlashEntry::Option { more: true, .. }
            | SlashEntry::McpPrompt {
                needs_args: true, ..
            } => format!("{} ", self.command_str()),
            _ => self.command_str(),
        }
    }

    /// Whether picking it should wait for more text instead of running.
    pub(crate) fn needs_more(&self) -> bool {
        matches!(
            self,
            SlashEntry::Option { more: true, .. }
                | SlashEntry::McpPrompt {
                    needs_args: true,
                    ..
                }
        )
    }

    pub(crate) fn command_str(&self) -> String {
        match self {
            SlashEntry::Command(s) => s.to_string(),
            SlashEntry::Option {
                command,
                option: "",
                ..
            } => command.to_string(),
            SlashEntry::Option {
                command, option, ..
            } => format!("{command} {option}"),
            SlashEntry::Skill { command, .. } => format!("/{command}"),
            SlashEntry::Value { command, value, .. } => format!("{command} {value}"),
            SlashEntry::McpPrompt { command, .. } => format!("/{command}"),
        }
    }

    /// One-line description shown beside the command in the popup (Codex-style).
    pub(crate) fn description_text(&self) -> String {
        match self {
            SlashEntry::Command(s) => {
                crate::slash_commands::slash_command_description(s).to_string()
            }
            SlashEntry::Option { what, .. } => what.to_string(),
            SlashEntry::Value { what, .. } => what.clone(),
            SlashEntry::McpPrompt { description, .. } => description.clone(),
            SlashEntry::Skill {
                description,
                source,
                ..
            } => {
                let tag = match source {
                    SkillSource::AgentsMd => "AGENTS.md skill",
                    SkillSource::FileSystem => "skill",
                    SkillSource::CommandFile => "custom command",
                };
                match description {
                    Some(desc) => desc.clone(),
                    None => tag.to_string(),
                }
            }
        }
    }
}

/// Collect skills from SkillCatalog for slash panel display.
pub(crate) fn collect_skill_entries(
    workspace_root: &Path,
    skill_dirs: &[PathBuf],
) -> Vec<SlashEntry> {
    match SkillCatalog::discover(workspace_root, skill_dirs) {
        Ok(skills) => skills
            .into_iter()
            // Hide the auto-generated AGENTS.md "learned-*" memory skills —
            // they clutter the command list and aren't user-invokable commands.
            .filter(|s| !s.command.starts_with("learned-"))
            .map(|s| SlashEntry::Skill {
                command: s.command,
                description: s.description,
                source: s.source,
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Load all slash-commands: hardcoded commands + discovered skills.
pub(crate) fn load_slash_entries(
    workspace_root: &Path,
    skill_dirs: &[PathBuf],
    values: &[(String, String, String)],
    prompts: &[dcode_ai_core::tools::mcp::McpPrompt],
) -> Vec<SlashEntry> {
    let mut entries: Vec<SlashEntry> = SLASH_COMMANDS
        .iter()
        .map(|c| SlashEntry::Command(c))
        .collect();

    // Add discovered skills
    entries.extend(collect_skill_entries(workspace_root, skill_dirs));

    // Sort by command name
    entries.sort_by(|a, b| {
        a.command_str()
            .to_lowercase()
            .cmp(&b.command_str().to_lowercase())
    });
    entries.dedup_by(|a, b| a.command_str().eq_ignore_ascii_case(&b.command_str()));
    // Each command with options: first, the command on its own.
    let mut bases: Vec<&'static str> = SUBCOMMANDS.iter().map(|(c, _)| *c).collect();
    bases.extend(listed_options().map(|(c, _)| c));
    bases.extend(VALUE_COMMANDS.iter().copied());
    bases.sort_unstable();
    bases.dedup();
    for command in bases {
        if let Some(c) = SLASH_COMMANDS.iter().find(|c| **c == command) {
            entries.push(SlashEntry::Option {
                command: c,
                option: "",
                more: false,
                what: crate::slash_commands::slash_command_description(c),
            });
        }
    }
    // Commands listed with an option become that command's options too.
    for (command, option) in listed_options() {
        if options_of(command).is_none() {
            entries.push(SlashEntry::Option {
                command,
                option,
                more: false,
                what: crate::slash_commands::slash_command_description(&format!(
                    "{command} {option}"
                )),
            });
        }
    }
    // Commands' options, in their own order (shown after `/command `).
    for (command, opts) in SUBCOMMANDS {
        for (option, more, what) in *opts {
            entries.push(SlashEntry::Option {
                command,
                option,
                more: *more,
                what,
            });
        }
    }
    // The MCP servers' prompts.
    for p in prompts {
        let args: Vec<String> = p
            .arguments
            .iter()
            .map(|(a, req)| {
                if *req {
                    format!("<{a}>")
                } else {
                    format!("[{a}]")
                }
            })
            .collect();
        entries.push(SlashEntry::McpPrompt {
            command: p.command(),
            description: format!(
                "{}{} ({} MCP)",
                if args.is_empty() {
                    String::new()
                } else {
                    format!("{} · ", args.join(" "))
                },
                p.description.as_deref().unwrap_or("MCP prompt"),
                p.server
            ),
            needs_args: p.arguments.iter().any(|(_, req)| *req),
        });
    }
    // Values from the session, then the themes.
    for (command, value, what) in values {
        if let Some(command) = value_command(command) {
            entries.push(SlashEntry::Value {
                command,
                value: value.clone(),
                what: what.clone(),
            });
        }
    }
    let current = crate::tui::theme::current().name;
    for t in crate::tui::theme::ALL_THEMES {
        entries.push(SlashEntry::Value {
            command: "/theme",
            value: t.name.to_string(),
            what: if t.name == current {
                format!("{} (current)", t.label)
            } else {
                t.label.to_string()
            },
        });
    }
    entries
}

/// Filter slash entries by buffer prefix.
pub(crate) fn filter_slash_entries<'a>(
    entries: &'a [SlashEntry],
    buffer: &str,
) -> Vec<&'a SlashEntry> {
    if !slash_panel_visible(buffer) {
        return Vec::new();
    }
    // After `/command `: that command's options, in order.
    if let Some((cmd, partial)) = option_query(buffer) {
        let partial = partial.to_lowercase();
        let starts: Vec<&SlashEntry> = entries
            .iter()
            .filter(|e| match e {
                SlashEntry::Option {
                    command, option, ..
                } => command.eq_ignore_ascii_case(cmd) && option.starts_with(&partial),
                SlashEntry::Value { command, value, .. } => {
                    command.eq_ignore_ascii_case(cmd) && value.to_lowercase().starts_with(&partial)
                }
                _ => false,
            })
            .collect();
        if !starts.is_empty() || partial.len() < 3 {
            return starts;
        }
        return entries
            .iter()
            .filter(|e| match e {
                SlashEntry::Option {
                    command, option, ..
                } => command.eq_ignore_ascii_case(cmd) && option.contains(&partial),
                SlashEntry::Value { command, value, .. } => {
                    command.eq_ignore_ascii_case(cmd) && value.to_lowercase().contains(&partial)
                }
                _ => false,
            })
            .collect();
    }
    let needle = buffer.trim_start_matches('/').to_lowercase();
    let recent = recent_commands();
    // Recently used first (when they match), then commands that start
    // with what's typed, then ones that mention it anywhere (name or
    // description) — each by group, then name.
    let mut ranked: Vec<(u8, usize, u8, String, &SlashEntry)> = entries
        .iter()
        .filter(|e| !matches!(e, SlashEntry::Option { .. } | SlashEntry::Value { .. }))
        .filter_map(|e| {
            let cmd = e.command_str();
            let name = cmd.trim_start_matches('/').to_lowercase();
            let tier = if name.starts_with(&needle) {
                1
            } else if needle.len() >= 3
                && (name.contains(&needle) || e.description_text().to_lowercase().contains(&needle))
            {
                2
            } else {
                return None;
            };
            let recency = recent.iter().position(|r| *r == cmd);
            let (tier, rank) = match recency {
                Some(i) if tier == 1 => (0, i),
                _ => (tier, 0),
            };
            Some((tier, rank, command_group(&cmd).0, name, e))
        })
        .collect();
    ranked.sort_by(|a, b| (a.0, a.1, a.2, &a.3).cmp(&(b.0, b.1, b.2, &b.3)));
    ranked.into_iter().map(|r| r.4).collect()
}

/// The group a command belongs to in the `/` menu: its order and name.
pub(crate) fn command_group(cmd: &str) -> (u8, &'static str) {
    const GROUPS: &[(&str, &[&str])] = &[
        (
            "Session",
            &[
                "/resume",
                "/detach",
                "/new",
                "/clear",
                "/fork",
                "/rewind",
                "/auto",
                "/undo",
                "/redo",
                "/rename",
                "/session-name",
                "/sessions",
                "/sessions-clean",
                "/delete",
                "/export",
                "/replay",
                "/record",
                "/video",
                "/share",
                "/handoff",
                "/side",
                "/btw",
                "/retry",
                "/stop",
                "/quit",
                "/exit",
                "/q",
                "/logs",
                "/attach",
                "/input",
            ],
        ),
        (
            "Context & cost",
            &[
                "/context",
                "/compact",
                "/cost",
                "/usage",
                "/stats",
                "/insights",
                "/memory",
                "/effort",
                "/model",
                "/models",
                "/think",
                "/add-dir",
            ],
        ),
        (
            "Board & Jira",
            &["/board", "/plan", "/grill", "/goal", "/goals", "/todo"],
        ),
        (
            "Team",
            &[
                "/invite", "/join", "/chat", "/people", "/kick", "/call", "/mute", "/watch",
                "/office",
            ],
        ),
        (
            "Agents & tools",
            &[
                "/agents",
                "/back",
                "/browser",
                "/app",
                "/mcp",
                "/plugins",
                "/plugin",
                "/skills",
                "/hooks",
                "/run-bg",
                "/schedule",
                "/fleet",
                "/bestof",
                "/workflows",
                "/sidekick",
                "/dive",
                "/loop",
                "/subtask",
                "/autofix-pr",
                "/advisor",
                "/auto-mode-setup",
                "/team-onboarding",
                "/skill-doctor",
                "/focus",
                "/brief",
                "/color",
                "/motion",
                "/tour",
                "/bashes",
                "/tasks",
                "/ps",
                "/diff",
                "/diagram",
                "/talk",
                "/standup",
                "/slack",
                "/teams",
                "/review",
                "/verify",
                "/second-opinion",
                "/security-review",
                "/pr-comments",
                "/init",
                "/ide",
            ],
        ),
        (
            "Settings",
            &[
                "/config",
                "/theme",
                "/permissions",
                "/mode",
                "/vim",
                "/trust",
                "/sounds",
                "/speak",
                "/terminal-setup",
                "/statusline",
                "/keymaps",
                "/login",
                "/logout",
                "/connect",
                "/setup",
                "/reload",
                "/restart",
            ],
        ),
        (
            "Help",
            &[
                "/help",
                "/status",
                "/release-notes",
                "/doctor",
                "/dashboard",
                "/dash",
                "/split",
                "/term",
                "/queue",
                "/transcript",
            ],
        ),
    ];
    for (i, (name, cmds)) in GROUPS.iter().enumerate() {
        if cmds.contains(&cmd) {
            return (i as u8, name);
        }
    }
    (GROUPS.len() as u8, "")
}

/// Recently used commands, newest first (`~/.dcode-ai/recent-commands`),
/// read once and kept in memory.
static RECENT: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);
const RECENT_KEEP: usize = 12;

fn recent_path() -> Option<PathBuf> {
    dcode_ai_common::config::dcode_ai_home_dir().map(|h| h.join("recent-commands"))
}

pub(crate) fn recent_commands() -> Vec<String> {
    let Ok(mut r) = RECENT.lock() else {
        return Vec::new();
    };
    r.get_or_insert_with(|| {
        if cfg!(test) {
            return Vec::new();
        }
        recent_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| {
                t.lines()
                    .map(str::to_string)
                    .filter(|l| l.starts_with('/'))
                    .collect()
            })
            .unwrap_or_default()
    })
    .clone()
}

/// Remember `cmd` (e.g. `/board`) as just used.
pub fn record_recent_command(cmd: &str) {
    if !cmd.starts_with('/') || cmd.len() < 2 || cmd.contains(char::is_whitespace) {
        return;
    }
    let mut list = recent_commands();
    list.retain(|c| c != cmd);
    list.insert(0, cmd.to_string());
    list.truncate(RECENT_KEEP);
    if let Ok(mut r) = RECENT.lock() {
        *r = Some(list.clone());
    }
    if !cfg!(test)
        && let Some(p) = recent_path()
    {
        let _ = std::fs::write(p, list.join("\n") + "\n");
    }
}

#[cfg(test)]
mod tests {
    /// Every option the `/` menu offers is one its command's handler knows:
    /// the option's first word appears as a string the handlers match on.
    /// (A renamed or removed subcommand fails here, not in front of a user.)
    #[test]
    fn every_menu_option_is_handled() {
        let handlers = [
            include_str!("../repl.rs"),
            include_str!("../feedback.rs"),
            include_str!("../repl_helpers.rs"),
            include_str!("../repl/cmd_choice.rs"),
            include_str!("../repl/cmd_doctor.rs"),
            include_str!("../repl/cmd_ext.rs"),
            include_str!("../repl/cmd_info.rs"),
            include_str!("../repl/cmd_mcp.rs"),
            include_str!("../repl/cmd_session.rs"),
            include_str!("../repl/cmd_settings.rs"),
            include_str!("../repl/cmd_team.rs"),
            include_str!("../repl/cmd_work.rs"),
            include_str!("app.rs"),
            include_str!("app/keys.rs"),
            include_str!("split.rs"),
        ]
        .concat();
        let mut missing = Vec::new();
        for (command, options) in SUBCOMMANDS {
            for (option, _, _) in options.iter() {
                // Placeholders (`<n>`) and free-text examples aren't words
                // a handler matches.
                let word = option.split_whitespace().next().unwrap_or("");
                if word.starts_with('<') || word.is_empty() {
                    continue;
                }
                let quoted = format!("\"{word}\"");
                let in_pattern = format!("\"{word}\" |");
                let in_list = format!("| \"{word}\"");
                if !(handlers.contains(&quoted)
                    || handlers.contains(&in_pattern)
                    || handlers.contains(&in_list))
                {
                    missing.push(format!("{command} {option}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "menu options no handler knows: {missing:?}"
        );
    }

    use super::*;

    fn cmds(list: &[&'static str]) -> Vec<SlashEntry> {
        list.iter().map(|c| SlashEntry::Command(c)).collect()
    }

    fn names(v: Vec<&SlashEntry>) -> Vec<String> {
        v.into_iter().map(|e| e.command_str()).collect()
    }

    #[test]
    fn grouped_recent_first_and_found_by_description() {
        let all = cmds(&[
            "/theme", "/compact", "/board", "/context", "/resume", "/cost",
        ]);
        // Grouped: Session, then Context & cost, then Board, then Settings.
        let by_group = names(filter_slash_entries(&all, "/"));
        assert_eq!(by_group[0], "/resume");
        assert_eq!(by_group.last().unwrap(), "/theme");
        // Prefix first.
        assert_eq!(
            names(filter_slash_entries(&all, "/co")),
            ["/compact", "/context", "/cost"]
        );
        // A word from a description finds the command (`/board` mentions Jira).
        assert!(names(filter_slash_entries(&all, "/jira")).contains(&"/board".to_string()));
        // Just used: on top.
        record_recent_command("/cost");
        assert_eq!(names(filter_slash_entries(&all, "/co"))[0], "/cost");
        assert_eq!(names(filter_slash_entries(&all, "/"))[0], "/cost");
        // Not a slash panel: nothing.
        assert!(filter_slash_entries(&all, "/co x").is_empty());
    }

    #[test]
    fn session_values_drop_down_and_narrow() {
        let values = vec![
            (
                "/models".into(),
                "claude-opus-5-5".into(),
                "current model".into(),
            ),
            (
                "/models".into(),
                "claude-haiku-5-5".into(),
                "used lately".into(),
            ),
            ("/mcp".into(), "test github".into(), "check".into()),
            ("/mcp".into(), "test jira".into(), "check".into()),
            ("/mcp".into(), "reconnect jira".into(), "again".into()),
            ("/agents".into(), "reviewer".into(), "reviews".into()),
        ];
        let prompts = vec![dcode_ai_core::tools::mcp::McpPrompt {
            server: "gh".into(),
            name: "review".into(),
            description: Some("Review a PR".into()),
            arguments: vec![("pr".into(), true)],
        }];
        let all = load_slash_entries(std::path::Path::new("/nonexistent"), &[], &values, &prompts);
        let names = |v: Vec<&SlashEntry>| v.iter().map(|e| e.command_str()).collect::<Vec<_>>();
        // An MCP prompt is a command of its own, waiting for its argument.
        let found = filter_slash_entries(&all, "/gh:");
        assert_eq!(names(found.clone()), ["/gh:review"]);
        assert_eq!(found[0].completion(), "/gh:review ");
        assert!(
            found[0]
                .description_text()
                .starts_with("<pr> · Review a PR (gh MCP)")
        );
        let models = names(filter_slash_entries(&all, "/models "));
        assert_eq!(
            models,
            [
                "/models",
                "/models claude-opus-5-5",
                "/models claude-haiku-5-5"
            ]
        );
        assert_eq!(
            names(filter_slash_entries(&all, "/models claude-h")),
            ["/models claude-haiku-5-5"]
        );
        // Words after the option keep narrowing.
        assert_eq!(
            names(filter_slash_entries(&all, "/mcp test j")),
            ["/mcp test jira"]
        );
        assert_eq!(
            names(filter_slash_entries(&all, "/mcp rec")),
            ["/mcp reconnect jira"]
        );
        assert!(
            names(filter_slash_entries(&all, "/agents ")).contains(&"/agents reviewer".to_string())
        );
        assert!(
            names(filter_slash_entries(&all, "/theme ")).contains(&"/theme dracula".to_string())
        );
        // Values never crowd the root list.
        assert!(
            !names(filter_slash_entries(&all, "/mo"))
                .iter()
                .any(|n| n.contains(' '))
        );
        // Picking `/models` waits for a value.
        assert_eq!(SlashEntry::Command("/models").completion(), "/models ");
    }

    #[test]
    fn a_commands_options_drop_down_after_a_space() {
        let all = load_slash_entries(std::path::Path::new("/nonexistent"), &[], &[], &[]);
        let names = |v: Vec<&SlashEntry>| v.iter().map(|e| e.command_str()).collect::<Vec<_>>();
        // Options never crowd the root list.
        assert!(
            !names(filter_slash_entries(&all, "/vid"))
                .iter()
                .any(|n| n.contains(' '))
        );
        // `/video ` lists every option, in order.
        let opts = names(filter_slash_entries(&all, "/video "));
        assert_eq!(
            opts.first().map(String::as_str),
            Some("/video"),
            "on its own first"
        );
        assert_eq!(opts.get(1).map(String::as_str), Some("/video list"));
        // Options listed as commands (`/project add`) drop down too.
        let project = names(filter_slash_entries(&all, "/project "));
        assert!(project.contains(&"/project add".to_string()), "{project:?}");
        assert!(opts.contains(&"/video translate".to_string()));
        assert!(opts.len() >= 15, "{opts:?}");
        // Typing narrows them; a two-word option still matches.
        assert_eq!(
            names(filter_slash_entries(&all, "/video tr")),
            ["/video translate"]
        );
        assert_eq!(
            names(filter_slash_entries(&all, "/video setup v")),
            ["/video setup voice"]
        );
        // Picking: a command with options opens them; an option needing
        // text waits for it.
        let video = all.iter().find(|e| e.command_str() == "/video").unwrap();
        assert_eq!(video.completion(), "/video ");
        let tr = all
            .iter()
            .find(|e| e.command_str() == "/video translate")
            .unwrap();
        assert!(tr.needs_more());
        assert_eq!(tr.completion(), "/video translate ");
        // Free text after an option: the panel closes.
        assert!(!slash_panel_visible("/video translate german"));
        assert!(!slash_panel_visible("/help me"), "no options: no panel");
        // Free text after a command with options isn't turned into one.
        assert!(names(filter_slash_entries(&all, "/memory the")).is_empty());
        assert!(slash_panel_visible("/talk "));
    }
}
