//! dsh takeover: the profile patch, the credential store and the TUI's
//! persisted model choice — all three, or dsh keeps its old route.

use serde_yaml::{Mapping, Value};

use super::{
    AgentKind, CREDENTIAL_REF, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};

fn patch_entry<'a>(entries: &'a mut [Value], id: &str) -> Option<&'a mut Value> {
    entries
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
}

/// The models dsh should list for our route, taken from the agent's selection.
fn route_models(config: &Config, profile: &AgentConfig) -> Vec<Value> {
    profile
        .mapped_models
        .iter()
        .filter_map(|name| {
            let model = config.mapped_models.get(name)?;
            let mut entry = Mapping::new();
            entry.insert(Value::from("id"), Value::from(name.clone()));
            entry.insert(Value::from("name"), Value::from(name.clone()));
            if let Some(window) = model.context_window {
                entry.insert(Value::from("contextWindow"), Value::from(window));
            }
            // Without reasoning metadata dsh treats a hand-declared model as
            // non-reasoning and offers no effort selector.
            let mut efforts = Mapping::new();
            efforts.insert(Value::from("off"), Value::Null);
            efforts.insert(Value::from("low"), Value::from("low"));
            efforts.insert(Value::from("medium"), Value::from("medium"));
            efforts.insert(Value::from("high"), Value::from("high"));
            efforts.insert(Value::from("max"), Value::from("max"));
            entry.insert(Value::from("reasoningEfforts"), Value::Mapping(efforts));
            Some(Value::Mapping(entry))
        })
        .collect()
}

fn managed_patch(
    original: &str,
    config: &Config,
    profile: &AgentConfig,
) -> Result<String, TakeoverError> {
    let mut entries: Vec<Value> = if original.trim().is_empty() {
        Vec::new()
    } else {
        serde_yaml::from_str(original).map_err(|e| TakeoverError::Yaml(e.to_string()))?
    };
    let base = gateway_profile_base(config, AgentKind::Dsh, &profile.name);
    let model = profile.roles.get("default").cloned();
    let models = route_models(config, profile);

    let pi_ai = patch_entry(&mut entries, "llm-pi-ai");
    let pi_ai = match pi_ai {
        Some(entry) => entry,
        None => {
            entries.push(Value::Mapping(Mapping::from_iter([
                (Value::from("id"), Value::from("llm-pi-ai")),
                (Value::from("config"), Value::Mapping(Mapping::new())),
            ])));
            entries.last_mut().expect("just pushed")
        }
    };
    {
        let config_value = pi_ai
            .as_mapping_mut()
            .ok_or_else(|| TakeoverError::Yaml("llm-pi-ai entry is not a mapping".into()))?
            .entry(Value::from("config"))
            .or_insert_with(|| Value::Mapping(Mapping::new()));
        let config_map = config_value
            .as_mapping_mut()
            .ok_or_else(|| TakeoverError::Yaml("llm-pi-ai config is not a mapping".into()))?;
        let providers = config_map
            .entry(Value::from("providers"))
            .or_insert_with(|| Value::Mapping(Mapping::new()));
        let providers = providers
            .as_mapping_mut()
            .ok_or_else(|| TakeoverError::Yaml("providers is not a mapping".into()))?;
        let mut route = Mapping::new();
        route.insert(Value::from("api"), Value::from("anthropic-messages"));
        route.insert(Value::from("displayName"), Value::from(ROUTE_NAME));
        // pi-ai's Anthropic client appends `/v1/messages` itself, so the
        // configured base must stop before our `/v1` endpoint segment.
        route.insert(Value::from("baseURL"), Value::from(base));
        route.insert(Value::from("apiKeyEnv"), Value::from(CREDENTIAL_REF));
        route.insert(Value::from("models"), Value::Sequence(models));
        providers.insert(Value::from(ROUTE_NAME), Value::Mapping(route));
    }

    if let Some(model) = model {
        let default = patch_entry(&mut entries, "agent-default-model");
        let default = match default {
            Some(entry) => entry,
            None => {
                entries.push(Value::Mapping(Mapping::from_iter([
                    (Value::from("id"), Value::from("agent-default-model")),
                    (Value::from("config"), Value::Mapping(Mapping::new())),
                ])));
                entries.last_mut().expect("just pushed")
            }
        };
        if let Some(config_map) = default.as_mapping_mut().and_then(|m| {
            m.entry(Value::from("config"))
                .or_insert_with(|| Value::Mapping(Mapping::new()))
                .as_mapping_mut()
        }) {
            config_map.insert(Value::from("provider"), Value::from(ROUTE_NAME));
            config_map.insert(Value::from("model"), Value::from(model));
        }
    }
    serde_yaml::to_string(&entries).map_err(|e| TakeoverError::Yaml(e.to_string()))
}

