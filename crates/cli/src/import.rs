//! `/import`: bring another coding agent's setup into dcode-ai.
//!
//! - Rules: Cursor (`.cursorrules`, `.cursor/rules/*.mdc`) and Gemini CLI
//!   (`GEMINI.md`) go into `AGENTS.md`, each under a marker so a second
//!   import skips it. (`AGENTS.md` and `CLAUDE.md` are read as they are.)
//! - MCP servers: Codex (`~/.codex/config.toml`), Gemini CLI
//!   (`settings.json`) and Cursor (`mcp.json`) go into `.mcp.json` (project
//!   files) or `~/.dcode-ai/mcp.json` (user files); a name already there is
//!   kept.

use std::path::{Path, PathBuf};

use dcode_ai_common::mcp_json::McpScope;
use serde_json::{Value, json};

/// Instructions to add to `AGENTS.md`.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleImport {
    /// Where it came from (`.cursor/rules/style.mdc`).
    pub source: String,
    pub text: String,
}

/// An MCP server to add.
#[derive(Debug, Clone, PartialEq)]
pub struct McpImport {
    pub name: String,
    pub source: String,
    pub scope: McpScope,
    /// The `.mcp.json` entry.
    pub spec: Value,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ImportPlan {
    pub rules: Vec<RuleImport>,
    pub mcp: Vec<McpImport>,
    /// Found but not imported, and why.
    pub notes: Vec<String>,
}

impl ImportPlan {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.mcp.is_empty()
    }

    /// One line per item, for a preview.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.rules {
            out.push(format!(
                "rules  {} → AGENTS.md ({} lines)",
                r.source,
                r.text.lines().count()
            ));
        }
        for m in &self.mcp {
            out.push(format!(
                "mcp    `{}` from {} → {} scope",
                m.name,
                m.source,
                m.scope.label()
            ));
        }
        out.extend(self.notes.iter().map(|n| format!("note   {n}")));
        out
    }
}

fn marker(source: &str) -> String {
    format!("<!-- imported from {source} -->")
}

/// What could be imported into `ws`.
pub fn scan(ws: &Path, home: Option<&Path>) -> ImportPlan {
    let mut plan = ImportPlan::default();
    let agents = std::fs::read_to_string(ws.join("AGENTS.md")).unwrap_or_default();
    let mut rule = |source: String, text: String| {
        let text = text.trim().to_string();
        if !text.is_empty() && !agents.contains(&marker(&source)) {
            plan.rules.push(RuleImport { source, text });
        }
    };
    if let Ok(t) = std::fs::read_to_string(ws.join(".cursorrules")) {
        rule(".cursorrules".into(), t);
    }
    let mut mdc: Vec<PathBuf> = std::fs::read_dir(ws.join(".cursor/rules"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "mdc" || e == "md"))
        .collect();
    mdc.sort();
    for p in mdc {
        if let Ok(t) = std::fs::read_to_string(&p) {
            let name = format!(
                ".cursor/rules/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            );
            rule(name, cursor_rule(&t));
        }
    }
    if let Ok(t) = std::fs::read_to_string(ws.join("GEMINI.md")) {
        rule("GEMINI.md".into(), t);
    }

    // MCP servers.
    let mut add = |name: &str, source: &str, scope: McpScope, spec: Option<Value>| match spec {
        Some(spec) => plan.mcp.push(McpImport {
            name: name.to_string(),
            source: source.to_string(),
            scope,
            spec,
        }),
        None => plan
            .notes
            .push(format!("`{name}` in {source}: no command or url, skipped")),
    };
    if let Some(h) = home {
        let codex = h.join(".codex/config.toml");
        if let Some(servers) = std::fs::read_to_string(&codex)
            .ok()
            .and_then(|t| toml::from_str::<toml::Table>(&t).ok())
            .and_then(|t| t.get("mcp_servers")?.as_table().cloned())
        {
            for (name, v) in servers {
                let v = serde_json::to_value(&v).unwrap_or(Value::Null);
                add(
                    &name,
                    "~/.codex/config.toml",
                    McpScope::User,
                    codex_server(&v),
                );
            }
        }
    }
    let json_sources: Vec<(PathBuf, String, McpScope)> = [
        home.map(|h| {
            (
                h.join(".gemini/settings.json"),
                "~/.gemini/settings.json",
                McpScope::User,
            )
        }),
        home.map(|h| {
            (
                h.join(".cursor/mcp.json"),
                "~/.cursor/mcp.json",
                McpScope::User,
            )
        }),
        Some((
            ws.join(".gemini/settings.json"),
            ".gemini/settings.json",
            McpScope::Project,
        )),
        Some((
            ws.join(".cursor/mcp.json"),
            ".cursor/mcp.json",
            McpScope::Project,
        )),
    ]
    .into_iter()
    .flatten()
    .map(|(p, l, s)| (p, l.to_string(), s))
    .collect();
    for (path, label, scope) in json_sources {
        let Some(map) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("mcpServers")?.as_object().cloned())
        else {
            continue;
        };
        for (name, v) in map {
            add(&name, &label, scope, json_server(&v));
        }
    }
    // Already configured: leave out.
    let have = |scope: McpScope, name: &str| {
        scope
            .path(ws)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v.get("mcpServers").and_then(|m| m.get(name)).is_some())
    };
    let mut seen = std::collections::HashSet::new();
    plan.mcp
        .retain(|m| !have(m.scope, &m.name) && seen.insert((m.scope.label(), m.name.clone())));
    plan
}

