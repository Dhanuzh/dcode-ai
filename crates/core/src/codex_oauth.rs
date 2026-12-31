//! OpenAI "Sign in with ChatGPT" for open-source apps — the protocol half
//! (the CLI drives the browser and the loopback listener).
//!
//! dcode-ai registers its **own** OAuth client per user and host through
//! OpenAI's dynamic registration (`client_id=dynamic_agent_client` the first
//! time, then the issued id). It never uses the Codex CLI's client.
//! Docs: <https://developers.openai.com/siwc/token-sharing-open-source>.

use std::time::Duration;

use serde_json::Value;

pub use crate::mcp_oauth::{Pkce, random_token};

/// First-registration entry point; never saved or used for token exchange.
pub const DYNAMIC_CLIENT_ID: &str = "dynamic_agent_client";
/// The app name OpenAI shows on the consent screen.
pub const AGENT_NAME: &str = "dcode-ai";
/// Identity + ChatGPT-plan scopes.
pub const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// The scopes without which plan usage is not granted.
pub const PLAN_SCOPES: [&str; 2] = ["resource.invoke", "chatgpt.tokens.use.direct"];
pub const RESOURCE: &str = "https://api.openai.com/v1";
/// Loopback callback path; only the port may change between sign-ins.
pub const CALLBACK_PATH: &str = "/auth/callback";
/// The port OpenAI's examples use; another free one is fine.
pub const PREFERRED_PORT: u16 = 1455;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// A stable host id for `ext_agent_host_id`: `urn:uuid:<v4>`.
pub fn new_host_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// `http://127.0.0.1:<port>/auth/callback` (never `localhost`).
pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

/// One sign-in attempt's parameters.
pub struct AuthorizeRequest<'a> {
    pub auth_base: &'a str,
    /// The issued client id; empty for a first registration.
    pub client_id: &'a str,
    pub host_id: &'a str,
    pub redirect_uri: &'a str,
    pub pkce: &'a Pkce,
    pub state: &'a str,
    pub nonce: &'a str,
    /// The saved ID token, for re-authorization.
    pub id_token_hint: Option<&'a str>,
}

/// The browser URL.
pub fn authorize_url(r: &AuthorizeRequest<'_>) -> String {
    let first = r.client_id.is_empty();
    let mut params: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        (
            "client_id",
            if first {
                DYNAMIC_CLIENT_ID
            } else {
                r.client_id
            },
        ),
        ("redirect_uri", r.redirect_uri),
        ("scope", SCOPES),
        ("resource", RESOURCE),
        ("state", r.state),
        ("nonce", r.nonce),
        ("code_challenge", &r.pkce.challenge),
        ("code_challenge_method", "S256"),
        ("ext_agent_host_id", r.host_id),
    ];
    if first {
        params.push(("agent_name_hint", AGENT_NAME));
    } else if let Some(hint) = r.id_token_hint.filter(|h| !h.is_empty()) {
        params.push(("id_token_hint", hint));
    }
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
        .collect();
    format!(
        "{}/api/accounts/authorize?{}",
        r.auth_base.trim_end_matches('/'),
        query.join("&")
    )
}

/// What a valid callback carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callback {
    pub code: String,
    /// The client id to use from now on.
    pub client_id: String,
}

/// Check a callback's query pairs: `state`, consent, and the issued client.
/// `saved_client_id` is empty for a first registration.
pub fn check_callback(
    get: impl Fn(&str) -> Option<String>,
    state: &str,
    saved_client_id: &str,
) -> Result<Callback, String> {
    if let Some(err) = get("error") {
        return Err(if err == "access_denied" {
            "ChatGPT sign-in was declined, so dcode-ai can't use your plan. \
             Run `dcode-ai login codex` again and allow access."
                .into()
        } else {
            format!(
                "ChatGPT sign-in failed: {err} {}",
                get("error_description").unwrap_or_default()
            )
            .trim()
            .to_string()
        });
    }
    if get("state").as_deref() != Some(state) {
        return Err(
            "sign-in state does not match (a different or stale sign-in); try again".into(),
        );
    }
    let code = get("code")
        .filter(|c| !c.is_empty())
        .ok_or("no authorization code in the callback")?;
    let returned = get("client_id").filter(|c| !c.is_empty());
    let client_id = match (saved_client_id.is_empty(), returned) {
        (true, Some(id)) => id,
        (true, None) => {
            return Err(
                "OpenAI did not issue a client id, so the registration is incomplete; try again"
                    .into(),
            );
        }
        (false, Some(id)) if id != saved_client_id => {
            return Err(
                "the callback names a different client than this machine's registration; \
                 refusing it (run `dcode-ai logout codex --forget` to register again)"
                    .into(),
            );
        }
        (false, _) => saved_client_id.to_string(),
    };
    Ok(Callback { code, client_id })
}

