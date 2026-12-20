//! Print-mode (`dcode-ai -p`) helpers for scripts and CI: structured answers
//! (`--json-schema`), messages on stdin (`--input-format stream-json`) and
//! best-of-N from a script (`--bestof`).

use serde_json::Value;

/// `--input-format`: where print mode's messages come from.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputFormat {
    /// The prompt from `-p` (or stdin with `--pipe`).
    #[default]
    Text,
    /// One JSON message per stdin line, each run as a turn of one session.
    StreamJson,
}

/// `--json-schema`: a file path, or the schema itself as JSON.
pub fn load_schema(arg: &str) -> Result<Value, String> {
    let text = if arg.trim_start().starts_with('{') {
        arg.to_string()
    } else {
        std::fs::read_to_string(arg).map_err(|e| format!("--json-schema {arg}: {e}"))?
    };
    let schema: Value =
        serde_json::from_str(&text).map_err(|e| format!("--json-schema is not JSON: {e}"))?;
    if !schema.is_object() {
        return Err("--json-schema must be a JSON object".into());
    }
    Ok(schema)
}

/// What the model is told when an answer must match a schema.
pub fn schema_instruction(schema: &Value) -> String {
    format!(
        "\n\nWhen you are done, give your final answer as ONE JSON value that matches this JSON Schema, \
         and nothing else in that last message (no prose, no code fence):\n{}",
        serde_json::to_string_pretty(schema).unwrap_or_default()
    )
}

/// The JSON value in a reply: the whole text, a fenced block, or the
/// outermost `{…}` / `[…]`.
pub fn extract_json(reply: &str) -> Option<Value> {
    let t = reply.trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Some(v);
    }
    if let Some(start) = t.find("```") {
        let body = &t[start + 3..];
        let body = body.split_once('\n').map_or(body, |(_, rest)| rest);
        if let Some(end) = body.find("```")
            && let Ok(v) = serde_json::from_str(body[..end].trim())
        {
            return Some(v);
        }
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(a), Some(b)) = (t.find(open), t.rfind(close))
            && a < b
            && let Ok(v) = serde_json::from_str(&t[a..=b])
        {
            return Some(v);
        }
    }
    None
}

/// Checks `value` against the parts of JSON Schema scripts rely on: `type`
/// (incl. lists), `required`, `properties`, `additionalProperties: false`,
/// `items`, `enum`, `const`, `minItems` / `maxItems`, `minimum` / `maximum`.
/// Returns every problem with its path (`$.items[2].name`).
pub fn validate(schema: &Value, value: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    check(schema, value, "$", &mut errors);
    errors
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "number" => v.is_number(),
        "integer" => v.as_i64().is_some() || v.as_u64().is_some(),
        _ => true,
    }
}

