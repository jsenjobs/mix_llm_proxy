//! opencode takeover: one custom provider in `opencode.json`, pointing at
//! this gateway with an `@ai-sdk/openai-compatible` adapter.
//!
//! opencode is a provider-menu client (no config switch flag): we add a
//! `mix-llm-proxy` provider whose `models` are the agent's mapped models, and
//! select it as opencode's default model. The user's own providers stay.

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};

const PROVIDER_KEY: &str = "mix-llm-proxy";

/// The models opencode should list for our provider.
fn route_models(config: &Config, profile: &AgentConfig) -> Value {
    let mut models = Map::new();
    for name in &profile.mapped_models {
        let Some(model) = config.mapped_models.get(name) else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("name".into(), Value::String(name.clone()));
        if let Some(window) = model.context_window {
            entry.insert("limit".into(), serde_json::json!({ "context": window }));
        }
        models.insert(name.clone(), Value::Object(entry));
    }
    Value::Object(models)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Opencode)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("opencode.json root is not an object".into()))?;
    root.entry("$schema")
        .or_insert_with(|| Value::String("https://opencode.ai/config.json".into()));
    let providers = root
        .entry("provider")
        .or_insert_with(|| Value::Object(Map::new()));
    let providers = providers
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("provider is not an object".into()))?;
    let base = gateway_profile_base(config, AgentKind::Opencode, &profile.name);
    let token = inbound_token(config);
    let mut provider = Map::new();
    provider.insert("name".into(), Value::String(ROUTE_NAME.to_string()));
    provider.insert(
        "npm".into(),
        Value::String("@ai-sdk/openai-compatible".into()),
    );
    provider.insert(
        "options".into(),
        serde_json::json!({
            "baseURL": format!("{base}/v1"),
            "apiKey": token,
            "setCacheKey": true,
        }),
    );
    provider.insert("models".into(), route_models(config, profile));
    providers.insert(PROVIDER_KEY.into(), Value::Object(provider));
    // Select our route as the default model (`provider/model`).
    if let Some(model) = profile.roles.get("default") {
        root.insert(
            "model".into(),
            Value::String(format!("{PROVIDER_KEY}/{model}")),
        );
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.opencode_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "opencode", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.opencode_config();
    if backup::restore(&paths.state, "opencode", &path)? {
        return Ok(());
    }
    // No backup: take our provider out of the live file.
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(providers) = document.get_mut("provider").and_then(Value::as_object_mut) {
        providers.remove(PROVIDER_KEY);
    }
    if document
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(|model| model.starts_with(&format!("{PROVIDER_KEY}/")))
    {
        document
            .as_object_mut()
            .expect("root object checked above")
            .remove("model");
    }
    let text =
        serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?;
    write_atomic(&path, &text)?;
    Ok(())
}

/// Whether the file lists our provider and points it at this gateway.
pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.opencode_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("provider")
        .and_then(|providers| providers.get(PROVIDER_KEY))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Opencode) else {
        return TakeoverStatus::PendingApply;
    };
    let base = gateway_profile_base(config, AgentKind::Opencode, &profile.name);
    let points_at_us = provider
        .get("options")
        .and_then(|options| options.get("baseURL"))
        .and_then(Value::as_str)
        .is_some_and(|url| url == format!("{base}/v1"));
    if points_at_us {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
