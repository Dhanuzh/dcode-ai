//! Hooks: shell commands run at points of the agent's life (before a tool,
//! after a prompt, at the end of a turn …). They follow Claude Code's
//! contract, so its hooks work unchanged:
//!
//! - the event's JSON on stdin (dcode-ai's fields plus Claude's
//!   `hook_event_name`, `tool_name`, `tool_input`, `cwd`);
//! - exit 0: success; JSON on stdout can decide (`decision`,
//!   `hookSpecificOutput.permissionDecision`, `updatedInput`,
//!   `additionalContext`, `continue`, `systemMessage`); plain stdout of a
//!   prompt or session-start hook is added as context;
//! - exit 2: block, stderr is the reason; other exits: a warning (a hook
//!   marked `blocking = true` blocks on any failure, dcode-ai's own rule);
//! - matchers are regexes over the tool name (`Edit|Write`, `mcp__.*`),
//!   tried on dcode-ai's name and Claude's (`edit_file` is also `Edit`);
//! - `timeout` per hook (seconds, default 60); hooks of one event run in
//!   parallel; `CLAUDE_PROJECT_DIR` / `DCODE_PROJECT_DIR` are set.

use dcode_ai_common::config::{HookCommand, HookConfig};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

/// Longest a hook may run unless it sets `timeout`.
pub const HOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// Most output kept from a hook (a hook that prints without end is cut off).
const HOOK_OUTPUT_MAX: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct HookRunner {
    config: HookConfig,
    /// The workspace: hooks run there, and it is `CLAUDE_PROJECT_DIR`.
    project_dir: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy)]
pub enum HookEventKind {
    SessionStart,
    SessionEnd,
    PreToolUse,
    PostToolUse,
    PostToolFailure,
    ApprovalRequested,
    SubagentStart,
    SubagentStop,
    UserPromptSubmit,
    Stop,
    PreCompact,
    /// Any other event of `HOOK_EVENTS` by its name (`post_compact`,
    /// `interrupt`, `permission_request`, `notification`, …).
    Named(&'static str),
}

impl HookEventKind {
    /// Claude Code's name for the event (`hook_event_name`).
    pub fn claude_name(self) -> String {
        let ours = match self {
            HookEventKind::SessionStart => "session_start",
            HookEventKind::SessionEnd => "session_end",
            HookEventKind::PreToolUse => "pre_tool_use",
            HookEventKind::PostToolUse => "post_tool_use",
            HookEventKind::PostToolFailure => return "PostToolUseFailure".into(),
            HookEventKind::ApprovalRequested => return "Notification".into(),
            HookEventKind::SubagentStart => "subagent_start",
            HookEventKind::SubagentStop => "subagent_stop",
            HookEventKind::UserPromptSubmit => "user_prompt_submit",
            HookEventKind::Stop => "stop",
            HookEventKind::PreCompact => "pre_compact",
            HookEventKind::Named(n) => n,
        };
        ours.split('_')
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Events whose plain stdout is context for the model.
    fn stdout_is_context(self) -> bool {
        matches!(
            self,
            HookEventKind::UserPromptSubmit | HookEventKind::SessionStart
        )
    }
}

/// A hook's verdict on a tool call (`permissionDecision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
    Ask,
}

/// What the hooks of one event decided, merged: a block or deny wins,
/// contexts and messages add up, the last `updatedInput` wins.
#[derive(Debug, Clone, Default)]
pub struct HookOutcome {
    /// Blocked (exit 2, `decision: "block"`, a failing blocking hook): why.
    pub blocked: Option<String>,
    pub permission: Option<PermissionDecision>,
    pub permission_reason: Option<String>,
    /// Replacement tool input (PreToolUse / PermissionRequest).
    pub updated_input: Option<Value>,
    /// Text for the model (`additionalContext`, a prompt hook's stdout).
    pub context: Vec<String>,
    /// Text for the user (`systemMessage`).
    pub messages: Vec<String>,
    /// `continue: false`: stop the agent, with this reason.
    pub stop: Option<String>,
}

impl HookOutcome {
    /// Why the guarded action must not happen, if it must not.
    pub fn denial(&self) -> Option<String> {
        if let Some(r) = &self.blocked {
            return Some(r.clone());
        }
        if let Some(r) = &self.stop {
            return Some(r.clone());
        }
        (self.permission == Some(PermissionDecision::Deny)).then(|| {
            self.permission_reason
                .clone()
                .unwrap_or_else(|| "denied by a hook".into())
        })
    }