fn credentials_document(original: &str, token: &str) -> Result<String, TakeoverError> {
    let mut doc: Value = if original.trim().is_empty() {
        Value::Mapping(Mapping::new())
    } else {
        serde_yaml::from_str(original).map_err(|e| TakeoverError::Yaml(e.to_string()))?
    };
    let root = doc
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("credentials root is not a mapping".into()))?;
    root.entry(Value::from("version"))
        .or_insert_with(|| Value::from(1));
    // `llm-pi-ai` resolves `apiKeyEnv` through the credential-reference
    // namespace (`refs`), where the key is the POSIX identifier itself.
    // `records` uses `<scope>/<id>` credential keys, so a bare env name there
    // makes dsh fail on boot.
    let refs = root
        .entry(Value::from("refs"))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    let refs = refs
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("credentials refs is not a mapping".into()))?;
    refs.insert(Value::from(CREDENTIAL_REF), Value::from(token));
    // Remove the malformed bare-key record written by older builds.
    if let Some(records) = root.get_mut("records").and_then(Value::as_mapping_mut) {
        records.remove(CREDENTIAL_REF);
    }
    serde_yaml::to_string(&doc).map_err(|e| TakeoverError::Yaml(e.to_string()))
}

fn managed_base_url(patch: &str, expected: &str) -> bool {
    serde_yaml::from_str::<Vec<Value>>(patch)
        .ok()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.get("id").and_then(Value::as_str) == Some("llm-pi-ai"))
                .and_then(|entry| entry.get("config"))
                .and_then(|config| config.get("providers"))
                .and_then(|providers| providers.get(ROUTE_NAME))
                .and_then(|provider| provider.get("baseURL"))
                .and_then(Value::as_str)
                .map(|url| url == expected)
        })
        .unwrap_or(false)
}

fn model_json(original: &str, profile: &AgentConfig) -> String {
    let model = profile.roles.get("default").cloned().unwrap_or_default();
    let mut value: serde_json::Value = serde_json::from_str(original).unwrap_or_default();
    value["provider"] = serde_json::Value::String(ROUTE_NAME.into());
    if !model.is_empty() {
        value["model"] = serde_json::Value::String(model);
    }
    serde_json::to_string_pretty(&value).unwrap_or(original.to_string())
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let takeover = takeover_config(config, AgentKind::Dsh)?;
    let token = inbound_token(config);
    for profile in takeover.profiles_or_default() {
        let patch_path = paths.dsh_profile_patch(&profile);
        let Some(original) = read_to_string(&patch_path)? else {
            return Err(TakeoverError::Conflict(format!(
                "dsh profile `{profile}` is not installed"
            )));
        };
        // `!!js` tags cannot be round-tripped by serde_yaml; refuse rather than corrupt.
        if original
            .lines()
            .any(|line| !line.trim_start().starts_with('#') && line.contains("!!js"))
        {
            return Err(TakeoverError::Conflict(format!(
                "profile `{profile}` uses !!js tags"
            )));
        }
        let managed = managed_patch(&original, config, takeover)?;
        backup::save(&paths.state, "dsh", &patch_path)?;
        write_atomic(&patch_path, &managed)?;
    }
    let credentials_path = paths.dsh_credentials();
    let original = read_to_string(&credentials_path)?.unwrap_or_default();
    let managed = credentials_document(&original, &token)?;
    backup::save(&paths.state, "dsh", &credentials_path)?;
    write_atomic(&credentials_path, &managed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&credentials_path, std::fs::Permissions::from_mode(0o600));
    }
    let model_path = paths.dsh_tui_model();
    let original = read_to_string(&model_path)?.unwrap_or_default();
    let managed = model_json(&original, takeover);
    backup::save(&paths.state, "dsh", &model_path)?;
    write_atomic(&model_path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let mut restored = false;
    for profile in ["tui", "web", "desktop", "headless", "acp"] {
        restored |= backup::restore(&paths.state, "dsh", &paths.dsh_profile_patch(profile))?;
    }
    restored |= backup::restore(&paths.state, "dsh", &paths.dsh_credentials())?;
    restored |= backup::restore(&paths.state, "dsh", &paths.dsh_tui_model())?;
    if !restored {
        return Ok(());
    }
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let Ok(takeover) = takeover_config(config, AgentKind::Dsh) else {
        return TakeoverStatus::PendingApply;
    };
    let profile = takeover
        .profiles_or_default()
        .into_iter()
        .next()
        .unwrap_or_else(|| "tui".into());
    let patch_path = paths.dsh_profile_patch(&profile);
    let Ok(Some(patch)) = read_to_string(&patch_path) else {
        return TakeoverStatus::NotInstalled;
    };
    let base = gateway_profile_base(config, AgentKind::Dsh, &takeover.name);
    let model = read_to_string(&paths.dsh_tui_model())
        .ok()
        .flatten()
        .unwrap_or_default();
    let model_ok = model.contains(ROUTE_NAME);
    if !patch.contains(ROUTE_NAME) {
        return TakeoverStatus::PendingApply;
    }
    if managed_base_url(&patch, &base) && model_ok {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
