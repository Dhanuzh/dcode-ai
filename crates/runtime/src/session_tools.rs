//! Tools the agent uses to work with the session itself (Claude Code's
//! Monitor, ScheduleWakeup / CronCreate, PushNotification and
//! Enter/ExitWorktree): watch a background job until something shows, ping
//! the user, run a prompt again later, add a scheduled run, move into a
//! worktree. What happens between turns is asked for with an
//! [`AgentEvent::SessionRequest`]; the interactive session carries it out.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dcode_ai_common::event::{AgentEvent, SessionRequest};
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use dcode_ai_core::tools::ToolExecutor;
use dcode_ai_core::tools::background_exec::BackgroundJobs;
use serde_json::json;
use tokio::sync::mpsc;

fn ok(call: &ToolCall, output: impl Into<String>) -> ToolResult {
    ToolResult {
        call_id: call.id.clone(),
        success: true,
        output: output.into(),
        error: None,
    }
}

fn err(call: &ToolCall, msg: impl Into<String>) -> ToolResult {
    ToolResult {
        call_id: call.id.clone(),
        success: false,
        output: String::new(),
        error: Some(msg.into()),
    }
}

/// Longest a `monitor` call waits.
const MONITOR_MAX: Duration = Duration::from_secs(600);

/// `monitor`: wait on a `run_background` job until its output matches,
/// it ends, or time runs out.
pub struct MonitorTool {
    jobs: BackgroundJobs,
}

impl MonitorTool {
    pub fn new(jobs: BackgroundJobs) -> Self {
        Self { jobs }
    }
}

/// What a watched job's new output says, line by line.
fn matching_lines(text: &str, re: Option<&regex::Regex>, max: usize) -> Vec<String> {
    let Some(re) = re else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| re.is_match(l))
        .take(max)
        .map(str::to_string)
        .collect()
}

