//! `run_workflow`: fan a list of tasks out to sub-agents, a few at a time,
//! and gather their reports — for jobs too big for one agent (migrate 40
//! files, review every module, fix every failing test). Progress goes to the
//! swarm board (the dashboard's swarm tab, `/fleet board`); cancelling the
//! turn stops the agents it started.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};

use super::ToolExecutor;
use super::spawn_subagent::{BackgroundAgents, SpawnRequest, SpawnResponse};
use super::workflow_runs::{TaskState, WorkflowRuns, cut};
use crate::approval::{ApprovalHandler, ModeCell};

/// At most this many tasks in one workflow.
pub const MAX_TASKS: usize = 100;
/// At most this many agents at once.
pub const MAX_PARALLEL: usize = 8;
/// One task may take this long.
const TASK_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// Each report is cut to this many characters in the combined result.
const REPORT_CHARS: usize = 1500;
/// The reports a next stage gets as `{previous}`, together.
const PREVIOUS_CHARS: usize = 24_000;
/// At most this many stages.
const MAX_STAGES: usize = 8;

pub struct RunWorkflowTool {
    spawn_tx: mpsc::Sender<SpawnRequest>,
    registry: BackgroundAgents,
    parent_mode: Option<ModeCell>,
    approval: Option<Arc<dyn ApprovalHandler>>,
    /// The swarm board progress is posted to.
    board: Option<PathBuf>,
    runs: WorkflowRuns,
}

impl RunWorkflowTool {
    pub fn new(
        spawn_tx: mpsc::Sender<SpawnRequest>,
        registry: BackgroundAgents,
        parent_mode: Option<ModeCell>,
        approval: Option<Arc<dyn ApprovalHandler>>,
        board: Option<PathBuf>,
    ) -> Self {
        Self {
            spawn_tx,
            registry,
            parent_mode,
            approval,
            board,
            runs: Default::default(),
        }
    }

    /// Keep the runs where the UI can see and stop them (`/workflows`).
    pub fn with_runs(mut self, runs: WorkflowRuns) -> Self {
        self.runs = runs;
        self
    }
}

/// The tasks from the call: `tasks`, or `template` with `{item}` filled from
/// each of `items`. Empty ones are dropped; at most [`MAX_TASKS`].
pub fn expand_tasks(input: &serde_json::Value) -> Result<Vec<String>, String> {
    let strings = |k: &str| -> Vec<String> {
        input[k]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| match v {
                        serde_json::Value::String(s) => Some(s.trim().to_string()),
                        serde_json::Value::Null => None,
                        other => Some(other.to_string()),
                    })
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut tasks = strings("tasks");
    let items = strings("items");
    if !items.is_empty() {
        let template = input["template"].as_str().unwrap_or("").trim();
        if !template.contains("{item}") {
            return Err("`items` needs a `template` containing {item}".into());
        }
        tasks.extend(items.iter().map(|i| template.replace("{item}", i)));
    }
    if tasks.is_empty() {
        return Err("give `tasks` (a list of tasks) or `items` + `template`".into());
    }
    if tasks.len() > MAX_TASKS {
        return Err(format!(
            "{} tasks is too many for one workflow (at most {MAX_TASKS}) — split it",
            tasks.len()
        ));
    }
    Ok(tasks)
}

/// "12/40 done · 2 failed · ~6 min left"
pub fn progress_line(done: usize, failed: usize, total: usize, elapsed: Duration) -> String {
    let finished = done + failed;
    let mut s = format!("{done}/{total} done");
    if failed > 0 {
        s.push_str(&format!(" · {failed} failed"));
    }
    if finished > 0 && finished < total {
        let per = elapsed.as_secs_f64() / finished as f64;
        let left = (per * (total - finished) as f64 / 60.0).ceil() as u64;
        s.push_str(&format!(" · ~{left} min left"));
    }
    s
}

