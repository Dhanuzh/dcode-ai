//! OpenTelemetry export (`[telemetry] otlp_endpoint`): each turn goes to a
//! collector as a trace span (one trace per session) plus token and cost
//! metrics, over OTLP/HTTP with JSON bodies. Fire and forget: a collector
//! that is down never slows or fails a turn. Only sizes, model names,
//! tokens, cost and ids leave the machine (prompts only with
//! `include_prompts`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dcode_ai_common::config::TelemetryConfig;
use serde_json::{Value, json};

use crate::usage_log::TurnUsage;

/// One finished turn.
pub struct TurnSpan<'a> {
    pub usage: &'a TurnUsage,
    pub provider: &'a str,
    pub started: SystemTime,
    pub ended: SystemTime,
    pub ok: bool,
    pub prompt: Option<&'a str>,
}

fn nanos(t: SystemTime) -> String {
    t.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

fn hash_hex(parts: &[&str], bytes: usize) -> String {
    use std::hash::{Hash, Hasher};
    let mut out = String::new();
    let mut seed = 0u64;
    while out.len() < bytes * 2 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        seed.hash(&mut h);
        parts.hash(&mut h);
        out.push_str(&format!("{:016x}", h.finish()));
        seed += 1;
    }
    out.truncate(bytes * 2);
    out
}

fn kv(key: &str, value: Value) -> Value {
    let v = match value {
        Value::String(s) => json!({ "stringValue": s }),
        Value::Bool(b) => json!({ "boolValue": b }),
        Value::Number(n) if n.is_f64() => json!({ "doubleValue": n }),
        Value::Number(n) => json!({ "intValue": n.to_string() }),
        other => json!({ "stringValue": other.to_string() }),
    };
    json!({ "key": key, "value": v })
}

fn resource(u: &TurnUsage) -> Value {
    json!({ "attributes": [
        kv("service.name", json!("dcode-ai")),
        kv("service.version", json!(env!("CARGO_PKG_VERSION"))),
        kv("session.id", json!(u.session)),
    ]})
}

/// The `/v1/traces` body for a turn.
pub fn traces_body(t: &TurnSpan) -> Value {
    let u = t.usage;
    let workspace = std::path::Path::new(&u.workspace)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut attrs = vec![
        kv("gen_ai.system", json!(t.provider)),
        kv("gen_ai.request.model", json!(u.model)),
        kv("gen_ai.usage.input_tokens", json!(u.input)),
        kv("gen_ai.usage.output_tokens", json!(u.output)),
        kv("dcode_ai.cache_read_tokens", json!(u.cache_read)),
        kv("dcode_ai.cache_write_tokens", json!(u.cache_write)),
        kv("dcode_ai.cost_usd", json!(u.cost_usd)),
        kv("dcode_ai.workspace", json!(workspace)),
    ];
    if !u.parent.is_empty() {
        attrs.push(kv("dcode_ai.parent_session", json!(u.parent)));
    }
    if let Some(p) = t.prompt {
        let short: String = dcode_ai_common::redact::redact_secrets(p)
            .chars()
            .take(200)
            .collect();
        attrs.push(kv("dcode_ai.prompt", json!(short)));
    }
    let start = nanos(t.started);
    json!({ "resourceSpans": [{
        "resource": resource(u),
        "scopeSpans": [{
            "scope": { "name": "dcode-ai" },
            "spans": [{
                "traceId": hash_hex(&[&u.session], 16),
                "spanId": hash_hex(&[&u.session, &start], 8),
                "name": "dcode-ai.turn",
                "kind": 1,
                "startTimeUnixNano": start,
                "endTimeUnixNano": nanos(t.ended),
                "attributes": attrs,
                "status": { "code": if t.ok { 1 } else { 2 } },
            }]
        }]
    }]})
}

