//! Which models the gateway exposes, and how a request resolves to a target chain.

use std::collections::BTreeSet;

use crate::config::Config;
use crate::protocol::Protocol;

/// One ordered step of a redirect chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub provider: String,
    pub model: String,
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
    for agent in [
        &cfg.agents.codex,
        &cfg.agents.dsh,
        &cfg.agents.claude,
        &cfg.agents.opencode,
    ] {
        if !agent.enabled {
            continue;
        }
        for model in &agent.mapped_models {
            if cfg.mapped_models.contains_key(model) {
                set.insert(model.clone());
            }
        }
    }
    set
}

/// The ordered targets a request for `raw_model` on `protocol` goes through.
pub fn resolve(cfg: &Config, protocol: Protocol, raw_model: &str) -> Option<Vec<ResolvedTarget>> {
    let id = normalize_model_id(raw_model);
    if !exposed_models(cfg).contains(id) {
        return None;
    }
    let mm = cfg.mapped_models.get(id)?;
    let chain: Vec<ResolvedTarget> = mm
        .chain(protocol)
        .iter()
        .map(|t| ResolvedTarget {
            provider: t.provider.clone(),
            model: t.model.clone(),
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
            (!mm.chain(protocol).is_empty()).then(|| (id, mm.context_window))
        })
        .collect()
}

/// The `invalid_model` error message, listing what the gateway does serve.
pub fn model_not_exposed_message(protocol: Protocol, available: &[String]) -> String {
    let list = if available.is_empty() {
        "(none)".to_string()
    } else {
        available.join(", ")
    };
    format!(
        "model is not exposed for protocol {}; available models: {list}",
        protocol.key()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AgentConfig, Config, MappedModel, Provider, Target};

    fn config_with_chain() -> Config {
        let mut cfg = Config::default();
        cfg.providers.insert(
            "p1".into(),
            Provider {
                base_url: "http://p1".into(),
                ..Provider::default()
            },
        );
        cfg.providers.insert(
            "p2".into(),
            Provider {
                base_url: "http://p2".into(),
                ..Provider::default()
            },
        );
        let mut mm = MappedModel::default();
        mm.responses = vec![
            Target {
                provider: "p1".into(),
                model: "m1".into(),
            },
            Target {
                provider: "p2".into(),
                model: "m1".into(),
            },
        ];
        cfg.mapped_models.insert("m1".into(), mm);
        cfg.agents.codex = AgentConfig {
            enabled: true,
            mapped_models: vec!["m1".into()],
            ..AgentConfig::default()
        };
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
        cfg.agents.codex.enabled = false;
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
}
