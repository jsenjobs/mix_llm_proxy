//! Agent configuration takeover: write, restore and check managed config.
//!
//! Only the user opening an agent's proxy switch or pressing apply writes a
//! file; every write is preceded by a backup the revert restores.

pub mod agy;
pub mod backup;
pub mod claude;
pub mod claude_desktop;
pub mod codebuddy;
pub mod codex;
pub mod copilot;
pub mod dsh;
pub mod gemini;
pub mod grok;
pub mod hermes;
pub mod kimi;
pub mod mcode;
pub mod omp;
pub mod openclaw;
pub mod opencode;
pub mod pi;
pub mod qoder;
pub mod workbuddy;
pub mod zcode;

use std::path::{Path, PathBuf};

use crate::config::Config;

/// The provider/route name every agent config uses to point at this gateway.
pub const ROUTE_NAME: &str = "mix-llm-proxy";
/// The credential ref dsh resolves its gateway key from.
pub const CREDENTIAL_REF: &str = "MIX_LLM_PROXY_API_KEY";

/// Everything that is common across harnesses. The takeover callbacks are
/// the only intentionally harness-specific part.
#[derive(Debug)]
pub struct HarnessSpec {
    pub key: &'static str,
    pub display_name: &'static str,
    pub icon: &'static str,
    pub protocol: crate::protocol::Protocol,
    pub roles: &'static [&'static str],
    pub takeover_supported: bool,
    apply: fn(&TakeoverPaths, &Config) -> Result<(), TakeoverError>,
    revert: fn(&TakeoverPaths) -> Result<(), TakeoverError>,
    status: fn(&TakeoverPaths, &Config) -> TakeoverStatus,
}

static CODEX_SPEC: HarnessSpec = HarnessSpec {
    key: "codex",
    display_name: "Codex",
    icon: "⬡",
    protocol: crate::protocol::Protocol::Responses,
    roles: &["default"],
    takeover_supported: true,
    apply: codex::apply,
    revert: codex::revert,
    status: codex::status,
};

static CLAUDE_SPEC: HarnessSpec = HarnessSpec {
    key: "claude",
    display_name: "Claude Code",
    icon: "✳",
    protocol: crate::protocol::Protocol::Messages,
    roles: &["default", "sonnet", "opus", "fable", "haiku"],
    takeover_supported: true,
    apply: claude::apply,
    revert: claude::revert,
    status: claude::status,
};

static OPENCODE_SPEC: HarnessSpec = HarnessSpec {
    key: "opencode",
    display_name: "OpenCode",
    icon: "▣",
    protocol: crate::protocol::Protocol::Chat,
    roles: &["default"],
    takeover_supported: true,
    apply: opencode::apply,
    revert: opencode::revert,
    status: opencode::status,
};

static GEMINI_SPEC: HarnessSpec = HarnessSpec {
    key: "gemini",
    display_name: "Gemini CLI",
    icon: "✦",
    protocol: crate::protocol::Protocol::Gemini,
    roles: &["default"],
    takeover_supported: true,
    apply: gemini::apply,
    revert: gemini::revert,
    status: gemini::status,
};

static CLAUDE_DESKTOP_SPEC: HarnessSpec = HarnessSpec {
    key: "claude-desktop",
    display_name: "Claude Desktop",
    icon: "▤",
    protocol: crate::protocol::Protocol::Messages,
    roles: &["default", "sonnet", "opus", "fable", "haiku"],
    takeover_supported: false,
    apply: claude_desktop::apply,
    revert: claude_desktop::revert,
    status: claude_desktop::status,
};

static OPENCLAW_SPEC: HarnessSpec = HarnessSpec {
    key: "openclaw",
    display_name: "OpenClaw",
    icon: "🦞",
    protocol: crate::protocol::Protocol::Chat,
    roles: &["default"],
    takeover_supported: true,
    apply: openclaw::apply,
    revert: openclaw::revert,
    status: openclaw::status,
};

