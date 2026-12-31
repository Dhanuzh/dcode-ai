use dcode_ai_core::mcp_label;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ToolUi {
    pub icon: &'static str,
    pub label: String,
    pub family: &'static str,
}

pub fn metadata(name: &str) -> ToolUi {
    if let Some(label) = mcp_label::title(name, &Value::Null) {
        return ToolUi {
            icon: "◆",
            label,
            family: "mcp",
        };
    }

    let (icon, label, family) = match name {
        "bash" | "execute_bash" | "shell" | "run_shell" => ("$", "Bash", "shell"),
        "run_background" => ("⛗", "Background", "shell"),
        "read_file" => ("R", "Read", "file"),
        "list_directory" => ("L", "List", "file"),
        "search" | "search_code" => ("S", "Search", "search"),
        "fetch_url" => ("F", "Fetch", "web"),
        "wait_for_port" => ("⧗", "Wait", "web"),
        "web_search" => ("W", "Web Search", "web"),
        "write_file" => ("W", "Write", "edit"),
        "edit_file" => ("E", "Update", "edit"),
        "notebook_edit" => ("N", "Notebook", "edit"),
        "browser" => ("◎", "Browser", "web"),
        "desktop" => ("▣", "Desktop", "web"),
        "apply_patch" => ("P", "Patch", "edit"),
        "replace_match" => ("R", "Update", "edit"),
        "create_directory" => ("D", "Create", "file"),
        "rename_path" => ("R", "Rename", "file"),
        "move_path" => ("M", "Move", "file"),
        "copy_path" => ("C", "Copy", "file"),
        "delete_path" => ("D", "Delete", "file"),
        "git_status" => ("G", "Git Status", "git"),
        "git_diff" => ("G", "Git Diff", "git"),
        "inspect_binary" => ("B", "Inspect", "search"),
        "tool_search" => ("S", "Tool Search", "search"),
        "invalid_tool_call" => ("!", "Invalid tool call", "other"),
        "run_validation" => ("V", "Validate", "check"),
        "code_intel" | "code_intel_tool" => ("I", "Code Intel", "code"),
        "spawn_subagent" => ("A", "Task", "agent"),
        "ask_question" => ("?", "Question", "input"),
        "update_plan" => ("✓", "Update Todos", "plan"),
        "invoke_skill" => ("K", "Skill", "skill"),
        _ => ("T", "", "tool"),
    };

    ToolUi {
        icon,
        label: if label.is_empty() {
            humanize_tool_name(name)
        } else {
            label.to_string()
        },
        family,
    }
}

/// A call's name: like [`metadata`]'s label, but a connected tool that
/// offers many operations is named by the one it runs.
pub fn call_label(tool: &str, value: &Value) -> String {
    mcp_label::title(tool, &parse_embedded_json(value)).unwrap_or_else(|| metadata(tool).label)
}

pub fn preview_from_value(tool: &str, value: &Value) -> String {
    if tool == "spawn_subagent" {
        return spawn_subagent_preview(value);
    }

    let value = parse_embedded_json(value);
    if mcp_label::parts(tool).is_some() {
        return mcp_label::brief(tool, &value);
    }
    // "launch notepad", not just "launch": what a permission prompt is about.
    if tool == "desktop"
        && let Some(action) = value["action"].as_str()
    {
        // All it would do: the prompt is about these steps.
        if action == "run_task" {
            use dcode_ai_core::desktop::tasks;
            let name = value["name"].as_str().unwrap_or("");
            let steps = tasks::load(name).unwrap_or_default();
            let steps: Vec<String> = steps.iter().map(tasks::describe).collect();
            return format!("run {name}: {}", steps.join(" → "));
        }
        let what = ["app", "text", "key", "window", "direction"]
            .iter()
            .find_map(|k| value[*k].as_str())
            .map(str::to_string)
            .or_else(|| value["ref"].as_u64().map(|r| format!("[{r}]")))
            .unwrap_or_default();
        return format!("{action} {what}").trim().to_string();
    }
    if let Some(obj) = value.as_object() {
        for key in preview_keys(tool) {
            if let Some(text) = obj.get(*key).and_then(value_to_preview) {
                return text;
            }
        }

        for (key, value) in obj {
            if key == "input" || key == "arguments" {
                continue;
            }
            if let Some(text) = value_to_preview(value) {
                return format!("{key}: {text}");
            }
        }
    }

    value_to_preview(&value).unwrap_or_default()
}

pub fn preview_from_display_input(tool: &str, input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if tool == "spawn_subagent"
        && let Some(task) = trimmed
            .lines()
            .find_map(|line| line.strip_prefix("task:").map(str::trim))
            .filter(|s| !s.is_empty())
    {
        return task.to_string();
    }

    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return preview_from_value(tool, &value);
    }

    trimmed.lines().next().unwrap_or("").trim().to_string()
}

pub fn format_input_for_display(tool: &str, value: &Value) -> String {
    if tool == "spawn_subagent" {
        return format_spawn_subagent_input(value);
    }
    let value = parse_embedded_json(value);
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
}

pub fn started_message(tool: &str, input: &Value) -> Option<String> {
    let preview = preview_from_value(tool, input);
    let ui = metadata(tool);
    let action = match ui.family {
        "shell" => "Running command",
        "web" => "Using web context",
        "search" => "Searching workspace",
        "edit" => "Editing workspace",
        "file" => "Inspecting files",
        "git" => "Inspecting git state",
        "check" => "Running validation",
        "agent" => "Starting sub-agent",
        "skill" => "Loading skill",
        "input" => "Asking a question",
        "mcp" => "Calling MCP tool",
        _ => "Running tool",
    };

    Some(with_preview(action, &preview))
}