/// A Cursor `.mdc` rule: its body, with what the front matter said about
/// when it applies.
fn cursor_rule(text: &str) -> String {
    let Some(rest) = text.strip_prefix("---") else {
        return text.to_string();
    };
    let Some(end) = rest.find("\n---") else {
        return text.to_string();
    };
    let front = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['\r', '\n']);
    let field = |k: &str| {
        front.lines().find_map(|l| {
            let v = l.trim().strip_prefix(k)?.strip_prefix(':')?.trim();
            (!v.is_empty()).then(|| v.trim_matches('"').to_string())
        })
    };
    let always = field("alwaysApply").is_some_and(|v| v == "true");
    let mut head = Vec::new();
    if let Some(d) = field("description") {
        head.push(format!("({d})"));
    }
    if !always && let Some(g) = field("globs") {
        head.push(format!("Applies to files matching: {g}"));
    }
    if head.is_empty() {
        body.to_string()
    } else {
        format!("{}\n\n{body}", head.join("\n"))
    }
}

/// A Codex `[mcp_servers.x]` table as a `.mcp.json` entry.
fn codex_server(v: &Value) -> Option<Value> {
    if let Some(cmd) = v.get("command").and_then(Value::as_str) {
        let mut out = json!({ "command": cmd });
        if let Some(a) = v.get("args") {
            out["args"] = a.clone();
        }
        if let Some(e) = v.get("env") {
            out["env"] = e.clone();
        }
        return Some(out);
    }
    let url = v.get("url")?.as_str()?;
    let mut out = json!({ "type": "http", "url": url });
    let mut headers = v
        .get("http_headers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(var) = v.get("bearer_token_env_var").and_then(Value::as_str) {
        headers.insert("Authorization".into(), json!(format!("Bearer ${{{var}}}")));
    }
    if !headers.is_empty() {
        out["headers"] = Value::Object(headers);
    }
    Some(out)
}

/// A Gemini / Cursor `mcpServers` entry as a `.mcp.json` entry.
fn json_server(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    if let Some(cmd) = o.get("command").and_then(Value::as_str) {
        let mut out = json!({ "command": cmd });
        for k in ["args", "env", "cwd"] {
            if let Some(x) = o.get(k) {
                out[k] = x.clone();
            }
        }
        return Some(out);
    }
    // Gemini: `httpUrl` streamable HTTP, `url` SSE; Cursor: `url`.
    let (url, kind) = match (o.get("httpUrl"), o.get("url")) {
        (Some(u), _) => (u.as_str()?, "http"),
        (None, Some(u)) => {
            let u = u.as_str()?;
            (
                u,
                if u.trim_end_matches('/').ends_with("/sse") {
                    "sse"
                } else {
                    "http"
                },
            )
        }
        _ => return None,
    };
    let mut out = json!({ "type": kind, "url": url });
    if let Some(h) = o.get("headers") {
        out["headers"] = h.clone();
    }
    Some(out)
}

