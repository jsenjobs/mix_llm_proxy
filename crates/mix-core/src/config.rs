//! Configuration: the single source of truth, validated and hot-reloaded.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use arc_swap::ArcSwap;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::protocol::Protocol;

/// Shared, atomically swapped configuration.
pub type SharedConfig = Arc<ArcSwap<Config>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub providers: BTreeMap<String, Provider>,
    pub failover: FailoverConfig,
    pub mapped_models: BTreeMap<String, MappedModel>,
    pub agents: AgentsConfig,
    pub keys: KeysConfig,
    pub ui: UiConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub listen: String,
    pub inbound_token: String,
    pub connect_timeout_ms: u64,
    pub stream_first_byte_timeout_ms: u64,
    pub stream_idle_timeout_ms: u64,
    pub non_stream_timeout_ms: u64,
    pub inject_stream_usage: bool,
    pub log_retention_days: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: "127.0.0.1:15722".into(),
            inbound_token: String::new(),
            connect_timeout_ms: 10_000,
            stream_first_byte_timeout_ms: 60_000,
            // Long reasoning models can stay silent for minutes between chunks;
            // keepalive pings keep clients alive while this bounds dead upstreams.
            stream_idle_timeout_ms: 600_000,
            non_stream_timeout_ms: 600_000,
            inject_stream_usage: true,
            log_retention_days: 30,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provider {
    pub base_url: String,
    pub api_key: String,
    /// Per-protocol base URL overrides, keyed by `Protocol::key()`.
    pub base_url_overrides: BTreeMap<String, String>,
    pub auth_header: Option<String>,
    /// Extra outbound request headers. Applied after forwarded/auth headers so
    /// a configured entry overrides the same header on the upstream request.
    pub headers: BTreeMap<String, String>,
    pub inject_stream_usage: Option<bool>,
    /// Endpoint families the provider itself accepted during probing.
    pub protocols: BTreeSet<Protocol>,
    /// Models advertised by `GET /models`, with per-model protocol overrides.
    pub models: Vec<ProviderModel>,
}

impl Provider {
    pub fn protocols_for_model(&self, model: &str) -> BTreeSet<Protocol> {
        self.models
            .iter()
            .find(|candidate| candidate.id == model)
            .and_then(|candidate| candidate.protocols.clone())
            .filter(|protocols| !protocols.is_empty())
            .unwrap_or_else(|| self.protocols.clone())
    }

    pub fn supports_model_protocol(&self, model: &str, protocol: Protocol) -> bool {
        let supported = self.protocols_for_model(model);
        // An unprobed provider is still usable: existing configuration keeps
        // working, while a probe narrows it to the protocols it advertised.
        supported.is_empty() || supported.contains(&protocol)
    }
}

/// Validate custom provider headers against HTTP header name/value rules.
pub fn validate_headers(headers: &BTreeMap<String, String>) -> Result<(), String> {
    for (name, value) in headers {
        if name.trim() != name || name.is_empty() {
            return Err(format!("invalid header name `{name}`"));
        }
        reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("invalid header name `{name}`"))?;
        reqwest::header::HeaderValue::from_str(value)
            .map_err(|_| format!("invalid header value for `{name}`"))?;
    }
    Ok(())
}

/// Parse a JSON object of header name → value into the provider header map.
/// Scalars are accepted for convenience; nested values are rejected.
pub fn parse_headers_json(text: &str) -> Result<BTreeMap<String, String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(BTreeMap::new());
    }
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Headers 需要是合法 JSON: {error}"))?;
    let serde_json::Value::Object(map) = value else {
        return Err("Headers 需要是 JSON 对象，例如 {\"x-foo\":\"bar\"}".into());
    };
    let mut headers = BTreeMap::new();
    for (name, value) in map {
        let value = match value {
            serde_json::Value::String(text) => text,
            serde_json::Value::Number(number) => number.to_string(),
            serde_json::Value::Bool(flag) => flag.to_string(),
            _ => {
                return Err(format!("Header `{name}` 的值必须是字符串、数字或布尔值"));
            }
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("Header 名称不能为空".into());
        }
        headers.insert(name, value);
    }
    validate_headers(&headers)?;
    Ok(headers)
}

