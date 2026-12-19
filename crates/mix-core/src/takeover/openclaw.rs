//! OpenClaw takeover: add an OpenAI-compatible provider under
//! `models.providers`, then select our mapped model as the default primary.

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
        entry.insert("id".into(), Value::String(name.clone()));
        entry.insert("name".into(), Value::String(name.clone()));
        if let Some(window) = model.context_window {
            entry.insert("contextWindow".into(), Value::from(window));
        }
        models.push(Value::Object(entry));
    }
    Value::Array(models)
}

fn provider_document(config: &Config, profile: &AgentConfig) -> Result<Value, TakeoverError> {
    let base = gateway_profile_base(config, AgentKind::Openclaw, &profile.name);
    Ok(serde_json::json!({
        "baseUrl": format!("{base}/v1"),
        "apiKey": inbound_token(config),
        "api": "openai-completions",
        "models": route_models(config, profile),
    }))
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Openclaw)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("openclaw.json root is not an object".into()))?;
    let models = root
        .entry("models")
        .or_insert_with(|| Value::Object(Map::new()));
    let models = models
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("models is not an object".into()))?;
    let providers = models
        .entry("providers")
        .or_insert_with(|| Value::Object(Map::new()));
    let providers = providers
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("models.providers is not an object".into()))?;
    providers.insert(ROUTE_NAME.into(), provider_document(config, profile)?);

    if let Some(model) = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
    {
        let agents = root
            .entry("agents")
            .or_insert_with(|| Value::Object(Map::new()));
        let agents = agents
            .as_object_mut()
            .ok_or_else(|| TakeoverError::Json("agents is not an object".into()))?;
        let defaults = agents
            .entry("defaults")
            .or_insert_with(|| Value::Object(Map::new()));
        let defaults = defaults
            .as_object_mut()
            .ok_or_else(|| TakeoverError::Json("agents.defaults is not an object".into()))?;
        let model_config = defaults
            .entry("model")
            .or_insert_with(|| Value::Object(Map::new()));
        let model_config = model_config
            .as_object_mut()
            .ok_or_else(|| TakeoverError::Json("agents.defaults.model is not an object".into()))?;
        model_config.insert(
            "primary".into(),
            Value::String(format!("{ROUTE_NAME}/{model}")),
        );
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.openclaw_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "openclaw", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.openclaw_config();
    if backup::restore(&paths.state, "openclaw", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(providers) = document
        .get_mut("models")
        .and_then(|models| models.get_mut("providers"))
        .and_then(Value::as_object_mut)
    {
        providers.remove(ROUTE_NAME);
    }
    if document
        .get("agents")
        .and_then(|agents| agents.get("defaults"))
        .and_then(|defaults| defaults.get("model"))
        .and_then(|model| model.get("primary"))
        .and_then(Value::as_str)
        .is_some_and(|model| model.starts_with(&format!("{ROUTE_NAME}/")))
        && let Some(model) = document
            .get_mut("agents")
            .and_then(|agents| agents.get_mut("defaults"))
            .and_then(|defaults| defaults.get_mut("model"))
            .and_then(Value::as_object_mut)
    {
        model.remove("primary");
    }
    write_atomic(
        &path,
        &serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.openclaw_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("models")
        .and_then(|models| models.get("providers"))
        .and_then(|providers| providers.get(ROUTE_NAME))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Openclaw) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Openclaw, &profile.name)
    );
    if provider
        .get("baseUrl")
        .and_then(Value::as_str)
        .is_some_and(|url| url == expected)
    {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
