//! Gemini on Google Cloud Vertex AI, through Vertex's OpenAI-compatible
//! chat endpoint (tools and streaming supported there).
//!
//! Sign-in is Google's own: `gcloud auth application-default login`.
//! dcode-ai asks `gcloud` for a short-lived access token (they live an hour)
//! and keeps it in memory only — nothing is written to `~/.dcode-ai`. It
//! never uses another product's OAuth client (not Antigravity's, not Gemini
//! CLI's).

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dcode_ai_common::config::{DcodeAiConfig, GoogleConfig, ProviderKind, vertex_model_id};
use dcode_ai_common::message::Message;
use dcode_ai_common::provider_runtime::windows_compat_command_tokio;
use dcode_ai_common::tool::ToolDefinition;

use super::openai_compat::{openai_request_body, spawn_openai_stream};
use super::{Provider, ProviderCapabilities, ProviderError, StreamChunk};

/// Env var with a ready access token (CI, tests); skips `gcloud`.
pub const TOKEN_ENV: &str = "DCODE_AI_GOOGLE_ACCESS_TOKEN";

/// How long a token from `gcloud` is reused (they live 60 minutes).
const TOKEN_REUSE: Duration = Duration::from_secs(50 * 60);

/// Gemini models offered in `/models` (Vertex has no documented list
/// endpoint for its OpenAI-compatible API; any other id can be typed).
pub const GEMINI_MODELS: [&str; 4] = [
    "google/gemini-3.5-flash",
    "google/gemini-3-pro-preview",
    "google/gemini-2.5-pro",
    "google/gemini-2.5-flash",
];

pub const GCLOUD_INSTALL_HINT: &str = "Google sign-in needs the Google Cloud CLI (`gcloud`): https://cloud.google.com/sdk/docs/install";

pub struct GoogleProvider {
    config: GoogleConfig,
    client: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
    project: tokio::sync::OnceCell<String>,
}

/// Run `gcloud <args>` and return its trimmed stdout.
async fn gcloud(args: &[&str]) -> Result<String, ProviderError> {
    let out = windows_compat_command_tokio("gcloud")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ProviderError::AuthError(GCLOUD_INSTALL_HINT.into())
            } else {
                ProviderError::AuthError(format!("couldn't run gcloud: {e}"))
            }
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(ProviderError::AuthError(explain_gcloud_error(&err)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// What a failed `gcloud` call means for the user.
fn explain_gcloud_error(stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("application-default login")
        || lower.contains("could not automatically determine credentials")
        || lower.contains("reauthentication")
        || lower.contains("refresh")
    {
        "not signed in to Google — run `dcode-ai login google`".into()
    } else if stderr.is_empty() {
        "gcloud failed — run `dcode-ai login google`".into()
    } else {
        format!(
            "gcloud: {} — run `dcode-ai login google`",
            stderr.lines().last().unwrap_or(stderr)
        )
    }
}

/// An access token from the env or `gcloud` (Application Default Credentials).
pub async fn fetch_access_token() -> Result<String, ProviderError> {
    if let Ok(t) = std::env::var(TOKEN_ENV) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let token = gcloud(&["auth", "application-default", "print-access-token"]).await?;
    if token.is_empty() {
        return Err(ProviderError::AuthError(
            "gcloud gave no access token — run `dcode-ai login google`".into(),
        ));
    }
    Ok(token)
}

/// The project to bill: config / `GOOGLE_CLOUD_PROJECT`, else gcloud's own.
pub async fn resolve_project(config: &GoogleConfig) -> Result<String, ProviderError> {
    if let Some(p) = config.configured_project() {
        return Ok(p);
    }
    let p = gcloud(&["config", "get-value", "project"])
        .await
        .unwrap_or_default();
    let p = p.lines().last().unwrap_or("").trim().to_string();
    if p.is_empty() || p == "(unset)" {
        return Err(ProviderError::Configuration(
            "no Google Cloud project — `dcode-ai login google` asks for one, or set [provider.google] project".into(),
        ));
    }
    Ok(p)
}

/// Whether `gcloud` is installed (quick; for the sign-in picker).
pub async fn gcloud_installed() -> bool {
    windows_compat_command_tokio("gcloud")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

/// What Vertex's common refusals mean.
fn explain(status: reqwest::StatusCode, body: &str, model: &str, project: &str) -> ProviderError {
    let lower = body.to_ascii_lowercase();
    match status.as_u16() {
        401 => ProviderError::AuthError(
            "Google sign-in expired or missing — run `dcode-ai login google`".into(),
        ),
        403 if lower.contains("has not been used") || lower.contains("is disabled") => {
            ProviderError::Configuration(format!(
                "the Vertex AI API is off in project `{project}` — `gcloud services enable aiplatform.googleapis.com --project {project}`"
            ))
        }
        403 => ProviderError::AuthError(format!(
            "no access to Vertex AI in project `{project}` — your account needs the \"Vertex AI User\" role there"
        )),
        404 => ProviderError::ModelNotFound(format!(
            "`{model}` isn't available in project `{project}` (location may matter: [provider.google] location)"
        )),
        _ => super::openai_compat::map_provider_error(status, body.to_string()),
    }
}

impl GoogleProvider {
    pub fn from_config(config: &DcodeAiConfig) -> Result<Self, ProviderError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60 * 30))
            .build()
            .map_err(|e| {
                ProviderError::Configuration(format!("failed to build HTTP client: {e}"))
            })?;
        Ok(Self {
            config: config.provider.google.clone(),
            client,
            token: Mutex::new(None),
            project: tokio::sync::OnceCell::new(),
        })
    }

    async fn token(&self, fresh: bool) -> Result<String, ProviderError> {
        if !fresh
            && let Some((t, at)) = self.token.lock().ok().and_then(|g| g.clone())
            && at.elapsed() < TOKEN_REUSE
        {
            return Ok(t);
        }
        let t = fetch_access_token().await?;
        if let Ok(mut g) = self.token.lock() {
            *g = Some((t.clone(), Instant::now()));
        }
        Ok(t)
    }

    async fn project(&self) -> Result<&String, ProviderError> {
        self.project
            .get_or_try_init(|| resolve_project(&self.config))
            .await
    }

    async fn send(
        &self,
        url: &str,
        body: &serde_json::Value,
        fresh_token: bool,
    ) -> Result<reqwest::Response, ProviderError> {
        let token = self.token(fresh_token).await?;
        self.client
            .post(url)
            .bearer_auth(token)
            .json(body)
            .send()
            .await
            .map_err(ProviderError::from_reqwest_send)
    }
}