/// One model advertised by a provider. Protocol support belongs to this
/// provider-side model, never to an external mapped model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderModel {
    pub id: String,
    pub display_name: Option<String>,
    pub context_window: Option<u64>,
    /// `None` means "use the provider's endpoint capabilities".
    pub protocols: Option<BTreeSet<Protocol>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MappedModel {
    pub context_window: Option<u64>,
    /// One ordered failover list. A request filters this list to targets whose
    /// provider-side model supports the inbound protocol, keeping this order.
    pub targets: Vec<Target>,
    /// Runs before an upstream request; returning true skips this target.
    pub request_script: Option<String>,
    /// Runs after an upstream response; returning true fails over.
    pub response_script: Option<String>,
}

/// The context window assumed when a mapped model does not set one.
pub const DEFAULT_CONTEXT_WINDOW: u64 = 1_000_000;

impl MappedModel {
    /// The configured context window, or the default 1M. CLI harnesses clamp
    /// their own context budget to this, so a missing value must not degrade
    /// to the target provider's built-in default.
    pub fn context_window_or_default(&self) -> u64 {
        self.context_window.unwrap_or(DEFAULT_CONTEXT_WINDOW)
    }

    /// The protocols this external model can expose, derived from its targets.
    pub fn protocols(&self, config: &Config) -> BTreeSet<Protocol> {
        let mut protocols = BTreeSet::new();
        for target in &self.targets {
            if let Some(provider) = config.providers.get(&target.provider) {
                protocols.extend(provider.protocols_for_model(&target.model));
            }
        }
        protocols
    }

