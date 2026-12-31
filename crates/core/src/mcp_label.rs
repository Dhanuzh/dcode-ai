//! Connected (MCP) tools in words: `mcp__tracker__executeDestructive` called
//! with `{"name": "updateProject", "inputs": {"projectId": 1}}` is
//! "Tracker · updateProject", with the field `projectId 1`.

use serde_json::Value;

/// Arguments that hold a gateway tool's own input.
const CONTAINERS: &[&str] = &[
    "inputs",
    "input",
    "arguments",
    "args",
    "params",
    "parameters",
];
/// Arguments that name a gateway tool's operation.
const OPERATIONS: &[&str] = &["name", "tool_name", "tool", "operation", "action"];

/// `mcp__server__tool` as `(server, tool)`.
pub fn parts(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    (!server.trim().is_empty() && !tool.trim().is_empty()).then_some((server, tool))
}

/// A server's name for people: `atlassian_atlassian` → "Atlassian".
pub fn server_label(server: &str) -> String {
    let mut words: Vec<&str> = server
        .split(['_', '-', ' '])
        .filter(|w| !w.is_empty())
        .collect();
    words.dedup();
    let s = words.join(" ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Some servers put many operations behind one tool, named by an argument
/// (`{"name": "updateProject", "inputs": {…}}`): the argument's key and value.
fn operation_arg<'a>(tool_name: &str, input: &'a Value) -> Option<(&'static str, &'a str)> {
    parts(tool_name)?;
    if !CONTAINERS.iter().any(|k| input[*k].is_object()) {
        return None;
    }
    OPERATIONS
        .iter()
        .find_map(|k| input[*k].as_str().map(|v| (*k, v)))
        .filter(|(_, v)| !v.is_empty())
}

/// The operation a gateway tool's call names.
pub fn operation<'a>(tool_name: &str, input: &'a Value) -> Option<&'a str> {
    operation_arg(tool_name, input).map(|(_, v)| v)
}

/// "Tracker · updateProject"; `None` for tools of our own.
pub fn title(tool_name: &str, input: &Value) -> Option<String> {
    let (server, tool) = parts(tool_name)?;
    Some(format!(
        "{} · {}",
        server_label(server),
        operation(tool_name, input).unwrap_or(tool)
    ))
}

fn is_id(key: &str) -> bool {
    let leaf = key.rsplit('.').next().unwrap_or(key);
    ["Id", "ID", "_id", "Key", "_key"]
        .iter()
        .any(|s| leaf.ends_with(s))
        || matches!(leaf, "id" | "key")
}

/// Ids of the account or site, the same on every call.
fn is_background(key: &str) -> bool {
    let k = key.to_lowercase().replace('_', "");
    ["cloudid", "tenantid", "accountid", "siteid"]
        .iter()
        .any(|s| k.ends_with(s))
}

/// What a call passes, one `(name, value)` per field: ids first, then the
/// rest, account-wide ids last. Nothing is left out.
pub fn fields(tool_name: &str, input: &Value) -> Vec<(String, String)> {
    let op = operation_arg(tool_name, input).map(|(k, _)| k);
    let mut out = Vec::new();
    if let Some(obj) = input.as_object() {
        for (k, v) in obj {
            if Some(k.as_str()) == op {
                continue;
            }
            // The container's own name says nothing.
            let gateway = op.is_some() && CONTAINERS.contains(&k.as_str()) && v.is_object();
            flatten(if gateway { "" } else { k }, v, &mut out);
        }
    }
    out.sort_by_key(|(k, _)| {
        if is_background(k) {
            2
        } else {
            u8::from(!is_id(k))
        }
    });
    out
}

