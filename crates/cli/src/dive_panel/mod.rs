//! The Dive panel: a small native window you can put anywhere that shows
//! what `/dive` is doing (status orb, task, steps, reply) and takes input
//! (type or talk, Stop, speaker on/off) while the agent works.
//!
//! It runs as its own process, `dcode-ai dive panel` (in WSL:
//! `dcode-ai.exe dive panel` on Windows, where the desktop is), and talks
//! JSON lines over stdin/stdout. Plan: `docs/plans/2026-12-22-dive-panel-voice.md`.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dcode_ai_common::event::AgentEvent;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

use crate::tui::app::TuiCmd;
use crate::tui::state::TuiSessionState;

pub mod keys;

#[cfg(feature = "dive-panel")]
mod gui;
#[cfg(feature = "dive-panel")]
pub use gui::run;

/// Without the window (a lean build): say so and fail.
#[cfg(not(feature = "dive-panel"))]
pub fn run() -> Result<(), String> {
    Err("this build of dcode-ai has no Dive panel (built without the `dive-panel` feature)".into())
}

/// The first line the panel prints.
pub const HELLO: &str = "dcode-ai-panel";
pub const PROTOCOL: u64 = 1;

static OUT: Mutex<Option<UnboundedSender<String>>> = Mutex::new(None);
static OPEN: AtomicBool = AtomicBool::new(false);
/// Closed by the user, but still there for its key.
static HIDDEN: AtomicBool = AtomicBool::new(false);
static OPENING: AtomicBool = AtomicBool::new(false);
static SPEAK: AtomicBool = AtomicBool::new(false);
static SPEAK_LOADED: AtomicBool = AtomicBool::new(false);
/// A spoken reply is playing.
static SPEAKING: AtomicBool = AtomicBool::new(false);
/// Set to cut a spoken reply off.
static SPEAK_STOP: std::sync::LazyLock<Arc<AtomicBool>> =
    std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(false)));
/// Dive voice is listening (`/dive voice`).
static VOICE: AtomicBool = AtomicBool::new(false);
/// The panel's mic button asked voice to end.
static MIC_OFF: AtomicBool = AtomicBool::new(false);
/// What the panel was last told (so the same state isn't sent per token).
static LAST_STATE: Mutex<String> = Mutex::new(String::new());

fn home_file(name: &str) -> Option<std::path::PathBuf> {
    dcode_ai_common::config::dcode_ai_home_dir().map(|d| d.join(name))
}

/// Whether the panel opens with `/dive` (`/dive panel off` turns it off).
pub fn enabled() -> bool {
    home_file("dive-panel")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_none_or(|s| s.trim() != "off")
}

pub fn set_enabled(on: bool) {
    if let Some(p) = home_file("dive-panel") {
        let _ = std::fs::write(p, if on { "on" } else { "off" });
    }
}

/// Whether finished replies are read aloud (the panel's speaker button).
/// Off unless turned on: Dive is silent by default.
pub fn speak_on() -> bool {
    if !SPEAK_LOADED.swap(true, Ordering::SeqCst) {
        let on = home_file("dive-speak")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|s| s.trim() == "on");
        SPEAK.store(on, Ordering::SeqCst);
    }
    SPEAK.load(Ordering::SeqCst)
}

pub fn set_speak(on: bool) {
    SPEAK_LOADED.store(true, Ordering::SeqCst);
    SPEAK.store(on, Ordering::SeqCst);
    if let Some(p) = home_file("dive-speak") {
        let _ = std::fs::write(p, if on { "on" } else { "off" });
    }
    if !on {
        stop_speaking();
    }
    send(json!({"t": "speak", "on": on}));
}

pub fn speaking() -> bool {
    SPEAKING.load(Ordering::SeqCst)
}

pub fn stop_speaking() {
    SPEAK_STOP.store(true, Ordering::SeqCst);
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

/// Whether the user can see it.
fn visible() -> bool {
    is_open() && !HIDDEN.load(Ordering::SeqCst)
}

/// When the panel's key works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub keys: String,
    /// From the start of every session, not only after the first `/dive`.
    pub always: bool,
}

/// The panel's key; `None` when it's turned off.
pub fn hotkey() -> Option<Hotkey> {
    let saved = home_file("dive-hotkey")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    read_hotkey(&saved)
}