    pub fn targets_for_protocol<'a>(
        &'a self,
        config: &'a Config,
        protocol: Protocol,
    ) -> impl Iterator<Item = &'a Target> + 'a {
        self.targets.iter().filter(move |target| {
            config
                .providers
                .get(&target.provider)
                .is_some_and(|provider| provider.supports_model_protocol(&target.model, protocol))
        })
    }

    pub fn supports_protocol(&self, config: &Config, protocol: Protocol) -> bool {
        self.targets_for_protocol(config, protocol).next().is_some()
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MappedModelWire {
    context_window: Option<u64>,
    targets: Vec<Target>,
    failover_script: Option<String>,
    request_script: Option<String>,
    response_script: Option<String>,
    // Read-only compatibility with the original per-protocol configuration.
    messages: Vec<Target>,
    responses: Vec<Target>,
    chat: Vec<Target>,
}

impl<'de> Deserialize<'de> for MappedModel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = MappedModelWire::deserialize(deserializer)?;
        let mut targets = Vec::new();
        let mut seen = BTreeSet::new();
        for target in wire
            .targets
            .into_iter()
            .chain(wire.messages)
            .chain(wire.responses)
            .chain(wire.chat)
        {
            let key = (target.provider.clone(), target.model.clone());
            if seen.insert(key) {
                targets.push(target);
            }
        }
        // A mapped model without an explicit window gets the default 1M, so
        // every consumer (exposure, takeover configs) sees a concrete value.
        Ok(Self {
            context_window: Some(wire.context_window.unwrap_or(DEFAULT_CONTEXT_WINDOW)),
            targets,
            request_script: wire.request_script,
            response_script: wire.response_script.or(wire.failover_script),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub provider: String,
    pub model: String,
    /// Store detailed request/response payloads only when this target fails.
    pub log_io_on_failure: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailoverConfig {
    pub status: Vec<u16>,
    pub transfer_on_401_403: bool,
    pub circuit_failure_threshold: u32,
    pub circuit_error_rate: f64,
    pub circuit_min_requests: u32,
    pub circuit_window_secs: u64,
    pub circuit_cooldown_secs: u64,
    pub max_attempts: usize,
    /// Legacy/default response intercept script.
    pub default_script: Option<String>,
    /// Default request intercept script.
    pub default_request_script: Option<String>,
}

impl Default for FailoverConfig {
    fn default() -> Self {
        Self {
            status: vec![408, 429, 500, 502, 503, 504],
            transfer_on_401_403: true,
            circuit_failure_threshold: 4,
            circuit_error_rate: 0.6,
            circuit_min_requests: 10,
            circuit_window_secs: 90,
            circuit_cooldown_secs: 60,
            max_attempts: 0,
            default_script: None,
            default_request_script: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentsConfig {
    pub harnesses: BTreeMap<String, HarnessConfigs>,
}

impl AgentsConfig {
    pub fn get(&self, harness: &str) -> Option<&HarnessConfigs> {
        self.harnesses.get(harness)
    }

    pub fn get_mut(&mut self, harness: &str) -> Option<&mut HarnessConfigs> {
        self.harnesses.get_mut(harness)
    }

    pub fn get_or_insert_mut(&mut self, harness: &str) -> &mut HarnessConfigs {
        self.harnesses.entry(harness.to_string()).or_default()
    }

    pub fn set(&mut self, harness: &str, configs: HarnessConfigs) {
        self.harnesses.insert(harness.to_string(), configs);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &HarnessConfigs)> {
        self.harnesses
            .iter()
            .map(|(key, configs)| (key.as_str(), configs))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut HarnessConfigs)> {
        self.harnesses
            .iter_mut()
            .map(|(key, configs)| (key.as_str(), configs))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessStatus {
    #[default]
    Off,
    /// The namespaced HTTP route is live, but no harness config is written.
    Http,
    /// HTTP route is live and this profile overwrites the harness default.
    Takeover,
}

impl HarnessStatus {
    pub fn is_http(self) -> bool {
        !matches!(self, HarnessStatus::Off)
    }

    pub fn label(self) -> &'static str {
        match self {
            HarnessStatus::Off => "关闭",
            HarnessStatus::Http => "仅 HTTP",
            HarnessStatus::Takeover => "接管",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub name: String,
    pub status: HarnessStatus,
    pub mapped_models: Vec<String>,
    /// Logical role → exposed model id. Most harnesses use `default`;
    /// Claude additionally uses `sonnet`/`opus`/`fable`/`haiku`.
    pub roles: BTreeMap<String, String>,
    /// dsh profiles the takeover writes (empty means every installed profile).
    pub profiles: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HarnessConfigs {
    pub configs: Vec<AgentConfig>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct HarnessConfigsWire {
    configs: Vec<AgentConfig>,
    enabled: bool,
    mapped_models: Vec<String>,
    roles: BTreeMap<String, String>,
    profiles: Vec<String>,
}

impl<'de> Deserialize<'de> for HarnessConfigs {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = HarnessConfigsWire::deserialize(deserializer)?;
        if !wire.configs.is_empty() {
            return Ok(Self {
                configs: wire.configs,
            });
        }
        // Legacy single-profile form: enabled meant takeover.
        if wire.enabled
            || !wire.mapped_models.is_empty()
            || !wire.roles.is_empty()
            || !wire.profiles.is_empty()
        {
            Ok(Self {
                configs: vec![AgentConfig {
                    name: "default".into(),
                    status: if wire.enabled {
                        HarnessStatus::Takeover
                    } else {
                        HarnessStatus::Off
                    },
                    mapped_models: wire.mapped_models,
                    roles: wire.roles,
                    profiles: wire.profiles,
                }],
            })
        } else {
            Ok(Self::default())
        }
    }
}

impl HarnessConfigs {
    pub fn get(&self, name: &str) -> Option<&AgentConfig> {
        self.configs.iter().find(|config| config.name == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut AgentConfig> {
        self.configs.iter_mut().find(|config| config.name == name)
    }

    pub fn takeover(&self) -> Option<&AgentConfig> {
        self.configs
            .iter()
            .find(|config| config.status == HarnessStatus::Takeover)
    }

    pub fn takeover_mut(&mut self) -> Option<&mut AgentConfig> {
        self.configs
            .iter_mut()
            .find(|config| config.status == HarnessStatus::Takeover)
    }

    pub fn active(&self) -> impl Iterator<Item = &AgentConfig> {
        self.configs.iter().filter(|config| config.status.is_http())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyPreset {
    #[default]
    Traditional,
    Vim,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysConfig {
    pub preset: KeyPreset,
    pub bindings: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub language: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: "zh".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config io: {0}")]
    Io(#[from] std::io::Error),
    #[error("config parse: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("config serialize: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("config validation failed: {0:?}")]
    Validation(Vec<ValidationError>),
    #[error("database: {0}")]
    Database(#[from] rusqlite::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub field: String,
    pub message: String,
}

impl ValidationError {
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl Config {
    /// The app's data directory: where the one SQLite database lives.
    ///
    /// `MIX_LLM_PROXY_HOME` overrides it (tests and portable installs).
    /// Otherwise the platform's per-app data location, on every OS at
    /// `.../mix-llm-proxy`:
    ///
    /// - macOS and Linux: `$XDG_DATA_HOME/mix-llm-proxy`, default `~/.local/share/mix-llm-proxy`
    /// - Windows: `%LOCALAPPDATA%\\mix-llm-proxy`
    pub fn home() -> PathBuf {
        if let Ok(home) = std::env::var("MIX_LLM_PROXY_HOME") {
            return PathBuf::from(home);
        }
        if cfg!(target_os = "windows") {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                return PathBuf::from(local).join("mix-llm-proxy");
            }
        } else if let Ok(data) = std::env::var("XDG_DATA_HOME") {
            return PathBuf::from(data).join("mix-llm-proxy");
        }
        let user_home = user_home_dir();
        PathBuf::from(user_home)
            .join(".local")
            .join("share")
            .join("mix-llm-proxy")
    }

    /// The single database: configuration, logs and the probe cache.
    pub fn database_path() -> PathBuf {
        Self::home().join("mix-llm-proxy.db")
    }

    /// Read the configuration out of the database (`sqlite`, table `settings`).
    pub fn load_db(connection: &rusqlite::Connection) -> Result<Config, ConfigError> {
        let text: Option<String> = connection
            .query_row(
                "SELECT value FROM settings WHERE key = 'config'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let mut config = match text {
            Some(text) => {
                let mut config: Config = toml::from_str(&text)?;
                migrate_stream_idle_timeout(connection, &mut config)?;
                config
            }
            None => {
                let mut config = Config::default();
                migrate_stream_idle_timeout(connection, &mut config)?;
                config
            }
        };
        config.hydrate_probe_cache(connection);
        Ok(config)
    }

    /// Merge persisted provider capabilities into the configuration. The probe
    /// cache is the authoritative source of model protocol support, so a
    /// headless `serve` sees exactly what the TUI last discovered.
    fn hydrate_probe_cache(&mut self, connection: &rusqlite::Connection) {
        let Ok(entries) = crate::logstore::load_probe_cache(connection) else {
            return;
        };
        for (provider, text) in entries {
            let Ok(report) = serde_json::from_str::<crate::probe::ProbeReport>(&text) else {
                continue;
            };
            self.apply_probe_report(&provider, &report);
        }
    }

    /// Copy one provider probe into the provider layer. A usage-only refresh
    /// carries no capabilities and must not erase a previous full probe.
    pub fn apply_probe_report(
        &mut self,
        provider: &str,
        report: &crate::probe::ProbeReport,
    ) -> bool {
        if report.protocols.is_empty() && report.models.is_empty() && report.models_error.is_none()
        {
            return false;
        }
        let Some(entry) = self.providers.get_mut(provider) else {
            return false;
        };
        let mut changed = false;
        if !report.protocols.is_empty() && entry.protocols != report.protocols {
            entry.protocols = report.protocols.clone();
            changed = true;
        }
        if !report.models.is_empty() || report.models_error.is_none() {
            let models: Vec<ProviderModel> = report
                .models
                .iter()
                .map(|model| ProviderModel {
                    id: model.id.clone(),
                    display_name: model.display_name.clone(),
                    context_window: model.context_window,
                    protocols: model.protocols.clone(),
                })
                .collect();
            if entry.models != models {
                entry.models = models;
                changed = true;
            }
        }
        changed
    }

    /// Write the configuration into the database inside one transaction.
    pub fn save_db(&self, connection: &rusqlite::Connection) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(self)?;
        connection.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('config', ?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            rusqlite::params![text, now_ms()],
        )?;
        Ok(())
    }

    /// Give every registered harness a default profile when its section is
    /// missing or empty. Older migrations could leave `configs = []`, which
    /// hid the harness (notably `claude`) from the Harness page.
    pub fn ensure_harness_defaults(&mut self) {
        for kind in crate::takeover::AgentKind::all() {
            let configs = self.agents.get_or_insert_mut(kind.key());
            if configs.configs.is_empty() {
                configs.configs.push(AgentConfig {
                    name: "default".into(),
                    ..AgentConfig::default()
                });
            }
        }
    }

    /// Structural validation. Script compilation is checked by `Scripts`.
    pub fn validate(&self) -> Vec<ValidationError> {
        let mut errors = Vec::new();
        for (name, provider) in &self.providers {
            if let Err(message) = validate_headers(&provider.headers) {
                errors.push(ValidationError::new(
                    format!("providers.{name}.headers"),
                    message,
                ));
            }
        }
        for (name, mm) in &self.mapped_models {
            for target in &mm.targets {
                if !self.providers.contains_key(&target.provider) {
                    errors.push(ValidationError::new(
                        format!("mapped_models.{name}.targets"),
                        format!("unknown provider `{}`", target.provider),
                    ));
                }
                if target.model.trim().is_empty() {
                    errors.push(ValidationError::new(
                        format!("mapped_models.{name}.targets"),
                        "empty remote model name",
                    ));
                }
            }
            if mm.targets.is_empty() {
                errors.push(ValidationError::new(
                    format!("mapped_models.{name}"),
                    "no provider model target",
                ));
            }
        }
        for (key, _) in self.agents.iter() {
            if crate::takeover::AgentKind::from_key(key).is_none() {
                errors.push(ValidationError::new(
                    format!("agents.{key}"),
                    format!("unknown harness `{key}`"),
                ));
            }
        }
        for agent in crate::takeover::AgentKind::all() {
            let Some(configs) = self.agents.get(agent.key()) else {
                continue;
            };
            let protocol = agent.protocol();
            let mut seen = BTreeSet::new();
            let mut takeover = 0;
            for cfg in &configs.configs {
                let field = format!("agents.{}.configs.{}", agent.key(), cfg.name);
                if cfg.name.is_empty()
                    || !cfg
                        .name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                {
                    errors.push(ValidationError::new(
                        field.clone(),
                        "配置名只能包含 ASCII 字母、数字、-、_、.",
                    ));
                }
                if !seen.insert(cfg.name.clone()) {
                    errors.push(ValidationError::new(
                        field.clone(),
                        format!("duplicate harness config `{}`", cfg.name),
                    ));
                }
                if cfg.status == HarnessStatus::Takeover {
                    takeover += 1;
                }
                if !cfg.status.is_http() {
                    continue;
                }
                for model in &cfg.mapped_models {
                    if !self.mapped_models.contains_key(model) {
                        errors.push(ValidationError::new(
                            format!("{field}.mapped_models"),
                            format!("unknown mapped model `{model}`"),
                        ));
                    }
                    let has_chain = self
                        .mapped_models
                        .get(model)
                        .is_some_and(|mapped| mapped.supports_protocol(self, protocol));
                    if !has_chain {
                        errors.push(ValidationError::new(
                            format!("{field}.mapped_models"),
                            format!(
                                "`{model}` has no target supporting {} (this harness only speaks {})",
                                protocol.key(),
                                protocol.key()
                            ),
                        ));
                    }
                }
                for (role, model) in &cfg.roles {
                    if !agent.roles().contains(&role.as_str()) {
                        errors.push(ValidationError::new(
                            format!("{field}.roles.{role}"),
                            format!("unknown role `{role}` for {}", agent.key()),
                        ));
                    }
                    if !cfg.mapped_models.contains(model) {
                        errors.push(ValidationError::new(
                            format!("{field}.roles.{role}"),
                            format!("role `{role}` points at a model not exposed by this harness"),
                        ));
                    }
                    if !self.mapped_models.contains_key(model) {
                        errors.push(ValidationError::new(
                            format!("{field}.roles.{role}"),
                            format!("unknown mapped model `{model}`"),
                        ));
                    }
                }
            }
            if takeover > 1 {
                errors.push(ValidationError::new(
                    format!("agents.{}.configs", agent.key()),
                    "同一个 Harness 只能有一个接管配置",
                ));
            }
        }
        errors
    }
}

/// The old default closed silent streams after two minutes. The fix adds
/// downstream keepalive pings, so the idle bound only needs to catch genuinely
/// dead upstreams; migrate configs that still carry the old default once.
const LEGACY_STREAM_IDLE_TIMEOUT_MS: u64 = 120_000;
const MIGRATED_STREAM_IDLE_TIMEOUT_KEY: &str = "migration.stream_idle_timeout_v2";

fn migrate_stream_idle_timeout(
    connection: &rusqlite::Connection,
    config: &mut Config,
) -> Result<(), ConfigError> {
    let migrated: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            rusqlite::params![MIGRATED_STREAM_IDLE_TIMEOUT_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if migrated.is_some() {
        return Ok(());
    }
    if config.server.stream_idle_timeout_ms == LEGACY_STREAM_IDLE_TIMEOUT_MS {
        config.server.stream_idle_timeout_ms = ServerConfig::default().stream_idle_timeout_ms;
        // Persist the new timeout; the marker alone would let the old stored
        // value come back on the next load.
        config.save_db(connection)?;
    }
    connection.execute(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
        rusqlite::params![MIGRATED_STREAM_IDLE_TIMEOUT_KEY, "1", now_ms()],
    )?;
    Ok(())
}

/// Load the config from the database, validate it and swap it in; on any
/// failure the old one stays (in-flight requests keep their snapshot).
pub fn reload_shared(
    shared: &SharedConfig,
    connection: &rusqlite::Connection,
) -> Result<(), ConfigError> {
    let cfg = Config::load_db(connection)?;
    let errors = cfg.validate();
    if !errors.is_empty() {
        return Err(ConfigError::Validation(errors));
    }
    shared.store(Arc::new(cfg));
    Ok(())
}

/// Unix milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Ensure the settings table exists; called once when the database opens.
pub fn init_settings(connection: &rusqlite::Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_toml() -> &'static str {
        r#"
[server]
inbound_token = "t"
[providers.opendesign]
base_url = "https://amr-link.open-design.ai/v1"
api_key = "sk-x"
[mapped_models."deepseek-v4.1-flash"]
display_name = "DS"
[[mapped_models."deepseek-v4.1-flash".responses]]
provider = "opendesign"
model = "deepseek-v4.1-flash"
[agents.codex]
enabled = true
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.roles]
default = "deepseek-v4.1-flash"
"#
    }

    #[test]
    fn parses_full_config_and_defaults() {
        let cfg: Config = toml::from_str(sample_toml()).unwrap();
        assert_eq!(cfg.server.listen, "127.0.0.1:15722");
        assert_eq!(cfg.failover.status, vec![408, 429, 500, 502, 503, 504]);
        assert_eq!(cfg.mapped_models["deepseek-v4.1-flash"].targets.len(), 1);
        assert_eq!(cfg.agents.get("codex").unwrap().configs[0].name, "default");
        assert_eq!(
            cfg.agents.get("codex").unwrap().configs[0].status,
            HarnessStatus::Takeover
        );
        assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());
    }

    #[test]
    fn validation_catches_dangling_references() {
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        // 1. target points at a missing provider
        cfg.mapped_models
            .get_mut("deepseek-v4.1-flash")
            .unwrap()
            .targets[0]
            .provider = "ghost".into();
        let errors = cfg.validate();
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("unknown provider"))
        );
        // 2. enabled agent references a missing mapped model
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents.get_mut("codex").unwrap().configs[0]
            .mapped_models
            .push("nope".into());
        let errors = cfg.validate();
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("unknown mapped model"))
        );
        // 3. a mapped model with no chain at all
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.mapped_models
            .insert("empty".into(), MappedModel::default());
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.field == "mapped_models.empty"));
        // 4. role points at a model the agent did not pick
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents.get_mut("codex").unwrap().configs[0]
            .roles
            .insert("default".into(), "other".into());
        let errors = cfg.validate();
        assert!(
            errors
                .iter()
                .any(|e| e.field == "agents.codex.configs.default.roles.default")
        );
    }

    #[test]
    fn one_harness_allows_only_one_takeover_profile() {
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents
            .get_or_insert_mut("codex")
            .configs
            .push(AgentConfig {
                name: "second".into(),
                status: HarnessStatus::Takeover,
                mapped_models: vec!["deepseek-v4.1-flash".into()],
                ..AgentConfig::default()
            });
        let errors = cfg.validate();
        assert!(errors.iter().any(|error| {
            error.field == "agents.codex.configs" && error.message.contains("只能有一个接管配置")
        }));
    }

    #[test]
    fn named_harness_profiles_roundtrip() {
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents
            .get_or_insert_mut("codex")
            .configs
            .push(AgentConfig {
                name: "work".into(),
                status: HarnessStatus::Http,
                mapped_models: vec!["deepseek-v4.1-flash".into()],
                ..AgentConfig::default()
            });
        let dir = tempfile::tempdir().unwrap();
        let connection = rusqlite::Connection::open(dir.path().join("db.sqlite")).unwrap();
        init_settings(&connection).unwrap();
        cfg.save_db(&connection).unwrap();
        let loaded = Config::load_db(&connection).unwrap();
        assert_eq!(loaded.agents.get("codex").unwrap().configs.len(), 2);
        assert_eq!(loaded.agents.get("codex").unwrap().configs[1].name, "work");
        assert_eq!(
            loaded.agents.get("codex").unwrap().configs[1].status,
            HarnessStatus::Http
        );
    }

    #[test]
    fn unknown_harness_keys_are_rejected_without_blocking_known_ones() {
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents.set("unknown-cli", HarnessConfigs::default());
        let errors = cfg.validate();
        assert!(
            errors
                .iter()
                .any(|error| error.field == "agents.unknown-cli")
        );
        assert!(cfg.agents.get("codex").is_some());
    }

    #[test]
    fn save_then_load_roundtrips_through_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rusqlite::Connection::open(dir.path().join("db.sqlite")).unwrap();
        init_settings(&connection).unwrap();
        let cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.save_db(&connection).unwrap();
        let loaded = Config::load_db(&connection).unwrap();
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn provider_probe_models_and_protocols_are_persisted() {
        let mut cfg = Config::default();
        cfg.providers.insert("p".into(), Provider::default());
        let report = crate::probe::ProbeReport {
            protocols: [Protocol::Messages, Protocol::Responses, Protocol::Chat].into(),
            models: vec![crate::probe::ModelInfo {
                id: "model-a".into(),
                display_name: Some("Model A".into()),
                context_window: Some(128_000),
                protocols: Some([Protocol::Messages, Protocol::Chat].into()),
            }],
            ..crate::probe::ProbeReport::default()
        };
        assert!(cfg.apply_probe_report("p", &report));
        {
            let provider = cfg.providers.get("p").unwrap();
            assert_eq!(provider.protocols.len(), 3);
            assert_eq!(provider.models.len(), 1);
            assert_eq!(
                provider.protocols_for_model("model-a"),
                [Protocol::Messages, Protocol::Chat].into()
            );
        }

        // A later successful /models probe replaces the complete model list;
        // failed probes keep the last good list.
        let refreshed = crate::probe::ProbeReport {
            protocols: [Protocol::Chat].into(),
            models: vec![crate::probe::ModelInfo {
                id: "model-b".into(),
                ..crate::probe::ModelInfo::default()
            }],
            ..crate::probe::ProbeReport::default()
        };
        assert!(cfg.apply_probe_report("p", &refreshed));
        let provider = cfg.providers.get("p").unwrap();
        assert_eq!(
            provider
                .models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["model-b"]
        );

        let dir = tempfile::tempdir().unwrap();
        let connection = rusqlite::Connection::open(dir.path().join("db.sqlite")).unwrap();
        init_settings(&connection).unwrap();
        cfg.save_db(&connection).unwrap();
        let loaded = Config::load_db(&connection).unwrap();
        assert_eq!(loaded.providers["p"].models, provider.models);
        assert_eq!(loaded.providers["p"].protocols, provider.protocols);
    }

    #[test]
    fn load_db_without_settings_is_default() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rusqlite::Connection::open(dir.path().join("db.sqlite")).unwrap();
        init_settings(&connection).unwrap();
        assert_eq!(Config::load_db(&connection).unwrap(), Config::default());
    }

    #[test]
    fn parses_custom_headers_json_and_rejects_bad_values() {
        let headers = parse_headers_json(r#"{"x-foo":"bar","X-Count":3,"X-Flag":true}"#).unwrap();
        assert_eq!(headers["x-foo"], "bar");
        assert_eq!(headers["X-Count"], "3");
        assert_eq!(headers["X-Flag"], "true");
        assert!(parse_headers_json(" ").unwrap().is_empty());
        assert!(parse_headers_json("[]").is_err());
        assert!(parse_headers_json(r#"{"bad name":"x"}"#).is_err());
        assert!(parse_headers_json(r#"{"x-nested":{"a":1}}"#).is_err());
        let mut cfg = Config::default();
        cfg.providers.insert(
            "p".into(),
            Provider {
                headers: [("bad header".to_string(), "v".to_string())].into(),
                ..Provider::default()
            },
        );
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.field == "providers.p.headers"));
    }

    #[test]
    fn legacy_default_stream_idle_timeout_is_migrated_once() {
        let dir = tempfile::tempdir().unwrap();
        let connection = rusqlite::Connection::open(dir.path().join("db.sqlite")).unwrap();
        init_settings(&connection).unwrap();
        let legacy = "[server]\nstream_idle_timeout_ms = 120000\n";
        connection
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('config', ?1, 0)",
                rusqlite::params![legacy],
            )
            .unwrap();
        let loaded = Config::load_db(&connection).unwrap();
        assert_eq!(loaded.server.stream_idle_timeout_ms, 600_000);
        // A later explicit choice of 120000 must be preserved after migration.
        connection
            .execute(
                "UPDATE settings SET value = ?1 WHERE key = 'config'",
                rusqlite::params![legacy],
            )
            .unwrap();
        let loaded_again = Config::load_db(&connection).unwrap();
        assert_eq!(loaded_again.server.stream_idle_timeout_ms, 120_000);
    }

    #[test]
    fn ensure_harness_defaults_fills_empty_and_missing_sections() {
        let mut cfg = Config::default();
        cfg.agents.set("claude", HarnessConfigs::default());
        cfg.ensure_harness_defaults();
        for kind in crate::takeover::AgentKind::all() {
            let configs = cfg.agents.get(kind.key()).unwrap();
            assert_eq!(configs.configs.len(), 1, "{}", kind.key());
            assert_eq!(configs.configs[0].name, "default");
            assert_eq!(configs.configs[0].status, HarnessStatus::Off);
        }
    }
}

/// The user's home directory: `HOME` on Unix, `USERPROFILE` on Windows.
pub fn user_home_dir() -> String {
    let vars: &[&str] = if cfg!(target_os = "windows") {
        &["USERPROFILE", "HOME"]
    } else {
        &["HOME", "USERPROFILE"]
    };
    for name in vars {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            return value;
        }
    }
    ".".into()
}
