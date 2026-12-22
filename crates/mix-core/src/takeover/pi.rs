//! Pi takeover: Pi's additive `models.json` provider registry plus the
//! `settings.json` default provider/model selection so bare `pi` uses it.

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
        entry.insert(
            "contextWindow".into(),
            Value::from(model.context_window_or_default()),
        );
        models.push(Value::Object(entry));
    }
    Value::Array(models)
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
    root.insert("defaultProvider".into(), Value::String(ROUTE_NAME.into()));
    root.insert("defaultModel".into(), Value::String(model.into()));
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

fn settings_defaults(paths: &TakeoverPaths) -> Option<(String, String)> {
    let text = read_to_string(&paths.pi_settings()).ok().flatten()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    let provider = document.get("defaultProvider")?.as_str()?.to_string();
    let model = document.get("defaultModel")?.as_str()?.to_string();
    Some((provider, model))
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Pi)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("models.json root is not an object".into()))?;
    let providers = root
        .entry("providers")
        .or_insert_with(|| Value::Object(Map::new()));
    let providers = providers
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("providers is not an object".into()))?;
    let base = gateway_profile_base(config, AgentKind::Pi, &profile.name);
    providers.insert(
        ROUTE_NAME.into(),
        serde_json::json!({
            "baseUrl": format!("{base}/v1"),
            "apiKey": inbound_token(config),
            "api": "openai-completions",
            "models": route_models(config, profile),
        }),
    );
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let profile = takeover_config(config, AgentKind::Pi)?;
    let model = default_model(profile)
        .ok_or_else(|| TakeoverError::Conflict("pi has no mapped model".into()))?
        .clone();
    let path = paths.pi_models();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed != original {
        backup::save(&paths.state, "pi", &path)?;
        write_atomic(&path, &managed)?;
    }

    let settings_path = paths.pi_settings();
    let settings_original = read_to_string(&settings_path)?.unwrap_or_default();
    let settings_managed = managed_settings(&settings_original, &model)?;
    if settings_managed != settings_original {
        backup::save(&paths.state, "pi", &settings_path)?;
        write_atomic(&settings_path, &settings_managed)?;
    }
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.pi_models();
    if !backup::restore(&paths.state, "pi", &path)? {
        if let Some(original) = read_to_string(&path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(providers) = document.get_mut("providers").and_then(Value::as_object_mut) {
                providers.remove(ROUTE_NAME);
            }
            write_atomic(
                &path,
                &serde_json::to_string_pretty(&document)
                    .map_err(|e| TakeoverError::Json(e.to_string()))?,
            )?;
        }
    }

    let settings_path = paths.pi_settings();
    if !backup::restore(&paths.state, "pi", &settings_path)? {
        if let Some(original) = read_to_string(&settings_path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(root) = document.as_object_mut() {
                if root.get("defaultProvider").and_then(Value::as_str) == Some(ROUTE_NAME) {
                    root.remove("defaultProvider");
                    root.remove("defaultModel");
                }
                write_atomic(
                    &settings_path,
                    &serde_json::to_string_pretty(&document)
                        .map_err(|e| TakeoverError::Json(e.to_string()))?,
                )?;
            }
        }
    }
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.pi_models();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("providers")
        .and_then(|providers| providers.get(ROUTE_NAME))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Pi) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Pi, &profile.name)
    );
    let expected_model = default_model(profile);
    let provider_matches = provider
        .get("baseUrl")
        .and_then(Value::as_str)
        .is_some_and(|url| url == expected);
    let defaults_match = settings_defaults(paths).is_some_and(|(provider, model)| {
        provider == ROUTE_NAME && expected_model.is_none_or(|expected| model == expected.as_str())
    });
    if provider_matches && defaults_match {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
