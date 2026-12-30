use crate::tui::state::{ModelPickerAction, ModelPickerEntry};
use dcode_ai_common::config::{PermissionMode, ProviderKind};
use dcode_ai_common::provider_runtime::anthropic_backend_available;

pub(crate) fn provider_label(
    _config: &dcode_ai_common::config::DcodeAiConfig,
    p: ProviderKind,
) -> String {
    p.display_name().to_string()
}

pub(crate) fn active_provider_connected(
    config: &dcode_ai_common::config::DcodeAiConfig,
    auth: &dcode_ai_common::auth::AuthStore,
) -> bool {
    provider_connected(config, auth, config.provider.default)
}

/// Cheap readiness check (no subprocess): a stored login, an env credential,
/// or the provider's sign-in CLI being installed.
fn provider_connected(
    config: &dcode_ai_common::config::DcodeAiConfig,
    auth: &dcode_ai_common::auth::AuthStore,
    p: ProviderKind,
) -> bool {
    config.provider.api_key_present_for(p)
        || match p {
            ProviderKind::Copilot => auth.copilot.is_some(),
            ProviderKind::Anthropic => {
                auth.anthropic.is_some() || anthropic_backend_available(&config.provider.anthropic)
            }
            // Chosen on purpose (`/provider local`); no sign-in.
            ProviderKind::Local => config.provider.default == ProviderKind::Local,
            // Signed in with ChatGPT (`dcode-ai login codex`).
            ProviderKind::Codex => auth
                .codex
                .as_ref()
                .is_some_and(dcode_ai_common::auth::CodexAuth::signed_in),
            // Signed in with OpenRouter (`dcode-ai login openrouter`).
            ProviderKind::OpenRouter => auth
                .openrouter
                .as_ref()
                .is_some_and(dcode_ai_common::auth::OpenRouterAuth::signed_in),
        }
}

pub(crate) fn active_surface_label(config: &dcode_ai_common::config::DcodeAiConfig) -> String {
    provider_label(config, config.provider.default)
}

pub(crate) fn build_model_picker_entries(
    config: &dcode_ai_common::config::DcodeAiConfig,
    provider_models: &[String],
) -> Vec<ModelPickerEntry> {
    let auth = dcode_ai_common::auth::AuthStore::load().unwrap_or_default();
    let mut entries = Vec::new();
    entries.push(ModelPickerEntry {
        label: "Providers".into(),
        detail: String::new(),
        action: ModelPickerAction::ApplyModel(String::new()),
        is_header: true,
    });
    for p in ProviderKind::ALL {
        let model = config.provider.model_for(p);
        let key_status = if provider_connected(config, &auth, p) {
            "signed in ✓"
        } else {
            "not signed in"
        };
        let selected = if p == config.provider.default {
            " [active]"
        } else {
            ""
        };
        entries.push(ModelPickerEntry {
            label: format!("{}{}", provider_label(config, p), selected),
            detail: format!("{model} ({key_status})"),
            action: ModelPickerAction::SwitchProvider(p),
            is_header: false,
        });
    }
    let active_connected = active_provider_connected(config, &auth);
    entries.push(ModelPickerEntry {
        label: format!("{} models", active_surface_label(config)),
        detail: String::new(),
        action: ModelPickerAction::ApplyModel(String::new()),
        is_header: true,
    });
    if provider_models.is_empty() {
        let fallback = if active_connected {
            "No models available for active provider."
        } else {
            "No provider connected. Run /connect or /login."
        };
        entries.push(ModelPickerEntry {
            label: fallback.to_string(),
            detail: String::new(),
            action: ModelPickerAction::ApplyModel(String::new()),
            is_header: false,
        });
    } else {
        for model_id in provider_models {
            entries.push(ModelPickerEntry {
                label: model_id.clone(),
                detail: String::new(),
                action: ModelPickerAction::ApplyModel(model_id.clone()),
                is_header: false,
            });
        }
    }

    entries
}

pub(crate) fn permission_mode_index(mode: PermissionMode) -> usize {
    match mode {
        PermissionMode::Default => 0,
        PermissionMode::Plan => 1,
        PermissionMode::AcceptEdits => 2,
        PermissionMode::DontAsk => 3,
        PermissionMode::BypassPermissions => 4,
        PermissionMode::Auto => 5,
    }
}

