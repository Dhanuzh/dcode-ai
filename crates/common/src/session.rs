use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::path::PathBuf;

use crate::message::Message;

/// Metadata for a persisted session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub workspace: PathBuf,
    pub model: String,
    /// Provider the session ran on (`anthropic` / `copilot`); restored on
    /// resume. Absent in sessions saved by older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::config::ProviderKind>,
    pub status: SessionStatus,
    pub pid: Option<u32>,
    pub socket_path: Option<PathBuf>,
    /// Git worktree path if the session runs in an isolated worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<PathBuf>,
    /// Branch name the session operates on (e.g. `dcode-ai/<session-id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Base branch the worktree was created from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Parent session id if this is a child/sub-agent session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// IDs of child sessions spawned from this session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_session_ids: Vec<String>,
    /// Summary inherited from parent session for context continuity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_summary: Option<String>,
    /// Why this child session was spawned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_reason: Option<String>,
    /// Persisted compact summary for resume and memory surfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_summary: Option<String>,
    /// External orchestration metadata for headless worker runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestration: Option<OrchestrationContext>,
    /// The session's `/goal`, so it survives `/resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<SessionGoal>,
}

/// A saved `/goal` (see `dcode_ai_runtime::goal`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionGoal {
    pub objective: String,
    /// `active`, `paused`, `blocked`, `budget_limited` or `complete`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<u64>,
    #[serde(default)]
    pub tokens_at_start: u64,
    #[serde(default)]
    pub turns: u32,
}

/// Full session state, including conversation history and cost tracking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub meta: SessionMeta,
    pub messages: Vec<Message>,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub estimated_cost_usd: f64,
}

/// Lightweight session summary for machine-readable orchestration surfaces.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub workspace: PathBuf,
    pub model: String,
    pub status: SessionStatus,
    pub pid: Option<u32>,
    pub socket_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestration: Option<OrchestrationContext>,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub estimated_cost_usd: f64,
}

/// Optional metadata injected by an external orchestrator for headless runs.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OrchestrationContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl SessionState {
    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            id: self.meta.id.clone(),
            session_name: self.meta.session_name.clone(),
            created_at: self.meta.created_at,
            updated_at: self.meta.updated_at,
            workspace: self.meta.workspace.clone(),
            model: self.meta.model.clone(),
            status: self.meta.status.clone(),
            pid: self.meta.pid,
            socket_path: self.meta.socket_path.clone(),
            worktree_path: self.meta.worktree_path.clone(),
            branch: self.meta.branch.clone(),
            base_branch: self.meta.base_branch.clone(),
            parent_session_id: self.meta.parent_session_id.clone(),
            child_session_ids: self.meta.child_session_ids.clone(),
            inherited_summary: self.meta.inherited_summary.clone(),
            spawn_reason: self.meta.spawn_reason.clone(),
            session_summary: self.meta.session_summary.clone(),
            orchestration: self.meta.orchestration.clone(),
            total_input_tokens: self.total_input_tokens,
            total_output_tokens: self.total_output_tokens,
            estimated_cost_usd: self.estimated_cost_usd,
        }
    }
}

impl OrchestrationContext {
    pub fn from_env() -> Option<Self> {
        let mut metadata = BTreeMap::new();
        for (key, value) in env::vars() {
            if let Some(meta_key) = key.strip_prefix("DCODE_AI_ORCH_META_")
                && !value.trim().is_empty()
            {
                metadata.insert(meta_key.to_ascii_lowercase(), value);
            }
        }

        let ctx = Self {
            orchestrator: non_empty_env("DCODE_AI_ORCH_NAME"),
            run_id: non_empty_env("DCODE_AI_ORCH_RUN_ID"),
            task_id: non_empty_env("DCODE_AI_ORCH_TASK_ID"),
            task_ref: non_empty_env("DCODE_AI_ORCH_TASK_REF"),
            parent_run_id: non_empty_env("DCODE_AI_ORCH_PARENT_RUN_ID"),
            callback_url: non_empty_env("DCODE_AI_ORCH_CALLBACK_URL"),
            metadata,
        };

        if ctx.is_empty() { None } else { Some(ctx) }
    }

