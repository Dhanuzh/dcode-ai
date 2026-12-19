use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Sign-ins dcode-ai stores itself. Claude sign-in lives in Claude Code
/// (`claude auth login`) or the `ant` CLI, not here. Entries written by
/// providers that were removed are ignored on load and dropped on save.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthStore {
    /// Legacy minted Anthropic API key (pre-OAuth). Still honored by the
    /// Messages-API backend when `ant` is not installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic: Option<ProviderAuth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copilot: Option<CopilotAuth>,
    /// ChatGPT plan sign-in for Codex models ("Sign in with ChatGPT").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex: Option<CodexAuth>,
    /// The key OpenRouter issued at browser sign-in (OAuth PKCE). Older
    /// files may hold another shape under this name: those load as `None`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_openrouter"
    )]
    pub openrouter: Option<OpenRouterAuth>,
    /// Last provider selected by successful login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_provider: Option<LoggedProvider>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoggedProvider {
    Anthropic,
    Copilot,
    /// A model on this machine (Ollama / LM Studio).
    Local,
    /// OpenAI models on the user's ChatGPT plan.
    Codex,
    /// Many providers' models through one OpenRouter sign-in.
    #[serde(rename = "openrouter")]
    OpenRouter,
    /// A provider that is no longer supported.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAuth {
    pub token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// "Sign in with ChatGPT" registration and tokens. `host_id` and
/// `client_id` outlive sign-out: OpenAI binds the issued client to this
/// user and host, and asks apps to reuse both.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CodexAuth {
    /// Stable `ext_agent_host_id` for this machine (`urn:uuid:…`).
    pub host_id: String,
    /// Client id OpenAI issued at first registration (empty before).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Kept for re-authorization (`id_token_hint`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    /// Unix seconds when the access token expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Validated ID-token subject (the account this registration belongs to).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub email: String,
}

impl CodexAuth {
    /// Tokens present (a refresh token is what keeps the sign-in alive).
    pub fn signed_in(&self) -> bool {
        self.refresh_token.as_deref().is_some_and(|t| !t.is_empty())
            || self.access_token.as_deref().is_some_and(|t| !t.is_empty())
    }
}

/// OpenRouter browser sign-in: the API key it issued for dcode-ai. It lasts
/// until the user revokes it at https://openrouter.ai/settings/keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRouterAuth {
    pub api_key: String,
    /// Unix seconds of the sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
}

impl OpenRouterAuth {
    pub fn signed_in(&self) -> bool {
        !self.api_key.trim().is_empty()
    }
}

fn lenient_openrouter<'de, D>(d: D) -> Result<Option<OpenRouterAuth>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopilotAuth {
    pub github_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copilot_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copilot_expires_at: Option<i64>,
}

impl AuthStore {
    pub fn load() -> anyhow::Result<Self> {
        let path = auth_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        // Files written before 1.0.49 could be readable by other users.
        lock_down(&path);
        let raw = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Writes the sign-in tokens readable only by you (0600 from the moment
    /// the file exists, then renamed into place).
    pub fn save(&self) -> anyhow::Result<()> {
        save_to(&auth_path(), self)
    }

    pub fn any_auth_present(&self) -> bool {
        self.anthropic.is_some()
            || self.copilot.is_some()
            || self.codex.as_ref().is_some_and(CodexAuth::signed_in)
    }
}

fn save_to(path: &std::path::Path, store: &AuthStore) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let raw = serde_json::to_string_pretty(store)?;
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    {
        use std::io::Write as _;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(raw.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    lock_down(path);
    Ok(())
}

/// Owner-only (Unix); a no-op elsewhere.
fn lock_down(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path)
            && meta.permissions().mode() & 0o077 != 0
        {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub fn auth_path() -> PathBuf {
    crate::config::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".dcode-ai")
        .join("auth.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_auth_file_with_removed_providers_still_loads() {
        let store: AuthStore = serde_json::from_str(
            r#"{
                "copilot": {"github_token": "gho_x"},
                "antigravity": {"access_token": "a", "refresh_token": "r", "project_id": "p"},
                "openai_oauth": {"access_token": "a", "refresh_token": "r"},
                "google": {"project": "p"},
                "openrouter": {"token": "old-shape"},
                "preferred_provider": "antigravity"
            }"#,
        )
        .expect("legacy auth.json");
        assert_eq!(store.copilot.expect("copilot kept").github_token, "gho_x");
        assert!(store.codex.is_none());
        assert!(
            store.openrouter.is_none(),
            "an old openrouter entry is dropped"
        );
        assert!(matches!(
            store.preferred_provider,
            Some(LoggedProvider::Other)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn auth_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        save_to(&path, &AuthStore::default()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "auth.json must be 0600");
        // An older, world-readable file is tightened.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        lock_down(&path);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn openrouter_sign_in_round_trips() {
        let store: AuthStore = serde_json::from_str(
            r#"{"openrouter": {"api_key": "sk-or-v1-abc", "created_at": 1}, "preferred_provider": "openrouter"}"#,
        )
        .expect("auth.json");
        assert!(store.openrouter.as_ref().is_some_and(|o| o.signed_in()));
        assert!(matches!(
            store.preferred_provider,
            Some(LoggedProvider::OpenRouter)
        ));
        let back = serde_json::to_string(&store).unwrap();
        assert!(back.contains("\"openrouter\":{\"api_key\""), "{back}");
    }
}