#[async_trait::async_trait]
impl Provider for GoogleProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        let m = self.config.model.to_ascii_lowercase();
        ProviderCapabilities {
            supports_thinking_stream: false,
            supports_native_images: dcode_ai_common::model_caps::model_accepts_native_images(
                ProviderKind::Google,
                &m,
            ),
            supports_video: false,
        }
    }

    async fn chat(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        model: &str,
        workspace_root: &Path,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, ProviderError> {
        let project = self.project().await?.clone();
        let asked = if model.trim().is_empty() {
            self.config.model.as_str()
        } else {
            model
        };
        let model = vertex_model_id(asked);
        let body = openai_request_body(
            messages,
            tools,
            &model,
            self.config.max_tokens,
            self.config.temperature,
            workspace_root,
        )?;
        let url = format!("{}/chat/completions", self.config.endpoint_base(&project));
        let mut resp = self.send(&url, &body, false).await?;
        // A token revoked or expired early: ask gcloud once more.
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            resp = self.send(&url, &body, true).await?;
        }
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(explain(status, &text, &model, &project));
        }
        Ok(spawn_openai_stream(resp, "google"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_get_the_publisher_prefix() {
        assert_eq!(vertex_model_id("gemini-2.5-pro"), "google/gemini-2.5-pro");
        assert_eq!(
            vertex_model_id("google/gemini-3.5-flash"),
            "google/gemini-3.5-flash"
        );
        assert_eq!(
            vertex_model_id("google:gemini-2.5-flash"),
            "google/gemini-2.5-flash"
        );
        assert_eq!(vertex_model_id(""), "google/gemini-3.5-flash");
    }

    #[test]
    fn endpoint_uses_project_and_location() {
        let mut c = GoogleConfig::default();
        assert_eq!(
            c.endpoint_base("p1"),
            "https://aiplatform.googleapis.com/v1/projects/p1/locations/global/endpoints/openapi"
        );
        c.location = "us-central1".into();
        assert_eq!(
            c.endpoint_base("p1"),
            "https://us-central1-aiplatform.googleapis.com/v1/projects/p1/locations/us-central1/endpoints/openapi"
        );
    }

    #[test]
    fn refusals_say_what_to_do() {
        let e = explain(reqwest::StatusCode::UNAUTHORIZED, "", "m", "p");
        assert!(e.to_string().contains("dcode-ai login google"), "{e}");
        let e = explain(
            reqwest::StatusCode::FORBIDDEN,
            "Vertex AI API has not been used in project p before or it is disabled",
            "m",
            "p",
        );
        assert!(e.to_string().contains("services enable aiplatform"), "{e}");
        let e = explain(reqwest::StatusCode::FORBIDDEN, "denied", "m", "p");
        assert!(e.to_string().contains("Vertex AI User"), "{e}");
        assert!(
            explain_gcloud_error("ERROR: ... run gcloud auth application-default login")
                .contains("login google")
        );
    }

    /// A mock Vertex endpoint: checks the path, bearer token and model id.
    #[tokio::test]
    async fn chats_through_the_openai_compatible_endpoint() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!(
            "http://{}/v1/projects/p1/locations/global/endpoints/openapi",
            listener.local_addr().unwrap()
        );
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 65536];
            let n = s.read(&mut buf).await.unwrap_or(0);
            *seen2.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = "data: {\"choices\":[{\"delta\":{\"content\":\"hi from gemini\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        });
        let mut cfg = DcodeAiConfig::default();
        cfg.provider.google.base_url = base;
        cfg.provider.google.project = "p1".into();
        let p = GoogleProvider::from_config(&cfg).unwrap();
        // A token set directly (what TOKEN_ENV does) so no gcloud is needed.
        *p.token.lock().unwrap() = Some(("tok-123".into(), Instant::now()));
        let mut rx = p
            .chat(
                &[Message::user("hi")],
                &[],
                "gemini-2.5-pro",
                Path::new("."),
            )
            .await
            .unwrap();
        let mut text = String::new();
        while let Some(c) = rx.recv().await {
            if let StreamChunk::TextDelta(t) = c {
                text.push_str(&t);
            }
        }
        assert_eq!(text, "hi from gemini");
        let req = seen.lock().unwrap().clone();
        assert!(
            req.starts_with(
                "POST /v1/projects/p1/locations/global/endpoints/openapi/chat/completions"
            ),
            "{req}"
        );
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer tok-123"),
            "{req}"
        );
        assert!(req.contains("\"model\":\"google/gemini-2.5-pro\""), "{req}");
    }
}
