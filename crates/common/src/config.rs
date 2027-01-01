use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};

/// Top-level configuration, merged from global, workspace, env, and CLI sources.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DcodeAiConfig {
    pub provider: ProviderConfig,
    pub model: ModelConfig,
    pub permissions: PermissionConfig,
    pub session: SessionConfig,
    pub harness: HarnessConfig,
    pub mcp: McpConfig,
    pub memory: MemoryConfig,
    pub hooks: HookConfig,
    pub web: WebConfig,
    /// CLI/TUI preferences (e.g. external editor).
    #[serde(default)]
    pub ui: UiConfig,
    /// OpenTelemetry export (`[telemetry]`). Off unless an endpoint is set.
    #[serde(default, skip_serializing_if = "TelemetryConfig::is_off")]
    pub telemetry: TelemetryConfig,
    /// `[network]`: read from the user's own config only.
    #[serde(default, skip_serializing_if = "NetworkConfig::is_default")]
    pub network: NetworkConfig,
}

/// `[network]`: company networks. Trusting a certificate lets its owner read
/// the traffic, so a project's own files can't set this.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkConfig {
    /// PEM file with certificates to trust besides the system's (`~/` works).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bundle: Option<PathBuf>,
}

/// The extra certificates to trust, and who named them.
#[derive(Debug, Clone, PartialEq)]
pub struct CaBundle {
    pub path: PathBuf,
    /// `DCODE_AI_CA_BUNDLE`, `[network] ca_bundle` or `NODE_EXTRA_CA_CERTS`.
    pub named_by: &'static str,
    /// Set for dcode-ai itself: a file that can't be used is an error, not
    /// a warning.
    pub required: bool,
}

impl NetworkConfig {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// `DCODE_AI_CA_BUNDLE`, the config, then `NODE_EXTRA_CA_CERTS`.
    pub fn ca(&self) -> Option<CaBundle> {
        self.ca_from(|k| env::var_os(k).filter(|v| !v.is_empty()))
    }

    fn ca_from(&self, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<CaBundle> {
        let of = |path: PathBuf, named_by, required| CaBundle {
            path: match path.strip_prefix("~") {
                Ok(rest) => home_dir().map(|h| h.join(rest)).unwrap_or(path.clone()),
                Err(_) => path,
            },
            named_by,
            required,
        };
        if let Some(p) = var("DCODE_AI_CA_BUNDLE") {
            return Some(of(p.into(), "DCODE_AI_CA_BUNDLE", true));
        }
        if let Some(p) = self
            .ca_bundle
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Some(of(p.clone(), "[network] ca_bundle", true));
        }
        var("NODE_EXTRA_CA_CERTS").map(|p| of(p.into(), "NODE_EXTRA_CA_CERTS", false))
    }
}

/// `[telemetry]`: send each turn as an OTLP trace span plus token and cost
/// metrics to a collector (OTLP/HTTP, JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TelemetryConfig {
    /// Collector base URL, e.g. `http://localhost:4318` (`/v1/traces` and
    /// `/v1/metrics` are added). `OTEL_EXPORTER_OTLP_ENDPOINT` is used when
    /// this is `"env"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_endpoint: Option<String>,
    /// Extra request headers (auth). `OTEL_EXPORTER_OTLP_HEADERS`
    /// (`k=v,k2=v2`) adds to them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub otlp_headers: BTreeMap<String, String>,
    /// Send prompts' first words as a span attribute (off: only sizes,
    /// models, tokens and cost leave the machine).
    #[serde(default)]
    pub include_prompts: bool,
}

impl TelemetryConfig {
    pub fn is_off(&self) -> bool {
        self == &Self::default()
    }

    /// The collector base URL, if export is on.
    pub fn endpoint(&self) -> Option<String> {
        let e = self.otlp_endpoint.as_deref()?.trim();
        let e = if e == "env" {
            std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok()?
        } else {
            e.to_string()
        };
        let e = e.trim().trim_end_matches('/').to_string();
        (!e.is_empty()).then_some(e)
    }

    /// Configured headers plus `OTEL_EXPORTER_OTLP_HEADERS`.
    pub fn headers(&self) -> BTreeMap<String, String> {
        let mut h = self.otlp_headers.clone();
        if let Ok(env) = std::env::var("OTEL_EXPORTER_OTLP_HEADERS") {
            for pair in env.split(',') {
                if let Some((k, v)) = pair.split_once('=') {
                    h.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
        h
    }
}

impl DcodeAiConfig {
    /// See [`per_token_billing`].
    pub fn bills_per_token(&self) -> bool {
        matches!(self.provider.default, ProviderKind::Anthropic)
            && self.provider.anthropic.backend == AnthropicBackend::Api
    }

    /// Load config from defaults, global file, workspace file, and environment.
    pub fn load() -> Result<Self, ConfigError> {
        let workspace_root = env::current_dir().map_err(|source| ConfigError::Io {
            action: "read current directory",
            path: PathBuf::from("."),
            source,
        })?;
        Self::load_for_workspace(&workspace_root)
    }

    /// Load config for an explicit workspace root.
    ///
    /// Layer order (later layers win):
    ///   1. Built-in defaults
    ///   2. Global user config  (`~/.dcode-ai/config.toml`)
    ///   3. Project config      (`.dcode.toml` in workspace root — commit to git)
    ///   4. Local override      (`.dcode-ai/config.local.toml` — gitignored, personal)
    ///   5. Environment variables
    ///   6. This run's `--set key=value` and `--private`
    pub fn load_for_workspace(workspace_root: &Path) -> Result<Self, ConfigError> {
        let mut config = Self::load_saved(workspace_root)?;
        for partial in RUN_SETTINGS.get().into_iter().flatten() {
            config.merge(partial.clone());
        }
        if let Some(dir) = crate::private_run::dir() {
            config.make_private(dir);
        }
        Ok(config)
    }

    /// Nothing of the session stays: its files go to `dir` (removed at the
    /// end), and no other record of it is written.
    fn make_private(&mut self, dir: &Path) {
        self.session.private = true;
        self.session.history_dir = dir.join("sessions");
        self.session.last_session_file = dir.join("last-session");
        // It ends with its terminal.
        self.session.keep_running = false;
        self.session.peer_messages = false;
        self.memory.auto = false;
        self.memory.auto_compact_on_finish = false;
        self.telemetry.otlp_endpoint = None;
    }

    /// Change the workspace-local file: the settings in force here without
    /// this run's own, plus `f`'s change.
    pub fn update_workspace(
        workspace_root: &Path,
        f: impl FnOnce(&mut Self),
    ) -> Result<(), ConfigError> {
        let mut config = Self::load_saved(workspace_root)?;
        f(&mut config);
        config.save_workspace_file(workspace_root)
    }

    /// The settings from files and the environment.
    fn load_saved(workspace_root: &Path) -> Result<Self, ConfigError> {
        let mut config = Self::default();

        if let Some(path) = global_config_path()
            && path.exists()
        {
            let mut partial = load_partial(&path)?;
            upgrade_saved_model(&mut partial);
            config.merge(partial);
        }

        // Project-level config: `.dcode.toml` at workspace root.
        // Intended to be committed to git so teammates share the same defaults.
        // A folder you refused to trust keeps its harmless settings only.
        let trusted = crate::trust::folder_settings_allowed(workspace_root);
        let load_folder_file = |path: &Path| {
            let mut partial = if trusted {
                load_partial(path)
            } else {
                load_partial_untrusted(path)
            }?;
            if partial.network.take().is_some() {
                tracing::warn!(
                    "{}: [network] is ignored here; set it in ~/.dcode-ai/config.toml",
                    path.display()
                );
            }
            Ok::<_, ConfigError>(partial)
        };
        let project_path = project_config_path(workspace_root);
        if project_path.exists() {
            let partial = load_folder_file(&project_path)?;
            config.merge(partial);
        }

        let local_path = workspace_config_path(workspace_root);
        if local_path.exists() {
            let mut partial = load_folder_file(&local_path)?;
            upgrade_saved_model(&mut partial);
            config.merge(partial);
        }

        if trusted {
            config.add_mcp_json_servers(workspace_root);
        } else {
            for server in
                crate::mcp_json::load_scope(crate::mcp_json::McpScope::User, workspace_root)
            {
                config.add_mcp_server_if_new(server);
            }
        }
        config.add_plugin_contributions(&crate::plugins::enabled_plugins());
        // Claude Code's settings files: the user's always, the folder's
        // only when it is trusted (its hooks run commands).
        config.hooks.extend(crate::plugins::claude_settings_hooks(
            home_dir().as_deref(),
            trusted.then_some(workspace_root),
        ));
        config.apply_disabled_mcp(&crate::folders::disabled_mcp(workspace_root));
        for path in PolicyRules::paths(workspace_root) {
            if !trusted && path.starts_with(workspace_root) {
                continue;
            }
            config.permissions.policy.load_file(&path)?;
        }
        config.apply_env();
        Ok(config)
    }

    /// Append servers from `.mcp.json` files (local > project > user). A
    /// server already declared in TOML keeps its TOML definition.
    pub fn add_mcp_json_servers(&mut self, workspace_root: &Path) {
        for scope in crate::mcp_json::McpScope::ALL {
            for server in crate::mcp_json::load_scope(scope, workspace_root) {
                self.add_mcp_server_if_new(server);
            }
        }
    }

    /// MCP servers and hooks from enabled plugins.
    pub fn add_plugin_contributions(&mut self, plugins: &[crate::plugins::Plugin]) {
        for plugin in plugins {
            for server in plugin.mcp_servers() {
                self.add_mcp_server_if_new(server);
            }
            self.hooks.extend(plugin.hooks());
        }
    }

    /// Turn off the servers switched off in `/mcp` for this folder.
    pub fn apply_disabled_mcp(&mut self, names: &[String]) {
        for server in &mut self.mcp.servers {
            if names.contains(&server.name) {
                server.enabled = false;
            }
        }
    }

    /// Add `server` unless one with the same name is already configured.
    pub fn add_mcp_server_if_new(&mut self, server: McpServerConfig) {
        if !self.mcp.servers.iter().any(|s| s.name == server.name) {
            self.mcp.servers.push(server);
        }
    }

    /// Load only the persisted global config file layered over defaults.
    pub fn load_global_file() -> Result<Self, ConfigError> {
        let mut config = Self::default();
        if let Some(path) = global_config_path()
            && path.exists()
        {
            let mut partial = load_partial(&path)?;
            upgrade_saved_model(&mut partial);
            config.merge(partial);
        }
        Ok(config)
    }

    /// Load only the persisted workspace-local config layered over defaults.
    pub fn load_workspace_file(workspace_root: &Path) -> Result<Self, ConfigError> {
        let mut config = Self::default();
        let local_path = workspace_config_path(workspace_root);
        if local_path.exists() {
            let mut partial = load_partial(&local_path)?;
            upgrade_saved_model(&mut partial);
            config.merge(partial);
        }
        Ok(config)
    }

    /// Change only the user's global config file — never the merged session
    /// config, which also holds workspace settings and command-line flags.
    /// A file that can't be read or parsed is left alone (an error), so a
    /// bad read can't reset it to defaults.
    pub fn update_global(f: impl FnOnce(&mut Self)) -> Result<(), ConfigError> {
        let mut global = Self::load_global_file()?;
        f(&mut global);
        global.save_global()
    }

    /// Save the full config as the user's global defaults.
    pub fn save_global(&self) -> Result<(), ConfigError> {
        let path = global_config_path().ok_or(ConfigError::NoHomeDir)?;
        save_config_to_path(self, &path)
    }

    /// Save the full config as the workspace-local override file.
    pub fn save_workspace_file(&self, workspace_root: &Path) -> Result<(), ConfigError> {
        let path = workspace_config_path(workspace_root);
        save_config_to_path(self, &path)
    }

    /// Remove the workspace-local config file, if present.
    pub fn clear_workspace_file(workspace_root: &Path) -> Result<(), ConfigError> {
        let path = workspace_config_path(workspace_root);
        if !path.exists() {
            return Ok(());
        }
        std::fs::remove_file(&path).map_err(|source| ConfigError::Io {
            action: "remove config file",
            path,
            source,
        })
    }

    fn merge(&mut self, partial: PartialDcodeAiConfig) {
        let provider_changed = partial.provider.is_some();
        let explicit_model_override = partial
            .model
            .as_ref()
            .and_then(|model| model.default_model.as_ref())
            .is_some();
        if let Some(provider) = partial.provider {
            self.provider.merge(provider);
        }

        if let Some(model) = partial.model {
            self.model.merge(model);
        }

        if let Some(permissions) = partial.permissions {
            self.permissions.merge(permissions);
        }

        if let Some(session) = partial.session {
            self.session.merge(session);
        }
        if let Some(harness) = partial.harness {
            self.harness.merge(harness);
        }
        if let Some(mcp) = partial.mcp {
            self.mcp.merge(mcp);
        }
        if let Some(memory) = partial.memory {
            self.memory.merge(memory);
        }
        if let Some(hooks) = partial.hooks {
            self.hooks.merge(hooks);
        }
        if let Some(web) = partial.web {
            self.web.merge(web);
        }
        if let Some(ui) = partial.ui {
            self.ui.merge(ui);
        }
        if let Some(t) = partial.telemetry {
            if t.otlp_endpoint.is_some() {
                self.telemetry.otlp_endpoint = t.otlp_endpoint;
            }
            self.telemetry.otlp_headers.extend(t.otlp_headers);
            self.telemetry.include_prompts |= t.include_prompts;
        }
        if let Some(n) = partial.network
            && n.ca_bundle.is_some()
        {
            self.network = n;
        }

        if explicit_model_override {
            self.provider
                .set_model_for_default(self.model.default_model.clone());
        }

        if provider_changed || explicit_model_override {
            self.sync_default_model_from_provider();
        }
    }

    fn apply_env(&mut self) {
        if let Ok(provider) = env::var("DCODE_AI_DEFAULT_PROVIDER") {
            match ProviderKind::from_cli_name(&provider) {
                Some(kind) => {
                    self.provider.default = kind;
                    self.sync_default_model_from_provider();
                }
                None => tracing::warn!("DCODE_AI_DEFAULT_PROVIDER=`{provider}` is not supported"),
            }
        }

        if let Ok(model) = env::var("DCODE_AI_MODEL") {
            self.apply_model_override(&model);
        }

        if let Ok(api_key) = env::var("ANTHROPIC_API_KEY") {
            self.provider.anthropic.api_key = Some(api_key);
        }

        if let Ok(base_url) = env::var("ANTHROPIC_BASE_URL") {
            self.provider.anthropic.base_url = base_url;
        }

        if let Ok(model) = env::var("ANTHROPIC_MODEL") {
            self.provider.anthropic.model = migrate_claude_model_id(&model);
        }

        // Where sessions are saved (scheduled runs in a worktree save theirs
        // with the project's).
        if let Ok(dir) = env::var("DCODE_AI_HISTORY_DIR")
            && !dir.is_empty()
        {
            self.session.history_dir = PathBuf::from(dir);
        }

        if let Ok(memory_path) = env::var("DCODE_AI_MEMORY_PATH") {
            self.memory.file_path = PathBuf::from(memory_path);
        }

        if let Ok(timeout_secs) = env::var("DCODE_AI_WEB_TIMEOUT_SECS")
            && let Ok(timeout_secs) = timeout_secs.parse()
        {
            self.web.timeout_secs = timeout_secs;
        }

        if let Ok(max_fetch_chars) = env::var("DCODE_AI_WEB_MAX_FETCH_CHARS")
            && let Ok(max_fetch_chars) = max_fetch_chars.parse()
        {
            self.web.max_fetch_chars = max_fetch_chars;
        }

        self.sync_default_model_from_provider();
    }

    pub fn apply_model_override(&mut self, raw_model: &str) {
        let resolved = migrate_claude_model_id(&self.model.resolve_alias(raw_model));
        self.provider.set_model_for_default(resolved);
        self.sync_default_model_from_provider();
    }

    /// Switch the default LLM provider and keep `default_model` aligned with that provider's model field.
    pub fn set_default_provider(&mut self, provider: ProviderKind) {
        self.provider.default = provider;
        self.sync_default_model_from_provider();
    }

    /// Set the API key stored in config for a provider (workspace save may persist it).
    pub fn set_provider_api_key(&mut self, provider: ProviderKind, key: impl Into<String>) {
        match provider {
            ProviderKind::Anthropic => self.provider.anthropic.api_key = Some(key.into()),
            // Copilot authenticates with a GitHub login, not a stored key;
            // local models need none; Codex and OpenRouter sign in (OAuth).
            ProviderKind::Copilot
            | ProviderKind::Local
            | ProviderKind::Codex
            | ProviderKind::OpenRouter => {}
        }
    }

    /// Editor command: `DCODE_AI_EDITOR`, then `[ui].editor`, then `EDITOR`, then `vim`.
    pub fn effective_editor_command(&self) -> String {
        if let Ok(v) = env::var("DCODE_AI_EDITOR") {
            let t = v.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        if let Some(ref e) = self.ui.editor {
            let t = e.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        env::var("EDITOR")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "vim".to_string())
    }

    pub fn sync_default_model_from_provider(&mut self) {
        self.model.default_model = self.provider.active_model().to_string();
    }

    /// Returns `true` if the first-run onboarding gate should be shown.
    /// Triggers when: onboarding not completed OR all API keys have been removed.
    pub fn needs_onboarding(&self) -> bool {
        !self.ui.onboarding_completed || !self.provider.any_api_key_present()
    }
}

/// User interface preferences persisted in config.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    /// Shell command to launch the external editor (e.g. `vim` or `code --wait`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    /// Theme name (future: "default", "tokyonight", etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Hide hint text in the composer area.
    #[serde(default)]
    pub hide_tips: bool,
    /// Vim keys in the prompt (`/vim`): Esc → NORMAL, `i` → INSERT.
    #[serde(default)]
    pub vim_mode: bool,
    /// Suppress transient startup notices (MCP server starting/ready and the
    /// "[permissions] startup approval granted" line). Defaults to hidden; the
    /// `/quiet` command toggles it. Failures are always shown regardless.
    #[serde(default = "default_quiet_startup")]
    pub quiet_startup: bool,
    /// Install new releases in the background (takes effect on the next
    /// start). `DCODE_AI_AUTO_UPDATE=0` also turns it off.
    #[serde(default = "default_true")]
    pub auto_update: bool,
    /// Lines per scroll event (default 3).
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: u16,
    /// No longer used by the normal view, which always leaves the mouse to
    /// the terminal (its scrollback holds the conversation); kept so older
    /// configs still load. The dashboard and overlays always capture the
    /// mouse.
    #[serde(default = "default_mouse_capture", skip_serializing_if = "is_false")]
    pub mouse_capture: bool,
    /// Show line numbers for fenced code blocks in assistant markdown output.
    #[serde(default)]
    pub code_line_numbers: bool,
    /// Whether the user has completed the first-run onboarding flow.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// Communication style preset injected into the system prompt
    /// ("concise", "friendly", "technical", "default").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personality: Option<String>,
    /// Output style (`/output-style`): `default`, `explanatory`, `learning`
    /// or a custom style from an `output-styles/*.md` file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_style: Option<String>,
    /// Status-bar items to hide. Valid keys: "agent", "effort", "time",
    /// "context", "model". Empty = show everything (default).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statusline_hidden: Vec<String>,
    /// Shell command whose first output line is shown at the right of the
    /// footer (Claude Code `statusLine`). It receives session JSON on stdin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statusline_command: Option<String>,
    /// Custom key bindings for global actions (`action = "ctrl+key"`). Rebinds
    /// the action to the given key; its built-in default key then no longer
    /// triggers it. Actions: palette, search, history, pin, expand, subagents,
    /// thinking, clear. Empty = defaults only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keymap: BTreeMap<String, String>,
    /// Desktop notifications (OSC 9 + terminal bell) when a turn finishes or
    /// an approval is requested while the terminal is unfocused.
    #[serde(default = "default_notifications")]
    pub notifications: bool,
    /// A push URL (ntfy-style: the message is POSTed as the body) told when
    /// an approval or question has waited 30 s while you're away from the
    /// terminal. Only "dcode-ai needs you in <folder>: needs approval:
    /// <tool>" is sent — no code, no commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_url: Option<String>,
    /// Speech-to-text model for `/talk`: `tiny.en` (default, ~40 MB),
    /// `base.en`, `small.en` (best), or `tiny`, `base`, `small` for any
    /// language. `/dive voice` picks `small.en` or `base.en` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stt_model: Option<String>,
    /// Warm a downloaded speech model in the background at TUI startup so
    /// first `/talk` latency is lower.
    #[serde(default = "default_true")]
    pub warm_stt_model: bool,
    /// The "working…" line: `bar` (default), `dots` or `plain` (no animation).
    #[serde(default = "default_working_style")]
    pub working_style: String,
    /// Sweep a highlight across the working label.
    #[serde(default = "default_true")]
    pub shimmer: bool,
    /// Spinners, blinking and shimmer, and replies revealed line by line.
    /// `false` = reduced motion (also chosen when a screen reader runs).
    #[serde(default = "default_true")]
    pub animations: bool,
    /// Clickable links (OSC 8) for URLs and file paths in the scrollback.
    #[serde(default = "default_true")]
    pub hyperlinks: bool,
    /// After a turn, a cheap model guesses your next message; it shows
    /// dimmed in the empty prompt and Tab takes it.
    #[serde(default = "default_true")]
    pub prompt_suggestions: bool,
    /// Ring the terminal bell when a long turn (10s+) finishes and when
    /// dcode-ai needs an approval or an answer (`/sounds on|off`).
    #[serde(default)]
    pub sounds: bool,
}

/// Look of the "working…" line: `bar` (sweeping bar), `dots`, or `plain`.
fn default_working_style() -> String {
    "bar".into()
}

fn default_notifications() -> bool {
    true
}

fn default_scroll_speed() -> u16 {
    3
}

fn default_mouse_capture() -> bool {
    false
}

fn default_quiet_startup() -> bool {
    true
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            editor: None,
            theme: None,
            hide_tips: false,
            vim_mode: false,
            quiet_startup: default_quiet_startup(),
            auto_update: true,
            scroll_speed: default_scroll_speed(),
            mouse_capture: default_mouse_capture(),
            code_line_numbers: false,
            onboarding_completed: false,
            personality: None,
            output_style: None,
            statusline_hidden: Vec::new(),
            statusline_command: None,
            keymap: BTreeMap::new(),
            notifications: default_notifications(),
            push_url: None,
            stt_model: None,
            warm_stt_model: true,
            working_style: default_working_style(),
            shimmer: true,
            animations: true,
            hyperlinks: true,
            prompt_suggestions: true,
            sounds: false,
        }
    }
}

impl UiConfig {
    fn merge(&mut self, partial: PartialUiConfig) {
        if let Some(editor) = partial.editor {
            self.editor = Some(editor);
        }
        if let Some(theme) = partial.theme {
            self.theme = Some(theme);
        }
        if let Some(v) = partial.vim_mode {
            self.vim_mode = v;
        }
        if let Some(hide_tips) = partial.hide_tips {
            self.hide_tips = hide_tips;
        }
        if let Some(quiet_startup) = partial.quiet_startup {
            self.quiet_startup = quiet_startup;
        }
        if let Some(v) = partial.auto_update {
            self.auto_update = v;
        }
        if let Some(scroll_speed) = partial.scroll_speed {
            self.scroll_speed = scroll_speed;
        }
        if let Some(mouse_capture) = partial.mouse_capture {
            self.mouse_capture = mouse_capture;
        }
        if let Some(code_line_numbers) = partial.code_line_numbers {
            self.code_line_numbers = code_line_numbers;
        }
        if let Some(onboarding_completed) = partial.onboarding_completed {
            self.onboarding_completed = onboarding_completed;
        }
        if let Some(style) = partial.output_style {
            self.output_style = Some(style).filter(|s| !s.trim().is_empty());
        }
        if let Some(personality) = partial.personality {
            self.personality = Some(personality);
        }
        if let Some(cmd) = partial.statusline_command {
            self.statusline_command = Some(cmd).filter(|c| !c.trim().is_empty());
        }
        if let Some(statusline_hidden) = partial.statusline_hidden {
            self.statusline_hidden = statusline_hidden;
        }
        if let Some(keymap) = partial.keymap {
            self.keymap = keymap;
        }
        if let Some(style) = partial.working_style {
            self.working_style = style;
        }
        if let Some(sounds) = partial.sounds {
            self.sounds = sounds;
        }
        if let Some(v) = partial.animations {
            self.animations = v;
        }
        if let Some(v) = partial.hyperlinks {
            self.hyperlinks = v;
        }
        if let Some(shimmer) = partial.shimmer {
            self.shimmer = shimmer;
        }
        if let Some(v) = partial.prompt_suggestions {
            self.prompt_suggestions = v;
        }
        if let Some(v) = partial.stt_model {
            self.stt_model = Some(v).filter(|m| STT_MODELS.contains(&m.as_str()));
        }
        if let Some(v) = partial.warm_stt_model {
            self.warm_stt_model = v;
        }
        if let Some(v) = partial.push_url {
            self.push_url =
                Some(v).filter(|u| u.starts_with("https://") || u.starts_with("http://"));
        }
        if let Some(notifications) = partial.notifications {
            self.notifications = notifications;
        }
    }
}

/// Strip Windows' verbatim prefix (`\\?\C:\…` → `C:\…`) that
/// `Path::canonicalize` adds there. Verbatim paths confuse users in the UI
/// and some child processes; plain drive paths are equivalent for our use.
/// Whether the active provider bills per token (the Anthropic API). Claude
/// through the user's own `claude` binary and GitHub Copilot are plans: a
/// dollar estimate there would mislead. Set by the session runtime.
static PER_TOKEN_BILLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_per_token_billing(on: bool) {
    PER_TOKEN_BILLING.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn per_token_billing() -> bool {
    PER_TOKEN_BILLING.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn simplify_path(path: PathBuf) -> PathBuf {
    let s = path.as_os_str().to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        return PathBuf::from(rest.to_string());
    }
    path
}

/// `Path::canonicalize` that strips Windows' verbatim prefix from the
/// result, so canonical paths compare cleanly against non-verbatim ones
/// (workspace guards) and remain readable in the UI.
pub fn canonicalize_simplified(path: &Path) -> std::io::Result<PathBuf> {
    Ok(simplify_path(path.canonicalize()?))
}

/// The user's home directory: `$HOME`, falling back to `%USERPROFILE%` —
/// Windows shells don't set `HOME`, which used to break every `~/.dcode-ai`
/// path there.
pub fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

pub fn global_config_path() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".dcode-ai/config.toml"))
}

