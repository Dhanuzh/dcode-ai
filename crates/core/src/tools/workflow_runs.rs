//! The workflows of this session (`run_workflow`), for `/workflows`: what
//! each task is doing, and stopping or restarting one while the others go on.
//! Also the ones saved in the project, `.dcode-ai/workflows/<name>.json`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde_json::Value;
use tokio::sync::Notify;

use super::spawn_subagent::{BackgroundAgents, SpawnResponse, stop_agent};

/// Runs remembered.
const KEEP: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Waiting,
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct TaskRun {
    pub stage: usize,
    pub task: String,
    pub state: TaskState,
    /// The sub-agent on it (the last one, after a restart).
    pub agent: Option<String>,
    pub branch: Option<String>,
    pub report: String,
    pub started: Option<Instant>,
    pub finished: Option<Instant>,
    /// Stopped to be started again.
    again: bool,
}

#[derive(Debug, Clone)]
pub struct WorkflowRun {
    pub id: u32,
    pub name: String,
    /// Each stage's name.
    pub stages: Vec<String>,
    pub tasks: Vec<TaskRun>,
    /// The call's input, to save or run it again.
    pub input: Value,
    pub stage: usize,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub stopped: bool,
    wake: Arc<Notify>,
    agents: BackgroundAgents,
}

impl WorkflowRun {
    pub fn count(&self, s: TaskState) -> usize {
        self.tasks.iter().filter(|t| t.state == s).count()
    }
}

/// All runs of the session, shared by the tool and the UI.
#[derive(Debug, Clone, Default)]
pub struct WorkflowRuns(Arc<Mutex<Vec<WorkflowRun>>>);

impl WorkflowRuns {
    fn lock(&self) -> MutexGuard<'_, Vec<WorkflowRun>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Newest first.
    pub fn list(&self) -> Vec<WorkflowRun> {
        self.lock().iter().rev().cloned().collect()
    }

    fn with<T>(&self, run: u32, f: impl FnOnce(&mut WorkflowRun) -> T) -> Option<T> {
        self.lock().iter_mut().find(|r| r.id == run).map(f)
    }

    /// `tasks`: `(stage, task)`.
    pub(crate) fn start(
        &self,
        name: String,
        stages: Vec<String>,
        tasks: Vec<(usize, String)>,
        input: Value,
        agents: BackgroundAgents,
    ) -> (u32, Arc<Notify>) {
        let mut all = self.lock();
        let id = all.last().map_or(1, |r| r.id + 1);
        let wake = Arc::new(Notify::new());
        all.push(WorkflowRun {
            id,
            name,
            stages,
            tasks: tasks
                .into_iter()
                .map(|(stage, task)| TaskRun {
                    stage,
                    task,
                    state: TaskState::Waiting,
                    agent: None,
                    branch: None,
                    report: String::new(),
                    started: None,
                    finished: None,
                    again: false,
                })
                .collect(),
            input,
            stage: 0,
            started: Instant::now(),
            finished: None,
            stopped: false,
            wake: wake.clone(),
            agents,
        });
        let extra = all.len().saturating_sub(KEEP);
        all.drain(..extra);
        (id, wake)
    }

    /// The next waiting task of `stage`, marked as running with `agent`.
    pub(crate) fn take(&self, run: u32, stage: usize, agent: &str) -> Option<(usize, String)> {
        self.with(run, |r| {
            r.stage = stage;
            if r.stopped {
                return None;
            }
            let (i, t) = r
                .tasks
                .iter_mut()
                .enumerate()
                .find(|(_, t)| t.stage == stage && t.state == TaskState::Waiting)?;
            t.state = TaskState::Running;
            t.agent = Some(agent.to_string());
            t.started = Some(Instant::now());
            t.finished = None;
            Some((i, t.task.clone()))
        })
        .flatten()
    }

