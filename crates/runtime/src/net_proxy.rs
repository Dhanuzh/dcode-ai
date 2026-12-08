//! The network allowlist for sandboxed commands (Codex's network proxy).
//!
//! With `[permissions] sandbox_bash = true` and
//! `sandbox_allowed_domains = [...]`, shell commands get `HTTP(S)_PROXY`
//! pointing at a small HTTP proxy in this process that lets through only the
//! listed hosts. The sandbox stops them going around it: Landlock (Linux 6.7+)
//! allows TCP connections only to the proxy's port, Seatbelt (macOS) only to
//! the proxy.
//!
//! The proxy speaks `CONNECT host:port` (HTTPS and anything tunnelled) and
//! absolute-form HTTP (`GET http://host/path`); every connection carries one
//! request, so a kept-alive connection can't reach a second host.

use std::sync::{Arc, RwLock};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OnceCell;

static ALLOWED: RwLock<Vec<String>> = RwLock::new(Vec::new());
static PORT: OnceCell<u16> = OnceCell::const_new();

/// Longest request head read.
const MAX_HEAD: usize = 32 * 1024;

/// Whether `host` is allowed by `patterns`: `example.com` allows it and its
/// subdomains, `*.example.com` only subdomains, `*` everything.
pub fn host_allowed(host: &str, patterns: &[String]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    patterns.iter().any(|p| {
        let p = p.trim().trim_end_matches('.').to_ascii_lowercase();
        if p == "*" {
            true
        } else if let Some(suffix) = p.strip_prefix("*.") {
            host.ends_with(&format!(".{suffix}"))
        } else {
            let p = p.trim_start_matches('.');
            host == p || host.ends_with(&format!(".{p}"))
        }
    })
}

/// Start the proxy (once) with this allowlist; its port.
pub async fn ensure(allowed: &[String]) -> std::io::Result<u16> {
    if let Ok(mut a) = ALLOWED.write() {
        *a = allowed.to_vec();
    }
    PORT.get_or_try_init(|| async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        tokio::spawn(async move {
            loop {
                let Ok((conn, _)) = listener.accept().await else {
                    continue;
                };
                tokio::spawn(async move {
                    let allowed = ALLOWED.read().map(|a| a.clone()).unwrap_or_default();
                    let _ = serve(conn, Arc::new(allowed)).await;
                });
            }
        });
        Ok::<u16, std::io::Error>(port)
    })
    .await
    .copied()
}

/// The proxy variables a sandboxed command gets.
pub fn proxy_env(port: u16) -> Vec<(&'static str, String)> {
    let url = format!("http://127.0.0.1:{port}");
    let mut env: Vec<(&'static str, String)> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .map(|k| (k, url.clone()))
    .collect();
    // Everything goes through the proxy, localhost too (allow `localhost`).
    env.push(("NO_PROXY", String::new()));
    env.push(("no_proxy", String::new()));
    env
}

/// What a request asked for: (host, port, the head to send upstream, or
/// `None` for a CONNECT tunnel).
#[derive(Debug, PartialEq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub forward_head: Option<Vec<u8>>,
}

fn split_host_port(s: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default_port,
        };
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_string(), p.parse().ok()?)),
        _ => Some((s.to_string(), default_port)),
    }
}

/// Read what a request asks for from its head.
pub fn parse_head(head: &str) -> Result<Target, &'static str> {
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let (method, target, version) = match (parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v)) => (m, t, v),
        _ => return Err("bad request line"),
    };
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_host_port(target, 443).ok_or("bad CONNECT target")?;
        return Ok(Target {
            host,
            port,
            forward_head: None,
        });
    }
    let rest = target
        .strip_prefix("http://")
        .ok_or("only http:// requests or CONNECT")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = split_host_port(authority, 80).ok_or("bad host")?;
    let mut out = format!("{method} {path} {version}\r\n");
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let name = line
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "proxy-connection" | "proxy-authorization" | "connection" | "keep-alive"
        ) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    Ok(Target {
        host,
        port,
        forward_head: Some(out.into_bytes()),
    })
}

async fn reply(conn: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let msg = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    conn.write_all(msg.as_bytes()).await
}