fn flatten(key: &str, v: &Value, out: &mut Vec<(String, String)>) {
    let mut push = |s: String| out.push((key.to_string(), s));
    match v {
        Value::Object(o) if o.is_empty() => push("{}".into()),
        Value::Object(o) => {
            for (k, v) in o {
                let k = if key.is_empty() {
                    k.clone()
                } else {
                    format!("{key}.{k}")
                };
                flatten(&k, v, out);
            }
        }
        Value::String(s) => push(plain_text(s)),
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => push(
            a.iter()
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        other => push(other.to_string()),
    }
}

/// A string on one line. Atlassian's rich text (`{"type":"doc",…}`) is shown
/// as the text it holds.
fn plain_text(s: &str) -> String {
    fn texts(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(t) = o.get("text").and_then(Value::as_str) {
                    out.push(t.to_string());
                }
                // Where a link goes is part of what is written.
                if let Some(h) = o.get("href").and_then(Value::as_str) {
                    out.push(format!("({h})"));
                }
                o.values().for_each(|v| texts(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| texts(v, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    if s.trim_start().starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(s)
        && v["type"] == "doc"
    {
        texts(&v, &mut found);
    }
    let s = if found.is_empty() {
        s.to_string()
    } else {
        found.join(" ")
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The one thing a call is about, in a few words: `project 1`, else its main
/// text, else its first field.
pub fn brief(tool_name: &str, input: &Value) -> String {
    let fields = fields(tool_name, input);
    let main = |(k, _): &&(String, String)| {
        matches!(
            k.rsplit('.').next().unwrap_or(k),
            "query" | "jql" | "cql" | "q" | "search" | "url" | "path" | "title" | "name"
        )
    };
    let Some((key, value)) = fields
        .iter()
        .find(|(k, _)| is_id(k) && !is_background(k) && !k.contains('.'))
        .or_else(|| fields.iter().find(main))
        .or_else(|| fields.iter().find(|(k, _)| is_id(k) && !is_background(k)))
        .or_else(|| fields.iter().find(|(k, _)| !is_background(k)))
    else {
        return String::new();
    };
    let value = crate::approval::one_line(value, 60);
    let leaf = key.rsplit('.').next().unwrap_or(key);
    if !is_id(key) {
        return if main(&&(key.clone(), String::new())) {
            value
        } else {
            format!("{leaf} {value}")
        };
    }
    let mut noun = leaf;
    for end in ["IdOrKey", "Id", "ID", "_id", "Key", "_key"] {
        if let Some(n) = noun.strip_suffix(end) {
            noun = n;
            break;
        }
    }
    let mut words = String::new();
    for c in noun.chars() {
        if c == '_' || c == '-' {
            words.push(' ');
        } else if c.is_uppercase() && !words.is_empty() {
            words.push(' ');
            words.extend(c.to_lowercase());
        } else {
            words.extend(c.to_lowercase());
        }
    }
    match words.as_str() {
        "" | "key" => value,
        "id" => format!("id {value}"),
        w => format!("{w} {value}"),
    }
}

/// Several calls' [`brief`]s in one line: `projects 1, 2, 3`.
pub fn join_briefs(briefs: &[String]) -> String {
    let mut seen: Vec<&String> = Vec::new();
    for b in briefs {
        if !b.is_empty() && !seen.contains(&b) {
            seen.push(b);
        }
    }
    let split: Vec<_> = seen.iter().filter_map(|b| b.split_once(' ')).collect();
    if seen.len() > 1
        && split.len() == seen.len()
        && let Some((noun, _)) = split.first()
        && split
            .iter()
            .all(|(n, v)| n == noun && !v.contains(' ') && v.len() < 40)
        && noun.chars().all(|c| c.is_ascii_lowercase())
    {
        let values: Vec<&str> = split.iter().map(|(_, v)| *v).collect();
        return format!("{noun}s {}", values.join(", "));
    }
    seen.into_iter().cloned().collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GATEWAY: &str = "mcp__atlassian_atlassian__executeDestructive";

    #[test]
    fn a_gateway_call_reads_as_its_operation() {
        let v = json!({"cloudId": "c", "name": "updateProject",
            "inputs": {"details": {"status": "done"}, "projectId": 9}});
        assert_eq!(title(GATEWAY, &v).unwrap(), "Atlassian · updateProject");
        assert_eq!(brief(GATEWAY, &v), "project 9");
        let f: Vec<_> = fields(GATEWAY, &v)
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        assert_eq!(f, ["projectId=9", "details.status=done", "cloudId=c"]);
    }

    #[test]
    fn a_plain_tool_keeps_its_name_and_arguments() {
        let v = json!({"name": "Demo", "tags": ["a", "b"]});
        let t = "mcp__ze-power-automate__create_flow";
        assert_eq!(title(t, &v).unwrap(), "Ze power automate · create_flow");
        assert_eq!(brief(t, &v), "Demo");
        assert_eq!(fields(t, &v)[1], ("tags".into(), "a, b".into()));
        assert_eq!(title("read_file", &v), None);
        assert_eq!(brief(t, &json!({})), "");
        assert_eq!(brief(t, &json!({"issueIdOrKey": "JR-1"})), "issue JR-1");
        assert_eq!(brief(t, &json!({"id": 5})), "id 5");
        assert_eq!(brief(t, &json!({"status": "on"})), "status on");
    }

    #[test]
    fn rich_text_shows_its_words() {
        let doc = r#"{"type":"doc","content":[{"type":"text","text":"Hello"},
            {"type":"text","text":"docs","marks":[{"attrs":{"href":"https://x.y"}}]}]}"#;
        assert_eq!(plain_text(doc), "Hello docs (https://x.y)");
        assert_eq!(plain_text(r#"{"a": 1}"#), r#"{"a": 1}"#);
    }

    #[test]
    fn briefs_join() {
        let j = |b: &[&str]| join_briefs(&b.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(j(&["project 1", "project 2", "project 1"]), "projects 1, 2");
        assert_eq!(j(&["project 1"]), "project 1");
        assert_eq!(j(&["Demo", "Other one"]), "Demo, Other one");
    }
}
