//! Agent configuration takeover: write, restore and check managed config.
//!
//! Only the user opening an agent's proxy switch or pressing apply writes a
//! file; every write is preceded by a backup the revert restores.

pub mod backup;
pub mod claude;
pub mod codex;
pub mod dsh;
pub mod opencode;

use std::path::{Path, PathBuf};

use crate::config::Config;

/// The provider/route name every agent config uses to point at this gateway.
pub const ROUTE_NAME: &str = "mix-llm-proxy";
/// The credential ref dsh resolves its gateway key from.
pub const CREDENTIAL_REF: &str = "MIX_LLM_PROXY_API_KEY";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentKind {
    Codex,
    Dsh,
    Claude,
    Opencode,
}

impl AgentKind {
    pub fn key(self) -> &'static str {
        match self {
            AgentKind::Codex => "codex",
            AgentKind::Dsh => "dsh",
            AgentKind::Claude => "claude",
            AgentKind::Opencode => "opencode",
        }
    }
}

/// What the takeover state of one agent means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeoverStatus {
    /// Our managed keys are present and point at this gateway.
    Applied,
    /// The agent is enabled but the files were never written (or were reverted).
    PendingApply,
    /// Our managed keys exist but point elsewhere (edited by hand or a stale port).
    Drifted,
    /// Something else owns a key we would replace.
    Conflict(String),
    /// The agent's config files are not present.
    NotInstalled,
    /// This agent is never taken over.
    NotSupported,
}

impl TakeoverStatus {
    pub fn label(&self) -> String {
        match self {
            TakeoverStatus::Applied => "已应用".into(),
            TakeoverStatus::PendingApply => "待应用".into(),
            TakeoverStatus::Drifted => "漂移".into(),
            TakeoverStatus::Conflict(reason) => format!("冲突: {reason}"),
            TakeoverStatus::NotInstalled => "未安装".into(),
            TakeoverStatus::NotSupported => "不代理".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TakeoverError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("toml: {0}")]
    Toml(String),
    #[error("yaml: {0}")]
    Yaml(String),
    #[error("json: {0}")]
    Json(String),
    #[error("conflict: {0}")]
    Conflict(String),
}

/// Where the takeover reads and writes. Tests point these at a tempdir.
#[derive(Clone, Debug)]
pub struct TakeoverPaths {
    /// The user's home directory (`~`).
    pub home: PathBuf,
    /// This gateway's state directory (`~/.mix_llm_proxy`).
    pub state: PathBuf,
}

impl TakeoverPaths {
    pub fn system() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        Self {
            home: PathBuf::from(home),
            state: Config::home(),
        }
    }

    pub fn codex_config(&self) -> PathBuf {
        self.home.join(".codex").join("config.toml")
    }

    pub fn dsh_profile_patch(&self, profile: &str) -> PathBuf {
        self.home
            .join(".dsh")
            .join("profiles")
            .join(profile)
            .join("cordis.patch.yml")
    }

    pub fn dsh_credentials(&self) -> PathBuf {
        self.home.join(".dsh").join(".credentials.yaml")
    }

    pub fn dsh_tui_model(&self) -> PathBuf {
        self.home.join(".dsh-tui").join("model.json")
    }

    /// opencode reads `~/.config/opencode/opencode.json` (or whatever
    /// `OPENCODE_CONFIG_DIR` points at).
    pub fn opencode_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("OPENCODE_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("opencode.json");
        }
        self.config_dir().join("opencode").join("opencode.json")
    }

    /// `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`).
    pub fn claude_settings(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("settings.json");
        }
        self.home.join(".claude").join("settings.json")
    }

    /// The XDG config directory (`~/.config`).
    fn config_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("XDG_CONFIG_HOME")
            && !dir.is_empty()
        {
            return PathBuf::from(dir);
        }
        self.home.join(".config")
    }

    pub fn backups(&self) -> PathBuf {
        self.state.join("backups")
    }
}

/// The base URL agents point at, derived from the configured listener.
pub fn gateway_base(config: &Config) -> String {
    let listen = &config.server.listen;
    let host = listen
        .rsplit_once(':')
        .map(|(host, _)| host)
        .unwrap_or("127.0.0.1");
    format!("http://{host}:{}", port_of(listen))
}

pub fn port_of(listen: &str) -> u16 {
    listen
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok())
        .unwrap_or(15722)
}

/// The inbound token agents send, or a placeholder when auth is open.
pub fn inbound_token(config: &Config) -> String {
    if config.server.inbound_token.is_empty() {
        "PROXY_MANAGED".to_string()
    } else {
        config.server.inbound_token.clone()
    }
}

/// Every agent's status, computed without writing anything.
pub fn status_all(paths: &TakeoverPaths, config: &Config) -> Vec<(AgentKind, TakeoverStatus)> {
    vec![
        (AgentKind::Codex, codex::status(paths, config)),
        (AgentKind::Dsh, dsh::status(paths, config)),
        (AgentKind::Claude, claude::status(paths, config)),
        (AgentKind::Opencode, opencode::status(paths, config)),
    ]
}

/// Write one agent's managed configuration.
pub fn apply(paths: &TakeoverPaths, config: &Config, kind: AgentKind) -> Result<(), TakeoverError> {
    match kind {
        AgentKind::Codex => codex::apply(paths, config),
        AgentKind::Dsh => dsh::apply(paths, config),
        AgentKind::Claude => claude::apply(paths, config),
        AgentKind::Opencode => opencode::apply(paths, config),
    }
}

/// Restore one agent's most recent backup.
pub fn revert(paths: &TakeoverPaths, kind: AgentKind) -> Result<(), TakeoverError> {
    match kind {
        AgentKind::Codex => codex::revert(paths),
        AgentKind::Dsh => dsh::revert(paths),
        AgentKind::Claude => claude::revert(paths),
        AgentKind::Opencode => opencode::revert(paths),
    }
}

pub(crate) fn read_to_string(path: &Path) -> Result<Option<String>, TakeoverError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn write_atomic(path: &Path, contents: &str) -> Result<(), TakeoverError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("mix-tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