#[async_trait::async_trait]
impl ToolExecutor for MonitorTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "monitor".into(),
            description: "Wait on a background job (from run_background) until a line of its \
new output matches `until` (a regex, e.g. `ready on port|error`), the job ends, or \
`timeout_secs` passes (default 120, at most 600). Returns the matching lines and the \
output's tail. Use it to wait for a dev server to come up, a build to fail, a test to \
print something — instead of sleeping and polling."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "integer", "description": "The background job's id."},
                    "until": {"type": "string", "description": "Regex a line must match. Leave out to wait for the job to end."},
                    "timeout_secs": {"type": "integer", "description": "Seconds to wait (default 120, max 600)."}
                },
                "required": ["id"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let Some(id) = call.input["id"].as_u64().map(|n| n as u32) else {
            return err(call, "id is required");
        };
        let re = match call.input["until"].as_str().filter(|s| !s.is_empty()) {
            Some(p) => match regex::Regex::new(p) {
                Ok(r) => Some(r),
                Err(e) => return err(call, format!("bad `until` regex: {e}")),
            },
            None => None,
        };
        let timeout = Duration::from_secs(call.input["timeout_secs"].as_u64().unwrap_or(120))
            .min(MONITOR_MAX);
        let find = |jobs: &BackgroundJobs| jobs.list().into_iter().find(|j| j.id == id);
        let Some(start) = find(&self.jobs) else {
            return err(
                call,
                format!("no background job {id} (run_background action=list)"),
            );
        };
        // Only output that arrives from now on counts.
        let mut seen = start.output.len();
        let began = Instant::now();
        loop {
            let Some(job) = find(&self.jobs) else {
                return err(call, format!("background job {id} is gone"));
            };
            let fresh = job.output.get(seen..).unwrap_or_default().to_string();
            // Judge whole lines only; a partial last line waits for its end.
            let cut = fresh.rfind('\n').map(|i| i + 1).unwrap_or(0);
            let hits = matching_lines(&fresh[..cut], re.as_ref(), 20);
            seen += cut;
            let ended = job.status != dcode_ai_common::event::BackgroundJobStatus::Running;
            let tail = dcode_ai_core::tools::background_exec::output_tail(&job.output);
            if !hits.is_empty() {
                return ok(
                    call,
                    format!(
                        "matched after {}s:\n{}\n\n(job {id} is {})",
                        began.elapsed().as_secs(),
                        hits.join("\n"),
                        if ended { "done" } else { "still running" }
                    ),
                );
            }
            if ended {
                return ok(
                    call,
                    format!(
                        "job {id} ended (exit {}) after {}s{}\n{tail}",
                        job.exit_code.map_or("?".into(), |c| c.to_string()),
                        began.elapsed().as_secs(),
                        if re.is_some() { " without a match" } else { "" }
                    ),
                );
            }
            if began.elapsed() >= timeout {
                return ok(
                    call,
                    format!(
                        "no match within {}s; job {id} still running. Output so far ends:\n{tail}",
                        timeout.as_secs()
                    ),
                );
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }
}

/// `push_notification`: ping the user.
pub struct PushNotificationTool {
    events: mpsc::Sender<AgentEvent>,
}

impl PushNotificationTool {
    pub fn new(events: mpsc::Sender<AgentEvent>) -> Self {
        Self { events }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for PushNotificationTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "push_notification".into(),
            description: "Ping the user (a desktop notification, and their phone when they set \
one up) — for something they asked to be told about, or a long task finishing while they \
may be away. One short sentence; don't use it for routine progress."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "message": {"type": "string", "description": "What to tell them, one sentence."},
                    "title": {"type": "string", "description": "Optional title (default: dcode-ai)."}
                },
                "required": ["message"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let body = call.input["message"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        if body.is_empty() {
            return err(call, "message is required");
        }
        let title = call.input["title"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("dcode-ai")
            .to_string();
        let _ = self
            .events
            .send(AgentEvent::PushNotification { title, body })
            .await;
        ok(call, "sent")
    }
}

/// `schedule_wakeup` and `schedule_task`: ask the session to run a prompt
/// again (a `/loop`) or on a schedule (a `/schedule` entry).
pub struct ScheduleTool {
    events: mpsc::Sender<AgentEvent>,
    /// `true`: `schedule_task`.
    cron: bool,
}

impl ScheduleTool {
    pub fn wakeup(events: mpsc::Sender<AgentEvent>) -> Self {
        Self {
            events,
            cron: false,
        }
    }

    pub fn task(events: mpsc::Sender<AgentEvent>) -> Self {
        Self { events, cron: true }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for ScheduleTool {
    fn definition(&self) -> ToolDefinition {
        if self.cron {
            return ToolDefinition {
                name: "schedule_task".into(),
                description: "Add a scheduled run of a prompt in this project (the user's \
/schedule): it runs in the background while dcode-ai is open here. `when`: `daily 09:00`, \
`weekdays 9am`, `mon 18:30`, `every 2h`, or cron (`0 9 * * 1-5`). Read-only unless `auto`. \
Only when the user asked for something recurring."
                    .into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "when": {"type": "string"},
                        "prompt": {"type": "string", "description": "What to do each time; complete on its own."},
                        "auto": {"type": "boolean", "description": "Let it edit files and run commands (default read-only)."}
                    },
                    "required": ["when", "prompt"]
                }),
            };
        }
        ToolDefinition {
            name: "schedule_wakeup".into(),
            description: "Have this session send `prompt` again later, after this turn ends — \
to check on something that takes time (CI, a deploy, a long job) without the user asking. \
`delay_secs` 60–3600 sets one fixed interval each time; leave it out and end each later \
reply with `next check: <duration>` or `loop done`. `stop: true` ends it. The user sees \
it in the footer and can /loop stop it."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "What to do on each wake-up; complete on its own."},
                    "delay_secs": {"type": "integer", "description": "Seconds between runs (60-3600)."},
                    "stop": {"type": "boolean"}
                }
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let prompt = call.input["prompt"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        let request = if self.cron {
            let when = call.input["when"].as_str().unwrap_or("").trim().to_string();
            if when.is_empty() || prompt.is_empty() {
                return err(call, "when and prompt are required");
            }
            SessionRequest::Schedule {
                when,
                prompt,
                auto: call.input["auto"].as_bool().unwrap_or(false),
            }
        } else if call.input["stop"].as_bool() == Some(true) {
            SessionRequest::StopLoop
        } else {
            if prompt.is_empty() {
                return err(call, "prompt is required");
            }
            SessionRequest::Loop {
                prompt,
                every_secs: call.input["delay_secs"].as_u64().map(|d| d.clamp(60, 3600)),
            }
        };
        let what = match &request {
            SessionRequest::Loop { every_secs, .. } => match every_secs {
                Some(d) => format!("will run again every {d}s after this turn"),
                None => "will run again when your reply says (next check: …)".into(),
            },
            SessionRequest::StopLoop => "the loop stops after this turn".into(),
            _ => "the schedule is added".into(),
        };
        let _ = self
            .events
            .send(AgentEvent::SessionRequest { request })
            .await;
        ok(call, format!("ok — {what}"))
    }
}

/// `enter_worktree` / `exit_worktree`: move the session (its conversation
/// too) into a new git worktree of this repository, or back.
pub struct WorktreeTool {
    events: mpsc::Sender<AgentEvent>,
    workspace_root: PathBuf,
    session_id: String,
    enter: bool,
}

impl WorktreeTool {
    pub fn new(
        events: mpsc::Sender<AgentEvent>,
        workspace_root: PathBuf,
        session_id: String,
        enter: bool,
    ) -> Self {
        Self {
            events,
            workspace_root,
            session_id,
            enter,
        }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for WorktreeTool {
    fn definition(&self) -> ToolDefinition {
        if self.enter {
            ToolDefinition {
                name: "enter_worktree".into(),
                description: "Create a new git worktree (its own branch) of this repository and \
move this session into it when this turn ends, conversation and all — for risky or \
experimental work kept apart from the user's checkout. End your turn after calling it; \
continue in the worktree next turn. Only when the user wants the work isolated."
                    .into(),
                parameters: json!({"type": "object", "properties": {}}),
            }
        } else {
            ToolDefinition {
                name: "exit_worktree".into(),
                description: "Move this session back from its worktree to the main checkout \
when this turn ends (the worktree and its branch stay; merge them first if wanted)."
                    .into(),
                parameters: json!({"type": "object", "properties": {}}),
            }
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let request = if self.enter {
            let mgr = crate::worktree::WorktreeManager::new(&self.workspace_root);
            if !mgr.is_git_repo() {
                return err(call, "this folder is not a git repository");
            }
            let name = format!("{}-wt", self.session_id);
            match mgr.create_worktree(&name) {
                Ok(info) => SessionRequest::EnterWorktree {
                    path: info.worktree_path.display().to_string(),
                    branch: info.branch_name,
                },
                Err(e) => return err(call, format!("could not create the worktree: {e}")),
            }
        } else {
            SessionRequest::ExitWorktree
        };
        let what = match &request {
            SessionRequest::EnterWorktree { path, branch } => {
                format!(
                    "worktree {path} (branch {branch}) created; the session moves there when this turn ends"
                )
            }
            _ => "the session moves back to the main checkout when this turn ends".into(),
        };
        let _ = self
            .events
            .send(AgentEvent::SessionRequest { request })
            .await;
        ok(call, what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_lines_count() {
        let re = regex::Regex::new("ready|error").unwrap();
        let lines = matching_lines("starting\nready on 3000\nok\nerror: x\n", Some(&re), 1);
        assert_eq!(lines, ["ready on 3000"]);
        assert!(matching_lines("ready", None, 5).is_empty());
    }

    #[tokio::test]
    async fn schedule_wakeup_asks_the_session() {
        let (tx, mut rx) = mpsc::channel(4);
        let tool = ScheduleTool::wakeup(tx);
        let call = ToolCall {
            id: "c".into(),
            name: "schedule_wakeup".into(),
            input: json!({"prompt": "check CI", "delay_secs": 5}),
        };
        let r = tool.execute(&call).await;
        assert!(r.success, "{r:?}");
        match rx.recv().await {
            Some(AgentEvent::SessionRequest {
                request: SessionRequest::Loop { prompt, every_secs },
            }) => {
                assert_eq!(prompt, "check CI");
                assert_eq!(every_secs, Some(60));
            }
            other => panic!("{other:?}"),
        }
        let r = tool
            .execute(&ToolCall {
                input: json!({}),
                ..call
            })
            .await;
        assert!(!r.success);
    }
}
