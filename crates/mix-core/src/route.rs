//! Which models the gateway exposes, and how a request resolves to a target chain.

use std::collections::BTreeSet;

use crate::config::Config;
use crate::protocol::Protocol;
use crate::takeover::AgentKind;

/// One ordered step of a redirect chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub provider: String,
    pub model: String,
    pub log_io_on_failure: bool,
}

/// Strip a context-length suffix such as `deepseek-v4.1-flash[1m]`.
pub fn normalize_model_id(raw: &str) -> &str {
    match raw.find('[') {
        Some(index) if raw.ends_with(']') => &raw[..index],
        _ => raw,
    }
}

/// Every model exposed by at least one enabled agent.
pub fn exposed_models(cfg: &Config) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for kind in AgentKind::all() {
        let Some(configs) = cfg.agents.get(kind.key()) else {
            continue;
        };
        for profile in configs.active() {
            for model in &profile.mapped_models {
                if cfg.mapped_models.contains_key(model) {
                    set.insert(model.clone());
                }
            }
        }
    }
    set
}

pub fn profile_config<'a>(
    cfg: &'a Config,
    kind: AgentKind,
    profile: &str,
) -> Option<&'a crate::config::AgentConfig> {
    cfg.agents
        .get(kind.key())?
        .get(profile)
        .filter(|config| config.status.is_http())
}

