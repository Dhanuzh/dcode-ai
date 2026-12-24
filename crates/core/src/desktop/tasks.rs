//! Saved desktop tasks: what the agent did once, done again without asking
//! the model for each step.
//!
//! Every action that works is remembered in a form that outlives element
//! numbers and window positions (`button "Save"` in `notepad`; see
//! [`super::replay`] for how a step is found again). `/dive tasks save <name>`
//! writes the last task's steps to `~/.dcode-ai/dive-tasks/<name>.json`, and
//! the `run_task` action runs them. A step that can't be found stops the
//! run, and the model takes over from there.
//!
//! The files live in the user's home folder, not in the project: a
//! repository can't bring tasks that act on the desktop.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::dive::Risk;

/// Steps of the newest message that acted: `(turn, steps)`.
static RECORDED: Mutex<(u64, Vec<Value>)> = Mutex::new((0, Vec::new()));
/// The most steps kept.
const MOST: usize = 200;

pub(super) fn record(turn: u64, steps: Vec<Value>) {
    if steps.is_empty() {
        return;
    }
    if let Ok(mut r) = RECORDED.lock() {
        if r.0 != turn {
            *r = (turn, Vec::new());
        }
        r.1.extend(steps);
        let extra = r.1.len().saturating_sub(MOST);
        r.1.drain(..extra);
    }
}

/// How many steps `save` would write.
pub fn recorded() -> usize {
    RECORDED.lock().map_or(0, |r| r.1.len())
}

/// The same, but none unless the current message is the one that acted.
pub fn just_recorded() -> usize {
    let turn = super::TURN.load(std::sync::atomic::Ordering::Relaxed);
    RECORDED
        .lock()
        .map_or(0, |r| if r.0 == turn { r.1.len() } else { 0 })
}

fn dir() -> Result<PathBuf, String> {
    dcode_ai_common::config::dcode_ai_home_dir()
        .map(|d| d.join("dive-tasks"))
        .ok_or_else(|| "no home folder".to_string())
}

/// A file name from what the user calls it: "Morning report" → `morning-report`.
pub fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>();
    s.join("-").chars().take(48).collect::<String>()
}

/// Writes the recorded steps as `name`; returns the name and step count.
pub fn save(name: &str) -> Result<(String, usize), String> {
    let name = slug(name);
    if name.is_empty() {
        return Err("give it a name: /dive tasks save <name>".into());
    }
    let steps = RECORDED.lock().map(|r| r.1.clone()).unwrap_or_default();
    if steps.is_empty() {
        return Err("no desktop steps to save yet: do the task once with /dive first".into());
    }
    let dir = dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = json!({"name": name, "steps": steps});
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    // What was typed is in there: for the user's eyes only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok((name, steps.len()))
}

/// Deletes a saved task.
pub fn remove(name: &str) -> Result<String, String> {
    let name = slug(name);
    std::fs::remove_file(dir()?.join(format!("{name}.json")))
        .map(|()| name.clone())
        .map_err(|_| format!("no saved task \"{name}\""))
}

/// Names of the saved tasks, newest first.
pub fn list() -> Vec<String> {
    let Some(files) = dir().ok().and_then(|d| std::fs::read_dir(d).ok()) else {
        return Vec::new();
    };
    let mut all: Vec<(std::time::SystemTime, String)> = files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_str()?.strip_suffix(".json")?.to_string();
            Some((f.metadata().ok()?.modified().ok()?, name))
        })
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, n)| n).collect()
}

/// The steps of a saved task.
pub fn load(name: &str) -> Result<Vec<Value>, String> {
    let name = slug(name);
    let missing = || {
        let all = list();
        if all.is_empty() {
            format!("no saved task \"{name}\" (none are saved yet)")
        } else {
            format!("no saved task \"{name}\"; saved: {}", all.join(", "))
        }
    };
    let text =
        std::fs::read_to_string(dir()?.join(format!("{name}.json"))).map_err(|_| missing())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
    match v["steps"].as_array() {
        Some(s) if !s.is_empty() => Ok(s.clone()),
        _ => Err(format!("{name} has no steps")),
    }
}