fn read_hotkey(saved: &str) -> Option<Hotkey> {
    let saved = saved.trim();
    if saved == "off" {
        return None;
    }
    let (always, k) = match saved.strip_prefix("always") {
        Some(k) => (true, k.trim()),
        None => (false, saved),
    };
    let k = if keys::parse(k).is_some() {
        k
    } else {
        keys::DEFAULT
    };
    Some(Hotkey {
        keys: k.to_lowercase(),
        always,
    })
}

/// `/dive hotkey …`: `on`, `off`, `always` or the keys. Returns what to say.
pub fn set_hotkey(arg: &str) -> String {
    let now = hotkey();
    let k = now
        .as_ref()
        .map_or(keys::DEFAULT.to_string(), |h| h.keys.clone());
    let always = now.as_ref().is_some_and(|h| h.always);
    let save = match arg.trim().to_lowercase().as_str() {
        "" => None,
        "off" => Some("off".to_string()),
        "on" => Some(k),
        "always" => Some(format!("always {k}")),
        new if keys::parse(new).is_some() => {
            Some(format!("{}{new}", if always { "always " } else { "" }))
        }
        bad => {
            return format!(
                "\"{bad}\" can't be the key: use Ctrl, Alt or Win with a letter, digit or Space (ctrl+alt+d), or an F key"
            );
        }
    };
    if let Some(s) = save
        && let Some(p) = home_file("dive-hotkey")
    {
        if let Err(e) = std::fs::write(p, s) {
            return format!("couldn't save it: {e}");
        }
        send_hotkey();
    }
    match hotkey() {
        None => "key off — /dive hotkey on brings it back".into(),
        Some(h) => format!(
            "{} brings up the Dive panel from any app{}; press it again to talk (Windows and WSL). /dive hotkey always|on|off, or other keys such as win+shift+d",
            keys::pretty(&h.keys),
            if h.always {
                ", from the start of every session"
            } else {
                ", after the first /dive of a session"
            }
        ),
    }
}

fn send_hotkey() {
    let k = hotkey().map(|h| h.keys).unwrap_or_default();
    send(json!({"t": "hotkey", "keys": k}));
}

