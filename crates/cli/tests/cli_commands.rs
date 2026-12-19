use assert_cmd::Command;
use dcode_ai_common::message::Message;
use dcode_ai_common::session::{SessionMeta, SessionState, SessionStatus};
use jiff::{SignedDuration, Timestamp};
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command as StdCommand;
use tempfile::tempdir;

fn write_local_config(workspace: &Path) {
    write_local_config_contents(
        workspace,
        "[provider]\ndefault = \"anthropic\"\n[provider.anthropic]\nbackend = \"api\"\napi_key = \"sk-ant-test-key\"\n",
    );
}

fn write_local_config_contents(workspace: &Path, contents: &str) {
    let config_dir = workspace.join(".dcode-ai");
    fs::create_dir_all(&config_dir).expect("create config dir");
    fs::write(config_dir.join("config.local.toml"), contents).expect("write local config");
}

fn write_session(
    workspace: &Path,
    id: &str,
    updated_at: jiff::Timestamp,
    model: &str,
    status: SessionStatus,
) {
    let sessions_dir = workspace.join(".dcode-ai").join("sessions");
    fs::create_dir_all(&sessions_dir).expect("create sessions dir");

    let session = SessionState {
        meta: SessionMeta {
            id: id.to_string(),
            session_name: None,
            created_at: updated_at - SignedDuration::from_mins(1),
            updated_at,
            workspace: workspace.to_path_buf(),
            model: model.to_string(),
            provider: None,
            status,
            pid: None,
            socket_path: None,
            worktree_path: None,
            branch: None,
            base_branch: None,
            parent_session_id: None,
            child_session_ids: Vec::new(),
            inherited_summary: None,
            spawn_reason: None,
            session_summary: None,
            orchestration: None,
            goal: None,
        },
        messages: vec![Message::user("hello")],
        total_input_tokens: 0,
        total_output_tokens: 0,
        estimated_cost_usd: 0.0,
    };

    let json = serde_json::to_string_pretty(&session).expect("serialize session");
    fs::write(sessions_dir.join(format!("{id}.json")), json).expect("write session");
}

fn write_event_log(workspace: &Path, id: &str, lines: &str) {
    let sessions_dir = workspace.join(".dcode-ai").join("sessions");
    fs::create_dir_all(&sessions_dir).expect("create sessions dir");
    fs::write(sessions_dir.join(format!("{id}.events.jsonl")), lines).expect("write event log");
}

fn spawn_model_catalog_server(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind model catalog server");
    let address = listener.local_addr().expect("model catalog address");
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept model catalog request");
        let mut request = [0_u8; 4096];
        let _ = stream
            .read(&mut request)
            .expect("read model catalog request");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .expect("write model catalog response");
    });
    format!("http://{address}")
}