/// A token-endpoint response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub expires_at: Option<i64>,
    pub scope: Option<String>,
}

impl Tokens {
    /// Whether the granted scopes allow ChatGPT plan usage. A response
    /// without `scope` is trusted (the request asked for them).
    pub fn plan_granted(&self) -> bool {
        self.scope.as_deref().is_none_or(|s| {
            PLAN_SCOPES
                .iter()
                .all(|need| s.split_whitespace().any(|g| g == *need))
        })
    }
}

/// A failed token request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenError {
    pub code: String,
    pub message: String,
}

impl TokenError {
    /// Refresh errors after which the tokens are useless: sign in again.
    pub fn needs_sign_in(&self) -> bool {
        matches!(
            self.code.as_str(),
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        )
    }
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn form_body(form: &[(&str, &str)]) -> String {
    form.iter()
        .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn token_request(
    http: &reqwest::Client,
    auth_base: &str,
    form: &[(&str, &str)],
) -> Result<Tokens, TokenError> {
    let url = format!(
        "{}/api/accounts/oauth/token",
        auth_base.trim_end_matches('/')
    );
    let net = |e: String| TokenError {
        code: "network".into(),
        message: e,
    };
    let resp = http
        .post(&url)
        .timeout(HTTP_TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(form_body(form))
        .send()
        .await
        .map_err(|e| {
            net(format!(
                "ChatGPT token request failed: {}",
                crate::http::explain(&e)
            ))
        })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() || value.get("error").is_some() {
        let code = value["error"]
            .as_str()
            .or_else(|| value.pointer("/error/code").and_then(Value::as_str))
            .unwrap_or("unknown_error")
            .to_string();
        let desc = value["error_description"]
            .as_str()
            .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
            .unwrap_or("");
        // Without a description, show OpenAI's reply (it may name the
        // field it disliked); never a token, as this is an error body.
        let detail = if desc.is_empty() {
            let raw: String = text.trim().chars().take(300).collect();
            if raw.is_empty() || raw.contains("access_token") {
                String::new()
            } else {
                format!(" — {raw}")
            }
        } else {
            format!(" {desc}")
        };
        return Err(TokenError {
            message: format!("ChatGPT sign-in rejected ({status}): {code}{detail}")
                .trim()
                .to_string(),
            code,
        });
    }
    let access_token = value["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| TokenError {
            code: "no_access_token".into(),
            message: "ChatGPT token response has no access_token".into(),
        })?
        .to_string();
    let now = jiff::Timestamp::now().as_second();
    let s = |k: &str| value[k].as_str().map(str::to_string);
    Ok(Tokens {
        access_token,
        refresh_token: s("refresh_token"),
        id_token: s("id_token"),
        expires_at: value["expires_in"].as_i64().map(|secs| now + secs),
        scope: s("scope"),
    })
}

/// Exchange the callback's code (same `redirect_uri` as the authorize URL).
pub async fn exchange_code(
    http: &reqwest::Client,
    auth_base: &str,
    client_id: &str,
    code: &str,
    pkce: &Pkce,
    redirect_uri: &str,
) -> Result<Tokens, TokenError> {
    token_request(
        http,
        auth_base,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", &pkce.verifier),
            ("redirect_uri", redirect_uri),
            ("resource", RESOURCE),
        ],
    )
    .await
}

/// New tokens (the refresh token rotates). No `scope`, per the docs.
pub async fn refresh(
    http: &reqwest::Client,
    auth_base: &str,
    client_id: &str,
    refresh_token: &str,
) -> Result<Tokens, TokenError> {
    token_request(
        http,
        auth_base,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("resource", RESOURCE),
        ],
    )
    .await
}

