//! Hermes takeover: one OpenAI-compatible entry in the YAML
//! `custom_providers` list plus Hermes' selected default model.

use serde_yaml::{Mapping, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, mapped_context_window, read_to_string, takeover_config,
    write_atomic,
};
use crate::config::{AgentConfig, Config};

fn route_models(config: &Config, profile: &AgentConfig) -> Value {
    let mut models = Mapping::new();
    for name in &profile.mapped_models {
        if !config.mapped_models.contains_key(name) {
            continue;
        }
        models.insert(
            Value::String(name.clone()),
            Value::Mapping(Mapping::from_iter([
                (Value::String("name".into()), Value::String(name.clone())),
                (
                    Value::String("context_window".into()),
                    Value::from(mapped_context_window(config, name)),
                ),
            ])),
        );
    }
    Value::Mapping(models)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Hermes)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Mapping(Mapping::new())
    } else {
        serde_yaml::from_str(original).map_err(|e| TakeoverError::Yaml(e.to_string()))?
    };
    let root = document
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("config.yaml root is not a mapping".into()))?;
    let providers = root
        .entry(Value::String("custom_providers".into()))
        .or_insert_with(|| Value::Sequence(Vec::new()));
    let providers = providers
        .as_sequence_mut()
        .ok_or_else(|| TakeoverError::Yaml("custom_providers is not a list".into()))?;
    let base = gateway_profile_base(config, AgentKind::Hermes, &profile.name);
    let default_model = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
        .cloned();
    let mut entry = Mapping::new();
    entry.insert(
        Value::String("name".into()),
        Value::String(ROUTE_NAME.into()),
    );
    entry.insert(
        Value::String("base_url".into()),
        Value::String(format!("{base}/v1")),
    );
    entry.insert(
        Value::String("api_key".into()),
        Value::String(inbound_token(config)),
    );
    if let Some(model) = &default_model {
        entry.insert(Value::String("model".into()), Value::String(model.clone()));
    }
    entry.insert(
        Value::String("models".into()),
        route_models(config, profile),
    );
    if let Some(existing) = providers
        .iter_mut()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(ROUTE_NAME))
    {
        *existing = Value::Mapping(entry);
    } else {
        providers.push(Value::Mapping(entry));
    }

    if let Some(model) = default_model {
        let selected = root
            .entry(Value::String("model".into()))
            .or_insert_with(|| Value::Mapping(Mapping::new()));
        let selected = selected
            .as_mapping_mut()
            .ok_or_else(|| TakeoverError::Yaml("model is not a mapping".into()))?;
        selected.insert(
            Value::String("provider".into()),
            Value::String(ROUTE_NAME.into()),
        );
        selected.insert(Value::String("default".into()), Value::String(model));
    }
    serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.hermes_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "hermes", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.hermes_config();
    if backup::restore(&paths.state, "hermes", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_yaml::from_str(&original).map_err(|e| TakeoverError::Yaml(e.to_string()))?;
    if let Some(providers) = document
        .get_mut("custom_providers")
        .and_then(Value::as_sequence_mut)
    {
        providers.retain(|entry| entry.get("name").and_then(Value::as_str) != Some(ROUTE_NAME));
    }
    if document
        .get("model")
        .and_then(|model| model.get("provider"))
        .and_then(Value::as_str)
        == Some(ROUTE_NAME)
        && let Some(model) = document.get_mut("model").and_then(Value::as_mapping_mut)
    {
        model.remove(Value::String("provider".into()));
        model.remove(Value::String("default".into()));
    }
    write_atomic(
        &path,
        &serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.hermes_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_yaml::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("custom_providers")
        .and_then(Value::as_sequence)
        .and_then(|providers| {
            providers
                .iter()
                .find(|entry| entry.get("name").and_then(Value::as_str) == Some(ROUTE_NAME))
        })
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Hermes) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Hermes, &profile.name)
    );
    if provider
        .get("base_url")
        .and_then(Value::as_str)
        .is_some_and(|url| url == expected)
    {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
