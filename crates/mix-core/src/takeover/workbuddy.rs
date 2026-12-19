//! WorkBuddy custom-model registry: each model entry owns its full endpoint
//! URL and API key, so takeover appends one managed entry per mapped model.

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, mapped_context_window, read_to_string, takeover_config,
    write_atomic,
};
use crate::config::{AgentConfig, Config};

const OWNER_FIELD: &str = "ccSwitchProviderId";

fn route_models(config: &Config, profile: &AgentConfig) -> Vec<Value> {
    let base = gateway_profile_base(config, AgentKind::Workbuddy, &profile.name);
    let token = inbound_token(config);
    profile
        .mapped_models
        .iter()
        .filter(|name| config.mapped_models.contains_key(*name))
        .map(|name| {
            serde_json::json!({
                "id": name,
                "name": ROUTE_NAME,
                "vendor": ROUTE_NAME,
                "url": format!("{base}/v1/chat/completions"),
                "apiKey": token,
                "api": "openai-completions",
                "contextWindow": mapped_context_window(config, name),
                OWNER_FIELD: ROUTE_NAME,
            })
        })
        .collect()
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Workbuddy)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("WorkBuddy models.json root is not an object".into()))?;
    let models = root
        .entry("models")
        .or_insert_with(|| Value::Array(Vec::new()));
    let models = models
        .as_array_mut()
        .ok_or_else(|| TakeoverError::Json("models is not an array".into()))?;
    let old_managed_ids: std::collections::BTreeSet<String> = models
        .iter()
        .filter(|entry| entry.get(OWNER_FIELD).and_then(Value::as_str) == Some(ROUTE_NAME))
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    models.retain(|entry| entry.get(OWNER_FIELD).and_then(Value::as_str) != Some(ROUTE_NAME));
    let managed = route_models(config, profile);
    let ids: Vec<String> = managed
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    models.extend(managed);
    if let Some(available) = root
        .get_mut("availableModels")
        .and_then(Value::as_array_mut)
    {
        available.retain(|value| {
            value
                .as_str()
                .is_none_or(|id| !old_managed_ids.contains(id))
        });
        for id in ids {
            if !available
                .iter()
                .any(|value| value.as_str() == Some(id.as_str()))
            {
                available.push(Value::String(id));
            }
        }
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.workbuddy_models();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "workbuddy", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.workbuddy_models();
    if backup::restore(&paths.state, "workbuddy", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(models) = document.get_mut("models").and_then(Value::as_array_mut) {
        models.retain(|entry| entry.get(OWNER_FIELD).and_then(Value::as_str) != Some(ROUTE_NAME));
    }
    write_atomic(
        &path,
        &serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.workbuddy_models();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(entries) = document.get("models").and_then(Value::as_array) else {
        return TakeoverStatus::Drifted;
    };
    if !entries
        .iter()
        .any(|entry| entry.get(OWNER_FIELD).and_then(Value::as_str) == Some(ROUTE_NAME))
    {
        return TakeoverStatus::PendingApply;
    }
    let Ok(profile) = takeover_config(config, AgentKind::Workbuddy) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1/chat/completions",
        gateway_profile_base(config, AgentKind::Workbuddy, &profile.name)
    );
    if entries.iter().any(|entry| {
        entry.get(OWNER_FIELD).and_then(Value::as_str) == Some(ROUTE_NAME)
            && entry.get("url").and_then(Value::as_str) == Some(expected.as_str())
    }) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