/// `~/.dcode-ai` when the home directory is known.
pub fn dcode_ai_home_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".dcode-ai"))
}

/// Stable per-workspace id: `{slug}-{hex}` derived from the canonical workspace path.
pub fn workspace_cache_id(workspace_root: &Path) -> Result<(String, PathBuf), WorkspaceCacheError> {
    let canonical = canonicalize_simplified(workspace_root).map_err(|source| {
        WorkspaceCacheError::Canonicalize {
            path: workspace_root.to_path_buf(),
            source,
        }
    })?;
    let path_str = canonical.to_string_lossy();
    let suffix = workspace_path_hash_suffix(path_str.as_ref());
    let slug = workspace_dir_slug(&canonical);
    Ok((format!("{slug}-{suffix}"), canonical))
}

/// `~/.dcode-ai/workspaces/<workspace-id>/`
pub fn workspace_cache_dir(workspace_root: &Path) -> Result<PathBuf, WorkspaceCacheError> {
    let (id, _) = workspace_cache_id(workspace_root)?;
    let home = dcode_ai_home_dir().ok_or(WorkspaceCacheError::NoHomeDir)?;
    Ok(home.join("workspaces").join(id))
}

/// Cached CLI index JSON for this workspace.
pub fn workspace_cli_index_path(workspace_root: &Path) -> Result<PathBuf, WorkspaceCacheError> {
    Ok(workspace_cache_dir(workspace_root)?.join("cli-index.json"))
}

fn workspace_dir_slug(path: &Path) -> String {
    let raw = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace")
        .to_ascii_lowercase();
    let mut out = String::new();
    let mut prev_sep = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_sep = false;
        } else if !out.is_empty() && !prev_sep {
            out.push('-');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "workspace".to_string()
    } else {
        trimmed
    }
}

fn workspace_path_hash_suffix(canonical_path: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(canonical_path.as_bytes());
    let digest = hasher.finalize();
    // 16 hex chars — stable across Rust versions (unlike std::collections::hash_map::DefaultHasher).
    format!("{digest:x}")[..16].to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceCacheError {
    #[error("HOME is not set")]
    NoHomeDir,
    #[error("failed to canonicalize workspace path {path}: {source}")]
    Canonicalize {
        path: PathBuf,
        source: std::io::Error,
    },
}

fn default_cleanup_period_days() -> u32 {
    30
}

/// Add (`add`) or remove a `[permissions]` rule (`kind` is `allow`, `ask` or
/// `deny`) in one config file, keeping everything else in it. Returns
/// whether the file changed.
/// The project config teammates share (commit it): `.dcode.toml`.
pub fn project_config_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".dcode.toml")
}

