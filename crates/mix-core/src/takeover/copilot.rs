//! GitHub Copilot CLI additive `providers.json` BYOK registry plus
//! `settings.json` selecting the managed provider/model pair by default.

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, mapped_context_window, read_to_string, takeover_config,
    write_atomic,
};
use crate::config::{AgentConfig, Config};

fn route_models(config: &Config, profile: &AgentConfig) -> Vec<Value> {
    profile
        .mapped_models
        .iter()
        .filter(|name| config.mapped_models.contains_key(*name))
        .map(|name| {
            serde_json::json!({
                "id": name,
                "provider": ROUTE_NAME,
                "name": name,
                "contextWindow": mapped_context_window(config, name),
            })
        })
        .collect()
}

fn default_model<'a>(profile: &'a AgentConfig) -> Option<&'a String> {
    profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
}

fn managed_settings(original: &str, model: &str) -> Result<String, TakeoverError> {
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("settings.json root is not an object".into()))?;
    root.insert(
        "model".into(),
        Value::String(format!("{ROUTE_NAME}/{model}")),
    );
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

fn settings_model(paths: &TakeoverPaths) -> Option<String> {
    let text = read_to_string(&paths.copilot_settings()).ok().flatten()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    document.get("model")?.as_str().map(str::to_string)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Copilot)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("providers.json root is not an object".into()))?;
    let providers = root
        .entry("providers")
        .or_insert_with(|| Value::Array(Vec::new()));
    let providers = providers
        .as_array_mut()
        .ok_or_else(|| TakeoverError::Json("providers is not an array".into()))?;
    providers.retain(|entry| entry.get("name").and_then(Value::as_str) != Some(ROUTE_NAME));
    let base = gateway_profile_base(config, AgentKind::Copilot, &profile.name);
    providers.push(serde_json::json!({
        "name": ROUTE_NAME,
        "type": "openai",
        "wireApi": "responses",
        "baseUrl": format!("{base}/v1"),
        "apiKey": inbound_token(config),
    }));
    let models = root
        .entry("models")
        .or_insert_with(|| Value::Array(Vec::new()));
    let models = models
        .as_array_mut()
        .ok_or_else(|| TakeoverError::Json("models is not an array".into()))?;
    models.retain(|entry| entry.get("provider").and_then(Value::as_str) != Some(ROUTE_NAME));
    models.extend(route_models(config, profile));
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let profile = takeover_config(config, AgentKind::Copilot)?;
    let model = default_model(profile)
        .ok_or_else(|| TakeoverError::Conflict("copilot has no mapped model".into()))?
        .clone();
    let path = paths.copilot_providers();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed != original {
        backup::save(&paths.state, "copilot", &path)?;
        write_atomic(&path, &managed)?;
    }

    let settings_path = paths.copilot_settings();
    let settings_original = read_to_string(&settings_path)?.unwrap_or_default();
    let settings_managed = managed_settings(&settings_original, &model)?;
    if settings_managed != settings_original {
        backup::save(&paths.state, "copilot", &settings_path)?;
        write_atomic(&settings_path, &settings_managed)?;
    }
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.copilot_providers();
    if !backup::restore(&paths.state, "copilot", &path)? {
        if let Some(original) = read_to_string(&path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(providers) = document.get_mut("providers").and_then(Value::as_array_mut) {
                providers
                    .retain(|entry| entry.get("name").and_then(Value::as_str) != Some(ROUTE_NAME));
            }
            if let Some(models) = document.get_mut("models").and_then(Value::as_array_mut) {
                models.retain(|entry| {
                    entry.get("provider").and_then(Value::as_str) != Some(ROUTE_NAME)
                });
            }
            write_atomic(
                &path,
                &serde_json::to_string_pretty(&document)
                    .map_err(|e| TakeoverError::Json(e.to_string()))?,
            )?;
        }
    }

    let settings_path = paths.copilot_settings();
    if !backup::restore(&paths.state, "copilot", &settings_path)? {
        if let Some(original) = read_to_string(&settings_path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(root) = document.as_object_mut() {
                let ours = root
                    .get("model")
                    .and_then(Value::as_str)
                    .is_some_and(|model| model.starts_with(&format!("{ROUTE_NAME}/")));
                if ours {
                    root.remove("model");
                }
            }
            write_atomic(
                &settings_path,
                &serde_json::to_string_pretty(&document)
                    .map_err(|e| TakeoverError::Json(e.to_string()))?,
            )?;
        }
    }
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.copilot_providers();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("providers")
        .and_then(Value::as_array)
        .and_then(|providers| {
            providers
                .iter()
                .find(|entry| entry.get("name").and_then(Value::as_str) == Some(ROUTE_NAME))
        })
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Copilot) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Copilot, &profile.name)
    );
    let expected_model = default_model(profile).map(|model| format!("{ROUTE_NAME}/{model}"));
    let model_matches = expected_model
        .as_deref()
        .is_none_or(|expected_model| settings_model(paths).as_deref() == Some(expected_model));
    if model_matches && provider.get("baseUrl").and_then(Value::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