static PI_SPEC: HarnessSpec = HarnessSpec {
    key: "pi",
    display_name: "Pi",
    icon: "π",
    protocol: crate::protocol::Protocol::Chat,
    roles: &[],
    takeover_supported: true,
    apply: pi::apply,
    revert: pi::revert,
    status: pi::status,
};

static HERMES_SPEC: HarnessSpec = HarnessSpec {
    key: "hermes",
    display_name: "Hermes",
    icon: "⚕",
    protocol: crate::protocol::Protocol::Chat,
    roles: &["default"],
    takeover_supported: true,
    apply: hermes::apply,
    revert: hermes::revert,
    status: hermes::status,
};

static DSH_SPEC: HarnessSpec = HarnessSpec {
    key: "dsh",
    display_name: "DeepSeek Harness",
    icon: "🐋",
    protocol: crate::protocol::Protocol::Messages,
    roles: &["default"],
    takeover_supported: true,
    apply: dsh::apply,
    revert: dsh::revert,
    status: dsh::status,
};

static WORKBUDDY_SPEC: HarnessSpec = HarnessSpec {
    key: "workbuddy",
    display_name: "WorkBuddy",
    icon: "🛠",
    protocol: crate::protocol::Protocol::Chat,
    roles: &[],
    takeover_supported: true,
    apply: workbuddy::apply,
    revert: workbuddy::revert,
    status: workbuddy::status,
};

static CODEBUDDY_SPEC: HarnessSpec = HarnessSpec {
    key: "codebuddy",
    display_name: "CodeBuddy CLI",
    icon: "◇",
    protocol: crate::protocol::Protocol::Chat,
    roles: &[],
    takeover_supported: true,
    apply: codebuddy::apply,
    revert: codebuddy::revert,
    status: codebuddy::status,
};

static KIMI_SPEC: HarnessSpec = HarnessSpec {
    key: "kimi",
    display_name: "Kimi Code",
    icon: "K",
    protocol: crate::protocol::Protocol::Chat,
    roles: &["default"],
    takeover_supported: true,
    apply: kimi::apply,
    revert: kimi::revert,
    status: kimi::status,
};

static GROK_SPEC: HarnessSpec = HarnessSpec {
    key: "grokbuild",
    display_name: "Grok Build",
    icon: "X",
    protocol: crate::protocol::Protocol::Responses,
    roles: &["default"],
    takeover_supported: true,
    apply: grok::apply,
    revert: grok::revert,
    status: grok::status,
};

static OMP_SPEC: HarnessSpec = HarnessSpec {
    key: "omp",
    display_name: "Oh My Pi",
    icon: "⌘",
    protocol: crate::protocol::Protocol::Chat,
    roles: &[],
    takeover_supported: true,
    apply: omp::apply,
    revert: omp::revert,
    status: omp::status,
};

static MCODE_SPEC: HarnessSpec = HarnessSpec {
    key: "mcode",
    display_name: "MiniMax Code",
    icon: "M",
    protocol: crate::protocol::Protocol::Chat,
    roles: &[],
    takeover_supported: true,
    apply: mcode::apply,
    revert: mcode::revert,
    status: mcode::status,
};

static QODER_SPEC: HarnessSpec = HarnessSpec {
    key: "qoder",
    display_name: "Qoder CLI",
    icon: "Q",
    protocol: crate::protocol::Protocol::Responses,
    roles: &["default"],
    takeover_supported: true,
    apply: qoder::apply,
    revert: qoder::revert,
    status: qoder::status,
};

static COPILOT_SPEC: HarnessSpec = HarnessSpec {
    key: "copilot",
    display_name: "Copilot CLI",
    icon: "◎",
    protocol: crate::protocol::Protocol::Responses,
    roles: &[],
    takeover_supported: true,
    apply: copilot::apply,
    revert: copilot::revert,
    status: copilot::status,
};