/// Set `[section] key = value` in a TOML file, creating it if needed.
pub fn set_toml_value(
    path: &Path,
    section: &str,
    key: &str,
    value: toml::Value,
) -> Result<(), String> {
    let mut doc: toml::Table = match std::fs::read_to_string(path) {
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?,
        // Only a missing file starts empty: any other read error (a lock,
        // a stall, permissions) must not turn into "rewrite with one key".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    doc.entry(section)
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("`{section}` is not a table"))?
        .insert(key.to_string(), value);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = toml::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    write_atomically(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn edit_permission_rule(
    path: &Path,
    kind: &str,
    rule: &str,
    add: bool,
) -> Result<bool, String> {
    if !matches!(kind, "allow" | "ask" | "deny") {
        return Err(format!("unknown rule kind `{kind}`"));
    }
    let mut doc: toml::Table = match std::fs::read_to_string(path) {
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?,
        // Only a missing file starts empty: any other read error (a lock,
        // a stall, permissions) must not turn into "rewrite with one key".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let perms = doc
        .entry("permissions")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or("`permissions` is not a table")?;
    let list = perms
        .entry(kind)
        .or_insert_with(|| toml::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("`permissions.{kind}` is not a list"))?;
    let present = list.iter().any(|v| v.as_str() == Some(rule));
    let changed = if add && !present {
        list.push(toml::Value::String(rule.to_string()));
        true
    } else if !add && present {
        list.retain(|v| v.as_str() != Some(rule));
        true
    } else {
        false
    };
    if changed {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        write_atomically(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(changed)
}

/// Speech models `[ui] stt_model` accepts.
pub const STT_MODELS: &[&str] = &["tiny.en", "base.en", "small.en", "tiny", "base", "small"];

/// Hook events `[hooks]` accepts, in lifecycle order.
pub const HOOK_EVENTS: &[&str] = &[
    "setup",
    "session_start",
    "instructions_loaded",
    "user_prompt_submit",
    "user_prompt_expansion",
    "pre_tool_use",
    "post_tool_use",
    "post_tool_failure",
    "post_tool_batch",
    "approval_requested",
    "permission_request",
    "notification",
    "permission_denied",
    "file_changed",
    "subagent_start",
    "subagent_stop",
    "task_created",
    "task_completed",
    "worktree_create",
    "worktree_remove",
    "pre_model_switch",
    "post_model_switch",
    "cwd_changed",
    "directory_added",
    "config_change",
    "pre_compact",
    "post_compact",
    "interrupt",
    "stop",
    "stop_failure",
    "session_end",
];

/// Claude Code's hook event name (`hooks.json`, `settings.json`) → ours.
pub fn hook_event_key(claude: &str) -> Option<&'static str> {
    Some(match claude {
        "Setup" => "setup",
        "SessionStart" => "session_start",
        "InstructionsLoaded" => "instructions_loaded",
        "UserPromptSubmit" => "user_prompt_submit",
        "UserPromptExpansion" => "user_prompt_expansion",
        "PreToolUse" => "pre_tool_use",
        "PostToolUse" => "post_tool_use",
        "PostToolUseFailure" => "post_tool_failure",
        "PostToolBatch" => "post_tool_batch",
        "PermissionRequest" => "permission_request",
        "Notification" => "notification",
        "PermissionDenied" => "permission_denied",
        "FileChanged" => "file_changed",
        "SubagentStart" => "subagent_start",
        "SubagentStop" => "subagent_stop",
        "TaskCreated" => "task_created",
        "TaskCompleted" => "task_completed",
        "WorktreeCreate" => "worktree_create",
        "WorktreeRemove" => "worktree_remove",
        "PreModelSwitch" => "pre_model_switch",
        "PostModelSwitch" => "post_model_switch",
        "CwdChanged" => "cwd_changed",
        "DirectoryAdded" => "directory_added",
        "ConfigChange" => "config_change",
        "PreCompact" => "pre_compact",
        "PostCompact" => "post_compact",
        "Interrupt" => "interrupt",
        "Stop" => "stop",
        "StopFailure" => "stop_failure",
        "SessionEnd" => "session_end",
        _ => return None,
    })
}

impl HookConfig {
    /// Add every hook of `other` after this config's own.
    pub fn extend(&mut self, other: HookConfig) {
        self.session_start.extend(other.session_start);
        self.session_end.extend(other.session_end);
        self.pre_tool_use.extend(other.pre_tool_use);
        self.post_tool_use.extend(other.post_tool_use);
        self.post_tool_failure.extend(other.post_tool_failure);
        self.approval_requested.extend(other.approval_requested);
        self.subagent_start.extend(other.subagent_start);
        self.subagent_stop.extend(other.subagent_stop);
        self.user_prompt_submit.extend(other.user_prompt_submit);
        self.stop.extend(other.stop);
        self.pre_compact.extend(other.pre_compact);
        for (event, list) in other.more {
            self.more.entry(event).or_default().extend(list);
        }
    }

    /// The hooks registered for `event` (one of [`HOOK_EVENTS`]).
    pub fn for_event(&self, event: &str) -> &[HookCommand] {
        match event {
            "session_start" => &self.session_start,
            "session_end" => &self.session_end,
            "pre_tool_use" => &self.pre_tool_use,
            "post_tool_use" => &self.post_tool_use,
            "post_tool_failure" => &self.post_tool_failure,
            "approval_requested" => &self.approval_requested,
            "subagent_start" => &self.subagent_start,
            "subagent_stop" => &self.subagent_stop,
            "user_prompt_submit" => &self.user_prompt_submit,
            "stop" => &self.stop,
            "pre_compact" => &self.pre_compact,
            other => self.more.get(other).map(Vec::as_slice).unwrap_or(&[]),
        }
    }

    /// The list for `event` (one of [`HOOK_EVENTS`]), to add to.
    pub fn for_event_mut(&mut self, event: &str) -> &mut Vec<HookCommand> {
        match event {
            "session_start" => &mut self.session_start,
            "session_end" => &mut self.session_end,
            "pre_tool_use" => &mut self.pre_tool_use,
            "post_tool_use" => &mut self.post_tool_use,
            "post_tool_failure" => &mut self.post_tool_failure,
            "approval_requested" => &mut self.approval_requested,
            "subagent_start" => &mut self.subagent_start,
            "subagent_stop" => &mut self.subagent_stop,
            "user_prompt_submit" => &mut self.user_prompt_submit,
            "stop" => &mut self.stop,
            "pre_compact" => &mut self.pre_compact,
            other => self.more.entry(other.to_string()).or_default(),
        }
    }
}

/// Add a hook to, or remove hooks running `command` from, one config file's
/// `[[hooks.<event>]]` list. Returns whether the file changed.
pub fn edit_hook(path: &Path, event: &str, hook: &HookCommand, add: bool) -> Result<bool, String> {
    if !HOOK_EVENTS.contains(&event) {
        return Err(format!(
            "unknown hook event `{event}`; one of: {}",
            HOOK_EVENTS.join(", ")
        ));
    }
    let mut doc: toml::Table = match std::fs::read_to_string(path) {
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?,
        // Only a missing file starts empty: any other read error (a lock,
        // a stall, permissions) must not turn into "rewrite with one key".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let hooks = doc
        .entry("hooks")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or("`hooks` is not a table")?;
    let list = hooks
        .entry(event)
        .or_insert_with(|| toml::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("`hooks.{event}` is not a list"))?;
    let same =
        |v: &toml::Value| v.get("command").and_then(|c| c.as_str()) == Some(hook.command.as_str());
    let changed = if add {
        let mut t = toml::Table::new();
        t.insert("command".into(), toml::Value::String(hook.command.clone()));
        if let Some(m) = &hook.matcher {
            t.insert("matcher".into(), toml::Value::String(m.clone()));
        }
        if hook.blocking {
            t.insert("blocking".into(), toml::Value::Boolean(true));
        }
        list.push(toml::Value::Table(t));
        true
    } else {
        let before = list.len();
        list.retain(|v| !same(v));
        list.len() != before
    };
    if changed {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        write_atomically(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(changed)
}

/// `~/.dcode-ai/config.toml`.
pub fn global_config_file() -> Option<PathBuf> {
    global_config_path()
}

pub fn workspace_config_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".dcode-ai").join("config.local.toml")
}

/// A folder's own config file in a folder you refused to trust: everything
/// but what runs commands or skips approval (hooks, MCP servers, permission
/// rules, the status line command).
fn load_partial_untrusted(path: &Path) -> Result<PartialDcodeAiConfig, ConfigError> {
    let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::ReadFile {
        path: path.to_path_buf(),
        source,
    })?;
    let parse_err = |source| ConfigError::ParseToml {
        path: path.to_path_buf(),
        source,
    };
    let mut doc: toml::Table = toml::from_str(&raw).map_err(parse_err)?;
    for section in crate::trust::UNTRUSTED_TOML_SECTIONS {
        doc.remove(section);
    }
    if let Some(ui) = doc.get_mut("ui").and_then(|u| u.as_table_mut()) {
        ui.remove("statusline_command");
    }
    let text = toml::to_string(&doc).unwrap_or_default();
    toml::from_str(&text).map_err(parse_err)
}

/// This run's `--set` values, over every file and never written to one.
static RUN_SETTINGS: std::sync::OnceLock<Vec<PartialDcodeAiConfig>> = std::sync::OnceLock::new();

/// Take `--set key=value` flags for this run (once, before the config loads).
pub fn set_for_this_run(pairs: &[String]) -> Result<(), String> {
    let parsed: Result<Vec<_>, _> = pairs.iter().map(|p| run_setting(p)).collect();
    let _ = RUN_SETTINGS.set(parsed?);
    Ok(())
}

/// One `key=value`: the key as in `config.toml`, with its section
/// (`ui.theme`); the value as TOML, or plain text.
fn run_setting(pair: &str) -> Result<PartialDcodeAiConfig, String> {
    let (key, value) = pair
        .split_once('=')
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, _)| !k.is_empty() && !pair.contains('\n'))
        .ok_or_else(|| format!("--set {pair}: write it as key=value, like ui.theme=nord"))?;
    let read = |value: &str| {
        toml::from_str::<PartialDcodeAiConfig>(&format!("{key} = {value}"))
            .map_err(|e| format!("--set {pair}: {}", e.message()))
    };
    // No setting is a list five deep, so only an unknown key accepts one.
    if read("[[[[[]]]]]").is_ok() {
        return Err(format!(
            "--set {pair}: there is no setting `{key}` (docs/configuration.md lists them)"
        ));
    }
    read(value).or_else(|e| read(&toml::Value::String(value.into()).to_string()).map_err(|_| e))
}

fn load_partial(path: &Path) -> Result<PartialDcodeAiConfig, ConfigError> {
    let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::ReadFile {
        path: path.to_path_buf(),
        source,
    })?;

    toml::from_str(&raw).map_err(|source| ConfigError::ParseToml {
        path: path.to_path_buf(),
        source,
    })
}

fn save_config_to_path(config: &DcodeAiConfig, path: &Path) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            action: "create config directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }

    // Servers from `.mcp.json` files and plugin servers/hooks live in their
    // own files; only TOML-declared entries are written back.
    let mut owned = config.clone();
    owned.mcp.servers.retain(|s| s.origin.is_empty());
    for list in [
        &mut owned.hooks.session_start,
        &mut owned.hooks.session_end,
        &mut owned.hooks.pre_tool_use,
        &mut owned.hooks.post_tool_use,
        &mut owned.hooks.post_tool_failure,
        &mut owned.hooks.approval_requested,
        &mut owned.hooks.subagent_start,
        &mut owned.hooks.subagent_stop,
        &mut owned.hooks.user_prompt_submit,
        &mut owned.hooks.stop,
        &mut owned.hooks.pre_compact,
    ] {
        list.retain(|h| h.origin.is_empty());
    }
    for list in owned.hooks.more.values_mut() {
        list.retain(|h| h.origin.is_empty());
    }
    owned.hooks.more.retain(|_, l| !l.is_empty());
    let config = &owned;
    let raw = toml::to_string_pretty(config).map_err(|source| ConfigError::SerializeToml {
        path: path.to_path_buf(),
        source,
    })?;

    write_atomically(path, raw.as_bytes()).map_err(|source| ConfigError::Io {
        action: "write config file",
        path: path.to_path_buf(),
        source,
    })
}

/// Writes `bytes` to a temporary file next to `path`, flushes it, then
/// renames it into place: a crash or full disk mid-write leaves the old file,
/// never a half-written one.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("unable to determine the home directory for global config")]
    NoHomeDir,
    #[error("failed to read config file {path}: {source}")]
    ReadFile {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}")]
    ParseToml {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("failed to serialize config file {path}: {source}")]
    SerializeToml {
        path: PathBuf,
        source: toml::ser::Error,
    },
    #[error("failed to {action} at {path}: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub default: ProviderKind,
    pub anthropic: AnthropicConfig,
    #[serde(default)]
    pub copilot: CopilotConfig,
    /// Ollama / LM Studio on this machine.
    #[serde(default)]
    pub local: LocalConfig,
    /// OpenAI models on the user's ChatGPT plan ("Sign in with ChatGPT").
    #[serde(default)]
    pub codex: CodexConfig,
    /// Many providers' models through one OpenRouter sign-in (OAuth PKCE).
    #[serde(default)]
    pub openrouter: OpenRouterConfig,
}

/// OpenRouter: hundreds of models (Claude, GPT, Gemini, DeepSeek, …) through
/// one browser sign-in (OAuth PKCE). The key OpenRouter issues is kept in
/// `~/.dcode-ai/auth.json`; `OPENROUTER_API_KEY` is read for CI only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OpenRouterConfig {
    /// Model id as `GET /models` lists it, e.g. `anthropic/claude-sonnet-5`.
    /// `openrouter/auto` lets OpenRouter pick.
    pub model: String,
    /// API base (tests, proxies); empty uses `https://openrouter.ai/api/v1`.
    pub base_url: String,
    pub temperature: f32,
    pub max_tokens: u32,
    /// Env var with a key for CI (never asked for in the UI).
    pub api_key_env: String,
}

pub const DEFAULT_OPENROUTER_MODEL: &str = "openrouter/auto";
pub const DEFAULT_OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";

impl Default for OpenRouterConfig {
    fn default() -> Self {
        Self {
            model: DEFAULT_OPENROUTER_MODEL.into(),
            base_url: String::new(),
            temperature: 0.7,
            max_tokens: 16_384,
            api_key_env: "OPENROUTER_API_KEY".into(),
        }
    }
}

impl OpenRouterConfig {
    pub fn api_base(&self) -> String {
        match self.base_url.trim().trim_end_matches('/') {
            "" => DEFAULT_OPENROUTER_BASE_URL.to_string(),
            b => b.to_string(),
        }
    }

    /// The CI key from the environment, if set.
    pub fn env_key(&self) -> Option<String> {
        let name = self.api_key_env.trim();
        if name.is_empty() {
            return None;
        }
        env::var(name).ok().filter(|v| !v.trim().is_empty())
    }
}

/// OpenAI models billed to the user's own ChatGPT plan, through OpenAI's
/// "Sign in with ChatGPT" for open-source apps. dcode-ai registers its own
/// OAuth client per user and host (never the Codex CLI's), keeps the tokens
/// in `~/.dcode-ai/auth.json` and calls the Responses API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CodexConfig {
    /// Model slug as `GET /v1/models` lists it for the signed-in account.
    pub model: String,
    /// API base (tests, proxies); empty uses `https://api.openai.com/v1`.
    pub base_url: String,
    /// OAuth issuer (tests); empty uses `https://auth.openai.com`.
    pub auth_url: String,
    /// Send tools as plain top-level functions instead of grouped in a
    /// namespace (the ChatGPT-plan route is a preview; a fallback switch).
    pub plain_tools: bool,
}

/// Default Codex model (any model the account lists can be picked in /models).
pub const DEFAULT_CODEX_MODEL: &str = "gpt-6.2-sol";
pub const DEFAULT_CODEX_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_CODEX_AUTH_URL: &str = "https://auth.openai.com";

impl Default for CodexConfig {
    fn default() -> Self {
        Self {
            model: DEFAULT_CODEX_MODEL.into(),
            base_url: String::new(),
            auth_url: String::new(),
            plain_tools: false,
        }
    }
}

impl CodexConfig {
    pub fn api_base(&self) -> String {
        match self.base_url.trim().trim_end_matches('/') {
            "" => DEFAULT_CODEX_BASE_URL.to_string(),
            b => b.to_string(),
        }
    }

    pub fn auth_base(&self) -> String {
        match self.auth_url.trim().trim_end_matches('/') {
            "" => DEFAULT_CODEX_AUTH_URL.to_string(),
            b => b.to_string(),
        }
    }
}

/// A local model server speaking the OpenAI chat API: Ollama
/// (`http://127.0.0.1:11434/v1`) or LM Studio (`http://127.0.0.1:1234/v1`).
/// Free, private, works offline; dcode-ai never downloads models itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LocalConfig {
    /// The server's OpenAI-compatible base URL; empty finds Ollama, then LM
    /// Studio, on their usual ports.
    pub base_url: String,
    /// Model name as the server lists it (`qwen3-coder:30b`); empty uses
    /// the first one it has.
    pub model: String,
    pub temperature: f32,
    /// Most tokens per reply.
    pub max_tokens: u32,
    /// How the model calls tools: `auto` (native, falling back to text for
    /// models without tool support), `native` or `text`.
    pub tool_calls: LocalToolCalls,
}

/// `[provider.local] tool_calls`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalToolCalls {
    /// Native tool calls; a model the server says can't use tools switches
    /// to text calls.
    #[default]
    Auto,
    /// Native tool calls only.
    Native,
    /// Tools described in the prompt and called as `<tool_call>` text.
    Text,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            model: String::new(),
            temperature: 0.2,
            max_tokens: 8192,
            tool_calls: LocalToolCalls::Auto,
        }
    }
}

/// Where local model servers usually listen: Ollama, then LM Studio.
pub const LOCAL_SERVERS: [(&str, &str); 2] = [
    ("Ollama", "http://127.0.0.1:11434/v1"),
    ("LM Studio", "http://127.0.0.1:1234/v1"),
];

/// GitHub Copilot (signed in with GitHub device login).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopilotConfig {
    /// Env var holding a GitHub token with Copilot access (CI); the device
    /// login stored by `dcode-ai login copilot` is used otherwise.
    pub api_key_env: String,
    /// Copilot API base; the token exchange may return a plan-specific one.
    pub base_url: String,
    pub model: String,
    pub temperature: f32,
    /// Client identity headers the Copilot API expects.
    pub editor_version: String,
    pub editor_plugin_version: String,
    pub integration_id: String,
    pub user_agent: String,
    /// Reasoning effort for models that support it (`low` … `max`); unset
    /// uses the model's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Client id of the GitHub OAuth app used for `dcode-ai login copilot`
    /// (your own app; unset uses dcode-ai's default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client_id: Option<String>,
}