    pub(crate) fn settle(&self, run: u32, task: usize, result: Result<SpawnResponse, String>) {
        self.with(run, |r| {
            let stopped = r.stopped;
            let Some(t) = r.tasks.get_mut(task) else {
                return;
            };
            t.finished = Some(Instant::now());
            if std::mem::take(&mut t.again) && !stopped {
                t.state = TaskState::Waiting;
                t.started = None;
                t.finished = None;
                return;
            }
            if t.state == TaskState::Stopped {
                return;
            }
            match result {
                Ok(resp) => {
                    t.state = if resp.status == "completed" {
                        TaskState::Done
                    } else {
                        TaskState::Failed
                    };
                    t.branch = resp.branch;
                    t.report = resp.output;
                }
                Err(e) => {
                    t.state = TaskState::Failed;
                    t.report = e;
                }
            }
        });
    }

    /// The run is over; agents still working for it are stopped.
    pub(crate) fn finish(&self, run: u32) {
        self.with(run, |r| {
            if r.finished.is_some() {
                return;
            }
            for t in &mut r.tasks {
                if t.state == TaskState::Running {
                    r.stopped = true;
                    t.state = TaskState::Stopped;
                    t.finished = Some(Instant::now());
                    if let Some(a) = &t.agent {
                        stop_agent(&r.agents, a, "The workflow was cancelled.");
                    }
                }
            }
            r.finished = Some(Instant::now());
        });
    }

    /// Stop a run: running tasks end, waiting ones don't start.
    pub fn stop_run(&self, run: u32) -> Result<String, String> {
        self.with(run, |r| {
            if r.finished.is_some() {
                return Err("this workflow is over".to_string());
            }
            r.stopped = true;
            for t in &mut r.tasks {
                match t.state {
                    TaskState::Running => {
                        if let Some(a) = &t.agent {
                            stop_agent(&r.agents, a, "The user stopped the workflow.");
                        }
                        t.state = TaskState::Stopped;
                        t.report = "stopped by the user".into();
                    }
                    TaskState::Waiting => t.state = TaskState::Stopped,
                    _ => {}
                }
            }
            r.wake.notify_one();
            Ok("Workflow stopped".to_string())
        })
        .unwrap_or_else(|| Err("no such workflow".into()))
    }

    pub fn stop_task(&self, run: u32, task: usize) -> Result<String, String> {
        self.with(run, |r| {
            let t = r.tasks.get_mut(task).ok_or("no such task")?;
            match t.state {
                TaskState::Waiting => {}
                TaskState::Running => {
                    let agent = t.agent.clone().unwrap_or_default();
                    if !stop_agent(&r.agents, &agent, "The user stopped this task.").0 {
                        return Err("it is just starting; try again in a second".to_string());
                    }
                }
                _ => return Err("this task isn't running".to_string()),
            }
            t.state = TaskState::Stopped;
            t.report = "stopped by the user".into();
            t.finished = Some(Instant::now());
            r.wake.notify_one();
            Ok(format!("Task {} stopped", task + 1))
        })
        .unwrap_or_else(|| Err("no such workflow".into()))
    }

    /// Start a task again, with a new agent.
    pub fn restart_task(&self, run: u32, task: usize) -> Result<String, String> {
        self.with(run, |r| {
            if r.finished.is_some() || r.stopped {
                return Err("this workflow is over; r on its title runs it again".to_string());
            }
            let stage = r.stage;
            let t = r.tasks.get_mut(task).ok_or("no such task")?;
            if t.stage < stage {
                return Err("a later stage already uses its report".to_string());
            }
            match t.state {
                TaskState::Waiting => return Err("it hasn't started yet".to_string()),
                TaskState::Running => {
                    let agent = t.agent.clone().unwrap_or_default();
                    if !stop_agent(&r.agents, &agent, "The user restarted this task.").0 {
                        return Err("it is just starting; try again in a second".to_string());
                    }
                    t.again = true;
                }
                _ => {
                    t.state = TaskState::Waiting;
                    t.report.clear();
                    t.started = None;
                    t.finished = None;
                }
            }
            r.wake.notify_one();
            Ok(format!("Task {} starts again", task + 1))
        })
        .unwrap_or_else(|| Err("no such workflow".into()))
    }

    /// The finished tasks' reports of `stage`, for `{previous}`.
    pub(crate) fn reports(&self, run: u32, stage: usize, each: usize, all: usize) -> String {
        self.with(run, |r| {
            let mut out = String::new();
            for t in r
                .tasks
                .iter()
                .filter(|t| t.stage == stage && t.state == TaskState::Done)
            {
                let branch = t
                    .branch
                    .as_ref()
                    .map(|b| format!("(branch {b})\n"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "### {}\n{branch}{}\n\n",
                    cut(&t.task, 120),
                    cut(&t.report, each)
                ));
            }
            cut(&out, all)
        })
        .unwrap_or_default()
    }