    /// The added context as one block, if any.
    pub fn context_text(&self) -> Option<String> {
        let parts: Vec<&str> = self
            .context
            .iter()
            .map(|c| c.trim())
            .filter(|c| !c.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    fn merge(&mut self, o: HookOutcome) {
        if self.blocked.is_none() {
            self.blocked = o.blocked;
        }
        if self.stop.is_none() {
            self.stop = o.stop;
        }
        // deny > ask > allow
        let rank = |p: Option<PermissionDecision>| match p {
            Some(PermissionDecision::Deny) => 3,
            Some(PermissionDecision::Ask) => 2,
            Some(PermissionDecision::Allow) => 1,
            None => 0,
        };
        if rank(o.permission) > rank(self.permission) {
            self.permission = o.permission;
            self.permission_reason = o.permission_reason;
        }
        if o.updated_input.is_some() {
            self.updated_input = o.updated_input;
        }
        self.context.extend(o.context);
        self.messages.extend(o.messages);
    }
}

impl HookRunner {
    pub fn new(config: HookConfig) -> Self {
        Self {
            config,
            project_dir: None,
        }
    }

    /// Run hooks in `dir` with `CLAUDE_PROJECT_DIR` / `DCODE_PROJECT_DIR`.
    pub fn with_project_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.project_dir = Some(dir.into());
        self
    }

    pub fn has_any(&self) -> bool {
        !self.config.session_start.is_empty()
            || !self.config.session_end.is_empty()
            || !self.config.pre_tool_use.is_empty()
            || !self.config.post_tool_use.is_empty()
            || !self.config.post_tool_failure.is_empty()
            || !self.config.approval_requested.is_empty()
            || !self.config.subagent_start.is_empty()
            || !self.config.subagent_stop.is_empty()
            || !self.config.user_prompt_submit.is_empty()
            || !self.config.stop.is_empty()
            || !self.config.pre_compact.is_empty()
            || self.config.more.values().any(|l| !l.is_empty())
    }

    /// Whether anything listens for `event` (skip building its payload).
    pub fn listens(&self, event: HookEventKind) -> bool {
        !hooks_for_event(&self.config, event).is_empty()
    }

    /// Run the hooks; `Err(reason)` when they block, deny or stop.
    pub async fn run(
        &self,
        event: HookEventKind,
        matcher_value: Option<&str>,
        payload: &Value,
    ) -> Result<(), String> {
        match self
            .run_outcome(event, matcher_value, payload)
            .await
            .denial()
        {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    /// Run the hooks matching `matcher_value` in parallel and merge what
    /// they decided.
    pub async fn run_outcome(
        &self,
        event: HookEventKind,
        matcher_value: Option<&str>,
        payload: &Value,
    ) -> HookOutcome {
        let hooks = self.matching_hooks(event, matcher_value);
        if hooks.is_empty() {
            return HookOutcome::default();
        }
        let payload = self.claude_payload(event, payload);
        let runs = hooks.into_iter().map(|hook| {
            let timeout = hook
                .timeout
                .filter(|t| *t > 0)
                .map(std::time::Duration::from_secs)
                .unwrap_or(HOOK_TIMEOUT);
            run_hook_command_with(hook, &payload, timeout, event, self.project_dir.as_deref())
        });
        let mut out = HookOutcome::default();
        for o in futures_util::future::join_all(runs).await {
            out.merge(o);
        }
        out
    }

    pub async fn run_best_effort(
        &self,
        event: HookEventKind,
        matcher_value: Option<&str>,
        payload: &Value,
    ) {
        if let Err(error) = self.run(event, matcher_value, payload).await {
            tracing::warn!("hook {:?} failed: {}", event, error);
        }
    }

    /// dcode-ai's payload plus Claude Code's field names.
    fn claude_payload(&self, event: HookEventKind, payload: &Value) -> Value {
        let mut p = payload.clone();
        let Some(o) = p.as_object_mut() else {
            return p;
        };
        o.entry("hook_event_name")
            .or_insert_with(|| json!(event.claude_name()));
        if let Some(dir) = &self.project_dir {
            o.entry("cwd")
                .or_insert_with(|| json!(dir.display().to_string()));
        }
        if let Some(tool) = o.get("tool").and_then(Value::as_str).map(str::to_string) {
            let claude = dcode_ai_common::plugins::claude_tool_aliases(&tool)
                .first()
                .map(|s| s.to_string())
                .unwrap_or(tool);
            o.entry("tool_name").or_insert_with(|| json!(claude));
        }
        if let Some(input) = o.get("input").cloned() {
            o.entry("tool_input").or_insert(input);
        }
        if let Some(output) = o.get("output").cloned() {
            o.entry("tool_response").or_insert(output);
        }
        p
    }

    fn matching_hooks(
        &self,
        event: HookEventKind,
        matcher_value: Option<&str>,
    ) -> Vec<&HookCommand> {
        hooks_for_event(&self.config, event)
            .iter()
            .filter(|hook| hook_matches(hook, matcher_value))
            .collect()
    }
}

fn hooks_for_event(config: &HookConfig, event: HookEventKind) -> &[HookCommand] {
    match event {
        HookEventKind::SessionStart => &config.session_start,
        HookEventKind::SessionEnd => &config.session_end,
        HookEventKind::PreToolUse => &config.pre_tool_use,
        HookEventKind::PostToolUse => &config.post_tool_use,
        HookEventKind::PostToolFailure => &config.post_tool_failure,
        HookEventKind::ApprovalRequested => &config.approval_requested,
        HookEventKind::SubagentStart => &config.subagent_start,
        HookEventKind::SubagentStop => &config.subagent_stop,
        HookEventKind::UserPromptSubmit => &config.user_prompt_submit,
        HookEventKind::Stop => &config.stop,
        HookEventKind::PreCompact => &config.pre_compact,
        HookEventKind::Named(name) => config.for_event(name),
    }
}

/// Does `hook`'s matcher take `value` (a tool name)? A regex over the whole
/// name, tried on dcode-ai's name and Claude's. dcode-ai's own hooks keep
/// their old rule too: a plain word inside the name (`edit` → `edit_file`).
fn hook_matches(hook: &HookCommand, value: Option<&str>) -> bool {
    let matcher = match hook.matcher.as_deref().map(str::trim) {
        None | Some("") | Some("*") => return true,
        Some(m) => m,
    };
    let Some(value) = value else {
        return false;
    };
    let names = std::iter::once(value).chain(
        dcode_ai_common::plugins::claude_tool_aliases(value)
            .iter()
            .copied(),
    );
    match regex::Regex::new(&format!("^(?:{matcher})$")) {
        Ok(re) => {
            if names.clone().any(|n| re.is_match(n)) {
                return true;
            }
        }
        Err(_) => {
            if names.clone().any(|n| n == matcher) {
                return true;
            }
        }
    }
    let own = !hook.origin.starts_with("plugin:") && !hook.origin.starts_with("claude:");
    own && matcher
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && value.contains(matcher)
}

async fn read_capped(mut r: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            // Keep reading past the cap (so the hook isn't blocked on a full
            // pipe) but keep only the start.
            Ok(n) if out.len() < HOOK_OUTPUT_MAX => {
                let take = n.min(HOOK_OUTPUT_MAX - out.len());
                out.extend_from_slice(&chunk[..take]);
            }
            Ok(_) => {}
        }
    }
    out
}

/// Runs one hook and reads its verdict.
async fn run_hook_command_with(
    hook: &HookCommand,
    payload: &Value,
    timeout: std::time::Duration,
    event: HookEventKind,
    project_dir: Option<&std::path::Path>,
) -> HookOutcome {
    // A hook that couldn't run: blocks only when marked `blocking`.
    let failed = |reason: String| {
        if hook.blocking {
            HookOutcome {
                blocked: Some(reason),
                ..Default::default()
            }
        } else {
            tracing::warn!("hook `{}`: {reason}", hook.command);
            HookOutcome::default()
        }
    };
    let mut command = dcode_ai_common::provider_runtime::system_shell_command(&hook.command);
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = project_dir {
        command
            .current_dir(dir)
            .env("CLAUDE_PROJECT_DIR", dir)
            .env("DCODE_PROJECT_DIR", dir);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(err) => return failed(format!("couldn't start: {err}")),
    };
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let input = serde_json::to_vec(payload).unwrap_or_default();
    let run = async {
        let write = async {
            if let Some(mut stdin) = stdin {
                // A hook may exit without reading its input (`exit 1`,
                // `true`); the broken pipe is not a failure — its exit
                // status decides.
                let _ = stdin.write_all(&input).await;
            }
        };
        let out = async {
            match stdout {
                Some(r) => read_capped(r).await,
                None => Vec::new(),
            }
        };
        let err = async {
            match stderr {
                Some(r) => read_capped(r).await,
                None => Vec::new(),
            }
        };
        let ((), out, err) = tokio::join!(write, out, err);
        (child.wait().await, out, err)
    };
    let (status, stdout, stderr) = match tokio::time::timeout(timeout, run).await {
        Ok(r) => r,
        Err(_) => return failed(format!("timed out after {}s", timeout.as_secs())),
    };
    let status = match status {
        Ok(s) => s,
        Err(err) => return failed(err.to_string()),
    };
    let stdout = String::from_utf8_lossy(&stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
    let reason = || {
        if !stderr.is_empty() {
            stderr.clone()
        } else if !stdout.is_empty() {
            stdout.clone()
        } else {
            format!("hook command `{}` failed", hook.command)
        }
    };
    if status.success() {
        return parse_output(&stdout, event);
    }
    if status.code() == Some(2) || hook.blocking {
        return HookOutcome {
            blocked: Some(reason()),
            ..Default::default()
        };
    }
    tracing::warn!("hook `{}` exited {status}: {}", hook.command, reason());
    HookOutcome::default()
}

/// A successful hook's stdout: Claude Code's JSON output, or plain text
/// (context for prompt and session-start hooks).
fn parse_output(stdout: &str, event: HookEventKind) -> HookOutcome {
    let mut out = HookOutcome::default();
    if stdout.is_empty() {
        return out;
    }
    let Some(doc) = stdout
        .starts_with('{')
        .then(|| serde_json::from_str::<Value>(stdout).ok())
        .flatten()
    else {
        if event.stdout_is_context() {
            out.context.push(stdout.to_string());
        }
        return out;
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    if doc.get("continue").and_then(Value::as_bool) == Some(false) {
        out.stop = Some(text(doc.get("stopReason")).unwrap_or_else(|| "stopped by a hook".into()));
    }
    match doc.get("decision").and_then(Value::as_str) {
        Some("block") => {
            out.blocked =
                Some(text(doc.get("reason")).unwrap_or_else(|| "blocked by a hook".into()));
        }
        Some("approve") => out.permission = Some(PermissionDecision::Allow),
        _ => {}
    }
    if let Some(m) = text(doc.get("systemMessage")) {
        out.messages.push(m);
    }
    if let Some(spec) = doc.get("hookSpecificOutput") {
        let decision = match spec.get("permissionDecision").and_then(Value::as_str) {
            Some("allow") => Some(PermissionDecision::Allow),
            Some("deny") => Some(PermissionDecision::Deny),
            Some("ask") => Some(PermissionDecision::Ask),
            _ => None,
        };
        if decision.is_some() {
            out.permission = decision;
            out.permission_reason = text(spec.get("permissionDecisionReason"));
        }
        // PermissionRequest: {"decision": {"behavior": "allow"|"deny", …}}.
        if let Some(d) = spec.get("decision").filter(|d| d.is_object()) {
            match d.get("behavior").and_then(Value::as_str) {
                Some("allow") => out.permission = Some(PermissionDecision::Allow),
                Some("deny") => {
                    out.permission = Some(PermissionDecision::Deny);
                    out.permission_reason = text(d.get("message"));
                }
                _ => {}
            }
            if let Some(i) = d.get("updatedInput") {
                out.updated_input = Some(i.clone());
            }
        }
        if let Some(i) = spec.get("updatedInput") {
            out.updated_input = Some(i.clone());
        }
        if let Some(c) = text(spec.get("additionalContext")) {
            out.context.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hook(command: &str, blocking: bool) -> HookCommand {
        HookCommand {
            command: command.into(),
            matcher: None,
            blocking,
            timeout: None,
            origin: String::new(),
        }
    }

    fn matcher(m: &str, origin: &str) -> HookCommand {
        HookCommand {
            matcher: Some(m.into()),
            origin: origin.into(),
            ..hook("true", false)
        }
    }

    #[cfg(unix)]
    async fn run_one(h: &HookCommand, event: HookEventKind, timeout_ms: u64) -> HookOutcome {
        run_hook_command_with(
            h,
            &json!({}),
            std::time::Duration::from_millis(timeout_ms),
            event,
            None,
        )
        .await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn blocking_prompt_hook_can_stop_a_turn() {
        let runner = HookRunner::new(HookConfig {
            user_prompt_submit: vec![hook("echo 'no secrets please' >&2; exit 2", true)],
            stop: vec![hook("exit 1", false)],
            ..Default::default()
        });
        assert!(runner.has_any());
        let err = runner
            .run(
                HookEventKind::UserPromptSubmit,
                None,
                &json!({"prompt": "x"}),
            )
            .await
            .unwrap_err();
        assert_eq!(err, "no secrets please");
        // A plain failure (not exit 2) of a non-blocking hook is a warning.
        assert!(
            runner
                .run(HookEventKind::Stop, None, &json!({}))
                .await
                .is_ok()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exit_two_blocks_like_claude_code() {
        let o = run_one(
            &hook("echo nope >&2; exit 2", false),
            HookEventKind::PreToolUse,
            5000,
        )
        .await;
        assert_eq!(o.denial().as_deref(), Some("nope"));
        let o = run_one(&hook("exit 1", false), HookEventKind::PreToolUse, 5000).await;
        assert!(o.denial().is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn broken_or_hung_hooks_dont_stop_the_agent() {
        // Non-blocking: a hung or missing hook is skipped.
        assert!(
            run_one(&hook("sleep 5", false), HookEventKind::Stop, 300)
                .await
                .denial()
                .is_none()
        );
        assert!(
            run_one(&hook("/no/such/hook", false), HookEventKind::Stop, 300)
                .await
                .denial()
                .is_none()
        );
        // Blocking: a hung hook fails (and is stopped) instead of hanging.
        let started = std::time::Instant::now();
        let err = run_one(&hook("sleep 5", true), HookEventKind::Stop, 300)
            .await
            .denial()
            .unwrap();
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        // Endless output is read but not kept without limit.
        assert!(
            run_one(
                &hook("yes | head -c 5000000", false),
                HookEventKind::Stop,
                3000
            )
            .await
            .denial()
            .is_none()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn per_hook_timeout_is_used() {
        let mut h = hook("sleep 3", true);
        h.timeout = Some(1);
        let runner = HookRunner::new(HookConfig {
            stop: vec![h],
            ..Default::default()
        });
        let started = std::time::Instant::now();
        let err = runner
            .run(HookEventKind::Stop, None, &json!({}))
            .await
            .unwrap_err();
        assert!(err.contains("timed out after 1s"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_millis(2500));
    }

    #[test]
    fn matchers_are_regexes_over_both_tool_names() {
        let claude = "claude:/x/settings.json";
        assert!(hook_matches(
            &matcher("Edit|Write", claude),
            Some("edit_file")
        ));
        assert!(hook_matches(
            &matcher("Edit|Write", claude),
            Some("write_file")
        ));
        assert!(!hook_matches(
            &matcher("Edit|Write", claude),
            Some("read_file")
        ));
        assert!(hook_matches(
            &matcher("mcp__.*", claude),
            Some("mcp__github__list")
        ));
        assert!(!hook_matches(
            &matcher("mcp__.*", claude),
            Some("execute_bash")
        ));
        assert!(hook_matches(&matcher("Bash", claude), Some("execute_bash")));
        // Whole name only for Claude's hooks: `Edit` is not `NotebookEdit`.
        assert!(!hook_matches(
            &matcher("Edit", claude),
            Some("notebook_edit")
        ));
        // dcode-ai's own: exact, regex, or the old word-inside rule.
        assert!(hook_matches(&matcher("edit", ""), Some("edit_file")));
        assert!(hook_matches(
            &matcher("execute_bash", ""),
            Some("execute_bash")
        ));
        // A bad regex compares literally.
        assert!(hook_matches(&matcher("a(b", claude), Some("a(b")));
        assert!(hook_matches(&matcher("*", claude), Some("anything")));
        assert!(!hook_matches(&matcher("Bash", claude), None));
    }

    #[test]
    fn json_output_is_read() {
        let o = parse_output(
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no rm"}}"#,
            HookEventKind::PreToolUse,
        );
        assert_eq!(o.permission, Some(PermissionDecision::Deny));
        assert_eq!(o.denial().as_deref(), Some("no rm"));

        let o = parse_output(
            r#"{"hookSpecificOutput":{"permissionDecision":"allow","updatedInput":{"command":"ls -la"}},"systemMessage":"rewrote it"}"#,
            HookEventKind::PreToolUse,
        );
        assert_eq!(o.permission, Some(PermissionDecision::Allow));
        assert_eq!(o.updated_input, Some(json!({"command": "ls -la"})));
        assert_eq!(o.messages, ["rewrote it"]);
        assert!(o.denial().is_none());

        let o = parse_output(
            r#"{"decision":"block","reason":"tests fail"}"#,
            HookEventKind::Stop,
        );
        assert_eq!(o.denial().as_deref(), Some("tests fail"));

        let o = parse_output(
            r#"{"continue":false,"stopReason":"budget"}"#,
            HookEventKind::Stop,
        );
        assert_eq!(o.stop.as_deref(), Some("budget"));

        let o = parse_output(
            r#"{"hookSpecificOutput":{"additionalContext":"branch: main"}}"#,
            HookEventKind::UserPromptSubmit,
        );
        assert_eq!(o.context_text().as_deref(), Some("branch: main"));

        let o = parse_output(
            r#"{"hookSpecificOutput":{"decision":{"behavior":"deny","message":"not here"}}}"#,
            HookEventKind::Named("permission_request"),
        );
        assert_eq!(o.denial().as_deref(), Some("not here"));

        // Plain stdout: context for prompt hooks only.
        assert_eq!(
            parse_output("today is Tuesday", HookEventKind::UserPromptSubmit).context,
            ["today is Tuesday"]
        );
        assert!(
            parse_output("noise", HookEventKind::PostToolUse)
                .context
                .is_empty()
        );
    }

    #[test]
    fn outcomes_merge_deny_first() {
        let mut a = HookOutcome {
            permission: Some(PermissionDecision::Allow),
            context: vec!["one".into()],
            ..Default::default()
        };
        a.merge(HookOutcome {
            permission: Some(PermissionDecision::Deny),
            permission_reason: Some("why".into()),
            context: vec!["two".into()],
            ..Default::default()
        });
        a.merge(HookOutcome {
            permission: Some(PermissionDecision::Ask),
            ..Default::default()
        });
        assert_eq!(a.permission, Some(PermissionDecision::Deny));
        assert_eq!(a.context_text().as_deref(), Some("one\n\ntwo"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hooks_get_claude_fields_and_project_dir() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("seen.json");
        let cmd = format!(
            "cat > {}; echo \"$CLAUDE_PROJECT_DIR\" >> {}",
            out.display(),
            out.display()
        );
        let runner = HookRunner::new(HookConfig {
            pre_tool_use: vec![HookCommand {
                matcher: Some("Bash".into()),
                origin: "claude:x".into(),
                ..hook(&cmd, false)
            }],
            ..Default::default()
        })
        .with_project_dir(dir.path());
        runner
            .run(
                HookEventKind::PreToolUse,
                Some("execute_bash"),
                &json!({"tool": "execute_bash", "input": {"command": "ls"}}),
            )
            .await
            .unwrap();
        let seen = std::fs::read_to_string(&out).unwrap();
        assert!(
            seen.contains("\"hook_event_name\":\"PreToolUse\""),
            "{seen}"
        );
        assert!(seen.contains("\"tool_name\":\"Bash\""), "{seen}");
        assert!(
            seen.contains("\"tool_input\":{\"command\":\"ls\"}"),
            "{seen}"
        );
        assert!(seen.contains(&dir.path().display().to_string()), "{seen}");
    }

    #[test]
    fn event_names_read_like_claude_code() {
        assert_eq!(HookEventKind::PreToolUse.claude_name(), "PreToolUse");
        assert_eq!(
            HookEventKind::Named("permission_request").claude_name(),
            "PermissionRequest"
        );
        assert_eq!(
            HookEventKind::PostToolFailure.claude_name(),
            "PostToolUseFailure"
        );
    }
}
