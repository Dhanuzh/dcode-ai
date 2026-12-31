//! What the agent did, for the eye: the files it touched (dashboard
//! `files` tab, `/files`) and the session as steps (`/timeline`). Both are
//! built from the event stream, so a resumed session gets them back from
//! its log.

use std::collections::{BTreeMap, BTreeSet};

/// A moment in the session (from the log on resume, so times stay real).
pub type At = jiff::Timestamp;

use dcode_ai_common::event::AgentEvent;
use serde_json::Value;

/// How the agent used a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileTouch {
    pub reads: u32,
    pub edits: u32,
    /// Last tool that touched it, and when (for the pulse and "2m ago").
    pub last_tool: String,
    pub last_at: Option<At>,
}

/// Every file touched this session, by workspace-relative path.
#[derive(Debug, Default)]
pub struct FileMap {
    pub files: BTreeMap<String, FileTouch>,
    /// Folders the agent listed (shown on the folder's own line).
    pub listed: BTreeSet<String>,
    /// The file of the call that is running now.
    pub current: Option<String>,
}

const EDIT_TOOLS: [&str; 8] = [
    "write_file",
    "edit_file",
    "apply_patch",
    "replace_match",
    "notebook_edit",
    "delete_path",
    "move_path",
    "rename_path",
];
const READ_TOOLS: [&str; 5] = [
    "read_file",
    "list_directory",
    "inspect_binary",
    "query_symbols",
    "copy_path",
];

/// The file a tool call is about, if any.
pub fn call_path(tool: &str, input: &Value) -> Option<String> {
    if !EDIT_TOOLS.contains(&tool) && !READ_TOOLS.contains(&tool) {
        return None;
    }
    [
        "path",
        "file_path",
        "notebook_path",
        "from",
        "source",
        "file",
    ]
    .iter()
    .find_map(|k| input[*k].as_str())
    .map(|p| p.trim_start_matches("./").to_string())
    .filter(|p| !p.is_empty())
}

impl FileMap {
    pub fn touch(&mut self, tool: &str, input: &Value, at: At) {
        let Some(path) = call_path(tool, input) else {
            return;
        };
        // A folder listing marks the folder, not a file of its own.
        if tool == "list_directory" {
            let dir = path.trim_end_matches('/');
            self.listed.insert(if dir.is_empty() {
                ".".into()
            } else {
                dir.to_string()
            });
            return;
        }
        let entry = self.files.entry(path.clone()).or_default();
        if EDIT_TOOLS.contains(&tool) {
            entry.edits += 1;
        } else {
            entry.reads += 1;
        }
        entry.last_tool = tool.to_string();
        entry.last_at = Some(at);
        self.current = Some(path);
    }

    pub fn edited(&self) -> usize {
        self.files.values().filter(|f| f.edits > 0).count()
    }

