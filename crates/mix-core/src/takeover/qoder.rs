//! Qoder native `settings.json.providers` entry (OpenAI Responses backend).

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};

fn route_models(config: &Config, profile: &AgentConfig) -> Value {
    let mut models = Vec::new();
    for name in &profile.mapped_models {
        let Some(model) = config.mapped_models.get(name) else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("model".into(), Value::String(name.clone()));
        if let Some(window) = model.context_window {
            entry.insert("contextWindow".into(), Value::from(window));
        }
        models.push(Value::Object(entry));
    }
    Value::Array(models)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Qoder)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("Qoder settings.json root is not an object".into()))?;
    let providers = root
        .entry("providers")
        .or_insert_with(|| Value::Object(Map::new()));
    let providers = providers
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("providers is not an object".into()))?;
    let default_model = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
        .cloned();
    let base = gateway_profile_base(config, AgentKind::Qoder, &profile.name);
    let mut provider = Map::new();
    provider.insert("displayName".into(), Value::String(ROUTE_NAME.into()));
    provider.insert("protocol".into(), Value::String("openai-responses".into()));
    provider.insert("baseUrl".into(), Value::String(format!("{base}/v1")));
    provider.insert("apiKey".into(), Value::String(inbound_token(config)));
    if let Some(model) = &default_model {
        provider.insert("model".into(), Value::String(model.clone()));
        provider.insert("routing".into(), serde_json::json!({"summary": model}));
    }
    provider.insert("models".into(), route_models(config, profile));
    providers.insert(ROUTE_NAME.into(), Value::Object(provider));
    if let Some(model) = default_model {
        let selected = root
            .entry("model")
            .or_insert_with(|| Value::Object(Map::new()));
        let selected = selected
            .as_object_mut()
            .ok_or_else(|| TakeoverError::Json("model is not an object".into()))?;
        selected.insert(
            "name".into(),
            Value::String(format!("{ROUTE_NAME}/{model}")),
        );
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.qoder_settings();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "qoder", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.qoder_settings();
    if backup::restore(&paths.state, "qoder", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(providers) = document.get_mut("providers").and_then(Value::as_object_mut) {
        providers.remove(ROUTE_NAME);
    }
    if document
        .get("model")
        .and_then(|model| model.get("name"))
        .and_then(Value::as_str)
        .is_some_and(|name| name.starts_with(&format!("{ROUTE_NAME}/")))
        && let Some(model) = document.get_mut("model").and_then(Value::as_object_mut)
    {
        model.insert("name".into(), Value::String("auto".into()));
    }
    write_atomic(
        &path,
        &serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.qoder_settings();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(ROUTE_NAME))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Qoder) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Qoder, &profile.name)
    );
    if provider.get("baseUrl").and_then(Value::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