static ZCODE_SPEC: HarnessSpec = HarnessSpec {
    key: "zcode",
    display_name: "ZCode",
    icon: "Z",
    protocol: crate::protocol::Protocol::Responses,
    roles: &["default"],
    takeover_supported: true,
    apply: zcode::apply,
    revert: zcode::revert,
    status: zcode::status,
};

static AGY_SPEC: HarnessSpec = HarnessSpec {
    key: "agy",
    display_name: "Antigravity",
    icon: "△",
    protocol: crate::protocol::Protocol::Gemini,
    roles: &[],
    takeover_supported: true,
    apply: agy::apply,
    revert: agy::revert,
    status: agy::status,
};

static HARNESS_SPECS: &[&HarnessSpec] = &[
    &CODEX_SPEC,
    &CLAUDE_SPEC,
    &OPENCODE_SPEC,
    &GEMINI_SPEC,
    &CLAUDE_DESKTOP_SPEC,
    &OPENCLAW_SPEC,
    &PI_SPEC,
    &HERMES_SPEC,
    &DSH_SPEC,
    &WORKBUDDY_SPEC,
    &CODEBUDDY_SPEC,
    &KIMI_SPEC,
    &GROK_SPEC,
    &OMP_SPEC,
    &MCODE_SPEC,
    &QODER_SPEC,
    &COPILOT_SPEC,
    &ZCODE_SPEC,
    &AGY_SPEC,
];