fn check(schema: &Value, v: &Value, path: &str, errors: &mut Vec<String>) {
    let Some(s) = schema.as_object() else { return };
    match s.get("type") {
        Some(Value::String(t)) if !type_ok(t, v) => {
            errors.push(format!("{path}: expected {t}"));
            return;
        }
        Some(Value::Array(ts)) if !ts.iter().filter_map(Value::as_str).any(|t| type_ok(t, v)) => {
            errors.push(format!(
                "{path}: expected one of {}",
                Value::Array(ts.clone())
            ));
            return;
        }
        _ => {}
    }
    if let Some(Value::Array(options)) = s.get("enum")
        && !options.contains(v)
    {
        errors.push(format!(
            "{path}: must be one of {}",
            Value::Array(options.clone())
        ));
    }
    if let Some(c) = s.get("const")
        && c != v
    {
        errors.push(format!("{path}: must be {c}"));
    }
    if let Some(n) = v.as_f64() {
        if let Some(min) = s.get("minimum").and_then(Value::as_f64)
            && n < min
        {
            errors.push(format!("{path}: below minimum {min}"));
        }
        if let Some(max) = s.get("maximum").and_then(Value::as_f64)
            && n > max
        {
            errors.push(format!("{path}: above maximum {max}"));
        }
    }
    if let Some(obj) = v.as_object() {
        if let Some(Value::Array(req)) = s.get("required") {
            for k in req.iter().filter_map(Value::as_str) {
                if !obj.contains_key(k) {
                    errors.push(format!("{path}: missing \"{k}\""));
                }
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (k, child) in obj {
            let p = format!("{path}.{k}");
            match props.and_then(|p| p.get(k)) {
                Some(sub) => check(sub, child, &p, errors),
                None => match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => errors.push(format!("{p}: not allowed")),
                    Some(sub @ Value::Object(_)) => check(sub, child, &p, errors),
                    _ => {}
                },
            }
        }
    }
    if let Some(arr) = v.as_array() {
        if let Some(min) = s.get("minItems").and_then(Value::as_u64)
            && (arr.len() as u64) < min
        {
            errors.push(format!("{path}: fewer than {min} items"));
        }
        if let Some(max) = s.get("maxItems").and_then(Value::as_u64)
            && (arr.len() as u64) > max
        {
            errors.push(format!("{path}: more than {max} items"));
        }
        if let Some(items) = s.get("items") {
            for (i, item) in arr.iter().enumerate() {
                check(items, item, &format!("{path}[{i}]"), errors);
            }
        }
    }
}

/// The reply as schema-checked JSON, or what is wrong with it.
pub fn structured(schema: &Value, reply: &str) -> Result<Value, String> {
    let v = extract_json(reply).ok_or("the reply holds no JSON")?;
    let errors = validate(schema, &v);
    if errors.is_empty() {
        Ok(v)
    } else {
        Err(errors.join("; "))
    }
}

/// What the model is told when its answer did not match.
pub fn retry_prompt(problem: &str) -> String {
    format!(
        "Your last answer did not match the JSON Schema: {problem}. \
         Reply again with only the corrected JSON value."
    )
}

/// One `--input-format stream-json` line → the user's text. Accepts Claude
/// Code's shape (`{"type":"user","message":{"role":"user","content":…}}`,
/// content a string or text blocks), `{"type":"user","text":…}`,
/// `{"prompt":…}` and a bare JSON string. Blank lines and other message
/// types give `None`.
pub fn stream_input_text(line: &str) -> Result<Option<String>, String> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    if let Some(s) = v.as_str() {
        return Ok(Some(s.to_string()));
    }
    if v.get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t != "user")
    {
        return Ok(None);
    }
    let content = v
        .pointer("/message/content")
        .or_else(|| v.get("text"))
        .or_else(|| v.get("prompt"))
        .or_else(|| v.get("content"));
    let text = match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str).unwrap_or("text") == "text")
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return Err("no message text (expected message.content, text or prompt)".into()),
    };
    Ok((!text.trim().is_empty()).then_some(text))
}