pub(crate) fn permission_mode_from_index(idx: usize) -> PermissionMode {
    match idx {
        0 => PermissionMode::Default,
        1 => PermissionMode::Plan,
        2 => PermissionMode::AcceptEdits,
        3 => PermissionMode::DontAsk,
        4 => PermissionMode::BypassPermissions,
        5 => PermissionMode::Auto,
        _ => PermissionMode::Default,
    }
}

pub(crate) fn parse_permission_mode(raw: &str) -> Option<PermissionMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "default" => Some(PermissionMode::Default),
        "plan" => Some(PermissionMode::Plan),
        "accept-edits" | "accept_edits" | "acceptedits" => Some(PermissionMode::AcceptEdits),
        "dont-ask" | "dont_ask" | "dontask" => Some(PermissionMode::DontAsk),
        "bypass-permissions" | "bypass_permissions" | "bypasspermissions" => {
            Some(PermissionMode::BypassPermissions)
        }
        "auto" => Some(PermissionMode::Auto),
        _ => None,
    }
}

// ── /import helper: import a Claude Code chat transcript ──────────────────────

/// Locate `~/.claude` (Claude Code's home), honoring HOME then USERPROFILE.
pub(crate) fn claude_home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| std::path::PathBuf::from(h).join(".claude"))
}

/// Encode a workspace path the way Claude Code names its project dirs: path
/// separators and the drive colon become `-` (e.g. `D:\a\b` → `D--a-b`).
pub(crate) fn encode_claude_project_dir(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            other => other,
        })
        .collect()
}

/// Pull the readable text out of a Claude Code `message` object (content may be
/// a plain string or an array of parts; only `text` parts are kept).
pub(crate) fn claude_message_text(msg: Option<&serde_json::Value>) -> String {
    let Some(msg) = msg else { return String::new() };
    match msg.get("content") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| {
                if p.get("type").and_then(|t| t.as_str()) == Some("text") {
                    p.get("text").and_then(|t| t.as_str()).map(str::to_string)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Import the most recent Claude Code chat for `workspace_root`, returning
/// `(title, transcript_text)`. Skips images/thinking/tool calls; keeps the
/// user/assistant text exchange, capped to keep context manageable.
pub(crate) fn import_latest_claude_chat(
    workspace_root: &std::path::Path,
) -> Result<(String, String), String> {
    let home = claude_home_dir().ok_or("could not locate ~/.claude")?;
    let dir = home
        .join("projects")
        .join(encode_claude_project_dir(workspace_root));
    if !dir.is_dir() {
        return Err(format!(
            "no Claude Code chats found for this workspace ({})",
            dir.display()
        ));
    }
    // Newest .jsonl by modified time.
    let mut sessions: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    sessions.sort_by_key(|(t, _)| *t);
    let (_, path) = sessions.pop().ok_or("no chat sessions in this workspace")?;

    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    const MAX_CHARS: usize = 16_384;
    let mut title = String::new();
    let mut out = String::new();
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("ai-title") => {
                if let Some(t) = v.get("aiTitle").and_then(|t| t.as_str()) {
                    title = t.to_string();
                }
            }
            Some(role @ ("user" | "assistant")) => {
                let text = claude_message_text(v.get("message"));
                if text.trim().is_empty() {
                    continue;
                }
                let who = if role == "user" { "User" } else { "Assistant" };
                out.push_str(&format!("{who}: {}\n\n", text.trim()));
                if out.len() > MAX_CHARS {
                    out.push_str("[… transcript truncated]");
                    break;
                }
            }
            _ => {}
        }
    }
    if out.trim().is_empty() {
        return Err("the latest chat had no importable text messages".into());
    }
    if title.is_empty() {
        title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("chat")
            .to_string();
    }
    Ok((title, out))
}

// ── /ide helpers: read editor context bridge + git working set ────────────────

/// Format IDE context JSON (written by an editor bridge to
/// `.dcode/ide-context.json`) into a readable context block. Recognized fields:
/// `active_file`, `cursor.line`, `open_files` (array), `selection`. Returns
/// `None` when the JSON is unusable or has nothing useful.
pub(crate) fn format_ide_context(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut out = String::from("Current IDE context:\n");
    let mut has_content = false;
    if let Some(f) = v.get("active_file").and_then(|x| x.as_str()) {
        out.push_str(&format!("Active file: {f}"));
        if let Some(line) = v
            .get("cursor")
            .and_then(|c| c.get("line"))
            .and_then(|l| l.as_u64())
        {
            out.push_str(&format!(" (line {line})"));
        }
        out.push('\n');
        has_content = true;
    }
    if let Some(files) = v.get("open_files").and_then(|x| x.as_array()) {
        let names: Vec<String> = files
            .iter()
            .filter_map(|f| f.as_str().map(String::from))
            .collect();
        if !names.is_empty() {
            out.push_str(&format!("Open files: {}\n", names.join(", ")));
            has_content = true;
        }
    }
    if let Some(sel) = v
        .get("selection")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        out.push_str(&format!("\nSelected code:\n```\n{sel}\n```\n"));
        has_content = true;
    }
    has_content.then_some(out)
}