    /// Lines for a tree: `(depth, name, touch)`; folders have `None` (a
    /// folder the agent listed says so: `src/ · listed`).
    pub fn tree(&self) -> Vec<(usize, String, Option<&FileTouch>)> {
        let mut out: Vec<(usize, String, Option<&FileTouch>)> = Vec::new();
        if self.listed.contains(".") {
            out.push((0, "./ · listed".into(), None));
        }
        // Files, plus listed folders with nothing touched inside (as
        // `path/` entries), in path order.
        let mut entries: Vec<(String, Option<&FileTouch>)> = self
            .files
            .iter()
            .map(|(p, t)| (p.clone(), Some(t)))
            .collect();
        for d in self.listed.iter().filter(|d| d.as_str() != ".") {
            let prefix = format!("{d}/");
            if !self.files.keys().any(|p| p.starts_with(&prefix)) {
                entries.push((prefix, None));
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let folder = |dirs: &[&str], i: usize| -> String {
            let full = dirs[..=i].join("/");
            if self.listed.contains(&full) {
                format!("{}/ · listed", dirs[i])
            } else {
                format!("{}/", dirs[i])
            }
        };
        let mut open: Vec<String> = Vec::new();
        for (path, touch) in entries {
            let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
            let (dirs, name) = if touch.is_none() {
                (&parts[..], &parts[parts.len()..])
            } else {
                parts.split_at(parts.len().saturating_sub(1))
            };
            // Close folders that this path is not in.
            let common = open
                .iter()
                .zip(dirs.iter())
                .take_while(|(a, b)| a.as_str() == **b)
                .count();
            open.truncate(common);
            for (i, d) in dirs.iter().enumerate().skip(common) {
                out.push((open.len(), folder(dirs, i), None));
                open.push((*d).to_string());
            }
            if let (Some(n), Some(t)) = (name.first(), touch) {
                out.push((open.len(), (*n).to_string(), Some(t)));
            }
        }
        out
    }
}

/// "now", "45s", "3m", "2h", "4d".
pub fn ago(at: Option<At>) -> String {
    let Some(at) = at else {
        return String::new();
    };
    let s = (jiff::Timestamp::now() - at).as_secs().max(0);
    match s {
        0..=4 => "now".into(),
        5..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// Whether a file was touched within the last few seconds (it pulses).
pub fn fresh(touch: &FileTouch) -> bool {
    touch
        .last_at
        .is_some_and(|t| (jiff::Timestamp::now() - t).as_secs() < 4)
}

/// One step of the session, for `/timeline`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub kind: StepKind,
    /// One line: the message, `tool target`, the reply's first line.
    pub label: String,
    /// More: full message, tool input, output excerpt.
    pub detail: String,
    pub at: jiff::Timestamp,
    /// For your messages: how many of your messages come after it (what
    /// rewind needs).
    pub user_index: Option<usize>,
    pub ok: Option<bool>,
    /// A tool call that may change something.
    pub acts: bool,
    /// The user was asked about it first.
    pub asked: bool,
}

/// Whether a call can change something, as far as its name and input tell.
fn acts(tool: &str, input: &Value) -> bool {
    use dcode_ai_core::command_safety::{CommandSafety, classify_command};
    match tool {
        "execute_bash" => input["command"]
            .as_str()
            .is_none_or(|c| classify_command(c) != CommandSafety::SafeReadOnly),
        // Its calls are steps of their own.
        "run_script" => false,
        "repo_map" | "query_symbols" | "agent_output" | "context_archive" | "board_view"
        | "wait_for_port" => false,
        t => !crate::tui::turn_recap::only_reads(t),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    User,
    Tool,
    Reply,
    Compaction,
    Agent,
    Error,
}

impl StepKind {
    pub fn icon(self) -> &'static str {
        match self {
            StepKind::User => "›",
            StepKind::Tool => "⚙",
            StepKind::Reply => "●",
            StepKind::Compaction => "⟳",
            StepKind::Agent => "◇",
            StepKind::Error => "✗",
        }
    }
}

fn first_line(s: &str, max: usize) -> String {
    let line = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_string()
    }
}

/// The session's steps, built from events.
#[derive(Debug, Default)]
pub struct Timeline {
    pub steps: Vec<Step>,
    /// call id → step index, to finish tool steps.
    open_calls: std::collections::HashMap<String, usize>,
}

const MAX_STEPS: usize = 5_000;

impl Timeline {
    /// `at`: when it happened (the log's time on resume).
    pub fn apply(&mut self, ev: &AgentEvent, at: At) {
        let now = at;
        let step = |kind, label: String, detail: String| Step {
            kind,
            label,
            detail,
            at: now,
            user_index: None,
            ok: None,
            acts: false,
            asked: false,
        };
        match ev {
            AgentEvent::MessageReceived { role, content } if role == "user" => {
                let mut s = step(StepKind::User, first_line(content, 90), content.clone());
                s.user_index = Some(0);
                self.push(s);
            }
            AgentEvent::MessageReceived { role, content } if role == "assistant" => {
                if !content.trim().is_empty() {
                    self.push(step(
                        StepKind::Reply,
                        first_line(content, 90),
                        content.clone(),
                    ));
                }
            }
            AgentEvent::ToolCallStarted {
                call_id,
                tool,
                input,
            } => {
                let target = call_path(tool, input)
                    .or_else(|| input["command"].as_str().map(|c| first_line(c, 60)))
                    .or_else(|| input["action"].as_str().map(str::to_string))
                    .or_else(|| input["query"].as_str().map(|q| first_line(q, 60)))
                    .unwrap_or_default();
                let detail = serde_json::to_string_pretty(input).unwrap_or_default();
                let label = if tool.starts_with("mcp__") {
                    format!(
                        "{} {}",
                        crate::tool_ui::call_label(tool, input),
                        crate::tool_ui::preview_from_value(tool, input)
                    )
                } else {
                    format!("{tool} {target}")
                };
                let mut s = step(StepKind::Tool, label, detail);
                s.acts = acts(tool, input);
                self.push(s);
                self.open_calls
                    .insert(call_id.clone(), self.steps.len().saturating_sub(1));
            }
            AgentEvent::ApprovalRequested { call_id, .. } => {
                if let Some(s) = self
                    .open_calls
                    .get(call_id)
                    .and_then(|i| self.steps.get_mut(*i))
                {
                    s.asked = true;
                }
            }
            AgentEvent::ToolCallCompleted { call_id, output } => {
                if let Some(i) = self.open_calls.remove(call_id)
                    && let Some(s) = self.steps.get_mut(i)
                {
                    s.ok = Some(output.success);
                    let text = output.text();
                    let excerpt: String = text.chars().take(1_500).collect();
                    s.detail = format!("{}\n\n── result ──\n{excerpt}", s.detail);
                }
            }
            AgentEvent::ContextCompaction { phase, message, .. } if phase == "completed" => {
                self.push(step(
                    StepKind::Compaction,
                    first_line(message, 90),
                    message.clone(),
                ));
            }
            AgentEvent::ChildSessionSpawned { task, .. } => {
                self.push(step(StepKind::Agent, first_line(task, 90), task.clone()));
            }
            AgentEvent::Error { message } => {
                self.push(step(
                    StepKind::Error,
                    first_line(message, 90),
                    message.clone(),
                ));
            }
            _ => {}
        }
    }

    /// `/auto`: what ran without asking, each run of steps under the message
    /// it was for.
    pub fn ran_alone(&self) -> Vec<Step> {
        let mut out: Vec<Step> = Vec::new();
        let mut message: Option<&Step> = None;
        for s in &self.steps {
            if s.kind == StepKind::User {
                message = Some(s);
            } else if s.acts && !s.asked && s.ok == Some(true) {
                out.extend(message.take().cloned());
                out.push(s.clone());
            }
        }
        out
    }

    fn push(&mut self, s: Step) {
        let is_user = s.kind == StepKind::User;
        self.steps.push(s);
        if is_user {
            // Count, for every user step, the user steps after it.
            let mut after = 0;
            for st in self.steps.iter_mut().rev() {
                if st.kind == StepKind::User {
                    st.user_index = Some(after);
                    after += 1;
                }
            }
        }
        if self.steps.len() > MAX_STEPS {
            let drop = self.steps.len() - MAX_STEPS;
            self.steps.drain(..drop);
            self.open_calls.retain(|_, i| *i >= drop);
            for i in self.open_calls.values_mut() {
                *i -= drop;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_map_counts_reads_and_edits_as_a_tree() {
        let mut m = FileMap::default();
        m.touch(
            "read_file",
            &json!({"path": "src/a.rs"}),
            jiff::Timestamp::now(),
        );
        m.touch(
            "edit_file",
            &json!({"path": "src/a.rs"}),
            jiff::Timestamp::now(),
        );
        m.touch(
            "read_file",
            &json!({"path": "./README.md"}),
            jiff::Timestamp::now(),
        );
        m.touch(
            "execute_bash",
            &json!({"command": "ls"}),
            jiff::Timestamp::now(),
        );
        m.touch(
            "list_directory",
            &json!({"path": "src"}),
            jiff::Timestamp::now(),
        );
        m.touch(
            "list_directory",
            &json!({"path": "docs"}),
            jiff::Timestamp::now(),
        );
        assert_eq!(m.files["src/a.rs"].reads, 1);
        assert_eq!(m.files["src/a.rs"].edits, 1);
        assert_eq!(m.edited(), 1);
        assert_eq!(m.current.as_deref(), Some("README.md"));
        let tree: Vec<(usize, String)> = m.tree().into_iter().map(|(d, n, _)| (d, n)).collect();
        assert_eq!(
            tree,
            [
                (0, "README.md".into()),
                (0, "docs/ · listed".into()),
                (0, "src/ · listed".into()),
                (1, "a.rs".into())
            ],
            "a listed folder shows on its own line, not as a second entry"
        );
    }

    #[test]
    fn timeline_records_steps_and_tool_results() {
        let mut t = Timeline::default();
        t.apply(
            &AgentEvent::MessageReceived {
                role: "user".into(),
                content: "fix the bug".into(),
            },
            jiff::Timestamp::now(),
        );
        t.apply(
            &AgentEvent::ToolCallStarted {
                call_id: "c1".into(),
                tool: "edit_file".into(),
                input: json!({"path": "src/a.rs"}),
            },
            jiff::Timestamp::now(),
        );
        t.apply(
            &AgentEvent::ToolCallCompleted {
                call_id: "c1".into(),
                output: dcode_ai_common::tool::ToolResult {
                    call_id: "c1".into(),
                    success: true,
                    output: "done".into(),
                    error: None,
                },
            },
            jiff::Timestamp::now(),
        );
        t.apply(
            &AgentEvent::MessageReceived {
                role: "user".into(),
                content: "thanks".into(),
            },
            jiff::Timestamp::now(),
        );
        assert_eq!(t.steps.len(), 3);
        assert_eq!(t.steps[1].label, "edit_file src/a.rs");
        assert_eq!(t.steps[1].ok, Some(true));
        assert!(t.steps[1].detail.contains("done"));
        assert_eq!(
            t.steps[0].user_index,
            Some(1),
            "one of your messages after it"
        );
        assert_eq!(t.steps[2].user_index, Some(0));
    }

    #[test]
    fn auto_lists_what_ran_without_asking() {
        let mut t = Timeline::default();
        let at = jiff::Timestamp::now();
        let say = |c: &str| AgentEvent::MessageReceived {
            role: "user".into(),
            content: c.into(),
        };
        let start = |id: &str, tool: &str, input: Value| AgentEvent::ToolCallStarted {
            call_id: id.into(),
            tool: tool.into(),
            input,
        };
        let done = |id: &str| AgentEvent::ToolCallCompleted {
            call_id: id.into(),
            output: dcode_ai_common::tool::ToolResult {
                call_id: id.into(),
                success: true,
                output: "ok".into(),
                error: None,
            },
        };
        let calls = [
            ("1", "read_file", serde_json::json!({"path": "a"})),
            ("2", "edit_file", serde_json::json!({"path": "a"})),
            ("3", "execute_bash", serde_json::json!({"command": "ls"})),
            (
                "4",
                "execute_bash",
                serde_json::json!({"command": "git push"}),
            ),
            (
                "5",
                "mcp__tracker__run",
                serde_json::json!({"projectId": 1}),
            ),
        ];
        t.apply(&say("just looking"), at);
        t.apply(&say("do it"), at);
        for (id, tool, input) in calls {
            t.apply(&start(id, tool, input), at);
            if id == "4" {
                t.apply(
                    &AgentEvent::ApprovalRequested {
                        call_id: id.into(),
                        tool: tool.into(),
                        description: String::new(),
                    },
                    at,
                );
            }
            t.apply(&done(id), at);
        }
        let labels: Vec<String> = t.ran_alone().into_iter().map(|s| s.label).collect();
        assert_eq!(labels, ["do it", "edit_file a", "Tracker · run project 1"]);
    }
}
