//! Configuration: the single source of truth, validated and hot-reloaded.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::protocol::Protocol;

/// Shared, atomically swapped configuration.
pub type SharedConfig = Arc<ArcSwap<Config>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            providers: BTreeMap::new(),
            failover: FailoverConfig::default(),
            mapped_models: BTreeMap::new(),
            agents: AgentsConfig::default(),
            keys: KeysConfig::default(),
            ui: UiConfig::default(),
        }
    }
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
            stream_idle_timeout_ms: 120_000,
            non_stream_timeout_ms: 600_000,
            inject_stream_usage: true,
            log_retention_days: 30,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provider {
    pub base_url: String,
    pub api_key: String,
    /// Per-protocol base URL overrides, keyed by `Protocol::key()`.
    pub base_url_overrides: BTreeMap<String, String>,
    pub auth_header: Option<String>,
    pub inject_stream_usage: Option<bool>,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_key: String::new(),
            base_url_overrides: BTreeMap::new(),
            auth_header: None,
            inject_stream_usage: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MappedModel {
    pub display_name: Option<String>,
    pub context_window: Option<u64>,
    pub messages: Vec<Target>,
    pub responses: Vec<Target>,
    pub chat: Vec<Target>,
    pub failover_script: Option<String>,
}

impl MappedModel {
    /// The ordered target chain for `protocol` (empty when not exposed there).
    pub fn chain(&self, protocol: Protocol) -> &[Target] {
        match protocol {
            Protocol::Messages => &self.messages,
            Protocol::Responses => &self.responses,
            Protocol::Chat => &self.chat,
        }
    }

    pub fn chain_mut(&mut self, protocol: Protocol) -> &mut Vec<Target> {
        match protocol {
            Protocol::Messages => &mut self.messages,
            Protocol::Responses => &mut self.responses,
            Protocol::Chat => &mut self.chat,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub provider: String,
    pub model: String,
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
    pub default_script: Option<String>,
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
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentsConfig {
    pub codex: AgentConfig,
    pub dsh: AgentConfig,
    pub claude: AgentConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub enabled: bool,
    pub mapped_models: Vec<String>,
    /// Logical role → exposed model id. codex: `default`; dsh: `default`;
    /// claude: `sonnet`/`opus`/`fable`/`haiku` (display only).
    pub roles: BTreeMap<String, String>,
    /// dsh profiles the takeover writes (default `["tui"]`).
    pub profiles: Vec<String>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mapped_models: Vec::new(),
            roles: BTreeMap::new(),
            profiles: Vec::new(),
        }
    }
}

impl AgentConfig {
    /// The dsh profile list with the documented default applied.
    pub fn profiles_or_default(&self) -> Vec<String> {
        if self.profiles.is_empty() {
            vec!["tui".to_string()]
        } else {
            self.profiles.clone()
        }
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
    /// `MIX_LLM_PROXY_HOME` or `~/.mix_llm_proxy`.
    pub fn home() -> PathBuf {
        if let Ok(home) = std::env::var("MIX_LLM_PROXY_HOME") {
            return PathBuf::from(home);
        }
        let user_home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(user_home).join(".mix_llm_proxy")
    }

    pub fn default_path() -> PathBuf {
        Self::home().join("config.toml")
    }

    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    /// Write atomically: a temporary file next to `path`, then a rename.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Structural validation. Script compilation is checked by `Scripts`.
    pub fn validate(&self) -> Vec<ValidationError> {
        let mut errors = Vec::new();
        for (name, mm) in &self.mapped_models {
            let mut any = false;
            for protocol in [Protocol::Messages, Protocol::Responses, Protocol::Chat] {
                for target in mm.chain(protocol) {
                    any = true;
                    if !self.providers.contains_key(&target.provider) {
                        errors.push(ValidationError::new(
                            format!("mapped_models.{name}.{}", protocol.key()),
                            format!("unknown provider `{}`", target.provider),
                        ));
                    }
                    if target.model.trim().is_empty() {
                        errors.push(ValidationError::new(
                            format!("mapped_models.{name}.{}", protocol.key()),
                            "empty remote model name",
                        ));
                    }
                }
            }
            if !any {
                errors.push(ValidationError::new(
                    format!("mapped_models.{name}"),
                    "no target in any protocol chain",
                ));
            }
        }
        for (agent, cfg) in [
            ("codex", &self.agents.codex),
            ("dsh", &self.agents.dsh),
            ("claude", &self.agents.claude),
        ] {
            if !cfg.enabled {
                continue;
            }
            for model in &cfg.mapped_models {
                if !self.mapped_models.contains_key(model) {
                    errors.push(ValidationError::new(
                        format!("agents.{agent}.mapped_models"),
                        format!("unknown mapped model `{model}`"),
                    ));
                }
            }
            for (role, model) in &cfg.roles {
                if !cfg.mapped_models.contains(model) {
                    errors.push(ValidationError::new(
                        format!("agents.{agent}.roles.{role}"),
                        format!("`{model}` is not one of this agent's mapped_models"),
                    ));
                }
            }
        }
        errors
    }
}

/// Parse, validate and swap in a new config; on any failure the old one stays.
pub fn reload_shared(shared: &SharedConfig, path: &Path) -> Result<(), ConfigError> {
    let cfg = Config::load(path)?;
    let errors = cfg.validate();
    if !errors.is_empty() {
        return Err(ConfigError::Validation(errors));
    }
    shared.store(Arc::new(cfg));
    Ok(())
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
        assert_eq!(
            cfg.mapped_models["deepseek-v4.1-flash"]
                .chain(Protocol::Responses)
                .len(),
            1
        );
        assert_eq!(cfg.agents.dsh.profiles_or_default(), vec!["tui"]);
        assert!(cfg.validate().is_empty(), "{:?}", cfg.validate());
    }

    #[test]
    fn validation_catches_dangling_references() {
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        // 1. target points at a missing provider
        cfg.mapped_models
            .get_mut("deepseek-v4.1-flash")
            .unwrap()
            .responses[0]
            .provider = "ghost".into();
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.message.contains("unknown provider")));
        // 2. enabled agent references a missing mapped model
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents.codex.mapped_models.push("nope".into());
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.message.contains("unknown mapped model")));
        // 3. a mapped model with no chain at all
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.mapped_models.insert("empty".into(), MappedModel::default());
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.field == "mapped_models.empty"));
        // 4. role points at a model the agent did not pick
        let mut cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.agents
            .codex
            .roles
            .insert("default".into(), "other".into());
        let errors = cfg.validate();
        assert!(errors.iter().any(|e| e.field == "agents.codex.roles.default"));
    }

    #[test]
    fn save_then_load_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg: Config = toml::from_str(sample_toml()).unwrap();
        cfg.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn reload_keeps_old_config_on_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let initial: Config = toml::from_str(sample_toml()).unwrap();
        initial.save(&path).unwrap();
        let shared: SharedConfig = Arc::new(ArcSwap::from_pointee(initial.clone()));
        reload_shared(&shared, &path).unwrap();
        assert_eq!(*shared.load().as_ref(), initial);
        std::fs::write(&path, "this is not toml [[[").unwrap();
        assert!(reload_shared(&shared, &path).is_err());
        // Review Focus #4: the request-visible snapshot survived the bad reload.
        assert_eq!(*shared.load().as_ref(), initial);
    }
}