/// The parts of OpenAI's OpenID configuration dcode-ai uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenIdConfig {
    pub issuer: String,
    pub jwks_uri: String,
    pub revocation_endpoint: Option<String>,
}

pub async fn openid_config(
    http: &reqwest::Client,
    auth_base: &str,
) -> Result<OpenIdConfig, String> {
    let url = format!(
        "{}/.well-known/openid-configuration",
        auth_base.trim_end_matches('/')
    );
    let v: Value = get_json(http, &url).await?;
    let s = |k: &str| v[k].as_str().map(str::to_string);
    Ok(OpenIdConfig {
        issuer: s("issuer").ok_or("OpenID configuration has no issuer")?,
        jwks_uri: s("jwks_uri").ok_or("OpenID configuration has no jwks_uri")?,
        revocation_endpoint: s("revocation_endpoint"),
    })
}

async fn get_json(http: &reqwest::Client, url: &str) -> Result<Value, String> {
    let resp = http
        .get(url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("GET {url}: {}", crate::http::explain(&e)))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("GET {url}: {status}"));
    }
    resp.json()
        .await
        .map_err(|e| format!("GET {url}: invalid JSON: {e}"))
}

/// Sign out: revoke the refresh token (best effort is the caller's call).
pub async fn revoke(
    http: &reqwest::Client,
    auth_base: &str,
    client_id: &str,
    refresh_token: &str,
) -> Result<(), String> {
    let cfg = openid_config(http, auth_base).await?;
    let endpoint = cfg
        .revocation_endpoint
        .ok_or("OpenAI's OpenID configuration has no revocation endpoint")?;
    let resp = http
        .post(&endpoint)
        .timeout(HTTP_TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form_body(&[
            ("token", refresh_token),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id),
        ]))
        .send()
        .await
        .map_err(|e| format!("revocation failed: {}", crate::http::explain(&e)))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("revocation rejected ({})", resp.status()))
    }
}

/// Who signed in, from a validated ID token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub subject: String,
    pub email: String,
}

/// Verify the ID token (RS256 against OpenAI's JWKS; issuer, audience =
/// issued client id, expiry, nonce).
pub async fn verify_id_token(
    http: &reqwest::Client,
    auth_base: &str,
    id_token: &str,
    client_id: &str,
    nonce: &str,
) -> Result<Identity, String> {
    let cfg = openid_config(http, auth_base).await?;
    let jwks = get_json(http, &cfg.jwks_uri).await?;
    verify_id_token_with(
        id_token,
        &jwks,
        &cfg.issuer,
        client_id,
        nonce,
        jiff::Timestamp::now().as_second(),
    )
}

fn b64url_decode(s: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|e| format!("ID token: bad base64: {e}"))
}