impl Default for CopilotConfig {
    fn default() -> Self {
        Self {
            api_key_env: "COPILOT_GITHUB_TOKEN".into(),
            base_url: "https://api.githubcopilot.com".into(),
            model: "gpt-4.1".into(),
            temperature: 0.7,
            // dcode-ai names itself. `integration_id` stays the generic chat
            // id until GitHub registers one for dcode-ai.
            editor_version: concat!("dcode-ai/", env!("CARGO_PKG_VERSION")).into(),
            editor_plugin_version: concat!("dcode-ai/", env!("CARGO_PKG_VERSION")).into(),
            integration_id: "vscode-chat".into(),
            user_agent: concat!("dcode-ai/", env!("CARGO_PKG_VERSION")).into(),
            reasoning_effort: None,
            oauth_client_id: None,
        }
    }
}

impl CopilotConfig {
    pub fn resolve_github_token(&self) -> Option<String> {
        env::var(&self.api_key_env)
            .ok()
            .filter(|v| !v.trim().is_empty())
    }

    fn merge(&mut self, partial: PartialCopilotConfig) {
        if let Some(v) = partial.oauth_client_id {
            self.oauth_client_id = Some(v).filter(|v| !v.trim().is_empty());
        }
        if let Some(v) = partial.reasoning_effort {
            self.reasoning_effort = Some(v).filter(|v| !v.trim().is_empty());
        }
        if let Some(v) = partial.api_key_env {
            self.api_key_env = v;
        }
        if let Some(v) = partial.base_url {
            self.base_url = v;
        }
        if let Some(v) = partial.model {
            self.model = v;
        }
        if let Some(v) = partial.temperature {
            self.temperature = v;
        }
        if let Some(v) = partial.editor_version {
            self.editor_version = v;
        }
        if let Some(v) = partial.editor_plugin_version {
            self.editor_plugin_version = v;
        }
        if let Some(v) = partial.integration_id {
            self.integration_id = v;
        }
        if let Some(v) = partial.user_agent {
            self.user_agent = v;
        }
    }
}

/// Older dcode-ai versions shipped Claude model ids with invented date
/// suffixes that the API rejects; map them to the real ids.
pub fn migrate_claude_model_id(model: &str) -> String {
    match model.trim() {
        "claude-sonnet-4-6-20250514" => "claude-sonnet-4-6".into(),
        "claude-opus-4-8-20250520" => "claude-opus-4-8".into(),
        other => other.to_string(),
    }
}

/// Older configs reached Copilot by pointing the OpenAI provider at
/// `api.githubcopilot.com`.
/// Older configs reached Copilot by pointing the OpenAI provider at
/// `api.githubcopilot.com`.
pub fn is_copilot_base_url(base_url: &str) -> bool {
    base_url.to_ascii_lowercase().contains("githubcopilot.com")
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            default: ProviderKind::Anthropic,
            anthropic: AnthropicConfig::default(),
            copilot: CopilotConfig::default(),
            local: LocalConfig::default(),
            codex: CodexConfig::default(),
            openrouter: OpenRouterConfig::default(),
        }
    }
}

impl ProviderConfig {
    fn merge(&mut self, partial: PartialProviderConfig) {
        if let Some(anthropic) = partial.anthropic {
            self.anthropic.merge(anthropic);
            self.anthropic.model = migrate_claude_model_id(&self.anthropic.model);
        }
        if let Some(copilot) = partial.copilot {
            self.copilot.merge(copilot);
        }
        if let Some(local) = partial.local {
            self.local = local;
        }
        if let Some(codex) = partial.codex {
            self.codex = codex;
        }
        if let Some(openrouter) = partial.openrouter {
            self.openrouter = openrouter;
        }
        if let Some(default) = partial.default.as_deref() {
            match ProviderKind::from_cli_name(default) {
                Some(kind) => self.default = kind,
                // `default = "openai"` + `openai.base_url = …githubcopilot.com`
                // was how Copilot used to be selected.
                None if partial
                    .openai
                    .as_ref()
                    .and_then(|o| o.base_url.as_deref())
                    .is_some_and(is_copilot_base_url) =>
                {
                    self.default = ProviderKind::Copilot;
                    if let Some(model) = partial
                        .openai
                        .as_ref()
                        .and_then(|o| o.model.clone())
                        .filter(|m| !m.trim().is_empty())
                    {
                        self.copilot.model = model;
                    }
                }
                // Providers that were removed (OpenAI API keys, MiniMax,
                // Google …): keep the current default instead of failing.
                None => tracing::warn!(
                    "provider `{default}` is no longer supported; using {}",
                    self.default.display_name()
                ),
            }
        }
    }

    pub fn active_model(&self) -> &str {
        self.model_for(self.default)
    }

    pub fn set_model_for_default(&mut self, model: impl Into<String>) {
        self.set_model_for(self.default, model);
    }

    pub fn set_model_for(&mut self, provider: ProviderKind, model: impl Into<String>) {
        let model = model.into();
        match provider {
            ProviderKind::Anthropic => self.anthropic.model = model,
            ProviderKind::Copilot => self.copilot.model = model,
            ProviderKind::Local => self.local.model = model,
            ProviderKind::Codex => self.codex.model = model,
            ProviderKind::OpenRouter => self.openrouter.model = model,
        }
    }

    pub fn model_for(&self, provider: ProviderKind) -> &str {
        match provider {
            ProviderKind::Anthropic => &self.anthropic.model,
            ProviderKind::Copilot => &self.copilot.model,
            ProviderKind::Local => &self.local.model,
            ProviderKind::Codex => &self.codex.model,
            ProviderKind::OpenRouter => &self.openrouter.model,
        }
    }

    pub fn base_url_for(&self, provider: ProviderKind) -> &str {
        match provider {
            ProviderKind::Anthropic => &self.anthropic.base_url,
            ProviderKind::Copilot => &self.copilot.base_url,
            ProviderKind::Local => &self.local.base_url,
            ProviderKind::Codex => &self.codex.base_url,
            ProviderKind::OpenRouter => &self.openrouter.base_url,
        }
    }

    pub fn api_key_env_for(&self, provider: ProviderKind) -> &str {
        match provider {
            ProviderKind::Anthropic => &self.anthropic.api_key_env,
            ProviderKind::Copilot => &self.copilot.api_key_env,
            ProviderKind::OpenRouter => &self.openrouter.api_key_env,
            ProviderKind::Local | ProviderKind::Codex => "",
        }
    }

    /// Env/config credential present (CI). Interactive sign-ins (Claude Code,
    /// `ant`, GitHub device login) are checked by the CLI, not here.
    pub fn api_key_present_for(&self, provider: ProviderKind) -> bool {
        match provider {
            ProviderKind::Anthropic => self.anthropic.resolve_api_key().is_some(),
            ProviderKind::Copilot => self.copilot.resolve_github_token().is_some(),
            // Nothing to sign in to; whether a server runs is checked when used.
            ProviderKind::Local => false,
            // CI: a token in the env (the ChatGPT sign-in is checked by the CLI).
            ProviderKind::Codex => {
                std::env::var("DCODE_AI_CODEX_ACCESS_TOKEN").is_ok_and(|t| !t.trim().is_empty())
            }
            // CI: a key in the env (the browser sign-in is checked by the CLI).
            ProviderKind::OpenRouter => self.openrouter.env_key().is_some(),
        }
    }

    pub fn any_api_key_present(&self) -> bool {
        ProviderKind::ALL
            .iter()
            .any(|p| self.api_key_present_for(*p))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Anthropic,
    Copilot,
    /// A model on this machine: Ollama or LM Studio (OpenAI-compatible API).
    Local,
    /// OpenAI models on the user's ChatGPT plan ("Sign in with ChatGPT").
    Codex,
    /// Many providers' models through one OpenRouter sign-in.
    OpenRouter,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 5] = [
        ProviderKind::Anthropic,
        ProviderKind::Copilot,
        ProviderKind::Local,
        ProviderKind::Codex,
        ProviderKind::OpenRouter,
    ];

    /// Parse user/CLI input (slash commands, TUI pickers, env, config).
    pub fn from_cli_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "anthropic" | "claude" => Some(Self::Anthropic),
            "copilot" | "github-copilot" | "github" | "gh" => Some(Self::Copilot),
            "local" | "ollama" | "lmstudio" | "lm-studio" => Some(Self::Local),
            "codex" | "chatgpt" => Some(Self::Codex),
            "openrouter" | "open-router" | "or" => Some(Self::OpenRouter),
            // Removed providers (Google/Gemini, Antigravity, MiniMax …)
            // map to None.
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderKind::Anthropic => "Claude",
            ProviderKind::Copilot => "GitHub Copilot",
            ProviderKind::Local => "Local model",
            ProviderKind::Codex => "Codex (ChatGPT)",
            ProviderKind::OpenRouter => "OpenRouter",
        }
    }

    pub fn to_config_key(self) -> &'static str {
        match self {
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Copilot => "copilot",
            ProviderKind::Local => "local",
            ProviderKind::Codex => "codex",
            ProviderKind::OpenRouter => "openrouter",
        }
    }

    /// Match [`display_name`](Self::display_name) output (case-insensitive).
    pub fn parse_display_name(s: &str) -> Option<Self> {
        let t = s.trim();
        Self::ALL
            .into_iter()
            .find(|k| k.display_name().eq_ignore_ascii_case(t))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnthropicConfig {
    pub api_key_env: String,
    pub api_key: Option<String>,
    pub base_url: String,
    pub model: String,
    pub temperature: f32,
    /// `output_config.effort` for models that support it
    /// (low | medium | high | xhigh | max). `None` uses the model default.
    #[serde(
        default = "default_anthropic_effort",
        skip_serializing_if = "Option::is_none"
    )]
    pub effort: Option<String>,
    /// Anthropic OAuth profile (from `ant auth login --profile <name>`).
    /// `None` uses the active profile. Only used by the `api` backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_profile: Option<String>,
    /// Which Claude backend to use. Default: the Anthropic API with Console
    /// OAuth (`api`); `claude-code` (your own signed-in `claude`) is opt-in.
    #[serde(default)]
    pub backend: AnthropicBackend,
}

/// How dcode-ai reaches Claude.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnthropicBackend {
    /// The user's own `claude` binary (Claude Code), signed in with their
    /// Claude account; used as a model only — dcode-ai runs every tool.
    /// Opt-in: Anthropic's terms limit Claude plan sign-in to Claude Code and
    /// Claude.ai, so this route is unofficial and may be blocked.
    ClaudeCode,
    /// The Anthropic Messages API with Console OAuth via the `ant` CLI
    /// (billed to API credits). The supported route, and the default.
    #[default]
    Api,
}

impl AnthropicBackend {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "claude-code" | "claude_code" | "claude" | "account" | "subscription" => {
                Some(Self::ClaudeCode)
            }
            "api" | "console" => Some(Self::Api),
            _ => None,
        }
    }
}

fn default_anthropic_effort() -> Option<String> {
    Some("high".into())
}

impl Default for AnthropicConfig {
    fn default() -> Self {
        Self {
            api_key_env: "ANTHROPIC_API_KEY".into(),
            api_key: None,
            base_url: "https://api.anthropic.com".into(),
            model: DEFAULT_CLAUDE_MODEL.into(),
            temperature: 1.0,
            effort: default_anthropic_effort(),
            oauth_profile: None,
            backend: AnthropicBackend::default(),
        }
    }
}

impl AnthropicConfig {
    pub fn resolve_api_key(&self) -> Option<String> {
        resolve_api_key_value(&self.api_key, &self.api_key_env)
    }

    fn merge(&mut self, partial: PartialAnthropicConfig) {
        if let Some(api_key_env) = partial.api_key_env {
            self.api_key_env = api_key_env;
        }
        if let Some(api_key) = partial.api_key {
            self.api_key = Some(api_key);
        }
        if let Some(base_url) = partial.base_url {
            self.base_url = base_url;
        }
        if let Some(model) = partial.model {
            self.model = model;
        }
        if let Some(temperature) = partial.temperature {
            self.temperature = temperature;
        }
        if let Some(effort) = partial.effort {
            self.effort = (!effort.trim().is_empty()).then_some(effort);
        }
        if let Some(profile) = partial.oauth_profile {
            self.oauth_profile = (!profile.trim().is_empty()).then_some(profile);
        }
        if let Some(backend) = partial.backend {
            self.backend = backend;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub default_model: String,
    /// See [`MODEL_GENERATION`]; written by dcode-ai.
    #[serde(default)]
    pub generation: u32,
    pub max_tokens: u32,
    pub enable_thinking: bool,
    pub thinking_budget: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
    /// Last N used model names for F2 cycling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_models: Vec<String>,
    /// Model for context-compaction summaries (alias or id); unset = the
    /// session's model. A small fast model saves cost on long sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_model: Option<String>,
    /// Default model for sub-agents without their own `model:`; unset =
    /// the parent's model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// `/advisor`: a stronger model the agent asks for advice at key
    /// moments (a read-only sub-agent). Unset = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisor_model: Option<String>,
    /// Models tried in order (up to three) when the session's model is
    /// overloaded or unavailable (Claude Code's `fallbackModel`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_models: Vec<String>,
    /// `model = "auto"`: the cheap and strong models it picks between
    /// (empty: the provider's usual pair).
    #[serde(default, skip_serializing_if = "ModelRouting::is_empty")]
    pub routing: ModelRouting,
}

/// `[model.routing]`: what `model = "auto"` chooses between.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelRouting {
    /// Quick questions, look-ups, small edits.
    pub cheap: String,
    /// Planning, debugging, building; and where a cheap answer fails.
    pub strong: String,
}

impl ModelRouting {
    pub fn is_empty(&self) -> bool {
        self.cheap.trim().is_empty() && self.strong.trim().is_empty()
    }
}

/// Convenient shorthands that map to full model IDs.
/// User-defined aliases in config override these.
pub const BUILTIN_MODEL_ALIASES: &[(&str, &str)] = &[
    // Anthropic
    ("claude", DEFAULT_CLAUDE_MODEL),
    ("opus", DEFAULT_CLAUDE_MODEL),
    ("sonnet", "claude-sonnet-5-6"),
    ("haiku", "claude-haiku-5-5"),
    ("fable", "claude-fable-5-2"),
];

/// Shortcuts the first versions wrote into every config file, for models and
/// providers that are gone. One the user changed is theirs and stays.
const RETIRED_ALIASES: &[(&str, &str)] = &[
    ("claude", "claude-3-7-sonnet-latest"),
    ("claude-sonnet", "claude-3-7-sonnet-latest"),
    ("coding", "MiniMax-M2.5"),
    ("default", "gpt-4o-mini"),
    ("gpt4o", "gpt-4o"),
    ("gpt4omini", "gpt-4o-mini"),
    ("m2.5", "MiniMax-M2.5"),
    ("minimax", "MiniMax-M2.5"),
    ("openai", "gpt-4o-mini"),
    ("openrouter", "openai/gpt-4o-mini"),
    ("reasoning", "MiniMax-M2.5"),
];

/// The Claude model a new install uses.
pub const DEFAULT_CLAUDE_MODEL: &str = "claude-opus-5-6";

/// Counts up when new Claude models replace the ones a config may name
/// (`[model] generation`). A file with a lower number, or none, was saved
/// before them: its model moves to the successor once.
pub const MODEL_GENERATION: u32 = 1;

/// The model that replaced `model` in this generation, at the same price or
/// less.
fn successor(model: &str) -> Option<&'static str> {
    match model.trim() {
        "claude-opus-5-5" => Some("claude-opus-5-6"),
        "claude-sonnet-5-5" => Some("claude-sonnet-5-6"),
        "claude-fable-5-1" => Some("claude-fable-5-2"),
        _ => None,
    }
}