/// The workspace's git working set (paths from `git status --porcelain`),
/// used as a fallback "what you're working on" when no editor bridge exists.
pub(crate) fn git_changed_files(ws: &std::path::Path) -> Vec<String> {
    match std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(ws)
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| l.get(3..).map(|s| s.trim().to_string()))
            // dcode-ai's own state is not part of the user's work.
            .filter(|s| !s.is_empty() && !s.starts_with(".dcode-ai/"))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Files the current branch changed against its base (`origin/HEAD`, `main`
/// or `master`), with the base used. `None` outside git or on the base itself.
pub(crate) fn git_branch_changes(ws: &std::path::Path) -> Option<(String, Vec<String>)> {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(ws)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let base = ["origin/HEAD", "main", "master"]
        .into_iter()
        .find_map(|b| git(&["merge-base", "HEAD", b]))?;
    let files: Vec<String> = git(&["diff", "--name-only", &format!("{base}...HEAD")])?
        .lines()
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .collect();
    (!files.is_empty()).then_some((base, files))
}

// ── /web helper: fetch URL and return plain text ──────────────────────────────

/// Fetch a URL and return its content as plain text (HTML tags stripped).
/// Truncates to ~16 KiB to keep context sizes manageable.
pub(crate) async fn fetch_url_as_text(url: &str) -> anyhow::Result<String> {
    use reqwest::header;
    let client = dcode_ai_core::http::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("dcode-ai/1.0 (URL context fetcher)")
        .build()?;
    let resp = client.get(url).send().await?;
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let body = resp.text().await?;
    const MAX_BYTES: usize = 16_384;
    let text = if content_type.contains("html") {
        strip_html_tags(&body)
    } else {
        body
    };
    if text.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(format!("{}\n[…content truncated at 16 KiB]", &text[..end]))
    } else {
        Ok(text)
    }
}

/// Very light HTML→text: remove tags, decode common entities, collapse whitespace.
pub(crate) fn strip_html_tags(html: &str) -> String {
    // Remove <script> and <style> blocks first.
    let mut s = html.to_string();
    for tag in &["script", "style", "head"] {
        loop {
            let open = format!("<{tag}");
            let close = format!("</{tag}>");
            if let Some(start) = s.to_ascii_lowercase().find(&open) {
                if let Some(end) = s[start..].to_ascii_lowercase().find(&close) {
                    s.drain(start..start + end + close.len());
                } else {
                    break;
                }
            } else {
                break;
            }
        }
    }
    // Strip remaining tags.
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    // Decode common HTML entities.
    let out = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    // Collapse runs of blank lines and trim.
    let lines: Vec<&str> = out.lines().collect();
    let mut result = String::new();
    let mut prev_blank = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                result.push('\n');
            }
            prev_blank = true;
        } else {
            result.push_str(trimmed);
            result.push('\n');
            prev_blank = false;
        }
    }
    result.trim().to_string()
}

/// Truncate to at most `max_bytes` UTF-8 bytes (on a char boundary).
pub(crate) fn truncate_str_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// ── /map helper: build an indented file tree ──────────────────────────────────