/// Ends the run in the list, and its agents, if the tool is dropped (the
/// turn was cancelled).
struct FinishOnDrop {
    runs: WorkflowRuns,
    id: u32,
}

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        self.runs.finish(self.id);
    }
}

/// One step of a workflow.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub name: String,
    pub tasks: Vec<String>,
    pub parallel: usize,
    pub explore: bool,
    pub use_worktree: bool,
}

/// The call's stages: `stages`, or the call itself as the only one. A stage
/// takes what it doesn't set from the call.
pub fn stages_of(input: &serde_json::Value) -> Result<Vec<Stage>, String> {
    let one = |v: &serde_json::Value, name: String| -> Result<Stage, String> {
        let get = |k: &str| if v[k].is_null() { &input[k] } else { &v[k] };
        let explore = get("explore").as_bool().unwrap_or(false);
        Ok(Stage {
            tasks: expand_tasks(v).map_err(|e| format!("{name}: {e}"))?,
            name,
            parallel: get("parallel")
                .as_u64()
                .unwrap_or(3)
                .clamp(1, MAX_PARALLEL as u64) as usize,
            explore,
            use_worktree: !explore && get("use_worktree").as_bool().unwrap_or(true),
        })
    };
    let Some(list) = input["stages"].as_array().filter(|l| !l.is_empty()) else {
        return Ok(vec![one(input, "tasks".into())?]);
    };
    if list.len() > MAX_STAGES {
        return Err(format!("at most {MAX_STAGES} stages"));
    }
    let stages = list
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let name = v["name"].as_str().unwrap_or("").trim();
            one(
                v,
                if name.is_empty() {
                    format!("stage {}", i + 1)
                } else {
                    cut(name, 60)
                },
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let total: usize = stages.iter().map(|s| s.tasks.len()).sum();
    if total > MAX_TASKS {
        return Err(format!(
            "{total} tasks is too many for one workflow (at most {MAX_TASKS}) — split it"
        ));
    }
    if stages[0].tasks.iter().any(|t| t.contains("{previous}")) {
        return Err("the first stage has no {previous} reports".into());
    }
    Ok(stages)
}

/// A session id for a workflow's agent.
fn agent_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(100_000);
    format!(
        "session-{}-{}",
        jiff::Timestamp::now().as_microsecond(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[async_trait::async_trait]
impl ToolExecutor for RunWorkflowTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "run_workflow".into(),
            description: format!(
                "Run many independent tasks with sub-agents, `parallel` at a time, and get every \
report back in one result — for jobs too big for one agent: migrate each of 40 files, review \
every module, fix each failing test. Give `tasks` (each complete and self-contained), or `items` \
plus a `template` with {{item}}. Agents share the swarm board (claims, findings) and progress is \
posted there for the user. `stages` runs steps one after the other (find, then fix, then review): \
{{previous}} in a later stage's task becomes the reports of the stage before. The user can watch, stop and \
restart tasks in /workflows. Up to {MAX_TASKS} tasks, {MAX_PARALLEL} at once; each may run up to 2 \
hours. Edits happen in worktrees (use_worktree, default true) — merge the branches you keep. Use \
spawn_subagent for one or two tasks."
            ),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "Short name for the user, e.g. port API to v2"},
                    "stages": {"type": "array", "description": "Steps in order instead of one list; each has its own tasks, or items + template", "items": {"type": "object", "properties": {
                        "name": {"type": "string"},
                        "tasks": {"type": "array", "items": {"type": "string"}},
                        "items": {"type": "array", "items": {"type": "string"}},
                        "template": {"type": "string"},
                        "parallel": {"type": "integer"},
                        "explore": {"type": "boolean"},
                        "use_worktree": {"type": "boolean"}
                    }}},
                    "tasks": {"type": "array", "items": {"type": "string"}, "description": "Each a complete task for one agent"},
                    "items": {"type": "array", "items": {"type": "string"}, "description": "Values to fill {item} in `template` with"},
                    "template": {"type": "string", "description": "A task with {item} in it, run once per item"},
                    "parallel": {"type": "integer", "description": "Agents at once (default 3, max 8)"},
                    "use_worktree": {"type": "boolean", "description": "Each agent in its own git worktree (default true)"},
                    "explore": {"type": "boolean", "description": "Read-only research on a fast, cheap model (no edits, no worktrees)"}
                }
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let fail = |e: String| ToolResult {
            call_id: call.id.clone(),
            success: false,
            output: String::new(),
            error: Some(e),
        };
        let stages = match stages_of(&call.input) {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let total: usize = stages.iter().map(|s| s.tasks.len()).sum();
        let started = Instant::now();
        let post = |text: String| {
            if let Some(b) = &self.board {
                let _ = dcode_ai_common::swarm::append(b, "workflow", "note", &text);
            }
        };
        post(format!(
            "started: {total} task(s), {} at a time",
            stages[0].parallel
        ));
        let name = call.input["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|n| cut(n, 60))
            .unwrap_or_else(|| cut(stages[0].tasks[0].lines().next().unwrap_or(""), 60));
        let (id, wake) = self.runs.start(
            name,
            stages.iter().map(|s| s.name.clone()).collect(),
            stages
                .iter()
                .enumerate()
                .flat_map(|(i, s)| s.tasks.iter().map(move |t| (i, t.clone())))
                .collect(),
            call.input.clone(),
            self.registry.clone(),
        );
        let _guard = FinishOnDrop {
            runs: self.runs.clone(),
            id,
        };

        let mut skipped = None;
        for (s, stage) in stages.iter().enumerate() {
            let previous = if s == 0 {
                String::new()
            } else {
                let p = self.runs.reports(id, s - 1, REPORT_CHARS, PREVIOUS_CHARS);
                if p.is_empty() {
                    skipped = Some(format!(
                        "No task of \"{}\" succeeded, so the later stages didn't run.",
                        stages[s - 1].name
                    ));
                    break;
                }
                p
            };
            let mut running = futures_util::stream::FuturesUnordered::new();
            loop {
                while running.len() < stage.parallel {
                    let agent = agent_id();
                    let Some((i, task)) = self.runs.take(id, s, &agent) else {
                        break;
                    };
                    let task = task.replace("{previous}", &previous);
                    running.push(async move { (i, self.run_one(task, stage, agent).await) });
                }
                if running.is_empty() {
                    break;
                }
                tokio::select! {
                    Some((i, r)) = running.next() => {
                        self.runs.settle(id, i, r);
                        if let Some(run) = self.runs.get(id) {
                            post(progress_line(
                                run.count(TaskState::Done),
                                run.count(TaskState::Failed) + run.count(TaskState::Stopped),
                                total,
                                started.elapsed(),
                            ));
                        }
                    }
                    // A task was stopped or restarted.
                    _ = wake.notified() => {}
                }
            }
        }

        let Some(run) = self.runs.get(id) else {
            return fail("the workflow's record is gone".into());
        };
        let done = run.count(TaskState::Done);
        let failed = run.count(TaskState::Failed) + run.count(TaskState::Stopped);
        let mins = started.elapsed().as_secs() / 60;
        let mut out = format!(
            "Workflow {} in {}: {}\n",
            if run.stopped {
                "stopped by the user"
            } else {
                "finished"
            },
            if mins > 0 {
                format!("{mins} min")
            } else {
                format!("{} s", started.elapsed().as_secs())
            },
            progress_line(done, failed, total, started.elapsed())
        );
        let mut shown = None;
        for (i, t) in run.tasks.iter().enumerate() {
            if stages.len() > 1 && shown != Some(t.stage) {
                shown = Some(t.stage);
                out.push_str(&format!("\n## {}\n", stages[t.stage].name));
            }
            out.push_str(&format!("\n### {}. {}\n", i + 1, cut(&t.task, 120)));
            let status = match t.state {
                TaskState::Done => "completed",
                TaskState::Failed => "failed",
                TaskState::Stopped => "stopped by the user",
                TaskState::Waiting | TaskState::Running => "not run",
            };
            out.push_str(&format!("status: {status}"));
            if let Some(b) = &t.branch {
                out.push_str(&format!(" · branch {b}"));
            }
            out.push('\n');
            if !t.report.is_empty() && t.state != TaskState::Stopped {
                out.push_str(&cut(&t.report, REPORT_CHARS));
                out.push('\n');
            }
        }
        if let Some(why) = skipped {
            out.push_str(&format!("\n{why}\n"));
        }
        ToolResult {
            call_id: call.id.clone(),
            success: done > 0,
            output: out,
            error: (done == 0).then(|| {
                if run.stopped {
                    "the user stopped the workflow".to_string()
                } else {
                    "every task failed".to_string()
                }
            }),
        }
    }
}

impl RunWorkflowTool {
    async fn run_one(
        &self,
        task: String,
        stage: &Stage,
        child_id: String,
    ) -> Result<SpawnResponse, String> {
        let (reply, rx) = oneshot::channel();
        let req = SpawnRequest {
            task,
            agent: None,
            focus_files: Vec::new(),
            use_worktree: stage.use_worktree,
            explore: stage.explore,
            parent_mode: self
                .parent_mode
                .as_ref()
                .and_then(|c| c.read().ok().map(|m| *m)),
            background: false,
            browser_task: false,
            resume: None,
            child_id: Some(child_id),
            fork: false,
            model: None,
            parent_messages: None,
            agents: self.registry.clone(),
            approval: self.approval.clone(),
            reply,
        };
        if self.spawn_tx.send(req).await.is_err() {
            return Err("the sub-agent spawner is not available".into());
        }
        match tokio::time::timeout(TASK_TIMEOUT, rx).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(_)) => Err("ended without a report".into()),
            Err(_) => Err("took more than 2 hours".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_come_from_a_list_or_a_template() {
        let t = expand_tasks(&serde_json::json!({"tasks": ["a", " ", "b"]})).unwrap();
        assert_eq!(t, vec!["a", "b"]);
        let t = expand_tasks(&serde_json::json!({
            "items": ["x.rs", "y.rs"], "template": "port {item} to the new API"
        }))
        .unwrap();
        assert_eq!(
            t,
            vec!["port x.rs to the new API", "port y.rs to the new API"]
        );
        assert!(expand_tasks(&serde_json::json!({"items": ["a"], "template": "no slot"})).is_err());
        assert!(expand_tasks(&serde_json::json!({})).is_err());
        let many: Vec<String> = (0..101).map(|i| i.to_string()).collect();
        assert!(expand_tasks(&serde_json::json!({ "tasks": many })).is_err());
    }

    #[test]
    fn progress_counts_and_estimates() {
        assert_eq!(progress_line(0, 0, 4, Duration::ZERO), "0/4 done");
        assert_eq!(
            progress_line(1, 1, 4, Duration::from_secs(120)),
            "1/4 done · 1 failed · ~2 min left"
        );
        assert_eq!(progress_line(4, 0, 4, Duration::from_secs(9)), "4/4 done");
    }

    /// A fake spawner: answers each request after a moment, records how many
    /// ran at once.
    #[tokio::test]
    async fn runs_every_task_within_the_parallel_limit() {
        let (tx, mut rx) = mpsc::channel::<SpawnRequest>(16);
        let live = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (l2, p2) = (live.clone(), peak.clone());
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let (l, p) = (l2.clone(), p2.clone());
                tokio::spawn(async move {
                    let now = l.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    p.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    l.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    let fail = req.task.contains("bad");
                    let _ = req.reply.send(SpawnResponse {
                        child_session_id: "c".into(),
                        status: if fail { "error" } else { "completed" }.into(),
                        output: format!("did {}", req.task),
                        workspace: String::new(),
                        branch: None,
                        worktree_path: None,
                    });
                });
            }
        });
        let dir = std::env::temp_dir().join(format!("dcode-wf-{}", std::process::id()));
        let board = dir.join("lead.jsonl");
        let tool = RunWorkflowTool::new(tx, Default::default(), None, None, Some(board.clone()));
        let tasks: Vec<String> = (0..7)
            .map(|i| format!("t{i}"))
            .chain(["bad".into()])
            .collect();
        let r = tool
            .execute(&ToolCall {
                id: "w".into(),
                name: "run_workflow".into(),
                input: serde_json::json!({"tasks": tasks, "parallel": 3}),
            })
            .await;
        assert!(r.success);
        assert!(r.output.contains("7/8 done · 1 failed"), "{}", r.output);
        assert!(r.output.contains("did t6") && r.output.contains("status: failed"));
        assert!(peak.load(std::sync::atomic::Ordering::SeqCst) <= 3);
        let posts = dcode_ai_common::swarm::load(&board);
        assert_eq!(posts.len(), 9, "start + one per task");
        assert!(posts.last().unwrap().text.starts_with("7/8 done"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stages_inherit_and_are_checked() {
        let s = stages_of(&serde_json::json!({
            "explore": true,
            "parallel": 20,
            "stages": [
                {"name": "find", "tasks": ["look"]},
                {"items": ["a", "b"], "template": "fix {item} using {previous}", "explore": false}
            ]
        }))
        .unwrap();
        assert_eq!(
            (s[0].explore, s[0].use_worktree, s[0].parallel),
            (true, false, 8)
        );
        assert_eq!((s[1].explore, s[1].use_worktree), (false, true));
        assert_eq!(s[1].name, "stage 2");
        assert_eq!(s[1].tasks[1], "fix b using {previous}");
        let bad = |v| stages_of(&v).unwrap_err();
        assert!(
            bad(serde_json::json!({"stages": [{"tasks": ["use {previous}"]}]})).contains("first")
        );
        assert!(bad(serde_json::json!({"stages": [{"name": "x"}]})).starts_with("x: "));
    }

    #[tokio::test]
    async fn a_stage_gets_the_reports_before_it_and_can_be_stopped() {
        let (tx, mut rx) = mpsc::channel::<SpawnRequest>(16);
        let runs = WorkflowRuns::default();
        let seen = runs.clone();
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                // "slow" never answers: its reply is dropped when stopped.
                if req.task == "slow" {
                    let id = req.child_id.clone().unwrap();
                    let rec = super::super::spawn_subagent::AgentRecord::new("slow");
                    req.agents.lock().unwrap().insert(id, rec);
                    let run = seen.list()[0].clone();
                    let at = run.tasks.iter().position(|t| t.task == "slow").unwrap();
                    seen.stop_task(run.id, at).unwrap();
                    drop(req);
                    continue;
                }
                let _ = req.reply.send(SpawnResponse {
                    child_session_id: "c".into(),
                    status: "completed".into(),
                    output: format!("did [{}]", req.task),
                    workspace: String::new(),
                    branch: None,
                    worktree_path: None,
                });
            }
        });
        let tool =
            RunWorkflowTool::new(tx, Default::default(), None, None, None).with_runs(runs.clone());
        let r = tool
            .execute(&ToolCall {
                id: "w".into(),
                name: "run_workflow".into(),
                input: serde_json::json!({"name": "two steps", "stages": [
                    {"name": "find", "tasks": ["look", "slow"]},
                    {"name": "fix", "tasks": ["use {previous}"]}
                ]}),
            })
            .await;
        assert!(r.success, "{:?}", r.error);
        assert!(r.output.contains("## fix"), "{}", r.output);
        assert!(
            r.output.contains("did [use ### look\ndid [look]"),
            "{}",
            r.output
        );
        assert!(
            r.output.contains("status: stopped by the user"),
            "{}",
            r.output
        );
        let run = &runs.list()[0];
        assert_eq!(
            (run.name.as_str(), run.count(TaskState::Done)),
            ("two steps", 2)
        );
        assert!(run.finished.is_some());
    }
}