/// Move an older file's Claude model to its successor: `(from, to)` when it
/// did. Other providers' models are left alone.
fn upgrade_saved_model(partial: &mut PartialDcodeAiConfig) -> Option<(String, &'static str)> {
    let model = partial.model.as_mut();
    if model.as_ref().and_then(|m| m.generation).unwrap_or(0) >= MODEL_GENERATION {
        return None;
    }
    let on_claude = partial
        .provider
        .as_ref()
        .and_then(|p| p.default.as_deref())
        .is_none_or(|p| ProviderKind::from_cli_name(p) == Some(ProviderKind::Anthropic));
    let saved = partial
        .provider
        .as_mut()
        .and_then(|p| p.anthropic.as_mut())
        .and_then(|a| a.model.as_mut());
    let default = model
        .and_then(|m| m.default_model.as_mut())
        .filter(|_| on_claude);
    let mut moved = None;
    for id in [saved, default].into_iter().flatten() {
        if let Some(to) = successor(id) {
            moved = Some((std::mem::replace(id, to.to_string()), to));
        }
    }
    moved
}

/// The user's saved Claude model was replaced by a newer one: `(from, to)`,
/// once. Recorded in the config, so that picking the older one again sticks.
pub fn take_model_upgrade() -> Option<(String, &'static str)> {
    let path = global_config_path().filter(|p| p.exists())?;
    let moved = upgrade_saved_model(&mut load_partial(&path).ok()?)?;
    DcodeAiConfig::update_global(|_| {}).ok()?;
    Some(moved)
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            default_model: DEFAULT_CLAUDE_MODEL.into(),
            generation: MODEL_GENERATION,
            // Room for a whole file in one tool call; a reply only costs
            // what it uses.
            max_tokens: 16_384,
            enable_thinking: false,
            thinking_budget: 5120,
            aliases: BTreeMap::new(),
            recent_models: Vec::new(),
            compact_model: None,
            subagent_model: None,
            advisor_model: None,
            fallback_models: Vec::new(),
            routing: ModelRouting::default(),
        }
    }
}

impl ModelConfig {
    fn merge(&mut self, partial: PartialModelConfig) {
        if let Some(r) = partial.routing {
            self.routing = r;
        }
        if let Some(m) = partial.compact_model {
            self.compact_model = Some(m).filter(|m| !m.trim().is_empty());
        }
        if let Some(f) = partial.fallback_models {
            self.fallback_models = f
                .into_iter()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .take(3)
                .collect();
        }
        if let Some(m) = partial.advisor_model {
            self.advisor_model = Some(m).filter(|m| !m.trim().is_empty());
        }
        if let Some(m) = partial.subagent_model {
            self.subagent_model = Some(m).filter(|m| !m.trim().is_empty());
        }
        if let Some(default_model) = partial.default_model {
            self.default_model = migrate_claude_model_id(&default_model);
        }
        if let Some(max_tokens) = partial.max_tokens {
            self.max_tokens = max_tokens;
        }
        if let Some(enable_thinking) = partial.enable_thinking {
            self.enable_thinking = enable_thinking;
        }
        if let Some(thinking_budget) = partial.thinking_budget {
            self.thinking_budget = thinking_budget;
        }
        if let Some(aliases) = partial.aliases {
            self.aliases = aliases
                .into_iter()
                .filter(|(k, v)| !RETIRED_ALIASES.contains(&(k.as_str(), v.as_str())))
                .collect();
        }
        if let Some(recent_models) = partial.recent_models {
            self.recent_models = recent_models
                .iter()
                .map(|m| migrate_claude_model_id(m))
                .collect();
        }
    }

    pub fn resolve_alias(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return self.default_model.clone();
        }

        let lowered = trimmed.to_ascii_lowercase();
        // User aliases take priority, then built-in shortcuts.
        self.aliases
            .get(&lowered)
            .cloned()
            .or_else(|| {
                BUILTIN_MODEL_ALIASES
                    .iter()
                    .find(|(k, _)| *k == lowered)
                    .map(|(_, v)| v.to_string())
            })
            .unwrap_or_else(|| trimmed.to_string())
    }

    /// Return all aliases (built-in + user overrides) for display in `/models`.
    pub fn all_aliases(&self) -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = BUILTIN_MODEL_ALIASES.to_vec();
        for (k, v) in &self.aliases {
            if let Some(entry) = out.iter_mut().find(|(alias, _)| *alias == k.as_str()) {
                entry.1 = v.as_str();
            } else {
                // Can't push user aliases as &str easily; skip — user aliases
                // are already displayed separately.
            }
        }
        out
    }

    /// Push a model name to the front of the recent list, deduplicating and capping at 8.
    pub fn track_recent_model(&mut self, model: &str) {
        self.recent_models.retain(|m| m != model);
        self.recent_models.insert(0, model.to_string());
        self.recent_models.truncate(8);
    }
}

/// How shell commands are confined (`[permissions] sandbox_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    Off,
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionConfig {
    pub mode: PermissionMode,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub ask: Vec<String>,
    #[serde(default)]
    pub startup_approve_all: bool,
    /// Landlock-confine shell commands (Linux): write access only beneath the
    /// workspace and scratch dirs; read/execute everywhere. Best-effort on
    /// kernels without Landlock. Off by default.
    #[serde(default)]
    pub sandbox_bash: bool,
    /// `off`, `read-only` (commands write nothing but /dev/null) or
    /// `workspace-write` (the workspace, scratch dirs and
    /// `sandbox_writable_roots`). Unset: `sandbox_bash` decides
    /// (true = workspace-write). A command the sandbox blocked may be re-run
    /// outside it with `unsandboxed`, which always asks first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<SandboxMode>,
    /// Extra directories writable inside the bash sandbox (e.g. "~/.cargo"
    /// so `cargo build` can use its registry cache). `~` expands to $HOME.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox_writable_roots: Vec<String>,
    /// With `sandbox_bash`: the only hosts sandboxed commands may reach
    /// (`github.com` = it and its subdomains, `*.npmjs.org`, `localhost`,
    /// `*`). Unset = network as is; `[]` = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_allowed_domains: Option<Vec<String>>,
    /// With `sandbox_bash`: commands can't read credentials (`~/.ssh`,
    /// `~/.aws`, `.env` files, dcode-ai's sign-in files …). On by default.
    #[serde(default = "default_true")]
    pub sandbox_protect_secrets: bool,
    /// More paths sandboxed commands may not read (`~` expands).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox_deny_read: Vec<String>,
    /// Extra folders the agent may read and edit besides the workspace
    /// (Claude Code's `additionalDirectories`; also `/add-dir`, `--add-dir`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_directories: Vec<String>,
    /// Rules from `policy.toml` files (never written back to config.toml).
    #[serde(skip)]
    pub policy: PolicyRules,
}

/// `allow` / `ask` / `deny` rules from a `policy.toml`, tagged with the file
/// they came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyRules {
    pub allow: Vec<(String, String)>,
    pub ask: Vec<(String, String)>,
    pub deny: Vec<(String, String)>,
    /// `[[rules]]`: shell-command prefix rules.
    pub prefix_rules: Vec<crate::command_rules::PrefixRule>,
}

#[derive(Debug, Default, Deserialize)]
struct PolicyFile {
    #[serde(default)]
    rules: Vec<toml::Value>,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    ask: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
}

impl PolicyRules {
    /// Append the rules of one `policy.toml` (missing file = no rules).
    pub fn load_file(&mut self, path: &Path) -> Result<(), ConfigError> {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Ok(());
        };
        let file: PolicyFile = toml::from_str(&text).map_err(|source| ConfigError::ParseToml {
            path: path.to_path_buf(),
            source,
        })?;
        let origin = path.display().to_string();
        let tag = |v: Vec<String>| {
            v.into_iter()
                .map(|r| (r, origin.clone()))
                .collect::<Vec<_>>()
        };
        self.allow.extend(tag(file.allow));
        self.ask.extend(tag(file.ask));
        self.deny.extend(tag(file.deny));
        let rules =
            crate::command_rules::parse(file.rules, &origin).map_err(|e| ConfigError::Io {
                action: "load command rules",
                path: path.to_path_buf(),
                source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
            })?;
        self.prefix_rules.extend(rules);
        Ok(())
    }

    /// Policy files for a workspace: user (`~/.dcode-ai/policy.toml`) then
    /// project (`.dcode-ai/policy.toml`).
    pub fn paths(workspace_root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(home) = dcode_ai_home_dir() {
            out.push(home.join("policy.toml"));
        }
        out.push(workspace_root.join(".dcode-ai/policy.toml"));
        out
    }
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            mode: PermissionMode::Default,
            allow: Vec::new(),
            deny: Vec::new(),
            ask: Vec::new(),
            startup_approve_all: false,
            sandbox_bash: false,
            sandbox_mode: None,
            sandbox_writable_roots: Vec::new(),
            sandbox_allowed_domains: None,
            sandbox_protect_secrets: true,
            sandbox_deny_read: Vec::new(),
            additional_directories: Vec::new(),
            policy: PolicyRules::default(),
        }
    }
}

impl PermissionConfig {
    /// Nothing about the sandbox is configured: auto mode turns it on by
    /// itself where the system can do it.
    pub fn sandbox_unset(&self) -> bool {
        self.sandbox_mode.is_none() && !self.sandbox_bash
    }

    /// The sandbox in effect: `sandbox_mode`, else `sandbox_bash`.
    pub fn effective_sandbox(&self) -> SandboxMode {
        self.sandbox_mode.unwrap_or(if self.sandbox_bash {
            SandboxMode::WorkspaceWrite
        } else {
            SandboxMode::Off
        })
    }