    pub fn is_empty(&self) -> bool {
        self.orchestrator.is_none()
            && self.run_id.is_none()
            && self.task_id.is_none()
            && self.task_ref.is_none()
            && self.parent_run_id.is_none()
            && self.callback_url.is_none()
            && self.metadata.is_empty()
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name).ok().and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Running,
    Completed,
    Error,
    Cancelled,
}

/// Whether process `pid` still exists. Windows can't tell cheaply: there a
/// recorded process is assumed alive.
#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    // Not allowed to signal it: it exists but belongs to someone else.
    r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// See above.
#[cfg(not(unix))]
pub fn process_alive(_pid: u32) -> bool {
    true
}

impl SessionSnapshot {
    /// Status for people: a session still marked running whose process has
    /// exited (closed terminal, crash) reads as `ended`.
    pub fn status_label(&self) -> &'static str {
        match self.status {
            SessionStatus::Running if self.pid.is_some_and(|p| !process_alive(p)) => "ended",
            SessionStatus::Running => "running",
            SessionStatus::Completed => "completed",
            SessionStatus::Error => "error",
            SessionStatus::Cancelled => "cancelled",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::OrchestrationContext;
    use std::env;

    #[test]
    fn timestamps_written_by_chrono_still_load() {
        use jiff::Timestamp;
        // What chrono's serde wrote: nanoseconds and `Z`, or an offset.
        for (raw, want) in [
            (
                "2026-11-30T12:34:56.123456789Z",
                "2026-11-30T12:34:56.123456789Z",
            ),
            ("2026-11-30T12:34:56Z", "2026-11-30T12:34:56Z"),
            ("2026-11-30T18:04:56+05:30", "2026-11-30T12:34:56Z"),
        ] {
            let t: Timestamp = serde_json::from_str(&format!("\"{raw}\"")).unwrap();
            assert_eq!(t.to_string(), want, "{raw}");
            // And what we write reads back the same.
            let again: Timestamp =
                serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
            assert_eq!(again, t);
        }
    }

    #[test]
    fn orchestration_context_reads_env_contract() {
        let vars = [
            ("DCODE_AI_ORCH_NAME", "paperclip-wrapper"),
            ("DCODE_AI_ORCH_RUN_ID", "run-123"),
            ("DCODE_AI_ORCH_TASK_ID", "task-456"),
            ("DCODE_AI_ORCH_TASK_REF", "issue/99"),
            ("DCODE_AI_ORCH_PARENT_RUN_ID", "run-122"),
            ("DCODE_AI_ORCH_CALLBACK_URL", "http://localhost/callback"),
            ("DCODE_AI_ORCH_META_CHANNEL", "ticket"),
        ];

        for (key, value) in vars {
            unsafe { env::set_var(key, value) };
        }

        let ctx = OrchestrationContext::from_env().expect("context from env");
        assert_eq!(ctx.orchestrator.as_deref(), Some("paperclip-wrapper"));
        assert_eq!(ctx.run_id.as_deref(), Some("run-123"));
        assert_eq!(ctx.task_id.as_deref(), Some("task-456"));
        assert_eq!(ctx.task_ref.as_deref(), Some("issue/99"));
        assert_eq!(ctx.parent_run_id.as_deref(), Some("run-122"));
        assert_eq!(
            ctx.callback_url.as_deref(),
            Some("http://localhost/callback")
        );
        assert_eq!(
            ctx.metadata.get("channel").map(String::as_str),
            Some("ticket")
        );

        for (key, _) in vars {
            unsafe { env::remove_var(key) };
        }
    }

    #[test]
    fn dead_running_session_reads_as_ended() {
        let json = serde_json::json!({
            "id": "s", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            "workspace": "/w", "model": "m", "status": "running", "pid": null, "socket_path": null,
            "total_input_tokens": 0, "total_output_tokens": 0, "estimated_cost_usd": 0.0
        });
        let mut snap: super::SessionSnapshot = serde_json::from_value(json).unwrap();
        assert_eq!(snap.status_label(), "running");
        snap.pid = Some(std::process::id());
        assert_eq!(snap.status_label(), "running");
        if cfg!(target_os = "linux") {
            snap.pid = Some(u32::MAX - 7);
            assert_eq!(snap.status_label(), "ended");
        }
    }
}