fn init_git_repo(workspace: &Path) -> bool {
    let init = StdCommand::new("git")
        .args(["init", "-b", "main"])
        .current_dir(workspace)
        .output();
    let Ok(init) = init else {
        return false;
    };
    if !init.status.success() {
        return false;
    }
    StdCommand::new("git")
        .args(["config", "user.email", "dcode-ai-test@example.com"])
        .current_dir(workspace)
        .output()
        .expect("git config email");
    StdCommand::new("git")
        .args(["config", "user.name", "dcode-ai test"])
        .current_dir(workspace)
        .output()
        .expect("git config name");
    fs::write(workspace.join("README.md"), "test repo\n").expect("readme");
    StdCommand::new("git")
        .args(["add", "README.md"])
        .current_dir(workspace)
        .output()
        .expect("git add");
    StdCommand::new("git")
        .args(["commit", "-m", "initial"])
        .current_dir(workspace)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[test]
fn run_without_config_exits_nonzero() {
    let temp = tempdir().expect("tempdir");

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("DCODE_AI_DEFAULT_PROVIDER", "copilot")
        .env_remove("COPILOT_GITHUB_TOKEN")
        .arg("run")
        .arg("--prompt")
        .arg("hello")
        .arg("--stream")
        .arg("off")
        .assert()
        .failure()
        .code(10)
        .stderr(predicates::str::contains("not signed in to GitHub Copilot"));
}

#[test]
fn worktrees_list_json_reports_dcode_worktree_dirs() {
    let temp = tempdir().expect("tempdir");
    if !init_git_repo(temp.path()) {
        return;
    }
    fs::create_dir_all(temp.path().join(".dcode-ai/worktrees/session-a")).expect("worktree dir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .args(["worktrees", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    let worktrees = payload["worktrees"].as_array().expect("worktrees array");
    assert_eq!(worktrees.len(), 1);
    assert_eq!(worktrees[0]["session_id"], "session-a");
    assert_eq!(worktrees[0]["branch_name"], "dcode-ai/session-a");
    assert_eq!(worktrees[0]["base_branch"], "main");
    assert_eq!(worktrees[0]["changed_files"], 0);
}

#[test]
fn worktrees_prune_json_reports_remaining_worktrees() {
    let temp = tempdir().expect("tempdir");
    if !init_git_repo(temp.path()) {
        return;
    }
    fs::create_dir_all(temp.path().join(".dcode-ai/worktrees/session-b")).expect("worktree dir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .args(["worktrees", "prune", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["pruned"], true);
    assert_eq!(payload["worktrees"][0]["session_id"], "session-b");
}

#[test]
fn sessions_lists_newest_saved_sessions_first_with_status() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();

    write_session(
        temp.path(),
        "session-older",
        now - SignedDuration::from_mins(5),
        "MiniMax-M2.5",
        SessionStatus::Completed,
    );
    write_session(
        temp.path(),
        "session-newer",
        now,
        "MiniMax-M2.5",
        SessionStatus::Cancelled,
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("sessions")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).expect("utf8");
    let newer = text.find("session-newer").expect("newer listed");
    let older = text.find("session-older").expect("older listed");
    assert!(newer < older, "newest first:\n{text}");
    assert!(
        text.contains("cancelled") && text.contains("completed"),
        "{text}"
    );
    assert!(text.contains("5m ago"), "{text}");
}

/// `--search` finds a session by what was said in it, with the text around
/// the match (human and `--json`).
#[test]
fn sessions_search_looks_inside_conversations() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();
    for id in ["session-login", "session-other"] {
        write_session(temp.path(), id, now, "m", SessionStatus::Completed);
    }
    // What session-login said.
    let path = temp.path().join(".dcode-ai/sessions/session-login.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    v["messages"] = serde_json::to_value(vec![
        Message::user("the token keeps expiring"),
        Message::assistant("Fixed the OAuth refresh in auth.rs."),
    ])
    .unwrap();
    fs::write(&path, v.to_string()).unwrap();

    let run = |args: &[&str]| {
        let out = Command::cargo_bin("dcode-ai")
            .expect("binary")
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out).expect("utf8")
    };
    let text = run(&["sessions", "--search", "refresh oauth"]);
    assert!(text.contains("OAuth refresh"), "{text}");
    assert!(
        !text.contains("session-other") && !text.contains("other"),
        "{text}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&run(&["sessions", "--json", "--search", "oauth"])).unwrap();
    assert_eq!(json["sessions"].as_array().unwrap().len(), 1);
    assert!(
        json["matches"]["session-login"]
            .as_str()
            .unwrap()
            .contains("OAuth")
    );
}

/// Same selection rule as `dcode-ai --resume` (latest `updated_at`).
#[tokio::test]
async fn resume_targets_session_with_latest_updated_at() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();

    write_local_config(temp.path());
    write_session(
        temp.path(),
        "session-older",
        now - SignedDuration::from_mins(5),
        "MiniMax-M2.5",
        SessionStatus::Completed,
    );
    write_session(
        temp.path(),
        "session-newer",
        now,
        "MiniMax-M2.5-latest",
        SessionStatus::Completed,
    );

    let store = dcode_ai_runtime::session_store::SessionStore::new(
        temp.path().join(".dcode-ai").join("sessions"),
    );
    let ids = store.list().await.expect("list");
    let mut latest: Option<(String, jiff::Timestamp)> = None;
    for id in ids {
        let Ok(session) = store.load(&id).await else {
            continue;
        };
        let replace = latest
            .as_ref()
            .map(|(_, t)| session.meta.updated_at > *t)
            .unwrap_or(true);
        if replace {
            latest = Some((session.meta.id, session.meta.updated_at));
        }
    }
    assert_eq!(latest.map(|(id, _)| id).as_deref(), Some("session-newer"));
}

#[test]
fn sessions_json_emits_sorted_machine_snapshots() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();

    write_session(
        temp.path(),
        "session-older",
        now - SignedDuration::from_mins(5),
        "MiniMax-M2.5",
        SessionStatus::Completed,
    );
    write_session(
        temp.path(),
        "session-newer",
        now,
        "MiniMax-M2.5",
        SessionStatus::Running,
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("sessions")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    let sessions = payload["sessions"].as_array().expect("sessions array");
    assert_eq!(sessions[0]["id"], "session-newer");
    assert_eq!(sessions[0]["status"], "running");
    assert_eq!(sessions[1]["id"], "session-older");
    assert!(
        payload["unreadable"]
            .as_array()
            .expect("unreadable array")
            .is_empty()
    );
}