/// Build a compact indented tree from a flat list of `/`-separated relative paths.
/// Limits output to 200 entries to avoid flooding the transcript.
pub(crate) fn build_file_tree(paths: &[String]) -> String {
    use std::collections::BTreeMap;

    // Represent the tree as nested BTreeMaps for sorted output.
    #[derive(Default)]
    struct Dir {
        children: BTreeMap<String, Dir>,
        files: Vec<String>,
    }

    let mut root = Dir::default();

    for path in paths.iter().take(2000) {
        let parts: Vec<&str> = path.split('/').collect();
        let mut cur = &mut root;
        if let Some((file, dirs)) = parts.split_last() {
            for dir in dirs {
                cur = cur.children.entry(dir.to_string()).or_default();
            }
            cur.files.push(file.to_string());
        }
    }

    fn render(dir: &Dir, prefix: &str, out: &mut Vec<String>, count: &mut usize) {
        for file in &dir.files {
            if *count >= 200 {
                return;
            }
            out.push(format!("{prefix}{file}"));
            *count += 1;
        }
        let mut children: Vec<(&String, &Dir)> = dir.children.iter().collect();
        children.sort_by_key(|(k, _)| k.as_str());
        for (name, child) in children {
            if *count >= 200 {
                out.push(format!("{prefix}… (truncated)"));
                return;
            }
            out.push(format!("{prefix}{name}/"));
            render(child, &format!("{prefix}  "), out, count);
        }
    }

    let mut lines = Vec::new();
    let mut count = 0usize;
    render(&root, "", &mut lines, &mut count);
    lines.join("\n")
}

// ── Session event preview ─────────────────────────────────────────────────────

/// Extract the last `n` user/assistant messages from a session's event log
/// for preview display.
pub(crate) fn session_event_preview(
    sessions_dir: &std::path::Path,
    session_id: &str,
    max_lines: usize,
) -> Option<String> {
    let log_path = sessions_dir.join(format!("{session_id}.events.jsonl"));
    let raw = std::fs::read_to_string(&log_path).ok()?;
    let mut previews: Vec<String> = Vec::new();
    for line in raw.lines().rev() {
        if previews.len() >= max_lines {
            break;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some((role, content)) = logged_message(&val) else {
            continue;
        };
        let content = content.chars().take(80).collect::<String>();
        if content.trim().is_empty() {
            continue;
        }
        previews.push(format!("{role}: {content}"));
    }
    previews.reverse();
    if previews.is_empty() {
        None
    } else {
        Some(previews.join("\n"))
    }
}

/// `(role, content)` of a logged `MessageReceived` event. Log lines are
/// envelopes (`{"event": {"type": …}}`); bare events are accepted too.
fn logged_message(val: &serde_json::Value) -> Option<(&str, &str)> {
    let ev = val.get("event").unwrap_or(val);
    if ev.get("type").and_then(|v| v.as_str()) != Some("MessageReceived") {
        return None;
    }
    Some((
        ev.get("role").and_then(|v| v.as_str()).unwrap_or("?"),
        ev.get("content").and_then(|v| v.as_str()).unwrap_or(""),
    ))
}

/// First user prompt of a session, one line.
pub(crate) fn session_first_prompt(
    sessions_dir: &std::path::Path,
    session_id: &str,
) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(sessions_dir.join(format!("{session_id}.events.jsonl"))).ok()?;
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if let Some(("user", content)) = logged_message(&val) {
            let one = content.split_whitespace().collect::<Vec<_>>().join(" ");
            if !one.is_empty() {
                return Some(one);
            }
        }
    }
    None
}

/// The conversation last worked on in this folder, other than `current`: its
/// title and `3h ago`. Looks only at the newest few files, so a folder with
/// hundreds of sessions doesn't slow the start.
pub(crate) async fn last_session(
    sessions_dir: &std::path::Path,
    current: &str,
) -> Option<(String, String)> {
    const LOOK_AT: usize = 6;
    let mut files: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(sessions_dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
            (id != current).then_some(())?;
            Some((e.metadata().ok()?.modified().ok()?, id))
        })
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    let ids = files.into_iter().take(LOOK_AT).map(|(_, id)| id).collect();
    let store = dcode_ai_runtime::session_store::SessionStore::new(sessions_dir);
    let (mut found, _) = store.load_snapshots(ids).await;
    found.retain(|s| s.parent_session_id.is_none() && s.id != current);
    found.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    let now = jiff::Timestamp::now();
    found.into_iter().find_map(|s| {
        // One that never got a message has nothing to continue.
        let title = s
            .session_name
            .or_else(|| session_first_prompt(sessions_dir, &s.id))?;
        Some((title, time_ago(s.updated_at, now)))
    })
}