async fn serve(mut conn: TcpStream, allowed: Arc<Vec<String>>) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let head_end = loop {
        let mut chunk = [0u8; 4096];
        let n = conn.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return reply(&mut conn, "431 Request Header Fields Too Large", "").await;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let leftover = buf[head_end..].to_vec();
    let target = match parse_head(&head) {
        Ok(t) => t,
        Err(e) => {
            return reply(
                &mut conn,
                "400 Bad Request",
                &format!("dcode-ai sandbox proxy: {e}\n"),
            )
            .await;
        }
    };
    if !host_allowed(&target.host, &allowed) {
        return reply(
            &mut conn,
            "403 Forbidden",
            &format!(
                "dcode-ai sandbox: {} is not in [permissions] sandbox_allowed_domains\n",
                target.host
            ),
        )
        .await;
    }
    let mut upstream = match TcpStream::connect((target.host.as_str(), target.port)).await {
        Ok(u) => u,
        Err(e) => {
            return reply(
                &mut conn,
                "502 Bad Gateway",
                &format!("dcode-ai sandbox proxy: {}: {e}\n", target.host),
            )
            .await;
        }
    };
    match target.forward_head {
        None => {
            conn.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await?;
        }
        Some(head) => upstream.write_all(&head).await?,
    }
    if !leftover.is_empty() {
        upstream.write_all(&leftover).await?;
    }
    let _ = tokio::io::copy_bidirectional(&mut conn, &mut upstream).await;
    Ok(())
}

/// Whether this kernel can confine TCP connections (Landlock ABI v4,
/// Linux 6.7+). Elsewhere the allowlist binds only programs that honour the
/// proxy variables.
#[cfg(target_os = "linux")]
pub fn kernel_enforces() -> bool {
    use landlock::{AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr};
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::ConnectTcp)
        .and_then(|r| r.create())
        .is_ok()
}

#[cfg(target_os = "macos")]
pub fn kernel_enforces() -> bool {
    true
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn kernel_enforces() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_match_the_list() {
        let list = vec!["github.com".to_string(), "*.npmjs.org".to_string()];
        assert!(host_allowed("github.com", &list));
        assert!(host_allowed("api.GitHub.com.", &list));
        assert!(!host_allowed("evilgithub.com", &list));
        assert!(host_allowed("registry.npmjs.org", &list));
        assert!(!host_allowed("npmjs.org", &list));
        assert!(!host_allowed("example.com", &list));
        assert!(host_allowed("anything", &["*".to_string()]));
        assert!(!host_allowed("github.com", &[]));
    }

    #[test]
    fn reads_connect_and_plain_http() {
        let t = parse_head("CONNECT github.com:443 HTTP/1.1\r\nHost: github.com\r\n\r\n").unwrap();
        assert_eq!(
            (t.host.as_str(), t.port, t.forward_head),
            ("github.com", 443, None)
        );
        let t = parse_head(
            "GET http://example.com:8080/a?b HTTP/1.1\r\nHost: example.com\r\nProxy-Connection: keep-alive\r\nConnection: keep-alive\r\n\r\n",
        )
        .unwrap();
        assert_eq!((t.host.as_str(), t.port), ("example.com", 8080));
        let head = String::from_utf8(t.forward_head.unwrap()).unwrap();
        assert_eq!(
            head,
            "GET /a?b HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n"
        );
        assert!(parse_head("GET /x HTTP/1.1\r\n\r\n").is_err());
        let t = parse_head("CONNECT [::1]:22 HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!((t.host.as_str(), t.port), ("::1", 22));
    }

    #[tokio::test]
    async fn the_proxy_refuses_hosts_not_listed() {
        let port = ensure(&["localhost".to_string()]).await.unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(b"CONNECT example.com:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
        assert!(out.contains("example.com is not in"), "{out}");

        // An allowed host is tunnelled.
        let up = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let up_port = up.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = up.accept().await.unwrap();
            s.write_all(b"hello").await.unwrap();
        });
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(format!("CONNECT localhost:{up_port} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.ends_with("hello"), "{out}");
    }
}