/// Write `plan`. Returns one line per thing done.
pub fn apply(plan: &ImportPlan, ws: &Path) -> Vec<String> {
    let mut done = Vec::new();
    if !plan.rules.is_empty() {
        let path = ws.join("AGENTS.md");
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        for r in &plan.rules {
            if text.contains(&marker(&r.source)) {
                continue;
            }
            if !text.trim().is_empty() {
                text = format!("{}\n\n", text.trim_end());
            }
            text.push_str(&format!(
                "{}\n## From {}\n\n{}\n",
                marker(&r.source),
                r.source,
                r.text
            ));
        }
        match std::fs::write(&path, text) {
            Ok(()) => done.push(format!(
                "added {} rule file(s) to AGENTS.md",
                plan.rules.len()
            )),
            Err(e) => done.push(format!("couldn't write AGENTS.md: {e}")),
        }
    }
    for m in &plan.mcp {
        match dcode_ai_common::mcp_json::add_raw_server_if_new(m.scope, ws, &m.name, m.spec.clone())
        {
            Ok(true) => done.push(format!(
                "added MCP `{}` ({} scope)",
                m.name,
                m.scope.label()
            )),
            Ok(false) => {}
            Err(e) => done.push(format!("MCP `{}`: {e}", m.name)),
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_apply_rules_and_servers() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let w = ws.path();
        std::fs::write(w.join(".cursorrules"), "Use tabs.\n").unwrap();
        std::fs::create_dir_all(w.join(".cursor/rules")).unwrap();
        std::fs::write(
            w.join(".cursor/rules/ts.mdc"),
            "---\ndescription: TypeScript style\nglobs: *.ts\nalwaysApply: false\n---\nPrefer type over interface.\n",
        )
        .unwrap();
        std::fs::write(w.join("GEMINI.md"), "Run tests with make test.").unwrap();
        std::fs::create_dir_all(home.path().join(".codex")).unwrap();
        std::fs::write(
            home.path().join(".codex/config.toml"),
            "[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs-mcp\"]\n\n[mcp_servers.api]\nurl = \"https://x.dev/mcp\"\nbearer_token_env_var = \"API_TOKEN\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(w.join(".gemini")).unwrap();
        std::fs::write(
            w.join(".gemini/settings.json"),
            r#"{"mcpServers": {"search": {"httpUrl": "https://s.dev/mcp"}, "broken": {}}}"#,
        )
        .unwrap();

        let plan = scan(w, Some(home.path()));
        let sources: Vec<&str> = plan.rules.iter().map(|r| r.source.as_str()).collect();
        assert_eq!(
            sources,
            [".cursorrules", ".cursor/rules/ts.mdc", "GEMINI.md"]
        );
        assert!(
            plan.rules[1]
                .text
                .starts_with("(TypeScript style)\nApplies to files matching: *.ts")
        );
        let api = plan.mcp.iter().find(|m| m.name == "api").unwrap();
        assert_eq!(api.spec["headers"]["Authorization"], "Bearer ${API_TOKEN}");
        assert_eq!(api.scope, McpScope::User);
        let search = plan.mcp.iter().find(|m| m.name == "search").unwrap();
        assert_eq!(search.scope, McpScope::Project);
        assert_eq!(
            search.spec,
            json!({"type": "http", "url": "https://s.dev/mcp"})
        );
        assert!(plan.notes.iter().any(|n| n.contains("`broken`")));

        // Only project-scope writes here (user scope is the real home).
        let mut project = plan.clone();
        project.mcp.retain(|m| m.scope == McpScope::Project);
        apply(&project, w);
        let agents = std::fs::read_to_string(w.join("AGENTS.md")).unwrap();
        assert!(
            agents.contains("## From GEMINI.md\n\nRun tests with make test."),
            "{agents}"
        );
        let mcp = std::fs::read_to_string(w.join(".mcp.json")).unwrap();
        assert!(mcp.contains("s.dev/mcp"), "{mcp}");
        // A second scan finds nothing new in the project.
        let again = scan(w, None);
        assert!(again.rules.is_empty(), "{:?}", again.rules);
        assert!(again.mcp.iter().all(|m| m.name != "search"));
    }
}