/// `3h ago`, `2d ago`, `just now`.
pub(crate) fn time_ago(then: jiff::Timestamp, now: jiff::Timestamp) -> String {
    let secs = (now - then).as_secs().max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// Full session id for `query`: an exact id or a unique part of one
/// (usually its last digits, as `dcode-ai sessions` shows them).
pub(crate) fn pick_session_by_suffix(ids: &[String], query: &str) -> Result<String, String> {
    let q = query.trim();
    if let Some(id) = ids.iter().find(|id| *id == q) {
        return Ok(id.clone());
    }
    let matches: Vec<&String> = ids.iter().filter(|id| id.contains(q)).collect();
    match matches.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!(
            "No session matches `{q}` — /resume opens the picker"
        )),
        many => Err(format!(
            "`{q}` matches {} sessions — use more digits",
            many.len()
        )),
    }
}

/// Session picker detail line: `3h ago · opus · main · 12.4k tokens`.
pub(crate) fn session_picker_meta(
    when: &str,
    model: &str,
    branch: Option<&str>,
    tokens: u64,
) -> String {
    let mut parts = vec![when.to_string()];
    if !model.is_empty() {
        parts.push(model.to_string());
    }
    if let Some(b) = branch.filter(|b| !b.is_empty()) {
        parts.push(b.to_string());
    }
    if tokens > 0 {
        parts.push(if tokens >= 1000 {
            format!("{:.1}k tokens", tokens as f64 / 1000.0)
        } else {
            format!("{tokens} tokens")
        });
    }
    parts.join(" · ")
}

/// The last `http(s)://` link in `text`, without trailing punctuation.
pub(crate) fn last_link(text: &str) -> Option<String> {
    let start = text.rfind("https://").max(text.rfind("http://"))?;
    let tail = &text[start..];
    let end = tail
        .find(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '<' | '>' | ')' | ']'))
        .unwrap_or(tail.len());
    let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    (url.len() > "https://".len()).then(|| url.to_string())
}

/// Search across all session event logs for a keyword.
pub(crate) fn search_session_history(
    sessions_dir: &std::path::Path,
    query: &str,
    max_results: usize,
) -> Vec<String> {
    let query_lower = query.to_ascii_lowercase();
    let mut results = Vec::new();
    let Ok(entries) = std::fs::read_dir(sessions_dir) else {
        return results;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".events.jsonl"))
        .collect();
    paths.sort_by_key(|e| std::cmp::Reverse(e.metadata().ok().and_then(|m| m.modified().ok())));
    for entry in paths {
        if results.len() >= max_results {
            break;
        }
        let session_id = entry
            .file_name()
            .to_string_lossy()
            .trim_end_matches(".events.jsonl")
            .to_string();
        let Ok(raw) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        for line in raw.lines() {
            if results.len() >= max_results {
                break;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some((role, content)) = logged_message(&val) else {
                continue;
            };
            if content.to_ascii_lowercase().contains(&query_lower) {
                let preview: String = content.chars().take(100).collect();
                results.push(format!("[{session_id}] {role}: {preview}"));
            }
        }
    }
    results
}

#[cfg(test)]
mod session_label_tests {
    use super::*;

    #[test]
    fn reads_envelope_logs_and_formats_labels() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("s1.events.jsonl"),
            concat!(
                r#"{"id":1,"event":{"type":"SessionStarted","session_id":"s1"}}"#, "\n",
                r#"{"id":2,"event":{"type":"MessageReceived","role":"user","content":"fix   the login bug"}}"#, "\n",
            ),
        )
        .unwrap();
        assert_eq!(
            session_first_prompt(dir.path(), "s1").as_deref(),
            Some("fix the login bug")
        );
        assert_eq!(
            session_event_preview(dir.path(), "s1", 3).as_deref(),
            Some("user: fix   the login bug")
        );
        assert_eq!(search_session_history(dir.path(), "LOGIN", 5).len(), 1);

        assert_eq!(
            last_link("open (https://a.example/x?y=1). then `http://b.example/cb?code=2`.")
                .as_deref(),
            Some("http://b.example/cb?code=2")
        );
        assert_eq!(last_link("no links here"), None);

        let now = jiff::Timestamp::now();
        assert_eq!(
            time_ago(now - jiff::SignedDuration::from_hours(3), now),
            "3h ago"
        );
        assert_eq!(time_ago(now, now), "just now");
        assert_eq!(
            session_picker_meta("3h ago", "opus", Some("main"), 12_400),
            "3h ago · opus · main · 12.4k tokens"
        );
    }
}

