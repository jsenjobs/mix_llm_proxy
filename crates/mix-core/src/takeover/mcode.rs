//! MiniMax Code (`mcode`) additive `custom_provider` YAML registry.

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

fn default_model<'a>(profile: &'a AgentConfig) -> Option<&'a String> {
    profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
}

fn managed_model_key(profile: &AgentConfig) -> Option<String> {
    default_model(profile).map(|model| format!("custom_provider:{ROUTE_NAME}/{model}"))
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Mcode)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Mapping(Mapping::new())
    } else {
        serde_yaml::from_str(original).map_err(|e| TakeoverError::Yaml(e.to_string()))?
    };
    let root = document
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("config.yaml root is not a mapping".into()))?;
    let providers = root
        .entry(Value::String("custom_provider".into()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    let providers = providers
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("custom_provider is not a mapping".into()))?;
    let base = gateway_profile_base(config, AgentKind::Mcode, &profile.name);
    let mut provider = Mapping::new();
    provider.insert(
        Value::String("name".into()),
        Value::String(ROUTE_NAME.into()),
    );
    provider.insert(Value::String("kind".into()), Value::String("custom".into()));
    provider.insert(Value::String("enabled".into()), Value::Bool(true));
    provider.insert(
        Value::String("api".into()),
        Value::String("openai-completions".into()),
    );
    provider.insert(
        Value::String("options".into()),
        Value::Mapping(Mapping::from_iter([
            (
                Value::String("baseURL".into()),
                Value::String(format!("{base}/v1")),
            ),
            (
                Value::String("apiKey".into()),
                Value::String(inbound_token(config)),
            ),
        ])),
    );
    provider.insert(
        Value::String("models".into()),
        route_models(config, profile),
    );
    providers.insert(Value::String(ROUTE_NAME.into()), Value::Mapping(provider));
    if let Some(model_key) = managed_model_key(profile) {
        root.insert(
            Value::String("defaultModel".into()),
            Value::String(model_key),
        );
    }
    serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.mcode_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "mcode", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.mcode_config();
    if backup::restore(&paths.state, "mcode", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_yaml::from_str(&original).map_err(|e| TakeoverError::Yaml(e.to_string()))?;
    if let Some(root) = document.as_mapping_mut() {
        if let Some(providers) = root
            .get_mut(Value::String("custom_provider".into()))
            .and_then(Value::as_mapping_mut)
        {
            providers.remove(Value::String(ROUTE_NAME.into()));
        }
        let ours = root
            .get(Value::String("defaultModel".into()))
            .and_then(Value::as_str)
            .is_some_and(|model| model.starts_with(&format!("custom_provider:{ROUTE_NAME}/")));
        if ours {
            root.remove(Value::String("defaultModel".into()));
        }
    }
    write_atomic(
        &path,
        &serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.mcode_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_yaml::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("custom_provider")
        .and_then(Value::as_mapping)
        .and_then(|providers| providers.get(ROUTE_NAME))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Mcode) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Mcode, &profile.name)
    );
    let model_matches = document
        .get("defaultModel")
        .and_then(Value::as_str)
        .is_some_and(|model| Some(model.to_string()) == managed_model_key(profile));
    if model_matches
        && provider
            .get("options")
            .and_then(|options| options.get("baseURL"))
            .and_then(Value::as_str)
            == Some(expected.as_str())
    {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