/// `--bestof N` in print mode: no one to ask, so the attempts are compared
/// and the best is named, but nothing is merged unless `merge` is set.
pub fn bestof_headless_prompt(n: usize, models: &[String], merge: bool) -> String {
    let interactive = crate::repl::bestof_prompt(n, models);
    let ask = interactive
        .lines()
        .find(|l| l.starts_with("5. "))
        .unwrap_or_default()
        .to_string();
    let finish = if merge {
        "5. Do not ask anyone: merge the attempt you recommend into the starting branch (`git merge --no-ff <branch>`). Leave the other branches alone and list them."
    } else {
        "5. Do not ask anyone and do not merge: leave every branch as it is."
    };
    let tail =
        "\nEnd with a line `BEST: <branch>` naming the attempt you recommend (or `BEST: none`).";
    let done = if merge {
        "Finish with what was merged."
    } else {
        "Finish with the comparison and the branches."
    };
    interactive
        .replacen(&ask, finish, 1)
        .replacen("Finish with what was merged.", done, 1)
        .replacen("\n\nThe task:\n", &format!("{tail}\n\nThe task:\n"), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_is_found_in_replies() {
        assert_eq!(extract_json(r#"{"ok":true}"#), Some(json!({"ok": true})));
        assert_eq!(
            extract_json("Here:\n```json\n{\"ok\": 1}\n```\ndone"),
            Some(json!({"ok": 1}))
        );
        assert_eq!(
            extract_json("Result is {\"a\": [1, 2]} as asked"),
            Some(json!({"a": [1, 2]}))
        );
        assert_eq!(extract_json("[1,2]"), Some(json!([1, 2])));
        assert!(extract_json("no json here").is_none());
    }

    #[test]
    fn schemas_are_checked() {
        let schema = json!({
            "type": "object",
            "required": ["ready", "reasons"],
            "additionalProperties": false,
            "properties": {
                "ready": {"type": "boolean"},
                "risk": {"enum": ["low", "high"]},
                "score": {"type": "integer", "minimum": 0, "maximum": 10},
                "reasons": {"type": "array", "minItems": 1, "items": {"type": "string"}}
            }
        });
        assert!(validate(&schema, &json!({"ready": true, "reasons": ["tests pass"]})).is_empty());
        let errs = validate(
            &schema,
            &json!({"ready": "yes", "risk": "medium", "score": 11, "reasons": [1], "extra": 0}),
        );
        let all = errs.join("\n");
        assert!(all.contains("$.ready: expected boolean"), "{all}");
        assert!(all.contains("$.risk: must be one of"), "{all}");
        assert!(all.contains("$.score: above maximum"), "{all}");
        assert!(all.contains("$.reasons[0]: expected string"), "{all}");
        assert!(all.contains("$.extra: not allowed"), "{all}");
        assert!(
            validate(&schema, &json!({"ready": true}))
                .join("")
                .contains("missing \"reasons\"")
        );
        assert!(validate(&json!({"type": ["string", "null"]}), &Value::Null).is_empty());
        assert!(structured(&schema, "nothing").is_err());
        assert_eq!(
            structured(
                &schema,
                "```json\n{\"ready\":false,\"reasons\":[\"x\"]}\n```"
            )
            .unwrap()["ready"],
            false
        );
    }

    #[test]
    fn schema_comes_from_a_file_or_inline() {
        assert!(load_schema(r#"{"type":"object"}"#).is_ok());
        assert!(load_schema("[1]").is_err());
        assert!(
            load_schema("/no/such/schema.json")
                .unwrap_err()
                .contains("--json-schema")
        );
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.json");
        std::fs::write(&p, r#"{"type":"array"}"#).unwrap();
        assert_eq!(load_schema(p.to_str().unwrap()).unwrap()["type"], "array");
        assert!(schema_instruction(&json!({"type":"object"})).contains("\"type\": \"object\""));
    }

    #[test]
    fn stream_input_accepts_common_shapes() {
        let claude = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi"},{"type":"image"}]}}"#;
        assert_eq!(stream_input_text(claude).unwrap().as_deref(), Some("hi"));
        assert_eq!(
            stream_input_text(r#"{"type":"user","message":{"content":"fix it"}}"#)
                .unwrap()
                .as_deref(),
            Some("fix it")
        );
        assert_eq!(
            stream_input_text(r#"{"prompt":"go"}"#).unwrap().as_deref(),
            Some("go")
        );
        assert_eq!(
            stream_input_text(r#""plain""#).unwrap().as_deref(),
            Some("plain")
        );
        assert_eq!(stream_input_text("   ").unwrap(), None);
        assert_eq!(
            stream_input_text(r#"{"type":"control","x":1}"#).unwrap(),
            None
        );
        assert!(stream_input_text("not json").is_err());
        assert!(stream_input_text(r#"{"type":"user"}"#).is_err());
    }

    #[test]
    fn headless_bestof_never_asks() {
        let p = bestof_headless_prompt(3, &[], false);
        assert!(!p.contains("ask_question"), "{p}");
        assert!(p.contains("do not merge"));
        assert!(!p.contains("what was merged"));
        assert!(p.contains("BEST: <branch>"));
        assert!(p.trim_end().ends_with("The task:"));
        let m = bestof_headless_prompt(2, &[], true);
        assert!(m.contains("merge the attempt you recommend"));
        assert!(!m.contains("ask_question"));
    }
}