/// `button "Save"`: what a step aims at.
fn aim(s: &Value) -> Option<String> {
    let t = &s["target"];
    t["role"]
        .as_str()
        .map(|r| format!("{r} \"{}\"", t["name"].as_str().unwrap_or("")))
}

/// A step in words.
pub fn describe(s: &Value) -> String {
    let f = |k: &str| s[k].as_str().unwrap_or("");
    let at = aim(s).unwrap_or_else(|| "a spot in the window".into());
    let place = match s["in"]["app"].as_str() {
        Some(a) if !a.is_empty() => format!(" in {a}"),
        _ => String::new(),
    };
    match f("action") {
        "launch" => format!("Open {}", f("app")),
        "focus" => format!("Switch to {}", s["to_window"]["app"].as_str().unwrap_or("")),
        "press" | "key" => format!("Press {}{place}", f("key")),
        "scroll" => format!("Scroll {}{place}", f("direction")),
        "drag" => format!("Drag{place}"),
        "secret" => format!("You type a password or card detail{place}"),
        "type" => {
            let enter = if s["submit"].as_bool() == Some(true) {
                ", then Enter"
            } else {
                ""
            };
            format!("Type “{}”{enter}{place}", f("text"))
        }
        a => format!("{} {at}{place}", a.replace('_', " ")),
    }
}

/// All of a task's steps, numbered, for the permission prompt.
pub fn describe_all(steps: &[Value]) -> String {
    steps
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {}", i + 1, describe(s)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// How risky running a saved task is: at least one question, more when a
/// step pays.
pub(super) fn risk(name: &str) -> Risk {
    let Ok(steps) = load(name) else {
        return Risk::None; // it fails with a message
    };
    steps
        .iter()
        .map(|s| match s["action"].as_str() {
            Some("press" | "key") => crate::dive::key_risk(s["key"].as_str().unwrap_or("")),
            _ => aim(s).map_or(Risk::None, |l| crate::dive::label_risk(&l)),
        })
        .fold(
            Risk::Ask(format!("it runs a saved task of {} steps", steps.len())),
            Risk::max,
        )
}

/// Runs a saved task, one step at a time, without the model.
pub(super) async fn run(name: &str) -> super::Reply {
    let steps = match load(name) {
        Ok(s) => s,
        Err(e) => return super::Reply::err(e),
    };
    for (i, s) in steps.iter().enumerate() {
        let r = super::call(&json!({"action": "replay_step", "step": s})).await;
        if !r.ok {
            let rest = &steps[i..];
            return super::Reply::err(format!(
                "The saved task did {i} of {} steps, then stopped at \"{}\": {}\nLook at the screen and finish it yourself. What was left:\n{}",
                steps.len(),
                describe(s),
                r.text,
                describe_all(rest)
            ));
        }
    }
    // Show how it ended, so the model needn't ask.
    let mut end = super::call(&json!({"action": "look", "force": true})).await;
    end.text = format!(
        "Did all {} steps of the saved task \"{}\".\n{}",
        steps.len(),
        slug(name),
        end.text
    );
    end.ok = true;
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_make_safe_file_names() {
        assert_eq!(slug("Morning report!"), "morning-report");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("  "), "");
    }

    #[test]
    fn steps_read_as_sentences() {
        let steps = [
            json!({"action": "launch", "app": "notepad"}),
            json!({"action": "type", "text": "hi", "submit": true, "in": {"app": "notepad"}}),
            json!({"action": "click", "target": {"role": "button", "name": "Save"}}),
        ];
        assert_eq!(
            describe_all(&steps),
            "1. Open notepad\n2. Type “hi”, then Enter in notepad\n3. click button \"Save\""
        );
    }

    #[test]
    fn only_the_newest_message_is_kept() {
        record(900_001, vec![json!(1), json!(2)]);
        record(900_001, vec![json!(3)]);
        assert_eq!(recorded(), 3);
        record(900_002, vec![]);
        assert_eq!(recorded(), 3);
        record(900_002, vec![json!(4)]);
        assert_eq!(recorded(), 1);
    }
}