/// The pure check behind [`verify_id_token`].
pub fn verify_id_token_with(
    id_token: &str,
    jwks: &Value,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<Identity, String> {
    let mut parts = id_token.split('.');
    let (Some(h), Some(p), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("ID token is not a JWT".into());
    };
    let header: Value =
        serde_json::from_slice(&b64url_decode(h)?).map_err(|e| format!("ID token header: {e}"))?;
    if header["alg"].as_str() != Some("RS256") {
        return Err(format!(
            "ID token uses unsupported algorithm {}",
            header["alg"]
        ));
    }
    let kid = header["kid"].as_str();
    let keys = jwks["keys"].as_array().ok_or("JWKS has no keys")?;
    let key = keys
        .iter()
        .find(|k| k["kty"] == "RSA" && (kid.is_none() || k["kid"].as_str() == kid))
        .ok_or("no JWKS key matches the ID token")?;
    let n = b64url_decode(key["n"].as_str().ok_or("JWKS key has no n")?)?;
    let e = b64url_decode(key["e"].as_str().ok_or("JWKS key has no e")?)?;
    let signed = &id_token[..h.len() + 1 + p.len()];
    ring::signature::RsaPublicKeyComponents { n: &n, e: &e }
        .verify(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &b64url_decode(sig)?,
        )
        .map_err(|_| "ID token signature is invalid".to_string())?;

    let claims: Value =
        serde_json::from_slice(&b64url_decode(p)?).map_err(|e| format!("ID token claims: {e}"))?;
    if claims["iss"].as_str() != Some(issuer) {
        return Err(format!("ID token issuer {} is not {issuer}", claims["iss"]));
    }
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(a) => a.iter().any(|x| x.as_str() == Some(client_id)),
        _ => false,
    };
    if !aud_ok {
        return Err("ID token is for a different client".into());
    }
    // A minute of clock skew.
    if claims["exp"].as_i64().is_none_or(|exp| exp + 60 < now) {
        return Err("ID token has expired (check this machine's clock)".into());
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err("ID token nonce does not match this sign-in".into());
    }
    let subject = claims["sub"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("ID token has no subject")?
        .to_string();
    Ok(Identity {
        subject,
        email: claims["email"].as_str().unwrap_or_default().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_id_is_a_v4_uuid_urn() {
        let id = new_host_id();
        assert!(id.starts_with("urn:uuid:"), "{id}");
        let u = &id["urn:uuid:".len()..];
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert!(matches!(&u[19..20], "8" | "9" | "a" | "b"));
        assert_ne!(id, new_host_id());
    }

    fn query(url: &str) -> Vec<(String, String)> {
        url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    #[test]
    fn first_sign_in_registers_with_the_dynamic_client() {
        let pkce = Pkce::from_verifier("v");
        let url = authorize_url(&AuthorizeRequest {
            auth_base: "https://auth.openai.com/",
            client_id: "",
            host_id: "urn:uuid:x",
            redirect_uri: &redirect_uri(1455),
            pkce: &pkce,
            state: "st",
            nonce: "no",
            id_token_hint: Some("ignored-on-first"),
        });
        assert!(url.starts_with("https://auth.openai.com/api/accounts/authorize?"));
        let q = query(&url);
        let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("client_id"), Some(DYNAMIC_CLIENT_ID));
        assert_eq!(get("agent_name_hint"), Some("dcode-ai"));
        assert_eq!(get("id_token_hint"), None);
        assert_eq!(
            get("redirect_uri"),
            Some("http://127.0.0.1:1455/auth/callback")
        );
        assert_eq!(get("scope"), Some(SCOPES));
        assert_eq!(get("resource"), Some(RESOURCE));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        assert_eq!(get("code_challenge"), Some(pkce.challenge.as_str()));
        assert_eq!(get("ext_agent_host_id"), Some("urn:uuid:x"));
        assert_eq!(get("nonce"), Some("no"));
    }

    #[test]
    fn later_sign_ins_reuse_the_issued_client() {
        let pkce = Pkce::from_verifier("v");
        let url = authorize_url(&AuthorizeRequest {
            auth_base: "https://auth.openai.com",
            client_id: "cli_123",
            host_id: "urn:uuid:x",
            redirect_uri: &redirect_uri(5000),
            pkce: &pkce,
            state: "st",
            nonce: "no",
            id_token_hint: Some("idt"),
        });
        let q = query(&url);
        let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("client_id"), Some("cli_123"));
        assert_eq!(get("agent_name_hint"), None);
        assert_eq!(get("id_token_hint"), Some("idt"));
    }

    fn pairs(list: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = list
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| owned.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    #[test]
    fn callbacks_are_checked() {
        let ok = check_callback(
            pairs(&[("code", "c"), ("state", "s"), ("client_id", "cli_1")]),
            "s",
            "",
        )
        .unwrap();
        assert_eq!(
            ok,
            Callback {
                code: "c".into(),
                client_id: "cli_1".into()
            }
        );
        // First registration without an issued client: incomplete.
        assert!(check_callback(pairs(&[("code", "c"), ("state", "s")]), "s", "").is_err());
        // Re-auth may omit it.
        assert_eq!(
            check_callback(pairs(&[("code", "c"), ("state", "s")]), "s", "cli_1")
                .unwrap()
                .client_id,
            "cli_1"
        );
        // A different client is refused.
        assert!(
            check_callback(
                pairs(&[("code", "c"), ("state", "s"), ("client_id", "cli_2")]),
                "s",
                "cli_1"
            )
            .is_err()
        );
        assert!(
            check_callback(
                pairs(&[("code", "c"), ("state", "x"), ("client_id", "a")]),
                "s",
                ""
            )
            .unwrap_err()
            .contains("state")
        );
        assert!(
            check_callback(pairs(&[("error", "access_denied")]), "s", "")
                .unwrap_err()
                .contains("declined")
        );
    }

    #[test]
    fn plan_scopes_must_be_granted() {
        let mut t = Tokens {
            scope: Some(SCOPES.into()),
            ..Default::default()
        };
        assert!(t.plan_granted());
        t.scope = Some("openid profile email offline_access".into());
        assert!(!t.plan_granted());
        t.scope = None;
        assert!(t.plan_granted());
    }

    #[test]
    fn terminal_refresh_errors_ask_for_sign_in() {
        for code in ["invalid_grant", "refresh_token_reused", "token_expired"] {
            assert!(
                TokenError {
                    code: code.into(),
                    message: String::new()
                }
                .needs_sign_in()
            );
        }
        assert!(
            !TokenError {
                code: "network".into(),
                message: String::new()
            }
            .needs_sign_in()
        );
    }

    /// A fixed 2048-bit test key (PKCS#8), only for signing test tokens.
    const TEST_KEY_PKCS8_B64: &str = concat!(
        "MIIEvwIBADANBgkqhkiG9w0BAQEFAASCBKkwggSlAgEAAoIBAQCcHhsVIal/9OH6JgXnLYB8P59BMLWdamy94lL3GvP0UbNd",
        "MxE47bKyECh9aygUla3UQnmWW05reJD0Q4oYirBSOy/7ejsQCggHnNAZSAORyhKJwFQnqnwu/A1Hm/6U0lJo+AECF7i/a1yB",
        "IKWGtiHLFeDgNDKWuhBTh0uTl9S47QB0AGMB6W5+7Y2SvHO7FIL7wnrqTDttJZETNkbXGm3GMfKYdhHMEbXs8QogU/s4Q81s",
        "uXrIj450jHy1SX6jq9f/rScdgvnm+GhhCO3McUTb0fbC/BMygQVZba9s2CoFYTLjL95FbjwX993zPg7X5zop1FQ8VlNQ1o2H",
        "RFPWK/ATAgMBAAECggEATOTZMwnO+jrL+RE0VB7Jy6jskEflFEFAiTBJ6/MHGJ4LKcsG3xLYsrKZttiKN8VXhpYtW/zh/bY3",
        "M1B22sqouP/1DLiyEZ7XQKSgrOsW8v5kLhwgdx8WJnA4PD6d4IBNXe1VVcoIUaQYPnOtg9H+iBBhIB0lk67WbsXTWEFu4Zv5",
        "bvMXFd2YJb9sU17CPyzlpY6nT0dzx5PXPvJlODuD6mHX0ZH7Ww+lGZA/lPdk3Pwd82iXoGq9n+8TYFVUC9jGtl/3Eb+aL8cc",
        "ujSPWjPicRhzdguvV6d1LmhuTXlkTpuWUR/rPbUbaJgLalcyJTRaI7dvaGYJ8IUnHQmQGjcPQQKBgQDIrepTv8lLFASYG1/X",
        "KS/6OXo5NjdauaMoZtnPUqbfS4UxKBLtp9OXxnUxA3OLIDP9wlONUIrrVC3FJlJe1EXJrj9tfQNiOwKMA0YSIxlUyqyWIkA0",
        "PsPuDwbK65ccEAyVoBTusD1mg3qTUbol5sPHncgdi7zHSp9V2t0Doh32wQKBgQDHJ2+JrGZdZ4boHM/eM4ABdQG92wgAcZeZ",
        "56yLzJluu7l+p6+VBPGrENueUhKAf+oyPYxtU/ZMUbqw8uwxVOr5eJC7Vpo7eFIvtTDztZg4GhnEM8GtVbNadQFCNQzXIBDs",
        "EnPI73GUcX/ZX4HF0EYG087ukKzQ4udESCRSQVRP0wKBgQDAYlo+p6HmI+6zk6qxrn6cN/YAWwV+KHFODivJIcdwUgoCMhTT",
        "WQz0eAFpV5GxUtIE+AL5erlzGWQ3mKFm38F3s2CDKlHQHho29/x47sUeEJ6b34IFlBZpZmZwqqJW+NvXpXvrx3FVkb409Sir",
        "pSsTdyOdj5UOyW8u837mOMjZAQKBgQCKD9uyDJM2Y4PRu8+bEgbGe9AGRybH7/eSGVqz29XuPzO8CxGc9D15QwmNOwZakNLR",
        "m3uTeyZ/CBWtf+qf1GfFJIDpboMjgSkwq6LRAO4Szn1YWC0HNidNKVoDBPXu2OsCTVR5Uw1hREHGdwBnGxjAuOt21VMIyJRc",
        "8MpFP8bsQwKBgQCQIvnufIusaee9d+vsEmPAPLMyBqjjfneOTuiSSoVqYL50SKWTWVZMnNPiWUQ/V32pVRcuwg3oTncIFDLj",
        "fG8QlEeni+xg6fGN3AvbOTyke89/xO7adHQqTmGcrn7Hh41V+jSLR83ve/Q53U0PYNnCRKjP9LY1c6iZ5M2fTp+TKA==",
    );

    const TEST_KEY_N: &str = concat!(
        "nB4bFSGpf_Th-iYF5y2AfD-fQTC1nWpsveJS9xrz9FGzXTMROO2yshAofWsoFJWt1EJ5lltOa3iQ9EOKGIqwUjsv-3o7EAoIB5zQ",
        "GUgDkcoSicBUJ6p8LvwNR5v-lNJSaPgBAhe4v2tcgSClhrYhyxXg4DQylroQU4dLk5fUuO0AdABjAelufu2NkrxzuxSC-8J66kw7",
        "bSWREzZG1xptxjHymHYRzBG17PEKIFP7OEPNbLl6yI-OdIx8tUl-o6vX_60nHYL55vhoYQjtzHFE29H2wvwTMoEFWW2vbNgqBWEy",
        "4y_eRW48F_fd8z4O1-c6KdRUPFZTUNaNh0RT1ivwEw"
    );

    #[test]
    fn id_tokens_are_verified() {
        use base64::Engine;
        use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
        let der = base64::engine::general_purpose::STANDARD
            .decode(TEST_KEY_PKCS8_B64)
            .unwrap();
        let kp = RsaKeyPair::from_pkcs8(&der).unwrap();
        let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
        // The test key's public half (modulus from `openssl rsa -modulus`).
        let n = TEST_KEY_N;
        let e = "AQAB";
        let jwks = json!({"keys": [{"kty": "RSA", "kid": "k1", "n": n, "e": e}]});
        let sign = |claims: Value| {
            let h = b64(br#"{"alg":"RS256","kid":"k1"}"#);
            let p = b64(claims.to_string().as_bytes());
            let msg = format!("{h}.{p}");
            let mut sig = vec![0u8; kp.public().modulus_len()];
            kp.sign(
                &RSA_PKCS1_SHA256,
                &ring::rand::SystemRandom::new(),
                msg.as_bytes(),
                &mut sig,
            )
            .unwrap();
            format!("{msg}.{}", b64(&sig))
        };
        let iss = "https://auth.openai.com";
        let good = json!({"iss": iss, "aud": "cli_1", "exp": 2000, "nonce": "no",
                          "sub": "user-1", "email": "a@b.c"});
        let id =
            verify_id_token_with(&sign(good.clone()), &jwks, iss, "cli_1", "no", 1000).unwrap();
        assert_eq!(id.subject, "user-1");
        assert_eq!(id.email, "a@b.c");

        let check =
            |claims: Value| verify_id_token_with(&sign(claims), &jwks, iss, "cli_1", "no", 1000);
        let mut c = good.clone();
        c["aud"] = json!("other");
        assert!(check(c).unwrap_err().contains("different client"));
        let mut c = good.clone();
        c["nonce"] = json!("x");
        assert!(check(c).unwrap_err().contains("nonce"));
        let mut c = good.clone();
        c["exp"] = json!(10);
        assert!(check(c).unwrap_err().contains("expired"));
        let mut c = good.clone();
        c["iss"] = json!("https://evil");
        assert!(check(c).unwrap_err().contains("issuer"));

        // A tampered payload fails the signature.
        let t = sign(good);
        let mut parts: Vec<&str> = t.split('.').collect();
        let forged = b64(
            json!({"iss": iss, "aud": "cli_1", "exp": 2000, "nonce": "no", "sub": "admin"})
                .to_string()
                .as_bytes(),
        );
        parts[1] = &forged;
        assert!(
            verify_id_token_with(&parts.join("."), &jwks, iss, "cli_1", "no", 1000)
                .unwrap_err()
                .contains("signature")
        );
    }
}