#[test]
fn status_outputs_session_snapshot_json() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();
    write_session(
        temp.path(),
        "session-status",
        now,
        "MiniMax-M2.5",
        SessionStatus::Completed,
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("status")
        .arg("session-status")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["id"], "session-status");
    assert_eq!(payload["status"], "completed");
    assert_eq!(payload["model"], "MiniMax-M2.5");
    assert_eq!(payload["estimated_cost_usd"], 0.0);
}

#[test]
fn status_json_missing_session_emits_stable_error_shape() {
    let temp = tempdir().expect("tempdir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("status")
        .arg("missing-session")
        .arg("--json")
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["error"]["code"], "session_not_found");
    assert_eq!(payload["error"]["session_id"], "missing-session");
    assert!(
        payload["error"]["message"]
            .as_str()
            .expect("message")
            .contains("missing-session")
    );
}

#[test]
fn cancel_json_updates_session_snapshot() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();
    write_session(
        temp.path(),
        "session-cancel",
        now,
        "MiniMax-M2.5",
        SessionStatus::Running,
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("cancel")
        .arg("session-cancel")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["cancelled"], true);
    assert_eq!(payload["session"]["status"], "cancelled");
}

#[test]
fn cancel_json_missing_session_emits_stable_error_shape() {
    let temp = tempdir().expect("tempdir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("cancel")
        .arg("missing-session")
        .arg("--json")
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["error"]["code"], "session_not_found");
    assert_eq!(payload["error"]["session_id"], "missing-session");
}

#[test]
fn attach_falls_back_to_enveloped_event_log() {
    let temp = tempdir().expect("tempdir");
    let now = Timestamp::now();
    write_session(
        temp.path(),
        "session-log",
        now,
        "MiniMax-M2.5",
        SessionStatus::Completed,
    );
    write_event_log(
        temp.path(),
        "session-log",
        "{\"id\":1,\"ts\":\"2026-03-14T00:00:00Z\",\"event\":{\"type\":\"SessionEnded\",\"reason\":\"Completed\"}}\n",
    );

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("attach")
        .arg("session-log")
        .arg("--json")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "\"event\":{\"type\":\"SessionEnded\"",
        ));
}

#[test]
fn attach_json_missing_session_emits_stable_error_shape() {
    let temp = tempdir().expect("tempdir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("attach")
        .arg("missing-session")
        .arg("--json")
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["error"]["code"], "session_not_found");
    assert_eq!(payload["error"]["session_id"], "missing-session");
}

#[test]
fn spawn_json_reports_machine_paths() {
    let temp = tempdir().expect("tempdir");

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("spawn")
        .arg("--prompt")
        .arg("hello")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    let session_id = payload["session_id"].as_str().expect("session id");
    assert!(session_id.starts_with("session-"));
    assert!(
        payload["spawn_log_path"]
            .as_str()
            .expect("spawn log path")
            .ends_with(".spawn.log")
    );
    assert!(
        payload["event_log_path"]
            .as_str()
            .expect("event log path")
            .ends_with(".events.jsonl")
    );
}