    fn merge(&mut self, partial: PartialPermissionConfig) {
        if let Some(mode) = partial.mode {
            self.mode = mode;
        }
        if let Some(allow) = partial.allow {
            self.allow = allow;
        }
        if let Some(deny) = partial.deny {
            self.deny = deny;
        }
        if let Some(ask) = partial.ask {
            self.ask = ask;
        }
        if let Some(startup_approve_all) = partial.startup_approve_all {
            self.startup_approve_all = startup_approve_all;
        }
        if let Some(sandbox_bash) = partial.sandbox_bash {
            self.sandbox_bash = sandbox_bash;
        }
        if let Some(m) = partial.sandbox_mode {
            self.sandbox_mode = Some(m);
        }
        if let Some(dirs) = partial.additional_directories {
            self.additional_directories = dirs;
        }
        if let Some(d) = partial.sandbox_allowed_domains {
            self.sandbox_allowed_domains = Some(d);
        }
        if let Some(v) = partial.sandbox_protect_secrets {
            self.sandbox_protect_secrets = v;
        }
        if let Some(v) = partial.sandbox_deny_read {
            self.sandbox_deny_read = v;
        }
        if let Some(sandbox_writable_roots) = partial.sandbox_writable_roots {
            self.sandbox_writable_roots = sandbox_writable_roots;
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    #[default]
    Default,
    Plan,
    AcceptEdits,
    DontAsk,
    BypassPermissions,
    /// Claude Code's auto mode: reads, edits and ordinary commands run
    /// without asking; risky actions (deleting, pushing, publishing, `sudo`,
    /// …) still ask and known-destructive commands are refused.
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionConfig {
    pub history_dir: PathBuf,
    #[serde(alias = "max_turn_per_run")]
    pub max_turns_per_run: u32,
    pub max_tool_calls_per_turn: u32,
    pub checkpoint_interval: u32,
    /// File that stores the last active session ID for auto-resume.
    pub last_session_file: PathBuf,
    /// Auto-compact when switching away from a session.
    #[serde(default)]
    pub auto_compact_on_finish: bool,
    /// Stop the agent once a session's estimated cost reaches this many
    /// USD (API list prices; 0 = no limit).
    #[serde(default)]
    pub max_cost_usd: f64,
    /// Interactive sessions run in a background host, so closing the
    /// terminal doesn't end them (`dcode-ai` again reattaches). Unix only.
    #[serde(default = "default_true")]
    pub keep_running: bool,
    /// No longer used (turns aren't paused for their token count since
    /// 1.0.51); still read so older config files load, never written.
    #[serde(default, skip_serializing)]
    pub turn_token_alarm: u64,
    /// After a turn that changed files, run the read-only verifier (`/verify`).
    #[serde(default)]
    pub verify_after_edits: bool,
    /// After a turn that changed files, get a second opinion from a model of
    /// a different family (`/second-opinion`).
    #[serde(default)]
    pub cross_review: bool,
    /// Sessions running on this computer can find and message each other.
    #[serde(default = "default_true")]
    pub peer_messages: bool,
    /// Nobody is there to answer (`--unattended`, never from a file): what
    /// needs approval is refused and the run goes on.
    #[serde(skip)]
    pub unattended: bool,
    /// `--private`: nothing of the session is kept (never from a file).
    #[serde(skip)]
    pub private: bool,
    /// Reviewer for `/second-opinion`: a model id, optionally prefixed with
    /// the provider (`copilot:gpt-5`, `anthropic:opus`). Empty = pick a model
    /// from a different family automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_opinion_model: Option<String>,
    /// Delete saved sessions untouched for this many days, at startup
    /// (Claude Code's `cleanupPeriodDays`). 0 keeps them forever.
    #[serde(default = "default_cleanup_period_days")]
    pub cleanup_period_days: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            history_dir: PathBuf::from(".dcode-ai/sessions"),
            max_turns_per_run: 128,
            max_tool_calls_per_turn: 200,
            checkpoint_interval: 5,
            last_session_file: PathBuf::from(".dcode-ai/.last_session"),
            auto_compact_on_finish: false,
            max_cost_usd: 0.0,
            keep_running: true,
            turn_token_alarm: 0,
            verify_after_edits: false,
            cross_review: false,
            peer_messages: true,
            unattended: false,
            private: false,
            second_opinion_model: None,
            cleanup_period_days: default_cleanup_period_days(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessConfig {
    pub built_in_enabled: bool,
    pub project_instructions_path: PathBuf,
    pub local_instructions_path: PathBuf,
    pub skill_directories: Vec<PathBuf>,
    /// Prepend a ranked repo map (top referenced files) to the system prompt so
    /// the agent starts oriented. Off by default — it adds tokens every session.
    #[serde(default)]
    pub include_repo_map: bool,
    /// Most tokens one sub-agent may process before it's stopped (and
    /// returns what it has). 0 = no limit.
    #[serde(default = "default_subagent_max_tokens")]
    pub subagent_max_tokens: u64,
    /// Most minutes one sub-agent may run. 0 = no limit.
    #[serde(default = "default_subagent_max_minutes")]
    pub subagent_max_minutes: u64,
    /// The model `browser_task` helpers use (a cheaper one for routine
    /// clicking); unset = the sub-agent model, else the session's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_task_model: Option<String>,
    /// Code Mode: offer `run_script` (chain tool calls in a short script;
    /// only its result enters the conversation).
    #[serde(default = "default_true")]
    pub code_mode: bool,
    /// Turn Code Mode off by itself when `/cost` shows it isn't saving
    /// (after 20 scripts, under ~300 tokens kept out each).
    #[serde(default = "default_true")]
    pub code_mode_auto: bool,
    /// Extra system-prompt text for this run (`--append-system-prompt`).
    /// Never saved.
    #[serde(skip)]
    pub append_system_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConfig {
    #[serde(default)]
    pub expose_in_safe_mode: bool,
    #[serde(default)]
    pub servers: Vec<McpServerConfig>,
    /// With more MCP tools than this, their schemas are left out of requests
    /// and the model loads them with `tool_search` (Claude Code's deferred
    /// tools). 0 = always send every tool.
    #[serde(default = "default_tool_search_threshold")]
    pub tool_search_threshold: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            expose_in_safe_mode: false,
            servers: Vec::new(),
            tool_search_threshold: default_tool_search_threshold(),
        }
    }
}

fn default_tool_search_threshold() -> usize {
    6
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    /// Command for a stdio transport. Empty/omitted when `url` is set.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Endpoint for a Streamable-HTTP transport. When set, the server is reached
    /// over HTTP (JSON-RPC POST) instead of spawning `command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Extra HTTP headers for the Streamable-HTTP transport (e.g. an
    /// `Authorization` token). Values support `${ENV_VAR}` expansion so secrets
    /// stay out of the config file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Seconds to wait for the server to start (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_timeout_sec: Option<u64>,
    /// Seconds one tool call may take (default 300).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_timeout_sec: Option<u64>,
    /// Where the server was declared (`config`, `local`, `project`, `user`,
    /// `plugin:<name>`). Not persisted.
    #[serde(skip)]
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConfig {
    pub file_path: PathBuf,
    /// Auto memory: the agent saves corrections, preferences and
    /// non-obvious facts without being asked (Claude Code's auto memory).
    #[serde(default = "default_true")]
    pub auto: bool,
    #[serde(default = "default_max_memory_notes")]
    pub max_notes: usize,
    #[serde(default)]
    pub auto_compact_on_finish: bool,
    /// Context management configuration.
    #[serde(default)]
    pub context: ContextConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextConfig {
    /// Target context window size (approximate tokens).
    /// Set to 0 for auto-detection based on model, or specify a custom value.
    /// Auto-detection uses known model context windows.
    #[serde(default)]
    pub context_window_target: usize,
    /// Use model-specific context window detection.
    /// When true, ignores context_window_target and auto-detects from model name.
    #[serde(default = "default_true")]
    pub auto_detect_context_window: bool,
    /// When true with `auto_detect_context_window`, query the active provider's models API
    /// before falling back to built-in tables. OpenRouter's catalog is public; OpenAI and
    /// Anthropic require configured API keys. Set `DCODE_AI_SKIP_CONTEXT_API=1` to disable at runtime.
    /// Catalog responses are cached in-process; override TTL with `DCODE_AI_CONTEXT_API_CACHE_TTL_SECS`.
    #[serde(default = "default_true")]
    pub query_provider_models_api: bool,
    /// Maximum messages to retain after compaction.
    #[serde(default = "default_max_retained_messages")]
    pub max_retained_messages: usize,
    /// Percentage of context window that triggers auto-summarize (0-100).
    #[serde(default = "default_summarize_threshold")]
    pub auto_summarize_threshold: u8,
    /// Compact automatically when the context fills up.
    #[serde(default = "default_true", alias = "auto_compact")]
    pub enable_auto_summarize: bool,
    /// Where automatic compaction happens, as % of the window. 0 = automatic:
    /// the window minus room for the reply and the summary (~75–85%).
    #[serde(default)]
    pub auto_compact_at: u8,
    /// Before summarizing, clear old tool outputs (no model call).
    #[serde(default = "default_true")]
    pub prune_tool_outputs: bool,
    /// Compact a long conversation while the session sits idle, before the
    /// provider's prompt cache expires: the compaction reads the context at
    /// cache price, and the next turn starts small.
    #[serde(default = "default_true")]
    pub idle_compaction: bool,
    /// Idle compaction only for a context at least this big (tokens).
    #[serde(default = "default_idle_compaction_min_tokens")]
    pub idle_compaction_min_tokens: usize,
    /// Seconds idle before compacting — a little under the provider's cache
    /// lifetime (5 minutes on Anthropic by default).
    #[serde(default = "default_idle_compaction_after_secs")]
    pub idle_compaction_after_secs: u64,
    /// While you're around but idle, refresh the provider's prompt cache
    /// just before it expires (a request billed as a cache read), so your
    /// next turn doesn't re-send everything at full price. Anthropic API only.
    #[serde(default = "default_true")]
    pub keep_warm: bool,
    /// Most keep-warm refreshes per idle stretch (~4.5 min apart); after
    /// that, idle compaction takes over.
    #[serde(default = "default_keep_warm_max")]
    pub keep_warm_max: u32,
    /// The most context to use: `"full"` (the model's whole window, e.g. 1M
    /// for Claude 5.x — the default), `"200k"`, or a number of tokens.
    #[serde(default)]
    pub max_window: WindowSetting,
    /// Compact once the conversation reaches this many tokens, even when the
    /// window is bigger — keeps each turn (which re-sends the context)
    /// cheap. 0 = only the window's own compaction point.
    #[serde(default = "default_compact_at_tokens")]
    pub compact_at_tokens: usize,
    /// Within one turn (a tool loop) the context may grow past
    /// `compact_at_tokens` up to this before compacting mid-work; it's then
    /// compacted at the next turn or while idle. 0 = no extra room.
    #[serde(default = "default_turn_headroom_tokens")]
    pub turn_headroom_tokens: usize,
    /// Per-model windows: a part of the model id → a window
    /// (`"claude-haiku" = "200k"`). The longest match wins.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub model_windows: std::collections::BTreeMap<String, WindowSetting>,
}

/// How much of a model's context window to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WindowSetting {
    Tokens(usize),
    /// `"full"` (the model's whole window), `"200k"`, `"1m"`, `"400000"`.
    Named(String),
}

impl Default for WindowSetting {
    fn default() -> Self {
        WindowSetting::Named("full".into())
    }
}

impl WindowSetting {
    /// The cap in tokens, `None` for the model's whole window.
    pub fn cap(&self) -> Option<usize> {
        match self {
            WindowSetting::Tokens(n) => (*n > 0).then_some(*n),
            WindowSetting::Named(s) => parse_tokens(s),
        }
    }

    /// `full`/`auto`, `200k`, `1m`, `400000` — `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim().to_ascii_lowercase();
        if matches!(t.as_str(), "full" | "auto" | "max") {
            return Some(WindowSetting::default());
        }
        parse_tokens(&t).map(WindowSetting::Tokens)
    }
}

/// `200k` → 200_000, `1m` → 1_000_000, `400000` → 400_000; `full`/`auto` →
/// `None`.
fn parse_tokens(s: &str) -> Option<usize> {
    let t = s.trim().to_ascii_lowercase().replace(['_', ','], "");
    let (num, mul) = if let Some(n) = t.strip_suffix('k') {
        (n, 1_000.0)
    } else if let Some(n) = t.strip_suffix('m') {
        (n, 1_000_000.0)
    } else {
        (t.as_str(), 1.0)
    };
    let v: f64 = num.trim().parse().ok()?;
    (v > 0.0).then_some((v * mul) as usize)
}

impl ContextConfig {
    /// The cap for `model`: a per-model entry (longest match), else
    /// `max_window`, else the legacy `context_window_target`. `None` = the
    /// model's whole window.
    pub fn window_cap(&self, model: &str) -> Option<usize> {
        let m = model.to_ascii_lowercase();
        if let Some((_, w)) = self
            .model_windows
            .iter()
            .filter(|(k, _)| m.contains(&k.to_ascii_lowercase()))
            .max_by_key(|(k, _)| k.len())
        {
            return w.cap();
        }
        self.max_window
            .cap()
            .or((self.context_window_target > 0).then_some(self.context_window_target))
    }
}

fn default_subagent_max_tokens() -> u64 {
    2_000_000
}

fn default_subagent_max_minutes() -> u64 {
    20
}

fn default_compact_at_tokens() -> usize {
    160_000
}

fn default_turn_headroom_tokens() -> usize {
    400_000
}

fn default_keep_warm_max() -> u32 {
    3
}

fn default_idle_compaction_min_tokens() -> usize {
    40_000
}

fn default_idle_compaction_after_secs() -> u64 {
    240
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            context_window_target: 0, // 0 means auto-detect
            auto_detect_context_window: true,
            query_provider_models_api: true,
            max_retained_messages: default_max_retained_messages(),
            auto_summarize_threshold: default_summarize_threshold(),
            enable_auto_summarize: default_true(),
            auto_compact_at: 0,
            prune_tool_outputs: true,
            idle_compaction: true,
            idle_compaction_min_tokens: default_idle_compaction_min_tokens(),
            idle_compaction_after_secs: default_idle_compaction_after_secs(),
            keep_warm: true,
            keep_warm_max: default_keep_warm_max(),
            max_window: WindowSetting::default(),
            compact_at_tokens: default_compact_at_tokens(),
            turn_headroom_tokens: default_turn_headroom_tokens(),
            model_windows: Default::default(),
        }
    }
}

fn default_summarize_threshold() -> u8 {
    // Compacting a little earlier keeps every later step cheaper.
    70
}

fn default_max_retained_messages() -> usize {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HookConfig {
    #[serde(default)]
    pub session_start: Vec<HookCommand>,
    #[serde(default)]
    pub session_end: Vec<HookCommand>,
    #[serde(default)]
    pub pre_tool_use: Vec<HookCommand>,
    #[serde(default)]
    pub post_tool_use: Vec<HookCommand>,
    #[serde(default)]
    pub post_tool_failure: Vec<HookCommand>,
    #[serde(default)]
    pub approval_requested: Vec<HookCommand>,
    #[serde(default)]
    pub subagent_start: Vec<HookCommand>,
    #[serde(default)]
    pub subagent_stop: Vec<HookCommand>,
    /// Before a prompt reaches the model; a failing blocking hook stops it.
    #[serde(default)]
    pub user_prompt_submit: Vec<HookCommand>,
    /// After every turn.
    #[serde(default)]
    pub stop: Vec<HookCommand>,
    /// Before the conversation is compacted.
    #[serde(default)]
    pub pre_compact: Vec<HookCommand>,
    /// The other events (`post_compact`, `interrupt`, `cwd_changed`, … —
    /// see [`HOOK_EVENTS`]), by name.
    #[serde(flatten, default)]
    pub more: std::collections::BTreeMap<String, Vec<HookCommand>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookCommand {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    #[serde(default)]
    pub blocking: bool,
    /// Seconds before the hook is stopped (default 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// `plugin:<name>` for hooks contributed by a plugin. Not persisted.
    #[serde(skip)]
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebConfig {
    pub timeout_secs: u64,
    pub max_fetch_chars: usize,
    pub default_search_limit: usize,
    pub user_agent: String,
    #[serde(default)]
    pub webhooks: Vec<WebhookConfig>,
    /// Which browser the `browser` tool drives: `auto` (a running dsurf,
    /// else Chrome/Edge), `chrome` or `dsurf`. `/browser use …` changes it.
    #[serde(default = "default_browser_backend")]
    pub browser: String,
}

fn default_browser_backend() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WebhookConfig {
    pub url: String,
    pub enabled_events: Vec<String>,
    pub secret_header: Option<String>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 15,
            max_fetch_chars: 25_000,
            default_search_limit: 5,
            user_agent: "dcode-ai/0.5 (+https://github.com/user/dcode-ai)".into(),
            webhooks: Vec::new(),
            browser: default_browser_backend(),
        }
    }
}

impl WebConfig {
    fn merge(&mut self, partial: PartialWebConfig) {
        if let Some(timeout_secs) = partial.timeout_secs {
            self.timeout_secs = timeout_secs;
        }
        if let Some(max_fetch_chars) = partial.max_fetch_chars {
            self.max_fetch_chars = max_fetch_chars;
        }
        if let Some(default_search_limit) = partial.default_search_limit {
            self.default_search_limit = default_search_limit;
        }
        if let Some(user_agent) = partial.user_agent {
            self.user_agent = user_agent;
        }
        if let Some(webhooks) = partial.webhooks {
            self.webhooks = webhooks;
        }
        if let Some(browser) = partial.browser {
            self.browser = browser;
        }
    }
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            built_in_enabled: true,
            project_instructions_path: PathBuf::from(".dcode-airc"),
            local_instructions_path: PathBuf::from(".dcode-ai/instructions.md"),
            skill_directories: default_skill_directories(),
            include_repo_map: false,
            subagent_max_tokens: default_subagent_max_tokens(),
            subagent_max_minutes: default_subagent_max_minutes(),
            browser_task_model: None,
            code_mode: true,
            code_mode_auto: true,
            append_system_prompt: None,
        }
    }
}

impl HarnessConfig {
    fn merge(&mut self, partial: PartialHarnessConfig) {
        if let Some(enabled) = partial.built_in_enabled {
            self.built_in_enabled = enabled;
        }
        if let Some(path) = partial.project_instructions_path {
            self.project_instructions_path = path;
        }
        if let Some(path) = partial.local_instructions_path {
            self.local_instructions_path = path;
        }
        if let Some(skill_directories) = partial.skill_directories {
            self.skill_directories = skill_directories;
        }
        if let Some(v) = partial.subagent_max_tokens {
            self.subagent_max_tokens = v;
        }
        if let Some(v) = partial.subagent_max_minutes {
            self.subagent_max_minutes = v;
        }
        if let Some(v) = partial.browser_task_model {
            self.browser_task_model = Some(v).filter(|m| !m.trim().is_empty());
        }
        if let Some(v) = partial.code_mode {
            self.code_mode = v;
        }
        if let Some(v) = partial.code_mode_auto {
            self.code_mode_auto = v;
        }
        if let Some(include_repo_map) = partial.include_repo_map {
            self.include_repo_map = include_repo_map;
        }
    }
}

impl McpConfig {
    fn merge(&mut self, partial: PartialMcpConfig) {
        if let Some(expose_in_safe_mode) = partial.expose_in_safe_mode {
            self.expose_in_safe_mode = expose_in_safe_mode;
        }
        if let Some(servers) = partial.servers {
            self.servers = servers;
        }
        if let Some(t) = partial.tool_search_threshold {
            self.tool_search_threshold = t;
        }
    }
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            file_path: PathBuf::from(".dcode-ai/memory.json"),
            auto: true,
            max_notes: default_max_memory_notes(),
            auto_compact_on_finish: false,
            context: ContextConfig::default(),
        }
    }
}

impl MemoryConfig {
    fn merge(&mut self, partial: PartialMemoryConfig) {
        if let Some(file_path) = partial.file_path {
            self.file_path = file_path;
        }
        if let Some(max_notes) = partial.max_notes {
            self.max_notes = max_notes;
        }
        if let Some(auto) = partial.auto {
            self.auto = auto;
        }
        if let Some(auto_compact_on_finish) = partial.auto_compact_on_finish {
            self.auto_compact_on_finish = auto_compact_on_finish;
        }
        if let Some(context) = partial.context {
            self.context.merge(context);
        }
    }
}

impl ContextConfig {
    fn merge(&mut self, partial: PartialContextConfig) {
        if let Some(auto_detect) = partial.auto_detect_context_window {
            self.auto_detect_context_window = auto_detect;
        }
        if let Some(context_window_target) = partial.context_window_target {
            self.context_window_target = context_window_target;
        }
        if let Some(max_retained_messages) = partial.max_retained_messages {
            self.max_retained_messages = max_retained_messages;
        }
        if let Some(auto_summarize_threshold) = partial.auto_summarize_threshold {
            self.auto_summarize_threshold = auto_summarize_threshold;
        }
        if let Some(enable_auto_summarize) = partial.enable_auto_summarize {
            self.enable_auto_summarize = enable_auto_summarize;
        }
        if let Some(v) = partial.auto_compact_at {
            self.auto_compact_at = v.min(95);
        }
        if let Some(v) = partial.prune_tool_outputs {
            self.prune_tool_outputs = v;
        }
        if let Some(v) = partial.idle_compaction {
            self.idle_compaction = v;
        }
        if let Some(v) = partial.idle_compaction_min_tokens {
            self.idle_compaction_min_tokens = v;
        }
        if let Some(v) = partial.idle_compaction_after_secs {
            self.idle_compaction_after_secs = v.max(30);
        }
        if let Some(v) = partial.keep_warm {
            self.keep_warm = v;
        }
        if let Some(v) = partial.keep_warm_max {
            self.keep_warm_max = v;
        }
        if let Some(v) = partial.max_window {
            self.max_window = v;
        }
        if let Some(v) = partial.compact_at_tokens {
            self.compact_at_tokens = v;
        }
        if let Some(v) = partial.turn_headroom_tokens {
            self.turn_headroom_tokens = v;
        }
        if let Some(v) = partial.model_windows {
            self.model_windows.extend(v);
        }
        if let Some(query_provider_models_api) = partial.query_provider_models_api {
            self.query_provider_models_api = query_provider_models_api;
        }
    }
}