/// Effort a thinking keyword in `text` asks for (Claude Code's
/// `think hard` < `think harder` < `ultrathink`), for that turn only.
pub(crate) fn thinking_keyword_effort(text: &str) -> Option<&'static str> {
    let t = text.to_ascii_lowercase();
    let has_word = |w: &str| {
        t.match_indices(w).any(|(i, _)| {
            let before = t[..i].chars().next_back();
            let after = t[i + w.len()..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric())
                && !after.is_some_and(|c| c.is_alphanumeric())
        })
    };
    if has_word("ultrathink") {
        Some("max")
    } else if has_word("think harder")
        || has_word("think very hard")
        || has_word("think super hard")
        || has_word("megathink")
    {
        Some("xhigh")
    } else if has_word("think hard") || has_word("think deeply") {
        Some("high")
    } else {
        None
    }
}

/// Order of effort levels, for "only ever raise".
pub(crate) fn effort_rank(level: &str) -> usize {
    ["low", "medium", "high", "xhigh", "max"]
        .iter()
        .position(|l| *l == level)
        .unwrap_or(2)
}

#[cfg(test)]
mod thinking_keyword_tests {
    use super::*;

    #[test]
    fn keywords_map_to_effort() {
        assert_eq!(
            thinking_keyword_effort("please ultrathink about this"),
            Some("max")
        );
        assert_eq!(thinking_keyword_effort("Think harder: why?"), Some("xhigh"));
        assert_eq!(
            thinking_keyword_effort("think hard about the bug"),
            Some("high")
        );
        assert_eq!(thinking_keyword_effort("I think this is fine"), None);
        assert_eq!(thinking_keyword_effort("rethink hardware"), None);
        assert!(effort_rank("max") > effort_rank("high"));
    }
}

/// The changelog shipped inside the binary, for `/release-notes`.
pub(crate) const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// `/release-notes`: the newest `versions` of the changelog, laid out to
/// read in the terminal — `v1.3.0 · 2026-12-08` over a rule, section names,
/// one `•` per item (its wrapped lines joined, Markdown marks dropped)
/// wrapped at `width` with a hanging indent.
pub(crate) fn release_notes(changelog: &str, versions: usize) -> Vec<String> {
    release_notes_width(changelog, versions, 76)
}

pub(crate) fn release_notes_width(changelog: &str, versions: usize, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = 0;
    let mut item: Option<String> = None;
    let flush = |item: &mut Option<String>, out: &mut Vec<String>| {
        if let Some(text) = item.take() {
            out.extend(wrap_hanging(&plain_markdown(&text), "  • ", "    ", width));
        }
    };
    for line in changelog.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            flush(&mut item, &mut out);
            seen += 1;
            if seen > versions {
                break;
            }
            if !out.is_empty() {
                out.push(String::new());
            }
            let head = head.replace(" — ", " · ");
            let head = if head.starts_with(|c: char| c.is_ascii_digit()) {
                format!("v{head}")
            } else {
                head
            };
            out.push(head.clone());
            out.push("─".repeat(head.chars().count()));
            continue;
        }
        if seen == 0 {
            continue;
        }
        if let Some(section) = line.strip_prefix("### ") {
            flush(&mut item, &mut out);
            out.push(String::new());
            out.push(section.trim().to_string());
            continue;
        }
        let t = line.trim();
        if t.is_empty() {
            flush(&mut item, &mut out);
        } else if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            flush(&mut item, &mut out);
            item = Some(rest.to_string());
        } else if let Some(cur) = item.as_mut() {
            cur.push(' ');
            cur.push_str(t);
        } else {
            out.extend(wrap_hanging(&plain_markdown(t), "  ", "  ", width));
        }
    }
    flush(&mut item, &mut out);
    out
}