#[test]
fn models_json_includes_live_active_provider_catalog() {
    let temp = tempdir().expect("tempdir");
    let base_url =
        spawn_model_catalog_server(r#"{"data":[{"id":"provider-new"},{"id":"provider-latest"}]}"#);
    write_local_config_contents(
        temp.path(),
        &format!(
            r#"
[provider]
default = "copilot"

[provider.copilot]
base_url = "{base_url}"
model = "gpt-4.1"
"#
        ),
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("COPILOT_GITHUB_TOKEN", "gho_test")
        .env("DCODE_AI_CONTEXT_API_CACHE_TTL_SECS", "1")
        .arg("models")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["default_provider"], "GitHub Copilot");
    assert_eq!(payload["default_model"], "gpt-4.1");
    assert_eq!(payload["source"], "provider_api");
    assert_eq!(
        payload["active_provider_models"],
        serde_json::json!(["provider-latest", "provider-new"])
    );
    let provider_models = payload["provider_models"]
        .as_array()
        .expect("provider_models array");
    // Claude, Copilot, the local model server, Codex (ChatGPT) and OpenRouter.
    assert_eq!(provider_models.len(), 5);
    assert!(provider_models.iter().any(|entry| {
        entry["provider"] == "GitHub Copilot"
            && entry["model"] == "gpt-4.1"
            && entry["selected"] == true
    }));
}

#[test]
fn doctor_json_reports_provider_readiness_for_all_backends() {
    let temp = tempdir().expect("tempdir");
    write_local_config_contents(
        temp.path(),
        r#"
[provider]
default = "anthropic"

[provider.anthropic]
model = "claude-sonnet-5-5"
"#,
    );

    let output = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .arg("doctor")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let payload: Value = serde_json::from_slice(&output).expect("json");
    assert_eq!(payload["binary_name"], "dcode-ai-cli");
    assert!(!payload["binary_version"].as_str().unwrap().is_empty());
    assert!(payload["platform"].as_str().unwrap().contains('-'));
    assert!(
        payload["runtime_socket_dir"]
            .as_str()
            .unwrap()
            .contains("dcode-ai")
    );
    assert_eq!(payload["provider"], "Claude");
    assert_eq!(payload["default_model"], "claude-sonnet-5-5");
    let providers = payload["providers"].as_array().expect("providers array");
    // Claude, Copilot, the local model server, Codex (ChatGPT) and OpenRouter.
    assert_eq!(providers.len(), 5);
    assert!(
        providers
            .iter()
            .any(|entry| entry["provider"] == "Local model")
    );
    assert!(
        providers
            .iter()
            .any(|entry| entry["provider"] == "Codex (ChatGPT)")
    );
    assert!(
        providers
            .iter()
            .any(|entry| entry["provider"] == "OpenRouter")
    );
    // api_key_present depends on the test environment having ANTHROPIC_API_KEY set.
    // We only assert the shape (provider + selected flag), not the key presence.
    assert!(
        providers
            .iter()
            .any(|entry| { entry["provider"] == "Claude" && entry["selected"] == true })
    );
    assert!(
        providers
            .iter()
            .any(|entry| { entry["provider"] == "GitHub Copilot" && entry["selected"] == false })
    );
}

#[test]
fn index_build_writes_cli_index_json_under_dcode_ai_home() {
    let ws = tempdir().expect("ws");
    let home = tempdir().expect("home");
    write_local_config(ws.path());

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(ws.path())
        .env("HOME", home.path())
        .args(["index", "build"])
        .assert()
        .success()
        .stdout(predicates::str::contains("wrote"));

    let workspaces = home.path().join(".dcode-ai/workspaces");
    assert!(workspaces.is_dir(), "expected {:?}", workspaces);
    let mut index_path = None;
    for entry in fs::read_dir(&workspaces).expect("read workspaces") {
        let p = entry.expect("entry").path().join("cli-index.json");
        if p.is_file() {
            index_path = Some(p);
            break;
        }
    }
    let index_path = index_path.expect("cli-index.json under workspaces");
    let raw = fs::read_to_string(&index_path).expect("read index");
    let v: Value = serde_json::from_str(&raw).expect("parse index");
    assert_eq!(v["schema_version"], 1);
    let cmds = v["commands"].as_array().expect("commands");
    assert!(!cmds.is_empty());
    assert!(cmds.iter().any(|c| c["path"] == serde_json::json!(["run"])));
}

#[test]
fn index_show_and_build_json_status() {
    let ws = tempdir().expect("ws");
    let home = tempdir().expect("home");
    write_local_config(ws.path());

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(ws.path())
        .env("HOME", home.path())
        .args(["index", "build"])
        .assert()
        .success();

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(ws.path())
        .env("HOME", home.path())
        .args(["index", "show"])
        .assert()
        .success()
        .stdout(predicates::str::contains("CLI index"));

    Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(ws.path())
        .env("HOME", home.path())
        .args(["index", "show", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("schema_version"));

    let out = Command::cargo_bin("dcode-ai")
        .expect("binary")
        .current_dir(ws.path())
        .env("HOME", home.path())
        .args(["index", "build", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status: Value = serde_json::from_slice(&out).expect("status json");
    assert!(status["path"].as_str().unwrap().contains("cli-index.json"));
    assert!(status["workspace_id"].as_str().unwrap().len() > 10);
}

/// `dcode-ai … | head`: the reader closing early is not a crash (B1).
#[cfg(unix)]
#[test]
fn piping_into_a_reader_that_closes_early_exits_quietly() {
    let temp = tempdir().expect("tempdir");
    let bin = assert_cmd::cargo::cargo_bin("dcode-ai");
    for args in [&["completion", "bash"][..], &["--help"][..]] {
        let mut child = StdCommand::new(&bin)
            .args(args)
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn");
        // Close the pipe right away, like a reader that has had enough.
        drop(child.stdout.take());
        let out = child.wait_with_output().expect("wait");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
        assert!(!stderr.contains("Broken pipe"), "{args:?}: {stderr}");
        assert!(out.status.success(), "{args:?}: {:?} {stderr}", out.status);
    }
    assert!(
        !temp.path().join(".dcode-ai/crashes").exists(),
        "no crash report"
    );
}