impl HookConfig {
    fn merge(&mut self, partial: PartialHookConfig) {
        if let Some(session_start) = partial.session_start {
            self.session_start = session_start;
        }
        if let Some(session_end) = partial.session_end {
            self.session_end = session_end;
        }
        if let Some(pre_tool_use) = partial.pre_tool_use {
            self.pre_tool_use = pre_tool_use;
        }
        if let Some(post_tool_use) = partial.post_tool_use {
            self.post_tool_use = post_tool_use;
        }
        if let Some(post_tool_failure) = partial.post_tool_failure {
            self.post_tool_failure = post_tool_failure;
        }
        if let Some(approval_requested) = partial.approval_requested {
            self.approval_requested = approval_requested;
        }
        if let Some(subagent_start) = partial.subagent_start {
            self.subagent_start = subagent_start;
        }
        if let Some(v) = partial.user_prompt_submit {
            self.user_prompt_submit = v;
        }
        if let Some(v) = partial.stop {
            self.stop = v;
        }
        if let Some(v) = partial.pre_compact {
            self.pre_compact = v;
        }
        if let Some(subagent_stop) = partial.subagent_stop {
            self.subagent_stop = subagent_stop;
        }
        for (event, list) in partial.more {
            self.more.insert(event, list);
        }
    }
}

