use dcode_ai_common::config::WebConfig;
use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};
use scraper::{Html, Selector};
use std::time::Duration;

use super::ToolExecutor;

/// How a page that doesn't answer programs is reported.
pub const REFUSED: &str = "the site refused an automated read";

pub struct FetchUrlTool {
    client: reqwest::Client,
    config: WebConfig,
}

/// A cloud server's metadata service, which hands out the machine's
/// credentials to whoever asks from it, or another address that only works on
/// the local link.
fn metadata_address(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    match ip {
        IpAddr::V4(v4) => v4.is_link_local() || v4 == Ipv4Addr::new(100, 100, 100, 200),
        IpAddr::V6(v6) => {
            v6.to_ipv4_mapped()
                .is_some_and(|v4| metadata_address(IpAddr::V4(v4)))
                || v6.is_unicast_link_local()
                || v6 == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)
        }
    }
}

const METADATA: &str =
    "this is a cloud server's metadata address, which can hand out its credentials: not fetched";

/// Whether `url` itself names such an address (`http://2852039166/` too).
fn names_metadata(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    match host.parse() {
        Ok(ip) => metadata_address(ip),
        Err(_) => [
            "metadata.google.internal",
            "metadata.goog",
            "instance-data.ec2.internal",
        ]
        .iter()
        .any(|m| host.eq_ignore_ascii_case(m)),
    }
}

/// Looks names up as usual, without the addresses above.
struct NoMetadata;

impl reqwest::dns::Resolve for NoMetadata {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found: Vec<std::net::SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.iter().any(|a| metadata_address(a.ip())) {
                return Err(METADATA.into());
            }
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

impl FetchUrlTool {
    pub fn new(config: WebConfig) -> Self {
        let client = crate::http::builder()
            .dns_resolver(std::sync::Arc::new(NoMetadata))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if names_metadata(a.url()) {
                    a.error(METADATA)
                } else if a.previous().len() >= 10 {
                    a.error("too many redirects")
                } else {
                    a.follow()
                }
            }))
            .timeout(Duration::from_secs(config.timeout_secs))
            .user_agent(config.user_agent.clone())
            .build()
            .unwrap_or_else(|_| crate::http::client());
        Self { client, config }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for FetchUrlTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "fetch_url".into(),
            description: "Fetch and normalize the text content of a web URL (http/https only). Do not use this for local workspace paths or file: URLs — use read_file for those instead.".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "The http(s) URL to fetch."
                    }
                },
                "required": ["url"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let url = call.input["url"].as_str().unwrap_or("").trim();
        if url.is_empty() {
            return ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some("url is required".into()),
            };
        }

        if reqwest::Url::parse(url).is_ok_and(|u| names_metadata(&u)) {
            return ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(METADATA.into()),
            };
        }

        let response = self.client.get(url).send().await;
        let response = match response {
            Ok(response) => response,
            Err(err) => {
                return ToolResult {
                    call_id: call.id.clone(),
                    success: false,
                    output: String::new(),
                    error: Some(format!("fetch failed: {}", crate::http::explain(&err))),
                };
            }
        };

        let status = response.status();
        if !status.is_success() {
            return ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(match status.as_u16() {
                    401 | 403 | 406 | 429 | 503 => format!("{REFUSED} ({status})"),
                    _ => format!("unexpected status: {status}"),
                }),
            };
        }

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();

        let body = match response.text().await {
            Ok(body) => body,
            Err(err) => {
                return ToolResult {
                    call_id: call.id.clone(),
                    success: false,
                    output: String::new(),
                    error: Some(format!("failed to read response body: {err}")),
                };
            }
        };

        let normalized = if content_type.contains("html") || body.contains("<html") {
            normalize_html(&body)
        } else {
            normalize_plain_text(&body)
        };

        ToolResult {
            call_id: call.id.clone(),
            success: true,
            output: normalized
                .chars()
                .take(self.config.max_fetch_chars)
                .collect(),
            error: None,
        }
    }
}

fn normalize_html(body: &str) -> String {
    let document = Html::parse_document(body);
    let title_selector = Selector::parse("title").unwrap();
    let body_selector = Selector::parse("body").unwrap();

    let title = document
        .select(&title_selector)
        .next()
        .map(|node| normalize_plain_text(&node.text().collect::<Vec<_>>().join(" ")))
        .filter(|text| !text.is_empty());
    let content = document
        .select(&body_selector)
        .next()
        .map(|node| normalize_plain_text(&node.text().collect::<Vec<_>>().join(" ")))
        .unwrap_or_default();

    match title {
        Some(title) if !content.is_empty() => format!("Title: {title}\n\n{content}"),
        Some(title) => title,
        None => content,
    }
}

fn normalize_plain_text(body: &str) -> String {
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_addresses_are_known_in_every_spelling() {
        for u in [
            "http://169.254.169.254/latest/meta-data/",
            "http://2852039166/",
            "http://0xa9.0xfe.0xa9.0xfe/",
            "http://[::ffff:169.254.169.254]/",
            "http://[fd00:ec2::254]/",
            "http://100.100.100.200/",
            "http://Metadata.Google.Internal./computeMetadata/v1/",
        ] {
            assert!(names_metadata(&u.parse().unwrap()), "{u}");
        }
        for u in [
            "https://example.com/169.254.169.254",
            "http://127.0.0.1:3000/",
            "http://192.168.1.4/",
        ] {
            assert!(!names_metadata(&u.parse().unwrap()), "{u}");
        }
    }

    #[tokio::test]
    async fn a_redirect_does_not_lead_there() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0; 2048];
                let _ = s.read(&mut b).await;
                let _ = s
                    .write_all(b"HTTP/1.1 302 Found\r\nlocation: http://169.254.169.254/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            }
        });
        let tool = FetchUrlTool::new(WebConfig::default());
        for url in [
            format!("http://127.0.0.1:{port}/"),
            "http://169.254.169.254/".into(),
        ] {
            let r = tool
                .execute(&ToolCall {
                    id: "1".into(),
                    name: "fetch_url".into(),
                    input: serde_json::json!({ "url": url }),
                })
                .await;
            assert!(r.error.unwrap().contains("metadata address"), "{url}");
        }
    }
}