pub fn completed_message(
    tool: &str,
    success: bool,
    output: &str,
    workspace_root: Option<&std::path::Path>,
) -> Option<String> {
    if !success {
        return None;
    }

    match tool {
        "write_file" => Some(crate::activity::format_write_summary_for_tool_ui(
            output,
            workspace_root,
        )),
        "edit_file" | "apply_patch" | "replace_match" => Some(
            crate::activity::format_edit_summary_for_tool_ui(output, workspace_root),
        ),
        // Generic tool completions ("File context ready", "Git context ready",
        // etc.) are redundant with the tool-call line itself (`● Read ✓ 18ms`),
        // so we don't emit a separate System block for them.
        _ => None,
    }
}

fn with_preview(action: &str, preview: &str) -> String {
    if preview.is_empty() {
        action.to_string()
    } else {
        format!("{action}: {}", truncate_chars(preview, 120))
    }
}

fn preview_keys(tool: &str) -> &'static [&'static str] {
    match tool {
        "bash" | "execute_bash" | "shell" | "run_shell" | "run_validation" => &["command", "cmd"],
        "run_background" => &["command", "action"],
        "web_search" => &["query", "q"],
        "browser" => &["url", "action", "expression", "key"],
        "desktop" => &["action", "app", "window", "key", "text"],
        "fetch_url" => &["url"],
        "wait_for_port" => &["port", "path"],
        "search" | "search_code" => &["pattern", "query", "path"],
        "read_file" | "list_directory" | "write_file" | "edit_file" | "notebook_edit"
        | "replace_match" | "create_directory" | "rename_path" | "move_path" | "copy_path"
        | "delete_path" | "git_diff" => &[
            "file_path",
            "path",
            "target_file",
            "old_path",
            "new_path",
            "from",
            "to",
        ],
        "invoke_skill" => &["skill", "name", "skill_name"],
        "ask_question" => &["prompt", "question"],
        _ => &[
            "file_path",
            "path",
            "command",
            "cmd",
            "pattern",
            "query",
            "url",
            "name",
            "prompt",
        ],
    }
}

fn parse_embedded_json(value: &Value) -> Value {
    if let Some(raw) = value.as_str()
        && let Ok(parsed) = serde_json::from_str::<Value>(raw)
    {
        return parsed;
    }
    value.clone()
}

fn value_to_preview(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => {
            let s = normalize_preview(s);
            (!s.is_empty()).then_some(s)
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(items) => Some(format!("{} item{}", items.len(), plural(items.len()))),
        // An empty object (e.g. a sub-agent's prompt, whose input isn't
        // known here) has nothing worth showing.
        Value::Object(obj) if obj.is_empty() => None,
        Value::Object(obj) => Some(format!("{} field{}", obj.len(), plural(obj.len()))),
        Value::Null => None,
    }
}

fn spawn_subagent_preview(value: &Value) -> String {
    let task = value
        .get("task")
        .and_then(Value::as_str)
        .map(normalize_preview)
        .unwrap_or_default();
    let worktree = value
        .get("use_worktree")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let focus = value
        .get("focus_files")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let mut parts = Vec::new();
    if !task.is_empty() {
        parts.push(task);
    }
    parts.push(if worktree {
        "worktree".to_string()
    } else {
        "shared workspace".to_string()
    });
    if focus > 0 {
        parts.push(format!("{focus} focus file{}", plural(focus)));
    }
    parts.join(" · ")
}

fn format_spawn_subagent_input(v: &Value) -> String {
    let task = v.get("task").and_then(Value::as_str).unwrap_or("").trim();
    let wt = v
        .get("use_worktree")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let n_focus = v
        .get("focus_files")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    format!(
        "task:\n{}\nworktree: {} · focus_files: {}",
        truncate_chars(task, 500),
        wt,
        n_focus
    )
}

fn humanize_tool_name(name: &str) -> String {
    let normalized = name.replace("__", " / ").replace(['_', '-'], " ");
    let mut chars = normalized.chars();
    let Some(first) = chars.next() else {
        return "Tool".to_string();
    };
    format!("{}{}", first.to_uppercase(), chars.collect::<String>())
}

fn normalize_preview(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!(
            "{}...",
            s.chars().take(max.saturating_sub(3)).collect::<String>()
        )
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_prompt_says_what_it_acts_on() {
        let p = |v| preview_from_value("desktop", &v);
        assert_eq!(
            p(serde_json::json!({"action": "launch", "app": "notepad"})),
            "launch notepad"
        );
        assert_eq!(
            p(serde_json::json!({"action": "click", "ref": 7})),
            "click [7]"
        );
        assert_eq!(p(serde_json::json!({"action": "look"})), "look");
    }

    #[test]
    fn metadata_handles_mcp_tools() {
        let ui = metadata("mcp__filesystem__read_file");
        assert_eq!(ui.family, "mcp");
        assert_eq!(ui.label, "Filesystem · read_file");
    }

    #[test]
    fn preview_prefers_tool_specific_keys() {
        let v = serde_json::json!({"query":"rust tui","path":"src"});
        assert_eq!(preview_from_value("web_search", &v), "rust tui");
    }

    #[test]
    fn preview_summarizes_spawn_subagent() {
        let v = serde_json::json!({
            "task":"Fix tests",
            "use_worktree": true,
            "focus_files": ["src/lib.rs"]
        });
        assert_eq!(
            preview_from_value("spawn_subagent", &v),
            "Fix tests · worktree · 1 focus file"
        );
    }
}