/// A registry-backed harness identity. Harness-specific behavior lives in
/// `HarnessSpec`; callers only need the key and common metadata.
#[derive(Clone, Copy, Debug)]
pub struct AgentKind(&'static HarnessSpec);

impl AgentKind {
    #[allow(non_upper_case_globals)]
    pub const Codex: Self = Self(&CODEX_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Claude: Self = Self(&CLAUDE_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Opencode: Self = Self(&OPENCODE_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Gemini: Self = Self(&GEMINI_SPEC);
    #[allow(non_upper_case_globals)]
    pub const ClaudeDesktop: Self = Self(&CLAUDE_DESKTOP_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Openclaw: Self = Self(&OPENCLAW_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Pi: Self = Self(&PI_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Hermes: Self = Self(&HERMES_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Dsh: Self = Self(&DSH_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Workbuddy: Self = Self(&WORKBUDDY_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Codebuddy: Self = Self(&CODEBUDDY_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Kimi: Self = Self(&KIMI_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Grokbuild: Self = Self(&GROK_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Omp: Self = Self(&OMP_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Mcode: Self = Self(&MCODE_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Qoder: Self = Self(&QODER_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Copilot: Self = Self(&COPILOT_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Zcode: Self = Self(&ZCODE_SPEC);
    #[allow(non_upper_case_globals)]
    pub const Agy: Self = Self(&AGY_SPEC);

    pub fn all() -> impl Iterator<Item = Self> {
        HARNESS_SPECS.iter().copied().map(Self)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        HARNESS_SPECS
            .iter()
            .copied()
            .find(|spec| spec.key == key)
            .map(Self)
    }

    pub fn key(self) -> &'static str {
        self.0.key
    }

    pub fn display_name(self) -> &'static str {
        self.0.display_name
    }

    pub fn icon(self) -> &'static str {
        self.0.icon
    }

    pub fn roles(self) -> &'static [&'static str] {
        self.0.roles
    }

    pub fn protocol(self) -> crate::protocol::Protocol {
        self.0.protocol
    }

    pub fn supports_takeover(self) -> bool {
        self.0.takeover_supported
    }
}

impl PartialEq for AgentKind {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for AgentKind {}

impl PartialOrd for AgentKind {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for AgentKind {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(other.key())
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
        Self {
            home: PathBuf::from(crate::config::user_home_dir()),
            state: Config::home(),
        }
    }

    pub fn codex_config(&self) -> PathBuf {
        self.home.join(".codex").join("config.toml")
    }

    /// Codex reads model lists from a catalog file rather than the `/models`
    /// endpoint; takeover writes this one and points `model_catalog_json` at it.
    pub fn codex_model_catalog(&self) -> PathBuf {
        self.home
            .join(".codex")
            .join("mix-llm-proxy-model-catalog.json")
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

    /// Gemini CLI reads its native gateway overrides from `~/.gemini/.env`.
    pub fn gemini_env(&self) -> PathBuf {
        self.gemini_dir().join(".env")
    }

    /// Gemini CLI's user settings select the API-key auth type so the gateway
    /// overrides in `.env` are accepted.
    pub fn gemini_settings(&self) -> PathBuf {
        self.gemini_dir().join("settings.json")
    }

    fn gemini_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("GEMINI_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir);
        }
        self.home.join(".gemini")
    }

    /// Hermes' provider registry and default route live in one YAML file.
    pub fn hermes_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("HERMES_HOME")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("config.yaml");
        }
        self.home.join(".hermes").join("config.yaml")
    }

    /// OpenClaw reads JSON from `OPENCLAW_CONFIG_PATH` when set.
    pub fn openclaw_config(&self) -> PathBuf {
        if let Ok(path) = std::env::var("OPENCLAW_CONFIG_PATH")
            && !path.is_empty()
        {
            return PathBuf::from(path);
        }
        if let Ok(dir) = std::env::var("OPENCLAW_STATE_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("openclaw.json");
        }
        self.home.join(".openclaw").join("openclaw.json")
    }

    /// Pi stores additive providers in `PI_CODING_AGENT_DIR/models.json`.
    pub fn pi_models(&self) -> PathBuf {
        self.pi_agent_dir().join("models.json")
    }

    /// Pi's default provider/model selection lives in `settings.json` next to
    /// `models.json`.
    pub fn pi_settings(&self) -> PathBuf {
        self.pi_agent_dir().join("settings.json")
    }

    fn pi_agent_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir);
        }
        self.home.join(".pi").join("agent")
    }

    pub fn workbuddy_models(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("WORKBUDDY_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("models.json");
        }
        if let Ok(dir) = std::env::var("WORKBUDDY_AI_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("models.json");
        }
        self.home.join(".workbuddy").join("models.json")
    }

    pub fn codebuddy_models(&self) -> PathBuf {
        self.codebuddy_dir().join("models.json")
    }

    /// CodeBuddy's selected default model lives in `settings.json` next to
    /// `models.json`.
    pub fn codebuddy_settings(&self) -> PathBuf {
        self.codebuddy_dir().join("settings.json")
    }

    fn codebuddy_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("CODEBUDDY_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir);
        }
        self.home.join(".codebuddy")
    }

    pub fn kimi_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("KIMI_CODE_HOME")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("config.toml");
        }
        self.home.join(".kimi-code").join("config.toml")
    }

    pub fn grok_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("GROK_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("config.toml");
        }
        self.home.join(".grok").join("config.toml")
    }

    pub fn omp_models(&self) -> PathBuf {
        let agent_dir = if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR")
            && !dir.is_empty()
        {
            PathBuf::from(dir)
        } else {
            self.home.join(".omp").join("agent")
        };
        for name in ["models.yml", "models.yaml"] {
            let path = agent_dir.join(name);
            if path.exists() {
                return path;
            }
        }
        agent_dir.join("models.yml")
    }

    pub fn mcode_config(&self) -> PathBuf {
        for name in ["MINIMAX_DATA_DIR", "MAVIS_DATA_DIR"] {
            if let Ok(dir) = std::env::var(name)
                && !dir.is_empty()
            {
                return PathBuf::from(dir).join("config.yaml");
            }
        }
        self.home.join(".minimax").join("config.yaml")
    }

    pub fn qoder_settings(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("QODER_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("settings.json");
        }
        self.home.join(".qoder").join("settings.json")
    }

    pub fn copilot_providers(&self) -> PathBuf {
        if let Ok(path) = std::env::var("COPILOT_PROVIDERS_CONFIG")
            && !path.is_empty()
        {
            return PathBuf::from(path);
        }
        self.copilot_dir().join("providers.json")
    }

    /// Copilot CLI's selected model lives in `settings.json` next to
    /// `providers.json`.
    pub fn copilot_settings(&self) -> PathBuf {
        self.copilot_dir().join("settings.json")
    }

    fn copilot_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("COPILOT_HOME")
            && !dir.is_empty()
        {
            return PathBuf::from(dir);
        }
        self.home.join(".copilot")
    }

    pub fn zcode_provider_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("ZCODE_HOME")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("v2").join("provider_config.json");
        }
        self.home
            .join(".zcode")
            .join("v2")
            .join("provider_config.json")
    }

    pub fn agy_config(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("AGY_CONFIG_DIR")
            && !dir.is_empty()
        {
            return PathBuf::from(dir).join("config.json");
        }
        self.home.join(".gemini").join("config").join("config.json")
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

pub fn gateway_profile_base(config: &Config, kind: AgentKind, profile: &str) -> String {
    format!("{}/{}/{}", gateway_base(config), kind.key(), profile)
}

pub(crate) fn takeover_config(
    config: &Config,
    kind: AgentKind,
) -> Result<&crate::config::AgentConfig, TakeoverError> {
    config
        .agents
        .get(kind.key())
        .and_then(|configs| configs.takeover())
        .ok_or_else(|| TakeoverError::Conflict(format!("{} has no takeover config", kind.key())))
}

/// The context window of a mapped model, for harness configs that declare it.
pub(crate) fn mapped_context_window(config: &Config, name: &str) -> u64 {
    config
        .mapped_models
        .get(name)
        .map(crate::config::MappedModel::context_window_or_default)
        .unwrap_or(crate::config::DEFAULT_CONTEXT_WINDOW)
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

/// Every registered harness's status, computed without writing anything.
pub fn status_all(paths: &TakeoverPaths, config: &Config) -> Vec<(AgentKind, TakeoverStatus)> {
    AgentKind::all()
        .map(|kind| {
            let status = if kind.supports_takeover() {
                (kind.0.status)(paths, config)
            } else {
                TakeoverStatus::NotSupported
            };
            (kind, status)
        })
        .collect()
}

/// Write one harness's managed configuration.
pub fn apply(paths: &TakeoverPaths, config: &Config, kind: AgentKind) -> Result<(), TakeoverError> {
    if !kind.supports_takeover() {
        return Err(TakeoverError::Conflict(format!(
            "{} takeover is not supported; use HTTP-only mode",
            kind.display_name()
        )));
    }
    (kind.0.apply)(paths, config)
}

/// Restore one harness's most recent backup.
pub fn revert(paths: &TakeoverPaths, kind: AgentKind) -> Result<(), TakeoverError> {
    if !kind.supports_takeover() {
        return Ok(());
    }
    (kind.0.revert)(paths)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn harness_registry_has_unique_keys_and_complete_metadata() {
        let mut keys = BTreeSet::new();
        for harness in AgentKind::all() {
            assert!(keys.insert(harness.key()), "duplicate {}", harness.key());
            assert!(!harness.display_name().is_empty());
            assert!(!harness.icon().is_empty());
            assert!(AgentKind::from_key(harness.key()).is_some());
        }
        for key in [
            "claude",
            "claude-desktop",
            "codex",
            "gemini",
            "grokbuild",
            "opencode",
            "openclaw",
            "hermes",
            "pi",
            "mcode",
            "kimi",
            "dsh",
            "agy",
            "omp",
            "copilot",
            "workbuddy",
            "codebuddy",
            "zcode",
            "qoder",
        ] {
            assert!(keys.contains(key), "missing {key}");
        }
        assert!(AgentKind::Claude.roles().contains(&"opus"));
        assert!(AgentKind::ClaudeDesktop.roles().contains(&"opus"));
        assert!(AgentKind::Pi.roles().is_empty());
        assert!(!AgentKind::ClaudeDesktop.supports_takeover());
    }
}