/// Markdown emphasis and code marks dropped: `**x**` → x, `` `x` `` → x.
fn plain_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// Word-wrap `text` to `width` columns: `first` before the first line,
/// `rest` before the others.
fn wrap_hanging(text: &str, first: &str, rest: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = first.to_string();
    let mut empty = true;
    for word in text.split_whitespace() {
        let fits = cur.chars().count() + 1 + word.chars().count() <= width;
        if !empty && !fits {
            lines.push(std::mem::replace(&mut cur, rest.to_string()));
            empty = true;
        }
        if !empty {
            cur.push(' ');
        }
        cur.push_str(word);
        empty = false;
    }
    if !empty {
        lines.push(cur);
    }
    lines
}

/// "What's new" after an update from `old`: the headline of each item in
/// the versions newer than `old` (first line of each bullet, no Markdown
/// bold), at most `max` of them.
pub(crate) fn whats_new_since(changelog: &str, old: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = false;
    let mut current: Option<String> = None;
    let flush = |cur: &mut Option<String>, out: &mut Vec<String>| {
        if let Some(item) = cur.take() {
            out.push(item);
        }
    };
    for line in changelog.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            flush(&mut current, &mut out);
            let version = head.split_whitespace().next().unwrap_or("");
            take = crate::update_check::version_newer(version, old);
            continue;
        }
        if !take {
            continue;
        }
        if let Some(item) = line.strip_prefix("- ") {
            flush(&mut current, &mut out);
            current = Some(item.trim().to_string());
        } else if line.starts_with("  ") && current.is_some() {
            if let Some(c) = current.as_mut() {
                c.push(' ');
                c.push_str(line.trim());
            }
        } else {
            flush(&mut current, &mut out);
        }
    }
    flush(&mut current, &mut out);
    out.into_iter()
        .map(|item| {
            let plain = item.replace("**", "");
            // The headline: up to the first sentence end or colon.
            let bytes = plain.as_bytes();
            let end = plain
                .char_indices()
                .find(|&(i, c)| {
                    matches!(c, '.' | ':')
                        && i > 12
                        && bytes.get(i + 1).is_none_or(|b| b.is_ascii_whitespace())
                })
                .map_or(plain.len(), |(i, _)| i);
            let cut = &plain[..end];
            let cut = cut.trim();
            if cut.chars().count() > 90 {
                format!("{}…", cut.chars().take(89).collect::<String>())
            } else {
                cut.to_string()
            }
        })
        .take(max)
        .collect()
}

#[cfg(test)]
mod release_notes_tests {
    use super::*;

    #[test]
    fn whats_new_lists_the_versions_since_the_old_one() {
        let log = "# Changelog\n\n## 1.0.3 — x\n### New\n- **Calls**: talk to people.\n  More text.\n- Faster resume\n\n## 1.0.2\n- **Roles**: watch or drive\n\n## 1.0.1\n- old\n";
        assert_eq!(
            whats_new_since(log, "1.0.1", 10),
            vec![
                "Calls: talk to people",
                "Faster resume",
                "Roles: watch or drive"
            ]
        );
        assert!(whats_new_since(log, "1.0.3", 10).is_empty());
        assert_eq!(whats_new_since(log, "1.0.1", 1).len(), 1);
    }

    #[test]
    fn newest_versions_only() {
        let log = "# Changelog\n\n## 1.0.2\n### Fixes\n- b\n\n## 1.0.1\n- a\n\n## 1.0.0\n- z\n";
        assert_eq!(
            release_notes(log, 2),
            vec![
                "v1.0.2",
                "──────",
                "",
                "Fixes",
                "  • b",
                "",
                "v1.0.1",
                "──────",
                "  • a"
            ]
        );
        let log = "## 1.3.0 — 2026-12-08\n\n### New\n- **`/loop`.** Reruns a prompt\n  every interval.\n- Second\n";
        assert_eq!(
            release_notes_width(log, 1, 24),
            vec![
                "v1.3.0 · 2026-12-08",
                "───────────────────",
                "",
                "New",
                "  • /loop. Reruns a",
                "    prompt every",
                "    interval.",
                "  • Second",
            ]
        );
        let newest = &release_notes(CHANGELOG, 1)[0];
        assert!(
            newest.starts_with("v1.") || newest == "Unreleased",
            "{newest}"
        );
    }
}