/// Tasks asked for before, newest first.
pub fn recent() -> Vec<String> {
    home_file("dive-recent.json")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// `task` first, without a second copy of it.
fn with_recent(mut all: Vec<String>, task: &str) -> Vec<String> {
    all.retain(|t| t != task);
    all.insert(0, task.to_string());
    all.truncate(8);
    all
}

fn remember(task: &str) {
    if task.is_empty() || task.chars().count() > 400 {
        return;
    }
    if let Some(p) = home_file("dive-recent.json")
        && let Ok(text) = serde_json::to_string_pretty(&with_recent(recent(), task))
    {
        let _ = std::fs::write(&p, text);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// Forgets the recent tasks.
pub fn clear_recent() {
    if let Some(p) = home_file("dive-recent.json") {
        let _ = std::fs::remove_file(p);
    }
    send_tasks();
}

/// The tasks to offer again while the panel is idle.
pub fn send_tasks() {
    let saved = dcode_ai_core::desktop::tasks::list();
    send(json!({"t": "tasks", "saved": saved, "recent": recent()}));
}

/// The last task was saved under this name.
pub fn saved(name: &str) {
    send(json!({"t": "saved", "name": name}));
    send_tasks();
}

/// Dive voice started or ended (the panel's mic button follows it).
pub fn set_voice(on: bool) {
    VOICE.store(on, Ordering::SeqCst);
    if on {
        MIC_OFF.store(false, Ordering::SeqCst);
    }
    send(json!({"t": "mic", "on": on}));
    if !on {
        state("idle", "");
    }
}

pub fn voice_on() -> bool {
    VOICE.load(Ordering::SeqCst)
}

/// Whether the panel's mic button asked voice to end.
pub fn mic_off_requested() -> bool {
    MIC_OFF.load(Ordering::SeqCst)
}

/// One message to the panel, if it's open.
pub fn send(v: Value) {
    if !is_open() {
        return;
    }
    if let Ok(g) = OUT.lock()
        && let Some(tx) = g.as_ref()
    {
        let _ = tx.send(v.to_string());
    }
}

/// The status orb: idle, listening, thinking, acting, speaking, approval,
/// done, error.
pub fn state(state: &str, text: &str) {
    if !is_open() {
        return;
    }
    let key = format!("{state}\u{1}{text}");
    if let Ok(mut last) = LAST_STATE.lock() {
        if *last == key {
            return;
        }
        *last = key;
    }
    send(json!({"t": "state", "state": state, "text": text}));
}

/// What the user said (voice), shown as it's understood.
pub fn heard(text: &str) {
    send(json!({"t": "you", "text": text}));
}

/// How loud the user is speaking (0 when they stop): the panel shows that
/// it hears them.
pub fn level(v: f32) {
    send(json!({"t": "level", "v": v}));
}

/// Closes the panel.
pub fn close() {
    send(json!({"t": "close"}));
}

/// A user message without the notes for the model that may follow it
/// (tools that finished loading, a server that failed).
pub fn without_notes(content: &str) -> &str {
    // The second is how sessions before 1.3.23 kept them.
    [dcode_ai_core::agent::TURN_NOTE, "(Note from dcode-ai:"]
        .iter()
        .filter_map(|n| content.find(&format!("\n\n{n}")))
        .min()
        .map_or(content, |at| &content[..at])
}

/// The task part of a user message: the dive instructions are left out.
fn task_text(content: &str) -> String {
    let mut t = without_notes(content);
    for p in [
        dcode_ai_core::dive::DIVE_PROMPT,
        dcode_ai_core::dive::GUIDE_PROMPT,
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            t = rest;
        }
    }
    let t = t.trim();
    if t.chars().count() <= 400 {
        return t.to_string();
    }
    // Some other long preset: its last paragraph is the ask.
    t.rsplit("\n\n").next().unwrap_or(t).trim().to_string()
}

fn short(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        return s;
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// "Clicking …", "Typing …": what a desktop or browser call is about to do.
fn step_text(tool: &str, input: &Value) -> (String, String) {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    let target = || {
        input["ref"]
            .as_u64()
            .map(|r| format!(" [{r}]"))
            .or_else(|| {
                input["x"]
                    .as_f64()
                    .map(|x| format!(" at {x:.0}, {:.0}", input["y"].as_f64().unwrap_or(0.0)))
            })
            .or_else(|| {
                let sel = s("selector");
                (!sel.is_empty()).then(|| format!(" {}", short(&sel, 40)))
            })
            .unwrap_or_default()
    };
    if matches!(tool, "desktop" | "browser") {
        let action = s("action");
        let (icon, text) = match action.as_str() {
            "look" | "snapshot" | "screenshot" => ("eye", "Looking at the screen".to_string()),
            "click" => ("click", format!("Clicking{}", target())),
            "double_click" => ("click", format!("Double-clicking{}", target())),
            "right_click" => ("click", format!("Right-clicking{}", target())),
            "move" | "hover" => ("click", format!("Pointing{}", target())),
            "drag" => ("click", "Dragging".to_string()),
            "type" | "fill" => ("type", format!("Typing “{}”", short(&s("text"), 48))),
            "press" | "key" => ("key", format!("Pressing {}", s("key"))),
            "scroll" => ("scroll", format!("Scrolling {}", s("direction"))),
            "windows" => ("window", "Listing windows".to_string()),
            "focus" => (
                "window",
                format!("Switching to {}", short(&s("window"), 40)),
            ),
            "launch" => ("app", format!("Opening {}", s("app"))),
            "open" | "navigate" | "goto" => ("web", format!("Opening {}", short(&s("url"), 60))),
            "wait" => ("wait", "Waiting".to_string()),
            "point" => ("point", format!("Pointing{}", target())),
            "do" => (
                "batch",
                format!(
                    "Doing {} steps",
                    input["steps"].as_array().map_or(0, Vec::len)
                ),
            ),
            "status" => ("info", "Checking the desktop".to_string()),
            "tasks" => ("info", "Looking at your saved tasks".to_string()),
            "run_task" => ("batch", format!("Running “{}”", short(&s("name"), 40))),
            "" => ("info", "Working".to_string()),
            a => ("info", a.replace('_', " ")),
        };
        return (icon.to_string(), text);
    }
    let label = crate::tool_ui::call_label(tool, input);
    let preview = crate::tool_ui::preview_from_value(tool, input);
    let text = if preview.is_empty() {
        label
    } else {
        format!("{label} {}", short(&preview, 60))
    };
    ("tool".to_string(), text)
}

/// What a finished desktop or browser step says: its first sentence without
/// element numbers and positions ("Clicked “View”"), or a short line for
/// screenshots and batches.
fn result_text(output: &str) -> String {
    // An action that opened a window has a picture of it on the first line.
    let output = match output.split_once('\n') {
        Some((first, rest))
            if first.starts_with("Saved a screenshot") && !rest.starts_with("Front window: ") =>
        {
            rest
        }
        _ => output,
    };
    let line = output.lines().next().unwrap_or("");
    if line.starts_with("Saved a screenshot") || line.starts_with("Front window: ") {
        let app = output
            .lines()
            .find_map(|l| l.strip_prefix("Front window: "))
            .and_then(quoted);
        return match app {
            Some(a) => format!("Looked at {}", short(a, 60)),
            None => "Looked at the screen".into(),
        };
    }
    if line.starts_with("1. ") {
        let n = output
            .lines()
            .filter(|l| {
                l.split_once(". ")
                    .is_some_and(|(d, _)| d.parse::<u32>().is_ok())
            })
            .count();
        return format!("Did {n} step{}", if n == 1 { "" } else { "s" });
    }
    if let Some((verb, rest)) = line.split_once(" [")
        && !verb.contains(' ')
        && let Some(name) = quoted(rest)
    {
        return format!("{verb} “{}”", short(name, 60));
    }
    let end = line
        .find(". Front window")
        .or_else(|| line.find(". The screen"))
        .unwrap_or(line.len());
    short(&line[..end], 90)
}

/// The first "quoted" part.
fn quoted(s: &str) -> Option<&str> {
    let (_, rest) = s.split_once('"')?;
    let (name, _) = rest.split_once('"')?;
    (!name.trim().is_empty()).then_some(name)
}

/// What the user said or typed while the agent works, until it reads it.
static STEERS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The newest `/dive` task.
static TASK: Mutex<String> = Mutex::new(String::new());
/// The step a permission prompt is about.
static LAST_STEP: Mutex<String> = Mutex::new(String::new());

/// The user changed the task while it runs (typed in the terminal or the
/// panel, or said).
pub fn steered(text: &str) {
    if !is_open() {
        return;
    }
    if let Ok(mut s) = STEERS.lock() {
        s.push(text.to_string());
    }
    send(json!({"t": "steer", "text": text}));
}

/// Whether a user message is a change that is already on the panel, rather
/// than a new task.
fn was_steered(content: &str) -> bool {
    STEERS.lock().is_ok_and(|mut s| {
        let hit = s.iter().any(|t| content.contains(t.as_str()));
        s.clear();
        hit
    })
}

/// The permission prompt the panel shows.
static ASKING: Mutex<String> = Mutex::new(String::new());

/// An answer given with the panel's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Yes,
    Always,
    No,
}

/// Shows a permission prompt with its buttons.
pub fn ask(req: &crate::tui::state::ApprovalRequest) {
    if !is_open() {
        return;
    }
    if let Ok(mut a) = ASKING.lock() {
        *a = req.call_id.clone();
    }
    let input: Value = serde_json::from_str(&req.input).unwrap_or_default();
    let (what, detail) = ask_text(&req.tool, &input, &req.description);
    let always = always_text(&req.allow_pattern());
    send(json!({"t": "ask", "id": req.call_id, "what": what, "detail": detail, "always": always}));
}

/// A permission prompt is over (answered anywhere, or gone).
pub fn asked(call_id: &str) {
    let ours = ASKING.lock().is_ok_and(|mut a| {
        let ours = !a.is_empty() && *a == call_id;
        if ours {
            a.clear();
        }
        ours
    });
    if ours {
        send(json!({"t": "ask", "id": ""}));
    }
}

/// What "Always allow" would cover: `desktop:*` is every desktop action.
fn always_text(pattern: &str) -> String {
    match pattern.split_once(':') {
        // One of these that sends, deletes or pays still asks.
        Some((tool @ ("desktop" | "browser"), "*")) => {
            format!("{tool} actions, except risky ones")
        }
        Some((_, exact)) if exact.starts_with('=') => "only exactly this".to_string(),
        Some((tool, _)) if tool.starts_with("mcp__") => {
            dcode_ai_core::approval::describe_allow_pattern(pattern)
        }
        Some((tool, "*")) => format!(
            "everything {} does",
            crate::tool_ui::metadata(tool).label.to_lowercase()
        ),
        Some(("execute_bash", what)) => format!("commands like “{what}”"),
        _ => pattern.to_string(),
    }
}

/// A permission prompt in the panel: what it wants to do, and all of what it
/// would run, type or change.
fn ask_text(tool: &str, input: &Value, description: &str) -> (String, String) {
    let (what, detail) = match tool {
        // Several calls, one prompt: the description lists them all.
        _ if let Some(n) = dcode_ai_core::approval::batch_size(description) => (
            format!("{} ({n} calls)?", crate::tool_ui::call_label(tool, input)),
            description
                .split_once('\n')
                .map_or(description, |(_, list)| list)
                .to_string(),
        ),
        "execute_bash" => (
            "Run this command?".to_string(),
            input["command"].as_str().unwrap_or(description).to_string(),
        ),
        "desktop" if input["action"] == "run_task" => {
            let name = input["name"].as_str().unwrap_or("");
            let steps = match dcode_ai_core::desktop::tasks::load(name) {
                Ok(s) => dcode_ai_core::desktop::tasks::describe_all(&s),
                Err(e) => e,
            };
            (format!("Run your saved task “{name}”?"), steps)
        }
        "desktop" | "browser" => {
            let one = |v: &Value| {
                let mut t = step_text(tool, v).1;
                if tool == "desktop"
                    && let Some(name) = dcode_ai_core::desktop::aimed_at(v)
                {
                    t = format!("{t}: {name}");
                }
                // All of the text, not the start of it.
                match v["text"].as_str() {
                    Some(s) if s.chars().count() > 48 => format!("{t}\n{s}"),
                    _ => t,
                }
            };
            let steps = input["steps"].as_array().filter(|s| !s.is_empty());
            let detail = match steps {
                Some(s) => s
                    .iter()
                    .enumerate()
                    .map(|(i, v)| format!("{}. {}", i + 1, one(v)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => one(input),
            };
            let place = if tool == "desktop" {
                "on your desktop"
            } else {
                "in the browser"
            };
            (format!("Do this {place}?"), detail)
        }
        _ if tool.starts_with("mcp__") && input.as_object().is_some_and(|o| !o.is_empty()) => (
            format!("{}?", crate::tool_ui::call_label(tool, input)),
            dcode_ai_core::mcp_label::fields(tool, input)
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => {
            let preview = crate::tool_ui::preview_from_value(tool, input);
            let label = crate::tool_ui::metadata(tool).label;
            if preview.is_empty() {
                (format!("{label}?"), description.to_string())
            } else {
                (format!("{label}?"), preview)
            }
        }
    };
    const MOST: usize = 4000;
    if detail.chars().count() <= MOST {
        return (what, detail);
    }
    let cut: String = detail.chars().take(MOST).collect();
    (what, format!("{cut}…\n(cut: the terminal shows the rest)"))
}

/// Feeds the panel from the agent's events (called by the TUI for each).
pub fn on_event(e: &AgentEvent) {
    if let AgentEvent::MessageReceived { role, content } = e
        && role == "user"
        && let task = task_text(content)
        && without_notes(content).starts_with(dcode_ai_core::dive::DIVE_PROMPT)
    {
        if !cfg!(test) && !task.starts_with(RUN) {
            remember(&task);
        }
        // `/dive <task>` starts at once; the panel may open a bit later.
        if let Ok(mut t) = TASK.lock() {
            *t = task;
        }
    }
    if !is_open() {
        return;
    }
    match e {
        AgentEvent::MessageReceived { role, content } if role == "user" && was_steered(content) => {
        }
        AgentEvent::MessageReceived { role, content } if role == "user" => {
            send(json!({"t": "task", "text": task_text(content)}));
            state("thinking", "Thinking");
        }
        AgentEvent::MessageReceived { role, content } if role == "assistant" => {
            send(json!({"t": "reply", "text": content}));
            send_tasks();
            if dcode_ai_core::desktop::tasks::just_recorded() > 0 {
                send(json!({"t": "savable"}));
            }
            if visible() && speak_on() && !content.trim().is_empty() {
                let text = crate::tui::notify::speakable(content);
                SPEAK_STOP.store(false, Ordering::SeqCst);
                SPEAKING.store(true, Ordering::SeqCst);
                state("speaking", "Speaking");
                std::thread::spawn(move || {
                    let _ = crate::tui::notify::speak_until(&text, &SPEAK_STOP);
                    SPEAKING.store(false, Ordering::SeqCst);
                    state(if voice_on() { "listening" } else { "done" }, "");
                });
            } else {
                state("done", "Done");
            }
        }
        AgentEvent::ThinkingDelta { .. } => state("thinking", "Thinking"),
        AgentEvent::TokensStreamed { .. } => state("thinking", "Writing"),
        AgentEvent::ToolCallStarted {
            call_id,
            tool,
            input,
        } => {
            let (icon, text) = step_text(tool, input);
            send(json!({"t": "step", "id": call_id, "icon": icon, "text": text}));
            state("acting", &text);
            if let Ok(mut l) = LAST_STEP.lock() {
                *l = text;
            }
        }
        AgentEvent::ToolCallCompleted { call_id, output } => {
            let text = if output.success {
                result_text(&output.output)
            } else {
                result_text(output.error.as_deref().unwrap_or(&output.output))
            };
            send(json!({"t": "done", "id": call_id, "ok": output.success, "text": text}));
        }
        AgentEvent::ApprovalRequested { description, .. } => {
            let step = LAST_STEP.lock().map(|l| l.clone()).unwrap_or_default();
            let what = if step.is_empty() { description } else { &step };
            state("approval", &short(what, 120));
        }
        AgentEvent::ApprovalResolved { call_id, .. } => {
            asked(call_id);
            state("acting", "Working");
        }
        AgentEvent::Error { message } => state("error", &short(message, 160)),
        AgentEvent::PromptTakenBack { .. } => state("idle", "Stopped"),
        _ => {}
    }
}

/// How the prompt that runs a saved task starts.
const RUN: &str = "Run my saved task ";

/// The prompt that runs a saved task.
pub fn run_prompt(name: &str) -> String {
    format!(
        "{RUN}\"{name}\": call the desktop tool's run_task with that name first, before looking at anything, then say in a line how it went."
    )
}

/// Opens the panel (shows it when it's hidden; no-op when it's opening). Errors say why it
/// couldn't, for one line in the transcript.
pub async fn open(
    st: Arc<Mutex<TuiSessionState>>,
    tx: UnboundedSender<TuiCmd>,
    hidden: bool,
) -> Result<(), String> {
    if is_open() {
        send(json!({"t": "show"}));
        return Ok(());
    }
    if OPENING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let r = open_inner(st, tx, hidden).await;
    OPENING.store(false, Ordering::SeqCst);
    r
}

async fn open_inner(
    st: Arc<Mutex<TuiSessionState>>,
    tx: UnboundedSender<TuiCmd>,
    hidden: bool,
) -> Result<(), String> {
    let wsl = dcode_ai_core::desktop::bridge::wanted();
    let exe = if wsl {
        dcode_ai_core::desktop::bridge::windows_exe().await?
    } else {
        std::env::current_exe().map_err(|e| e.to_string())?
    };
    let (child, stdin, out) = match start(&exe, wsl, hidden).await {
        Ok(c) => c,
        // An older dcode-ai.exe (on PATH) has no panel: use this version's.
        Err(first) if wsl => {
            let managed = dcode_ai_core::desktop::bridge::ensure_windows_exe(&|_| {})
                .await
                .map_err(|e| format!("{first} ({e})"))?;
            if managed == exe {
                return Err(first);
            }
            start(&managed, wsl, hidden).await?
        }
        Err(e) => return Err(e),
    };
    let mut stdin = stdin;
    let mut out = out;
    let mut child = child;
    let (otx, mut orx) = tokio::sync::mpsc::unbounded_channel::<String>();
    if let Ok(mut g) = OUT.lock() {
        *g = Some(otx);
    }
    if let Ok(mut last) = LAST_STATE.lock() {
        last.clear();
    }
    HIDDEN.store(hidden, Ordering::SeqCst);
    OPEN.store(true, Ordering::SeqCst);
    tokio::spawn(async move {
        while let Some(line) = orx.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err()
                || stdin.write_all(b"\n").await.is_err()
                || stdin.flush().await.is_err()
            {
                break;
            }
        }
    });
    send(json!({"t": "speak", "on": speak_on()}));
    send(json!({"t": "mic", "on": voice_on()}));
    send_hotkey();
    send_tasks();
    let busy = st.lock().is_ok_and(|g| g.busy);
    if busy
        && let Ok(t) = TASK.lock()
        && !t.is_empty()
    {
        send(json!({"t": "task", "text": *t}));
    }
    state(
        if busy { "acting" } else { "idle" },
        if busy { "Working" } else { "" },
    );
    if let Some(req) = st.lock().ok().and_then(|g| g.active_approval.clone()) {
        ask(&req);
    }
    tokio::spawn(async move {
        while let Ok(Some(line)) = out.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            handle(&v, &st, &tx);
        }
        OPEN.store(false, Ordering::SeqCst);
        if let Ok(mut g) = OUT.lock() {
            *g = None;
        }
        let _ = child.kill().await;
    });
    Ok(())
}

type Started = (
    tokio::process::Child,
    tokio::process::ChildStdin,
    tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
);

/// Starts `exe dive panel` and checks its hello line.
async fn start(exe: &std::path::Path, wsl: bool, hidden: bool) -> Result<Started, String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["dive", "panel"])
        .args(hidden.then_some("--hidden"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if wsl && std::path::Path::new("/mnt/c").is_dir() {
        cmd.current_dir("/mnt/c");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("couldn't start the Dive panel ({}): {e}", exe.display()))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let mut out = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
    let hello = match tokio::time::timeout(Duration::from_secs(20), out.next_line()).await {
        Ok(Ok(Some(l))) => serde_json::from_str::<Value>(&l).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    if hello["hello"] != HELLO || hello["protocol"].as_u64() != Some(PROTOCOL) {
        let _ = child.start_kill();
        let why = hello["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} has no matching Dive panel", exe.display()));
        return Err(format!("the Dive panel didn't open: {why}"));
    }
    Ok((child, stdin, out))
}

/// Input from the panel.
fn handle(v: &Value, st: &Arc<Mutex<TuiSessionState>>, tx: &UnboundedSender<TuiCmd>) {
    match v["t"].as_str().unwrap_or("") {
        "say" => {
            let text = v["text"].as_str().unwrap_or("").trim().to_string();
            if !text.is_empty() {
                submit_or_steer(st, tx, &text);
            }
        }
        "answer" => {
            let choice = match v["v"].as_str() {
                Some("yes") => Choice::Yes,
                Some("always") => Choice::Always,
                Some("no") => Choice::No,
                _ => return,
            };
            // The terminal's loop gives the answer, if that prompt is still
            // the open one.
            if let Some(id) = v["id"].as_str()
                && let Ok(mut g) = st.lock()
            {
                g.panel_answer = Some((id.to_string(), choice));
            }
        }
        "stop" => {
            stop_speaking();
            cancel(st, tx);
        }
        "mic" => {
            if v["on"].as_bool() == Some(true) {
                if !voice_on() {
                    MIC_OFF.store(false, Ordering::SeqCst);
                    let _ = tx.send(TuiCmd::Submit("/dive voice".into()));
                }
            } else {
                MIC_OFF.store(true, Ordering::SeqCst);
                if let Ok(g) = st.lock()
                    && let Some(stop) = &g.talk_stop
                {
                    stop.store(true, Ordering::SeqCst);
                }
            }
        }
        "again" => {
            let text = v["text"].as_str().unwrap_or("").trim();
            if !text.is_empty() {
                let _ = tx.send(TuiCmd::Submit(format!("/dive {text}")));
            }
        }
        "run" | "save" => {
            let (what, name) = (&v["t"], v["name"].as_str().unwrap_or("").trim());
            if let Some(what) = what.as_str()
                && !name.is_empty()
            {
                let _ = tx.send(TuiCmd::Submit(format!("/dive tasks {what} {name}")));
            }
        }
        "hidden" => {
            HIDDEN.store(true, Ordering::SeqCst);
            stop_speaking();
        }
        "shown" => HIDDEN.store(false, Ordering::SeqCst),
        "hotkey" if v["ok"].as_bool() == Some(false) => {
            if let Ok(mut g) = st.lock() {
                let k = keys::pretty(v["keys"].as_str().unwrap_or(""));
                g.push_block(crate::tui::state::DisplayBlock::System(format!(
                    "[dive] {k} is already taken (by another app or dcode-ai session), so it won't bring up this panel; pick other keys with /dive hotkey <keys>"
                )));
                g.touch_transcript();
            }
        }
        "speak" => set_speak(v["on"].as_bool() == Some(true)),
        _ => {}
    }
}

/// Idle: a new request. Working: a steer message, read at the next step.
pub fn submit_or_steer(st: &Arc<Mutex<TuiSessionState>>, tx: &UnboundedSender<TuiCmd>, text: &str) {
    let steered = st.lock().is_ok_and(|mut g| {
        if g.busy && g.steer(text.to_string()) {
            g.push_block(crate::tui::state::DisplayBlock::System(format!(
                "[dive] ↪ {text}"
            )));
            g.touch_transcript();
            true
        } else {
            false
        }
    });
    if !steered {
        let _ = tx.send(TuiCmd::Submit(text.to_string()));
    }
}

/// Stops the running turn, as Esc does.
pub fn cancel(st: &Arc<Mutex<TuiSessionState>>, tx: &UnboundedSender<TuiCmd>) {
    if let Ok(mut g) = st.lock()
        && g.busy
    {
        g.push_block(crate::tui::state::DisplayBlock::System(
            "Cancelling current run...".into(),
        ));
        g.set_busy_state(dcode_ai_common::event::BusyState::Idle);
        g.touch_transcript();
        let _ = tx.send(TuiCmd::CancelTurn);
    }
    state("idle", "Stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_text_drops_the_dive_instructions() {
        let c = format!("{}open notepad", dcode_ai_core::dive::DIVE_PROMPT);
        assert_eq!(task_text(&c), "open notepad");
        assert_eq!(task_text("hello"), "hello");
        let tools = "mcp__a__b, ".repeat(60);
        let noted = format!("{c}\n\n(Note from dcode-ai: more tools: {tools}.)");
        assert_eq!(task_text(&noted), "open notepad");
    }

    #[test]
    fn the_key_and_recent_tasks_are_read_back() {
        let k = |s: &str| read_hotkey(s).map(|h| (h.keys, h.always));
        assert_eq!(k("off"), None);
        assert_eq!(k(""), Some((keys::DEFAULT.into(), false)));
        assert_eq!(k("always"), Some((keys::DEFAULT.into(), true)));
        assert_eq!(k("always win+j\n"), Some(("win+j".into(), true)));
        assert_eq!(k("nonsense"), Some((keys::DEFAULT.into(), false)));
        let all = (0..9).fold(Vec::new(), |a, i| with_recent(a, &format!("t{i}")));
        assert_eq!(all.len(), 8);
        assert_eq!(with_recent(all, "t4")[..2], ["t4", "t8"]);
    }

    #[test]
    fn a_question_shows_all_of_what_it_would_do() {
        let long = format!("echo {} && rm -rf build", "x".repeat(300));
        let (what, d) = ask_text("execute_bash", &json!({"command": long}), "");
        assert_eq!((what.as_str(), d), ("Run this command?", long));
        let typed = "word ".repeat(30);
        let v = json!({"action": "do", "steps": [
            {"action": "launch", "app": "notepad"}, {"action": "type", "text": typed}]});
        let (_, d) = ask_text("desktop", &v, "");
        assert!(d.starts_with("1. Opening notepad\n2. Typing"), "{d}");
        assert!(d.contains(&typed), "{d}");
        // A cut is never silent.
        let (_, d) = ask_text("execute_bash", &json!({"command": "y".repeat(9000)}), "");
        assert!(d.ends_with("(cut: the terminal shows the rest)"));
        assert_eq!(always_text("execute_bash:git *"), "commands like “git *”");
        assert!(always_text("desktop:*").contains("except risky"));
        assert!(always_text("delete_path:*").starts_with("everything"));
        assert_eq!(always_text("execute_bash:=rm -r x"), "only exactly this");
    }

    #[test]
    fn steps_read_like_sentences() {
        let (_, t) = step_text("desktop", &json!({"action": "click", "ref": 7}));
        assert_eq!(t, "Clicking [7]");
        let (_, t) = step_text("desktop", &json!({"action": "launch", "app": "notepad"}));
        assert_eq!(t, "Opening notepad");
        assert_eq!(
            result_text("Clicked [9] menu item \"View\". Front window: \"x\". The screen changed."),
            "Clicked “View”"
        );
        assert_eq!(
            result_text(
                "Saved a screenshot to a.jpg\nFront window: \"Calculator\" (App)\nPicture: 1"
            ),
            "Looked at Calculator"
        );
        assert_eq!(
            result_text("1. Clicked [1] button \"One\".\n2. Clicked [2] button \"Two\"."),
            "Did 2 steps"
        );
        assert_eq!(
            result_text(
                "Saved a screenshot to a.jpg\nClicked [2] button \"Open\" at (1, 2). Front window: x"
            ),
            "Clicked “Open”"
        );
        assert_eq!(
            result_text("Typed 17 characters. Front window: x"),
            "Typed 17 characters"
        );
    }
}
