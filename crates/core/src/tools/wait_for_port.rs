//! `wait_for_port`: wait until a local dev server answers, before the
//! browser opens it or a test hits it. Local hosts only — a readiness check,
//! not a network probe.

use std::time::{Duration, Instant};

use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};

use super::ToolExecutor;

/// Seconds waited when the call names none.
const DEFAULT_TIMEOUT_SECS: u64 = 60;
/// Longest wait one call may ask for.
const MAX_TIMEOUT_SECS: u64 = 300;
/// Time between tries.
const POLL: Duration = Duration::from_millis(250);

pub struct WaitForPortTool;

/// Hosts the tool may wait on.
fn is_local(host: &str) -> bool {
    matches!(
        host.trim_matches(|c| c == '[' || c == ']'),
        "localhost" | "127.0.0.1" | "::1" | "0.0.0.0"
    )
}

/// Where to connect: `0.0.0.0` (listen on all) is reached on loopback.
fn connect_host(host: &str) -> &str {
    match host.trim_matches(|c| c == '[' || c == ']') {
        "0.0.0.0" => "127.0.0.1",
        "::1" => "[::1]",
        h => h,
    }
}

fn fail(call: &ToolCall, msg: String) -> ToolResult {
    ToolResult {
        call_id: call.id.clone(),
        success: false,
        output: String::new(),
        error: Some(msg),
    }
}

#[async_trait::async_trait]
impl ToolExecutor for WaitForPortTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "wait_for_port".into(),
            description: "Wait until a local server (a dev server you started, e.g. with \
                run_background) accepts connections on a port — and, with `path`, answers HTTP \
                with a status below 500. Use it before opening a local page in the browser or \
                running tests against it, instead of sleeping or retrying. Local hosts only \
                (localhost, 127.0.0.1, ::1)."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "port": {"type": "integer", "minimum": 1, "maximum": 65535,
                        "description": "The port to wait for."},
                    "host": {"type": "string",
                        "description": "localhost (default 127.0.0.1), 127.0.0.1 or ::1."},
                    "path": {"type": "string",
                        "description": "Also wait for an HTTP answer at this path, e.g. \"/\" or \"/health\"."},
                    "tls": {"type": "boolean",
                        "description": "Use https for `path` (self-signed certificates are accepted)."},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_SECS,
                        "description": "How long to wait (default 60)."}
                },
                "required": ["port"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let input = &call.input;
        let Some(port) = input["port"]
            .as_u64()
            .filter(|p| (1..=65535).contains(p))
            .map(|p| p as u16)
        else {
            return fail(call, "port must be a number from 1 to 65535".into());
        };
        let host = input["host"]
            .as_str()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .unwrap_or("127.0.0.1");
        if !is_local(host) {
            return fail(
                call,
                format!(
                    "`{host}` is not a local host — wait_for_port only checks localhost, 127.0.0.1 and ::1"
                ),
            );
        }
        let timeout = Duration::from_secs(
            input["timeout_secs"]
                .as_u64()
                .unwrap_or(DEFAULT_TIMEOUT_SECS)
                .clamp(1, MAX_TIMEOUT_SECS),
        );
        let path = input["path"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let scheme = if input["tls"].as_bool().unwrap_or(false) {
            "https"
        } else {
            "http"
        };
        let addr = format!("{}:{port}", connect_host(host));
        let url = path.map(|p| {
            let p = if p.starts_with('/') {
                p.to_string()
            } else {
                format!("/{p}")
            };
            format!("{scheme}://{addr}{p}")
        });
        // Local dev servers often use self-signed certificates; this client
        // only ever talks to loopback.
        let client = crate::http::builder()
            .timeout(Duration::from_secs(5))
            .tls_danger_accept_invalid_certs(true)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| crate::http::client());

        let started = Instant::now();
        let mut last: String;
        loop {
            let left = timeout.saturating_sub(started.elapsed());
            let tcp = tokio::time::timeout(
                left.min(Duration::from_secs(2)),
                tokio::net::TcpStream::connect(&addr),
            )
            .await;
            match tcp {
                Ok(Ok(_)) => match &url {
                    None => {
                        return ToolResult {
                            call_id: call.id.clone(),
                            success: true,
                            output: format!(
                                "port {port} on {host} is up after {:.1}s",
                                started.elapsed().as_secs_f64()
                            ),
                            error: None,
                        };
                    }
                    Some(url) => match client.get(url).send().await {
                        Ok(r) if r.status().as_u16() < 500 => {
                            return ToolResult {
                                call_id: call.id.clone(),
                                success: true,
                                output: format!(
                                    "{url} answered HTTP {} after {:.1}s",
                                    r.status().as_u16(),
                                    started.elapsed().as_secs_f64()
                                ),
                                error: None,
                            };
                        }
                        Ok(r) => last = format!("HTTP {}", r.status().as_u16()),
                        Err(e) => last = format!("port open, but HTTP failed: {e}"),
                    },
                },
                Ok(Err(e)) => last = format!("connection failed: {e}"),
                Err(_) => last = "connection attempt timed out".into(),
            }
            if started.elapsed() + POLL >= timeout {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
        fail(
            call,
            format!(
                "port {port} on {host} not ready after {}s (last: {last}). Check the server's \
                 output (run_background logs) — it may have failed to start or use another port.",
                timeout.as_secs()
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(input: serde_json::Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: "wait_for_port".into(),
            input,
        }
    }

    #[test]
    fn only_local_hosts() {
        assert!(is_local("localhost"));
        assert!(is_local("127.0.0.1"));
        assert!(is_local("[::1]"));
        assert!(!is_local("example.com"));
        assert!(!is_local("10.0.0.5"));
    }

    #[tokio::test]
    async fn an_open_port_is_up_at_once() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let r = WaitForPortTool
            .execute(&call(serde_json::json!({"port": port, "timeout_secs": 5})))
            .await;
        assert!(r.success, "{:?}", r.error);
        assert!(r.output.contains("is up"), "{}", r.output);
    }

    #[tokio::test]
    async fn a_closed_port_times_out_with_a_reason() {
        // Bind then drop: the port is free (closed) for the test.
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let r = WaitForPortTool
            .execute(&call(serde_json::json!({"port": port, "timeout_secs": 1})))
            .await;
        assert!(!r.success);
        assert!(r.error.unwrap().contains("not ready"));
    }

    #[tokio::test]
    async fn remote_hosts_are_refused() {
        let r = WaitForPortTool
            .execute(&call(
                serde_json::json!({"port": 80, "host": "example.com"}),
            ))
            .await;
        assert!(!r.success);
        assert!(r.error.unwrap().contains("not a local host"));
    }
}