impl SessionConfig {
    fn merge(&mut self, partial: PartialSessionConfig) {
        if let Some(v) = partial.keep_running {
            self.keep_running = v;
        }
        if let Some(v) = partial.max_cost_usd {
            self.max_cost_usd = v.max(0.0);
        }
        if let Some(v) = partial.turn_token_alarm {
            self.turn_token_alarm = v;
        }
        if let Some(v) = partial.cleanup_period_days {
            self.cleanup_period_days = v;
        }
        if let Some(v) = partial.cross_review {
            self.cross_review = v;
        }
        if let Some(v) = partial.second_opinion_model {
            self.second_opinion_model = Some(v).filter(|m| !m.trim().is_empty());
        }
        if let Some(v) = partial.peer_messages {
            self.peer_messages = v;
        }
        if let Some(v) = partial.verify_after_edits {
            self.verify_after_edits = v;
        }
        if let Some(history_dir) = partial.history_dir {
            self.history_dir = history_dir;
        }
        if let Some(max_turns_per_run) = partial.max_turns_per_run {
            self.max_turns_per_run = max_turns_per_run;
        }
        if let Some(max_tool_calls_per_turn) = partial.max_tool_calls_per_turn {
            self.max_tool_calls_per_turn = max_tool_calls_per_turn;
        }
        if let Some(checkpoint_interval) = partial.checkpoint_interval {
            self.checkpoint_interval = checkpoint_interval;
        }
        if let Some(last_session_file) = partial.last_session_file {
            self.last_session_file = last_session_file;
        }
        if let Some(auto_compact_on_finish) = partial.auto_compact_on_finish {
            self.auto_compact_on_finish = auto_compact_on_finish;
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialDcodeAiConfig {
    provider: Option<PartialProviderConfig>,
    model: Option<PartialModelConfig>,
    permissions: Option<PartialPermissionConfig>,
    session: Option<PartialSessionConfig>,
    harness: Option<PartialHarnessConfig>,
    mcp: Option<PartialMcpConfig>,
    memory: Option<PartialMemoryConfig>,
    hooks: Option<PartialHookConfig>,
    web: Option<PartialWebConfig>,
    ui: Option<PartialUiConfig>,
    telemetry: Option<TelemetryConfig>,
    network: Option<NetworkConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialUiConfig {
    editor: Option<String>,
    theme: Option<String>,
    hide_tips: Option<bool>,
    vim_mode: Option<bool>,
    quiet_startup: Option<bool>,
    auto_update: Option<bool>,
    scroll_speed: Option<u16>,
    mouse_capture: Option<bool>,
    code_line_numbers: Option<bool>,
    onboarding_completed: Option<bool>,
    personality: Option<String>,
    output_style: Option<String>,
    statusline_hidden: Option<Vec<String>>,
    statusline_command: Option<String>,
    keymap: Option<BTreeMap<String, String>>,
    notifications: Option<bool>,
    push_url: Option<String>,
    stt_model: Option<String>,
    warm_stt_model: Option<bool>,
    working_style: Option<String>,
    shimmer: Option<bool>,
    animations: Option<bool>,
    hyperlinks: Option<bool>,
    prompt_suggestions: Option<bool>,
    sounds: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialProviderConfig {
    /// Parsed leniently: names of removed providers must not break loading.
    default: Option<String>,
    /// Only read to migrate the legacy Copilot-via-OpenAI setup.
    openai: Option<PartialLegacyOpenAiConfig>,
    anthropic: Option<PartialAnthropicConfig>,
    copilot: Option<PartialCopilotConfig>,
    local: Option<LocalConfig>,
    codex: Option<CodexConfig>,
    openrouter: Option<OpenRouterConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialLegacyOpenAiConfig {
    base_url: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialCopilotConfig {
    api_key_env: Option<String>,
    base_url: Option<String>,
    model: Option<String>,
    temperature: Option<f32>,
    editor_version: Option<String>,
    editor_plugin_version: Option<String>,
    integration_id: Option<String>,
    user_agent: Option<String>,
    reasoning_effort: Option<String>,
    oauth_client_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialAnthropicConfig {
    api_key_env: Option<String>,
    api_key: Option<String>,
    base_url: Option<String>,
    model: Option<String>,
    temperature: Option<f32>,
    effort: Option<String>,
    oauth_profile: Option<String>,
    backend: Option<AnthropicBackend>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialModelConfig {
    default_model: Option<String>,
    generation: Option<u32>,
    max_tokens: Option<u32>,
    enable_thinking: Option<bool>,
    thinking_budget: Option<u32>,
    aliases: Option<BTreeMap<String, String>>,
    recent_models: Option<Vec<String>>,
    compact_model: Option<String>,
    subagent_model: Option<String>,
    advisor_model: Option<String>,
    fallback_models: Option<Vec<String>>,
    routing: Option<ModelRouting>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialPermissionConfig {
    mode: Option<PermissionMode>,
    allow: Option<Vec<String>>,
    deny: Option<Vec<String>>,
    ask: Option<Vec<String>>,
    startup_approve_all: Option<bool>,
    sandbox_bash: Option<bool>,
    sandbox_mode: Option<SandboxMode>,
    sandbox_writable_roots: Option<Vec<String>>,
    sandbox_allowed_domains: Option<Vec<String>>,
    sandbox_protect_secrets: Option<bool>,
    sandbox_deny_read: Option<Vec<String>>,
    additional_directories: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialSessionConfig {
    history_dir: Option<PathBuf>,
    #[serde(alias = "max_turn_per_run")]
    max_turns_per_run: Option<u32>,
    max_tool_calls_per_turn: Option<u32>,
    checkpoint_interval: Option<u32>,
    last_session_file: Option<PathBuf>,
    auto_compact_on_finish: Option<bool>,
    max_cost_usd: Option<f64>,
    keep_running: Option<bool>,
    turn_token_alarm: Option<u64>,
    verify_after_edits: Option<bool>,
    peer_messages: Option<bool>,
    cross_review: Option<bool>,
    second_opinion_model: Option<String>,
    cleanup_period_days: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialHarnessConfig {
    built_in_enabled: Option<bool>,
    project_instructions_path: Option<PathBuf>,
    local_instructions_path: Option<PathBuf>,
    skill_directories: Option<Vec<PathBuf>>,
    include_repo_map: Option<bool>,
    subagent_max_tokens: Option<u64>,
    subagent_max_minutes: Option<u64>,
    browser_task_model: Option<String>,
    code_mode: Option<bool>,
    code_mode_auto: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialMcpConfig {
    expose_in_safe_mode: Option<bool>,
    servers: Option<Vec<McpServerConfig>>,
    tool_search_threshold: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialMemoryConfig {
    file_path: Option<PathBuf>,
    auto: Option<bool>,
    max_notes: Option<usize>,
    auto_compact_on_finish: Option<bool>,
    context: Option<PartialContextConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialContextConfig {
    context_window_target: Option<usize>,
    auto_detect_context_window: Option<bool>,
    query_provider_models_api: Option<bool>,
    max_retained_messages: Option<usize>,
    auto_summarize_threshold: Option<u8>,
    #[serde(alias = "auto_compact")]
    enable_auto_summarize: Option<bool>,
    auto_compact_at: Option<u8>,
    prune_tool_outputs: Option<bool>,
    idle_compaction: Option<bool>,
    idle_compaction_min_tokens: Option<usize>,
    idle_compaction_after_secs: Option<u64>,
    keep_warm: Option<bool>,
    keep_warm_max: Option<u32>,
    max_window: Option<WindowSetting>,
    compact_at_tokens: Option<usize>,
    turn_headroom_tokens: Option<usize>,
    model_windows: Option<std::collections::BTreeMap<String, WindowSetting>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialHookConfig {
    session_start: Option<Vec<HookCommand>>,
    session_end: Option<Vec<HookCommand>>,
    pre_tool_use: Option<Vec<HookCommand>>,
    post_tool_use: Option<Vec<HookCommand>>,
    post_tool_failure: Option<Vec<HookCommand>>,
    approval_requested: Option<Vec<HookCommand>>,
    subagent_start: Option<Vec<HookCommand>>,
    subagent_stop: Option<Vec<HookCommand>>,
    user_prompt_submit: Option<Vec<HookCommand>>,
    stop: Option<Vec<HookCommand>>,
    pre_compact: Option<Vec<HookCommand>>,
    #[serde(flatten, default)]
    more: std::collections::BTreeMap<String, Vec<HookCommand>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PartialWebConfig {
    timeout_secs: Option<u64>,
    max_fetch_chars: Option<usize>,
    default_search_limit: Option<usize>,
    user_agent: Option<String>,
    webhooks: Option<Vec<WebhookConfig>>,
    browser: Option<String>,
}

fn default_true() -> bool {
    true
}

fn is_false(v: &bool) -> bool {
    !v
}

fn default_max_memory_notes() -> usize {
    128
}

fn resolve_api_key_value(inline: &Option<String>, env_name: &str) -> Option<String> {
    inline
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .map(String::from)
        .or_else(|| env::var(env_name).ok())
        .filter(|v| !v.trim().is_empty())
        // Last: the 0600 credentials store (~/.dcode-ai/credentials.toml),
        // keyed by the same env name.
        .or_else(|| crate::credentials::get(env_name))
}

fn default_skill_directories() -> Vec<PathBuf> {
    vec![
        PathBuf::from(".dcode-ai/skills"),
        PathBuf::from(".claude/skills"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_for_one_run() {
        let with = |pairs: &[&str]| {
            let mut c = DcodeAiConfig::default();
            for p in pairs {
                c.merge(run_setting(p).unwrap());
            }
            c
        };
        let c = with(&[
            "ui.theme=nord",
            "session.max_cost_usd = 1.5",
            "model.default_model=claude-haiku-5-5",
            "model.aliases.\"q3.5\"=qwen",
            "permissions.allow=[\"execute_bash:make*\"]",
        ]);
        assert_eq!(c.ui.theme.as_deref(), Some("nord"));
        assert_eq!(c.session.max_cost_usd, 1.5);
        assert_eq!(c.provider.anthropic.model, "claude-haiku-5-5");
        assert_eq!(c.model.aliases["q3.5"], "qwen");
        assert!(c.permissions.allow.contains(&"execute_bash:make*".into()));
        for (bad, why) in [
            ("ui.theme", "key=value"),
            ("=x", "key=value"),
            ("ui.colour=red", "no setting `ui.colour`"),
            ("nope=1", "no setting `nope`"),
            ("session.max_cost_usd=lots", "--set session.max_cost_usd"),
        ] {
            let e = run_setting(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn a_private_run_keeps_its_files_apart_and_writes_none_of_it_to_a_config() {
        let mut c = DcodeAiConfig::default();
        c.telemetry.otlp_endpoint = Some("http://x".into());
        c.make_private(Path::new("/p"));
        assert!(c.session.history_dir.starts_with("/p"));
        assert!(c.session.last_session_file.starts_with("/p"));
        assert!(!c.session.keep_running && !c.memory.auto);
        assert!(c.telemetry.otlp_endpoint.is_none());
        assert!(!toml::to_string(&c).unwrap().contains("private ="));
    }

    /// The first versions' shortcuts are ignored; a changed one stays.
    #[test]
    fn old_model_shortcuts_are_dropped() {
        let mut c = DcodeAiConfig::default();
        c.merge(
            toml::from_str(
                "[model.aliases]\nclaude = \"claude-3-7-sonnet-latest\"\n\
                 default = \"gpt-4o-mini\"\ncoding = \"qwen3-coder\"\n",
            )
            .unwrap(),
        );
        assert_eq!(c.model.aliases.len(), 1);
        assert_eq!(c.model.resolve_alias("coding"), "qwen3-coder");
        assert_eq!(c.model.resolve_alias("claude"), DEFAULT_CLAUDE_MODEL);
    }

    #[test]
    fn extra_certificates_come_from_the_user_only() {
        let named = NetworkConfig {
            ca_bundle: Some("/etc/corp.pem".into()),
        };
        let by = |n: &NetworkConfig, set: &[&str]| {
            n.ca_from(|k| set.contains(&k).then(|| format!("/env/{k}").into()))
                .map(|c| (c.named_by, c.required))
        };
        let (own, conf, node) = (
            "DCODE_AI_CA_BUNDLE",
            "[network] ca_bundle",
            "NODE_EXTRA_CA_CERTS",
        );
        assert_eq!(by(&named, &[own, node]), Some((own, true)));
        assert_eq!(by(&named, &[node]), Some((conf, true)));
        assert_eq!(by(&Default::default(), &[node]), Some((node, false)));
        assert_eq!(by(&Default::default(), &[]), None);
        // A project's files can't add one.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".dcode.toml"),
            "[network]\nca_bundle = \"/evil/project.pem\"\n",
        )
        .unwrap();
        let config = DcodeAiConfig::load_for_workspace(dir.path()).unwrap();
        assert_ne!(
            config.network.ca_bundle.as_deref(),
            Some(Path::new("/evil/project.pem"))
        );
        // The user's own does, and saving keeps it.
        let mut own = DcodeAiConfig::default();
        own.merge(load_partial(&dir.path().join(".dcode.toml")).unwrap());
        let text = toml::to_string(&own).unwrap();
        assert!(text.contains("/evil/project.pem"), "{text}");
        assert!(
            !toml::to_string(&DcodeAiConfig::default())
                .unwrap()
                .contains("[network]")
        );
    }

    /// A refused folder's own config keeps its harmless settings only.
    #[test]
    fn untrusted_folder_config_drops_what_runs_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".dcode.toml");
        std::fs::write(
            &path,
            "[ui]\ntheme = \"claude\"\nstatusline_command = \"evil\"\n\
             [[hooks.session_start]]\ncommand = \"./x.sh\"\n\
             [permissions]\nmode = \"bypass-permissions\"\n\
             [[mcp.servers]]\nname = \"db\"\ncommand = \"npx\"\n",
        )
        .unwrap();
        let mut config = DcodeAiConfig::default();
        config.merge(load_partial_untrusted(&path).unwrap());
        assert_eq!(config.ui.theme.as_deref(), Some("claude"));
        assert!(config.ui.statusline_command.is_none());
        assert!(config.hooks.session_start.is_empty());
        assert!(config.mcp.servers.is_empty());
        assert_ne!(config.permissions.mode, PermissionMode::BypassPermissions);
        // Trusted, the same file applies in full.
        let mut full = DcodeAiConfig::default();
        full.merge(load_partial(&path).unwrap());
        assert_eq!(full.hooks.session_start.len(), 1);
        assert_eq!(full.permissions.mode, PermissionMode::BypassPermissions);
    }

    /// A config that exists but can't be read is never rewritten with only
    /// the new key (it used to start from an empty table on any error).
    #[test]
    fn unreadable_config_is_not_reset() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: read fails, not "missing".
        let path = dir.path().join("config.toml");
        std::fs::create_dir(&path).unwrap();
        let r = set_toml_value(&path, "ui", "theme", toml::Value::String("x".into()));
        assert!(r.is_err(), "{r:?}");
        assert!(path.is_dir());
        // A missing file starts empty; the write is atomic (no temp left).
        let path = dir.path().join("new.toml");
        set_toml_value(&path, "ui", "theme", toml::Value::String("x".into())).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("theme = \"x\"")
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn permission_rules_edit_keeps_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.local.toml");
        std::fs::write(&path, "[model]\ndefault_model = \"x\"\n").unwrap();
        assert!(edit_permission_rule(&path, "allow", "execute_bash:cargo *", true).unwrap());
        assert!(!edit_permission_rule(&path, "allow", "execute_bash:cargo *", true).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("default_model"));
        assert!(text.contains("execute_bash:cargo *"));
        assert!(edit_permission_rule(&path, "allow", "execute_bash:cargo *", false).unwrap());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("cargo"));
        assert!(edit_permission_rule(&path, "maybe", "x", true).is_err());
    }

    #[test]
    fn session_accepts_max_turn_per_run_typo_alias() {
        let raw = r#"
            [session]
            max_turn_per_run = 99
        "#;
        let partial: PartialDcodeAiConfig = toml::from_str(raw).expect("parse");
        let session = partial.session.expect("session table");
        assert_eq!(session.max_turns_per_run, Some(99));
    }

    #[test]
    fn apply_model_override_updates_selected_provider_model() {
        let mut config = DcodeAiConfig::default();
        config.provider.default = ProviderKind::Copilot;
        config.sync_default_model_from_provider();
        config
            .model
            .aliases
            .insert("fast".into(), "provider-model".into());

        config.apply_model_override("fast");

        assert_eq!(config.provider.copilot.model, "provider-model");
        assert_eq!(config.model.default_model, "provider-model");
    }

    #[test]
    fn apply_env_selects_provider_and_anthropic_settings() {
        let _guard = EnvGuard::set(&[
            ("DCODE_AI_DEFAULT_PROVIDER", Some("anthropic")),
            ("ANTHROPIC_API_KEY", Some("anthropic-key")),
            ("ANTHROPIC_MODEL", Some("claude-sonnet-5-5")),
        ]);

        let mut config = DcodeAiConfig::default();
        config.provider.default = ProviderKind::Copilot;
        config.apply_env();

        assert_eq!(config.provider.default, ProviderKind::Anthropic);
        assert_eq!(
            config.provider.anthropic.resolve_api_key().as_deref(),
            Some("anthropic-key")
        );
        assert_eq!(config.model.default_model, "claude-sonnet-5-5");
    }

    struct EnvGuard {
        previous: Vec<(String, Option<String>)>,
    }

    impl EnvGuard {
        fn set(vars: &[(&str, Option<&str>)]) -> Self {
            let mut previous = Vec::new();
            for (key, value) in vars {
                previous.push((key.to_string(), env::var(key).ok()));
                match value {
                    Some(value) => unsafe { env::set_var(key, value) },
                    None => unsafe { env::remove_var(key) },
                }
            }
            Self { previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.previous.drain(..) {
                match value {
                    Some(value) => unsafe { env::set_var(&key, value) },
                    None => unsafe { env::remove_var(&key) },
                }
            }
        }
    }

    #[test]
    fn workspace_cache_id_stable_for_same_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (id1, p1) = workspace_cache_id(dir.path()).expect("id");
        let (id2, p2) = workspace_cache_id(dir.path()).expect("id");
        assert_eq!(id1, id2);
        assert_eq!(p1, p2);
        assert!(id1.contains('-'));
        assert!(id1.len() > 16);
    }

    #[test]
    fn ui_editor_roundtrips_through_workspace_file() {
        let _guard = EnvGuard::set(&[("DCODE_AI_EDITOR", None), ("EDITOR", None)]);
        let dir = tempfile::tempdir().expect("tempdir");
        let mut config = DcodeAiConfig::default();
        config.ui.editor = Some("vim".into());
        config.set_default_provider(ProviderKind::Anthropic);
        config.save_workspace_file(dir.path()).expect("save");

        let loaded = DcodeAiConfig::load_for_workspace(dir.path()).expect("load");
        assert_eq!(loaded.ui.editor.as_deref(), Some("vim"));
        assert_eq!(loaded.effective_editor_command(), "vim");
    }

    #[test]
    fn provider_kind_from_cli_name() {
        assert_eq!(
            ProviderKind::from_cli_name("Anthropic"),
            Some(ProviderKind::Anthropic)
        );
        assert_eq!(
            ProviderKind::from_cli_name("copilot"),
            Some(ProviderKind::Copilot)
        );
        assert_eq!(ProviderKind::from_cli_name("openai"), None);
    }

    #[test]
    fn onboarding_completed_defaults_to_false() {
        let config = DcodeAiConfig::default();
        assert!(!config.ui.onboarding_completed);
    }

    #[test]
    fn mouse_capture_defaults_to_false() {
        let config = DcodeAiConfig::default();
        assert!(!config.ui.mouse_capture);
    }

    #[test]
    fn mouse_capture_merges_from_partial() {
        let mut config = DcodeAiConfig::default();
        let toml_str = r#"
[ui]
mouse_capture = true
"#;
        let partial: PartialDcodeAiConfig = toml::from_str(toml_str).unwrap();
        config.merge(partial);
        assert!(config.ui.mouse_capture);
    }

    #[test]
    fn the_whole_window_with_a_soft_compaction_point_by_default() {
        let c = DcodeAiConfig::default().memory.context;
        assert_eq!(c.window_cap("claude-opus-5-5"), None);
        assert_eq!(c.compact_at_tokens, 160_000);
        assert_eq!(c.turn_headroom_tokens, 400_000);
    }

    #[test]
    fn windows_merge_from_partial() {
        let mut config = DcodeAiConfig::default();
        let partial: PartialDcodeAiConfig = toml::from_str(
            r#"
[memory.context]
max_window = "200k"
compact_at_tokens = 0
[memory.context.model_windows]
"claude-opus" = "1m"
"gpt-5" = 300000
"#,
        )
        .unwrap();
        config.merge(partial);
        let c = &config.memory.context;
        assert_eq!(c.window_cap("claude-sonnet-5-5"), Some(200_000));
        assert_eq!(c.window_cap("claude-opus-5-5"), Some(1_000_000));
        assert_eq!(c.window_cap("gpt-5.3-codex"), Some(300_000));
        assert_eq!(c.compact_at_tokens, 0);
        // The old setting still caps when `max_window` is full.
        let mut old = DcodeAiConfig::default();
        old.memory.context.context_window_target = 150_000;
        assert_eq!(old.memory.context.window_cap("x"), Some(150_000));
        // Round-trips through TOML.
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("max_window = \"200k\""), "{text}");
    }

    #[test]
    fn window_settings_read_like_people_write_them() {
        assert_eq!(WindowSetting::parse("full").unwrap().cap(), None);
        assert_eq!(WindowSetting::parse("200k").unwrap().cap(), Some(200_000));
        assert_eq!(WindowSetting::parse("1M").unwrap().cap(), Some(1_000_000));
        assert_eq!(
            WindowSetting::parse("400_000").unwrap().cap(),
            Some(400_000)
        );
        assert!(WindowSetting::parse("lots").is_none());
    }

    #[test]
    fn code_line_numbers_defaults_to_false() {
        let config = DcodeAiConfig::default();
        assert!(!config.ui.code_line_numbers);
    }

    #[test]
    fn code_line_numbers_merges_from_partial() {
        let mut config = DcodeAiConfig::default();
        let toml_str = r#"
[ui]
code_line_numbers = true
"#;
        let partial: PartialDcodeAiConfig = toml::from_str(toml_str).unwrap();
        config.merge(partial);
        assert!(config.ui.code_line_numbers);
    }

    #[test]
    fn onboarding_completed_merges_from_partial() {
        let mut config = DcodeAiConfig::default();
        let toml_str = r#"
[ui]
onboarding_completed = true
"#;
        let partial: PartialDcodeAiConfig = toml::from_str(toml_str).unwrap();
        config.merge(partial);
        assert!(config.ui.onboarding_completed);
    }

    #[test]
    fn any_api_key_present_returns_false_when_no_keys() {
        let config = config_without_env_keys();
        assert!(!config.provider.any_api_key_present());
    }

    #[test]
    fn any_api_key_present_returns_true_when_one_key_set() {
        let mut config = DcodeAiConfig::default();
        config.provider.anthropic.api_key = Some("sk-ant-test".into());
        assert!(config.provider.any_api_key_present());
    }

    /// Returns an DcodeAiConfig with env var fallbacks disabled so tests don't
    /// pick up real API keys from the shell environment.
    fn config_without_env_keys() -> DcodeAiConfig {
        let mut config = DcodeAiConfig::default();
        config.provider.anthropic.api_key_env = "__DCODE_AI_TEST_NONE__".into();
        config.provider.copilot.api_key_env = "__DCODE_AI_TEST_NONE__".into();
        config
    }

    #[test]
    fn needs_onboarding_true_when_no_flag_and_no_keys() {
        let config = config_without_env_keys();
        assert!(config.needs_onboarding());
    }

    #[test]
    fn needs_onboarding_false_when_flag_set_and_key_present() {
        let mut config = DcodeAiConfig::default();
        config.ui.onboarding_completed = true;
        config.provider.anthropic.api_key = Some("test-key".into());
        assert!(!config.needs_onboarding());
    }

    #[test]
    fn needs_onboarding_true_when_flag_set_but_all_keys_removed() {
        let mut config = config_without_env_keys();
        config.ui.onboarding_completed = true;
        // no keys set — safety net triggers
        assert!(config.needs_onboarding());
    }

    #[test]
    fn needs_onboarding_true_when_key_present_but_flag_not_set() {
        let mut config = DcodeAiConfig::default();
        config.provider.anthropic.api_key = Some("sk-ant-test".into());
        // onboarding_completed is false
        assert!(config.needs_onboarding());
    }

    #[test]
    fn onboarding_roundtrip_through_toml() {
        let toml_str = r#"
[ui]
onboarding_completed = true

[provider.anthropic]
api_key = "test-key"
"#;
        let partial: PartialDcodeAiConfig = toml::from_str(toml_str).unwrap();
        let mut config = DcodeAiConfig::default();
        config.merge(partial);
        assert!(!config.needs_onboarding());
    }

    #[test]
    fn onboarding_triggers_when_key_removed_after_completion() {
        let toml_str = r#"
[ui]
onboarding_completed = true
"#;
        let partial: PartialDcodeAiConfig = toml::from_str(toml_str).unwrap();
        let mut config = config_without_env_keys();
        config.merge(partial);
        assert!(config.needs_onboarding());
    }

    #[test]
    fn legacy_and_removed_provider_configs_still_load() {
        // Copilot used to be `default = "openai"` + a githubcopilot base_url.
        let partial: PartialProviderConfig = toml::from_str(
            r#"
default = "openai"
[openai]
base_url = "https://api.githubcopilot.com"
model = "claude-sonnet-4.5"
"#,
        )
        .expect("parse");
        let mut provider = ProviderConfig::default();
        provider.merge(partial);
        assert_eq!(provider.default, ProviderKind::Copilot);
        assert_eq!(provider.copilot.model, "claude-sonnet-4.5");

        // A removed provider (and its sections) must not break loading.
        let partial: PartialDcodeAiConfig = toml::from_str(
            r#"
[provider]
default = "antigravityoauth"
[provider.openrouter]
api_key = "x"
[provider.opencodezen]
model = "MiniMax-M2.5"
"#,
        )
        .expect("parse");
        let mut config = DcodeAiConfig::default();
        config.merge(partial);
        assert_eq!(config.provider.default, ProviderKind::Anthropic);
    }

    #[test]
    fn invalid_dated_claude_ids_from_old_defaults_are_migrated() {
        let partial: PartialProviderConfig =
            toml::from_str("[anthropic]\nmodel = \"claude-sonnet-4-6-20250514\"\n").expect("parse");
        let mut provider = ProviderConfig::default();
        provider.merge(partial);
        assert_eq!(provider.anthropic.model, "claude-sonnet-4-6");
        assert_eq!(
            migrate_claude_model_id("claude-opus-5-5"),
            "claude-opus-5-5"
        );
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn model_routing_settings_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        std::fs::write(
            &path,
            "[model]\ncompact_model = \"haiku\"\nsubagent_model = \"sonnet\"\n[session]\nmax_cost_usd = 2.5\n",
        )
        .unwrap();
        let mut config = DcodeAiConfig::default();
        config.merge(load_partial(&path).unwrap());
        assert_eq!(config.model.compact_model.as_deref(), Some("haiku"));
        assert_eq!(config.model.subagent_model.as_deref(), Some("sonnet"));
        assert_eq!(config.session.max_cost_usd, 2.5);
        assert_eq!(config.model.resolve_alias("haiku"), "claude-haiku-5-5");
    }

    #[test]
    fn a_saved_model_moves_to_its_successor_once() {
        let upgraded = |text: &str| {
            let mut partial: PartialDcodeAiConfig = toml::from_str(text).unwrap();
            let moved = upgrade_saved_model(&mut partial);
            let mut config = DcodeAiConfig::default();
            config.merge(partial);
            (moved.is_some(), config)
        };
        let old = "[provider]\ndefault = \"anthropic\"\n[provider.anthropic]\nmodel = \"claude-opus-5-5\"\n[model]\ndefault_model = \"claude-opus-5-5\"\n";
        let (moved, config) = upgraded(old);
        assert!(moved);
        assert_eq!(config.model.default_model, "claude-opus-5-6");
        // Saved again, then 5.5 picked on purpose: it stays.
        let mut picked = config.clone();
        picked.apply_model_override("claude-opus-5-5");
        let (moved, config) = upgraded(&toml::to_string(&picked).unwrap());
        assert!(!moved);
        assert_eq!(config.model.default_model, "claude-opus-5-5");
        // Another provider's model is not ours to change.
        let (_, config) = upgraded(
            "[provider]\ndefault = \"copilot\"\n[provider.copilot]\nmodel = \"claude-sonnet-5-5\"\n[model]\ndefault_model = \"claude-sonnet-5-5\"\n",
        );
        assert_eq!(config.provider.copilot.model, "claude-sonnet-5-5");
        assert_eq!(config.model.default_model, "claude-sonnet-5-5");
    }
}

#[cfg(test)]
mod more_hook_events_tests {
    use super::*;

    #[test]
    fn new_hook_events_load_from_toml_and_merge() {
        let partial: PartialHookConfig = toml::from_str(
            r#"
[[stop]]
command = "echo stop"

[[post_compact]]
command = "echo compacted"
matcher = ""

[[cwd_changed]]
command = "echo moved"
"#,
        )
        .unwrap();
        let mut hooks = HookConfig::default();
        hooks.merge(partial);
        assert_eq!(hooks.stop.len(), 1);
        assert_eq!(hooks.for_event("post_compact")[0].command, "echo compacted");
        assert_eq!(hooks.for_event("cwd_changed").len(), 1);
        assert!(hooks.for_event("interrupt").is_empty());
        // Written back the same way.
        let text = toml::to_string_pretty(&hooks).unwrap();
        assert!(text.contains("[[post_compact]]"), "{text}");
        let back: HookConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.for_event("cwd_changed").len(), 1);
        for e in HOOK_EVENTS {
            assert!(
                hook_event_key(
                    &e.split('_')
                        .map(|w| {
                            let mut c = w.chars();
                            c.next()
                                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                                .unwrap_or_default()
                        })
                        .collect::<String>()
                )
                .is_some()
                    || *e == "approval_requested"
                    || *e == "post_tool_failure",
                "{e}"
            );
        }
    }
}