pub fn profile_models(cfg: &Config, kind: AgentKind, profile: &str) -> BTreeSet<String> {
    profile_config(cfg, kind, profile)
        .map(|config| config.mapped_models.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn exposed_models_for_profile(
    cfg: &Config,
    kind: AgentKind,
    profile: &str,
    protocol: Protocol,
) -> Vec<(String, Option<u64>)> {
    profile_models(cfg, kind, profile)
        .into_iter()
        .filter_map(|id| {
            let mm = cfg.mapped_models.get(&id)?;
            mm.supports_protocol(cfg, protocol)
                .then_some((id, mm.context_window))
        })
        .collect()
}

pub fn resolve_profile(
    cfg: &Config,
    kind: AgentKind,
    profile: &str,
    protocol: Protocol,
    raw_model: &str,
) -> Option<Vec<ResolvedTarget>> {
    let id = normalize_model_id(raw_model);
    if !profile_models(cfg, kind, profile).contains(id) {
        return None;
    }
    let mm = cfg.mapped_models.get(id)?;
    let chain: Vec<ResolvedTarget> = mm
        .targets_for_protocol(cfg, protocol)
        .map(|target| ResolvedTarget {
            provider: target.provider.clone(),
            model: target.model.clone(),
            log_io_on_failure: target.log_io_on_failure,
        })
        .collect();
    if chain.is_empty() { None } else { Some(chain) }
}

/// The ordered targets a request for `raw_model` on `protocol` goes through.
pub fn resolve(cfg: &Config, protocol: Protocol, raw_model: &str) -> Option<Vec<ResolvedTarget>> {
    let id = normalize_model_id(raw_model);
    if !exposed_models(cfg).contains(id) {
        return None;
    }
    let mm = cfg.mapped_models.get(id)?;
    let chain: Vec<ResolvedTarget> = mm
        .targets_for_protocol(cfg, protocol)
        .map(|t| ResolvedTarget {
            provider: t.provider.clone(),
            model: t.model.clone(),
            log_io_on_failure: t.log_io_on_failure,
        })
        .collect();
    if chain.is_empty() { None } else { Some(chain) }
}

/// Exposed models that have a chain for `protocol`, with context windows.
pub fn exposed_models_for(cfg: &Config, protocol: Protocol) -> Vec<(String, Option<u64>)> {
    exposed_models(cfg)
        .into_iter()
        .filter_map(|id| {
            let mm = cfg.mapped_models.get(&id)?;
            mm.supports_protocol(cfg, protocol)
                .then_some((id, mm.context_window))
        })
        .collect()
}

/// The `invalid_model` error message, listing what the gateway does serve.
pub fn model_not_exposed_message(
    protocol: Protocol,
    requested: &str,
    available: &[String],
) -> String {
    let list = if available.is_empty() {
        "(none)".to_string()
    } else {
        available.join(", ")
    };
    format!(
        "model `{requested}` is not exposed for protocol {}; available models: {list}",
        protocol.key()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        AgentConfig, Config, HarnessConfigs, HarnessStatus, MappedModel, Provider, Target,
    };

    fn config_with_chain() -> Config {
        let mut cfg = Config::default();
        cfg.providers.insert(
            "p1".into(),
            Provider {
                base_url: "http://p1".into(),
                protocols: [Protocol::Responses].into(),
                ..Provider::default()
            },
        );
        cfg.providers.insert(
            "p2".into(),
            Provider {
                base_url: "http://p2".into(),
                protocols: [Protocol::Responses].into(),
                ..Provider::default()
            },
        );
        let mm = MappedModel {
            targets: vec![
                Target {
                    provider: "p1".into(),
                    model: "m1".into(),
                    ..Target::default()
                },
                Target {
                    provider: "p2".into(),
                    model: "m1".into(),
                    ..Target::default()
                },
            ],
            ..MappedModel::default()
        };
        cfg.mapped_models.insert("m1".into(), mm);
        cfg.agents.set(
            "codex",
            HarnessConfigs {
                configs: vec![AgentConfig {
                    name: "default".into(),
                    status: HarnessStatus::Takeover,
                    mapped_models: vec!["m1".into()],
                    ..AgentConfig::default()
                }],
            },
        );
        cfg
    }

    #[test]
    fn resolves_suffix_and_keeps_chain_order() {
        let cfg = config_with_chain();
        let targets = resolve(&cfg, Protocol::Responses, "m1[1m]").unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].provider, "p1");
        assert_eq!(targets[1].provider, "p2");
        assert_eq!(targets[0].model, "m1");
    }

    #[test]
    fn disabled_agent_models_are_hidden() {
        let mut cfg = config_with_chain();
        assert!(resolve(&cfg, Protocol::Responses, "m1").is_some());
        cfg.agents.get_mut("codex").unwrap().configs[0].status = HarnessStatus::Off;
        assert!(resolve(&cfg, Protocol::Responses, "m1").is_none());
    }

    #[test]
    fn protocol_without_chain_is_not_exposed() {
        let cfg = config_with_chain();
        assert!(
            exposed_models_for(&cfg, Protocol::Messages)
                .iter()
                .all(|(id, _)| id != "m1")
        );
        assert_eq!(exposed_models_for(&cfg, Protocol::Responses).len(), 1);
    }

    #[test]
    fn one_mapping_chain_filters_targets_by_provider_model_protocol() {
        let mut cfg = Config::default();
        cfg.providers.insert(
            "responses-only".into(),
            Provider {
                base_url: "http://responses".into(),
                protocols: [Protocol::Responses].into(),
                ..Provider::default()
            },
        );
        cfg.providers.insert(
            "chat-only".into(),
            Provider {
                base_url: "http://chat".into(),
                protocols: [Protocol::Chat].into(),
                ..Provider::default()
            },
        );
        cfg.mapped_models.insert(
            "external".into(),
            MappedModel {
                targets: vec![
                    Target {
                        provider: "responses-only".into(),
                        model: "r".into(),
                        ..Target::default()
                    },
                    Target {
                        provider: "chat-only".into(),
                        model: "c".into(),
                        ..Target::default()
                    },
                ],
                ..MappedModel::default()
            },
        );
        cfg.agents.set(
            "codex",
            HarnessConfigs {
                configs: vec![AgentConfig {
                    name: "default".into(),
                    status: HarnessStatus::Takeover,
                    mapped_models: vec!["external".into()],
                    ..AgentConfig::default()
                }],
            },
        );

        let responses = resolve(&cfg, Protocol::Responses, "external").unwrap();
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].provider, "responses-only");
        let chat = resolve(&cfg, Protocol::Chat, "external").unwrap();
        assert_eq!(chat.len(), 1);
        assert_eq!(chat[0].provider, "chat-only");
        assert!(resolve(&cfg, Protocol::Messages, "external").is_none());
    }

    #[test]
    fn protocol_is_derived_from_the_supplier_model() {
        let mut cfg = config_with_chain();
        let provider = cfg.providers.get_mut("p1").unwrap();
        provider.protocols = [Protocol::Messages, Protocol::Responses, Protocol::Chat].into();
        let exposed = exposed_models_for(&cfg, Protocol::Chat);
        assert_eq!(exposed.len(), 1);
        assert_eq!(exposed[0].0, "m1");
    }
}
