//! CodeBuddy custom-model registry: strict JSON, full endpoint URL per model,
//! plus `settings.json` selecting the managed model as the default.

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, mapped_context_window, read_to_string, takeover_config,
    write_atomic,
};
use crate::config::{AgentConfig, Config};

const OWNER_FIELD: &str = "ccSwitchProviderId";

fn route_models(config: &Config, profile: &AgentConfig) -> Vec<Value> {
    let base = gateway_profile_base(config, AgentKind::Codebuddy, &profile.name);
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
    root.insert("model".into(), Value::String(model.into()));
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

fn settings_model(paths: &TakeoverPaths) -> Option<String> {
    let text = read_to_string(&paths.codebuddy_settings()).ok().flatten()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    document.get("model")?.as_str().map(str::to_string)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Codebuddy)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("CodeBuddy models.json root is not an object".into()))?;
    let models = root
        .entry("models")
        .or_insert_with(|| Value::Array(Vec::new()));
    let models = models
        .as_array_mut()
        .ok_or_else(|| TakeoverError::Json("models is not an array".into()))?;
    let old_ids: std::collections::BTreeSet<String> = models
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
        available.retain(|value| value.as_str().is_none_or(|id| !old_ids.contains(id)));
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
    let profile = takeover_config(config, AgentKind::Codebuddy)?;
    let model = default_model(profile)
        .ok_or_else(|| TakeoverError::Conflict("codebuddy has no mapped model".into()))?
        .clone();
    let path = paths.codebuddy_models();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed != original {
        backup::save(&paths.state, "codebuddy", &path)?;
        write_atomic(&path, &managed)?;
    }

    let settings_path = paths.codebuddy_settings();
    let settings_original = read_to_string(&settings_path)?.unwrap_or_default();
    let settings_managed = managed_settings(&settings_original, &model)?;
    if settings_managed != settings_original {
        backup::save(&paths.state, "codebuddy", &settings_path)?;
        write_atomic(&settings_path, &settings_managed)?;
    }
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.codebuddy_models();
    let mut removed_ids = std::collections::BTreeSet::new();
    if !backup::restore(&paths.state, "codebuddy", &path)? {
        if let Some(original) = read_to_string(&path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(models) = document.get_mut("models").and_then(Value::as_array_mut) {
                models.retain(|entry| {
                    let ours = entry.get(OWNER_FIELD).and_then(Value::as_str) == Some(ROUTE_NAME);
                    if ours && let Some(id) = entry.get("id").and_then(Value::as_str) {
                        removed_ids.insert(id.to_string());
                    }
                    !ours
                });
            }
            write_atomic(
                &path,
                &serde_json::to_string_pretty(&document)
                    .map_err(|e| TakeoverError::Json(e.to_string()))?,
            )?;
        }
    }

    let settings_path = paths.codebuddy_settings();
    if !backup::restore(&paths.state, "codebuddy", &settings_path)? {
        if let Some(original) = read_to_string(&settings_path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(root) = document.as_object_mut() {
                let ours = root
                    .get("model")
                    .and_then(Value::as_str)
                    .is_some_and(|model| removed_ids.contains(model));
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
    let path = paths.codebuddy_models();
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
    let Ok(profile) = takeover_config(config, AgentKind::Codebuddy) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1/chat/completions",
        gateway_profile_base(config, AgentKind::Codebuddy, &profile.name)
    );
    let model_matches = settings_model(paths)
        .is_some_and(|model| default_model(profile).is_some_and(|expected| model == *expected));
    if model_matches
        && entries.iter().any(|entry| {
            entry.get(OWNER_FIELD).and_then(Value::as_str) == Some(ROUTE_NAME)
                && entry.get("url").and_then(Value::as_str) == Some(expected.as_str())
        })
    {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