/// What a saved session said (its prompts and replies) and the files it
/// changed, for searching it (`/resume`, `dcode-ai sessions --search`).
pub(crate) fn session_content_text(sessions_dir: &std::path::Path, id: &str) -> Option<String> {
    let raw = std::fs::read_to_string(sessions_dir.join(format!("{id}.json"))).ok()?;
    let state: dcode_ai_common::session::SessionState = serde_json::from_str(&raw).ok()?;
    let mut text = session_search_text(&state.messages);
    let files = session_files_touched(&state.messages);
    if !files.is_empty() {
        // Search finds "the session that changed auth.rs".
        text.push_str(&format!("\nfiles: {}\n", files.join(" ")));
    }
    Some(text)
}

/// The words of a conversation worth searching: user and assistant text,
/// capped so a huge session stays cheap to match.
pub(crate) fn session_search_text(messages: &[dcode_ai_common::message::Message]) -> String {
    use dcode_ai_common::message::Role;
    const CAP: usize = 200_000;
    let mut out = String::new();
    for m in messages {
        if !matches!(m.role, Role::User | Role::Assistant) {
            continue;
        }
        let text = m.content.to_summary_text();
        if text.trim().is_empty() {
            continue;
        }
        out.push_str(text.trim());
        out.push('\n');
        if out.len() > CAP {
            break;
        }
    }
    out
}

/// The files a session's tools wrote, edited, moved or deleted — from the
/// tool calls in its saved messages — in first-touched order.
pub(crate) fn session_files_touched(messages: &[dcode_ai_common::message::Message]) -> Vec<String> {
    const WRITERS: [&str; 10] = [
        "write_file",
        "edit_file",
        "apply_patch",
        "replace_match",
        "notebook_edit",
        "create_directory",
        "delete_path",
        "move_path",
        "rename_path",
        "copy_path",
    ];
    let mut out: Vec<String> = Vec::new();
    let mut add = |p: &str| {
        let p = p.trim().trim_start_matches("./");
        if !p.is_empty() && !out.iter().any(|x| x == p) && out.len() < 200 {
            out.push(p.to_string());
        }
    };
    for m in messages {
        for call in m.tool_calls.iter().flatten() {
            if !WRITERS.contains(&call.name.as_str()) {
                continue;
            }
            let args = &call.arguments;
            for k in ["path", "to", "destination", "new_path"] {
                if let Some(p) = args.get(k).and_then(|v| v.as_str()) {
                    add(p);
                }
            }
            // A patch names its files in its headers.
            if let Some(patch) = args
                .get("patch")
                .or_else(|| args.get("input"))
                .and_then(|v| v.as_str())
            {
                for line in patch.lines() {
                    for head in [
                        "*** Add File: ",
                        "*** Update File: ",
                        "*** Delete File: ",
                        "+++ b/",
                    ] {
                        if let Some(p) = line.strip_prefix(head) {
                            add(p);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Values the `/` menu offers after `/models ` and `/mcp test `: the
/// models you can switch to (the current one first) and the MCP servers.
pub(crate) fn slash_values(
    config: &dcode_ai_common::config::DcodeAiConfig,
    current: &str,
    workspace: &std::path::Path,
) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut model = |name: &str, what: String| {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|(c, v, _)| c == "/models" && v == name) {
            out.push(("/models".into(), name.to_string(), what));
        }
    };
    model(current, "current model".into());
    for m in config.model.recent_models.iter().rev() {
        model(m, "used lately".into());
    }
    for p in ProviderKind::ALL {
        model(
            config.provider.model_for(p),
            format!("{} default", provider_label(config, p)),
        );
    }
    for (alias, target) in &config.model.aliases {
        model(alias, format!("alias → {target}"));
    }
    model(
        "auto",
        "cheap model for easy turns, strong for hard ones".into(),
    );
    for s in &config.mcp.servers {
        out.push((
            "/mcp".into(),
            format!("test {}", s.name),
            if s.enabled {
                "check this server answers".into()
            } else {
                "check this server answers (disabled)".into()
            },
        ));
        out.push((
            "/mcp".into(),
            format!("reconnect {}", s.name),
            "stop it and connect again".into(),
        ));
    }
    out.push((
        "/agents".into(),
        "running".into(),
        "this session's sub-agents (enter view · r switch · /back)".into(),
    ));
    let defs = dcode_ai_core::agent_defs::discover(
        workspace,
        &dcode_ai_common::plugins::enabled_plugins(),
    );
    for d in defs {
        let what: String = d.description.chars().take(70).collect();
        out.push(("/agents".into(), d.name, what));
    }
    out
}