/// The `/v1/metrics` body for a turn (delta sums).
pub fn metrics_body(t: &TurnSpan) -> Value {
    let u = t.usage;
    let (start, end) = (nanos(t.started), nanos(t.ended));
    let model = kv("gen_ai.request.model", json!(u.model));
    let tokens: Vec<Value> = [
        ("input", u.input),
        ("output", u.output),
        ("cache_read", u.cache_read),
        ("cache_write", u.cache_write),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(kind, n)| {
        json!({
            "attributes": [kv("type", json!(kind)), model.clone()],
            "startTimeUnixNano": start,
            "timeUnixNano": end,
            "asInt": n.to_string(),
        })
    })
    .collect();
    let sum = |points: Vec<Value>| json!({ "aggregationTemporality": 1, "isMonotonic": true, "dataPoints": points });
    json!({ "resourceMetrics": [{
        "resource": resource(u),
        "scopeMetrics": [{
            "scope": { "name": "dcode-ai" },
            "metrics": [
                { "name": "dcode_ai.tokens", "unit": "{token}", "sum": sum(tokens) },
                { "name": "dcode_ai.cost", "unit": "USD", "sum": sum(vec![json!({
                    "attributes": [model.clone()],
                    "startTimeUnixNano": start,
                    "timeUnixNano": end,
                    "asDouble": u.cost_usd,
                })]) },
            ]
        }]
    }]})
}

/// Send a turn to the collector in the background (no-op when off).
pub fn export_turn(cfg: &TelemetryConfig, t: TurnSpan) {
    let Some(base) = cfg.endpoint() else {
        return;
    };
    let headers = cfg.headers();
    let bodies = [
        (format!("{base}/v1/traces"), traces_body(&t)),
        (format!("{base}/v1/metrics"), metrics_body(&t)),
    ];
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            dcode_ai_core::http::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap_or_default()
        })
        .clone();
    tokio::spawn(async move {
        for (url, body) in bodies {
            let mut req = client.post(&url).json(&body);
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(r) if !r.status().is_success() => {
                    tracing::debug!("otlp {url}: {}", r.status());
                }
                Err(e) => tracing::debug!("otlp {url}: {e}"),
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_becomes_a_span_and_metrics() {
        let usage = TurnUsage {
            model: "claude-sonnet".into(),
            session: "s1".into(),
            workspace: "/home/x/proj".into(),
            input: 100,
            output: 20,
            cost_usd: 0.25,
            ..Default::default()
        };
        let t0 = UNIX_EPOCH + Duration::from_secs(10);
        let t = TurnSpan {
            usage: &usage,
            provider: "anthropic",
            started: t0,
            ended: t0 + Duration::from_secs(2),
            ok: true,
            prompt: None,
        };
        let tr = traces_body(&t);
        let span = &tr["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(span["traceId"].as_str().unwrap().len(), 32);
        assert_eq!(span["spanId"].as_str().unwrap().len(), 16);
        assert_eq!(span["startTimeUnixNano"], "10000000000");
        let attrs = span["attributes"].to_string();
        assert!(attrs.contains(r#""key":"gen_ai.usage.input_tokens","value":{"intValue":"100"}"#));
        assert!(
            attrs.contains(r#""stringValue":"proj""#),
            "only the folder name: {attrs}"
        );
        assert!(!attrs.contains("dcode_ai.prompt"));
        let m = metrics_body(&t);
        let metrics = &m["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
        assert_eq!(metrics[0]["sum"]["dataPoints"].as_array().unwrap().len(), 2);
        assert_eq!(metrics[1]["sum"]["dataPoints"][0]["asDouble"], 0.25);
        // Same session, same trace.
        let later = TurnSpan {
            started: t0 + Duration::from_secs(60),
            ..t
        };
        let tr2 = traces_body(&later);
        assert_eq!(
            tr2["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["traceId"],
            span["traceId"]
        );
    }

    #[test]
    fn off_without_an_endpoint() {
        assert_eq!(TelemetryConfig::default().endpoint(), None);
        let c = TelemetryConfig {
            otlp_endpoint: Some("http://localhost:4318/".into()),
            ..Default::default()
        };
        assert_eq!(c.endpoint().as_deref(), Some("http://localhost:4318"));
    }
}