    pub(crate) fn get(&self, run: u32) -> Option<WorkflowRun> {
        self.with(run, |r| r.clone())
    }
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

fn dir(root: &Path) -> PathBuf {
    root.join(".dcode-ai").join("workflows")
}

/// A name usable as a file name: `Port to v2!` → `port-to-v2`.
pub fn file_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.chars().take(60).collect();
    out.trim_end_matches('-').to_string()
}

/// Keep a workflow in the project under `name`.
pub fn save(root: &Path, name: &str, input: &Value) -> Result<PathBuf, String> {
    let name = file_name(name);
    if name.is_empty() {
        return Err("give it a name: /workflows save <name>".into());
    }
    let dir = dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(input).map_err(|e| e.to_string())?;
    std::fs::write(&path, text + "\n").map_err(|e| e.to_string())?;
    Ok(path)
}

/// The names of the saved workflows.
pub fn saved(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

pub fn load(root: &Path, name: &str) -> Result<Value, String> {
    let path = dir(root).join(format!("{}.json", file_name(name)));
    let text = std::fs::read_to_string(&path)
        .map_err(|_| format!("no saved workflow `{name}`; /workflows lists them"))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs() -> (WorkflowRuns, u32) {
        let w = WorkflowRuns::default();
        let (id, _) = w.start(
            "port".into(),
            vec!["do".into(), "check".into()],
            vec![(0, "a".into()), (0, "b".into()), (1, "c".into())],
            Value::Null,
            Default::default(),
        );
        (w, id)
    }

    fn ok(report: &str) -> Result<SpawnResponse, String> {
        Ok(SpawnResponse {
            child_session_id: "s".into(),
            status: "completed".into(),
            output: report.into(),
            workspace: String::new(),
            branch: Some("b1".into()),
            worktree_path: None,
        })
    }

    #[test]
    fn a_failed_task_can_start_again() {
        let (w, id) = runs();
        assert_eq!(w.take(id, 0, "x").unwrap().1, "a");
        assert_eq!(w.take(id, 0, "y").unwrap().1, "b");
        assert!(w.take(id, 0, "z").is_none(), "stage 1 waits");
        w.settle(id, 0, Err("no".into()));
        assert_eq!(w.get(id).unwrap().tasks[0].state, TaskState::Failed);
        w.restart_task(id, 0).unwrap();
        assert_eq!(w.take(id, 0, "z").unwrap().0, 0);
        w.settle(id, 0, ok("fine"));
        assert!(
            w.reports(id, 0, 100, 1000)
                .contains("### a\n(branch b1)\nfine")
        );
        // Stage 1 has begun: stage 0's reports are in use.
        assert_eq!(w.take(id, 1, "q").unwrap().1, "c");
        assert!(w.restart_task(id, 0).is_err());
        w.finish(id);
        let r = w.get(id).unwrap();
        assert!(r.finished.is_some() && r.stopped);
        assert!(w.restart_task(id, 2).is_err());
    }

    #[test]
    fn a_stopped_run_starts_nothing_more() {
        let (w, id) = runs();
        w.stop_task(id, 1).unwrap();
        assert_eq!(w.get(id).unwrap().tasks[1].state, TaskState::Stopped);
        w.stop_run(id).unwrap();
        assert!(w.take(id, 0, "x").is_none());
        assert_eq!(w.get(id).unwrap().count(TaskState::Stopped), 3);
    }

    #[test]
    fn workflows_are_saved_by_name() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(file_name("../Port to v2!"), "port-to-v2");
        let input = serde_json::json!({"tasks": ["a"]});
        save(d.path(), "Port to v2!", &input).unwrap();
        assert_eq!(saved(d.path()), ["port-to-v2"]);
        assert_eq!(load(d.path(), "port to v2").unwrap(), input);
        assert!(load(d.path(), "x").is_err());
        assert!(save(d.path(), "../", &input).is_err());
    }
}
