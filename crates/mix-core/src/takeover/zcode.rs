//! ZCode personal provider rule in `~/.zcode/v2/provider_config.json`.

use serde_json::{Map, Value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::Config;

fn managed_rule(config: &Config) -> Result<Value, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Zcode)?;
    let base = gateway_profile_base(config, AgentKind::Zcode, &profile.name);
    let ids: Vec<Value> = profile
        .mapped_models
        .iter()
        .filter(|model| config.mapped_models.contains_key(*model))
        .map(|model| Value::String(model.clone()))
        .collect();
    Ok(serde_json::json!({
        "providerId": ROUTE_NAME,
        "providerName": ROUTE_NAME,
        "enabled": true,
        "config": {
            "group": "standard-personal",
            "access": {"type": "api-key", "apiKey": inbound_token(config)},
            "personalModelIds": ids,
            "modelOrder": ids,
            "api": {"type": "openai-responses", "baseUrl": format!("{base}/v1")},
        }
    }))
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Zcode)?;
    let mut document: Value = if original.trim().is_empty() {
        serde_json::json!({"schemaVersion": 1, "config": {}})
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("provider_config.json root is not an object".into()))?;
    root.entry("schemaVersion")
        .or_insert_with(|| Value::from(1));
    let config_root = root
        .entry("config")
        .or_insert_with(|| Value::Object(Map::new()));
    let config_root = config_root
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("config is not an object".into()))?;
    let rules = config_root
        .entry("providerConfigRules")
        .or_insert_with(|| serde_json::json!({"providerRules": []}));
    let rules = rules
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("providerConfigRules is not an object".into()))?;
    let rules = rules
        .entry("providerRules")
        .or_insert_with(|| Value::Array(Vec::new()));
    let rules = rules
        .as_array_mut()
        .ok_or_else(|| TakeoverError::Json("providerRules is not an array".into()))?;
    rules.retain(|rule| rule.get("providerId").and_then(Value::as_str) != Some(ROUTE_NAME));
    rules.push(managed_rule(config)?);
    if let Some(model) = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
    {
        config_root.insert(
            "defaultModelSelection".into(),
            serde_json::json!({"providerId": ROUTE_NAME, "modelId": model}),
        );
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.zcode_provider_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "zcode", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.zcode_provider_config();
    if backup::restore(&paths.state, "zcode", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(config) = document.get_mut("config").and_then(Value::as_object_mut) {
        if let Some(rules) = config
            .get_mut("providerConfigRules")
            .and_then(|rules| rules.get_mut("providerRules"))
            .and_then(Value::as_array_mut)
        {
            rules.retain(|rule| rule.get("providerId").and_then(Value::as_str) != Some(ROUTE_NAME));
        }
        if config
            .get("defaultModelSelection")
            .and_then(|selection| selection.get("providerId"))
            .and_then(Value::as_str)
            == Some(ROUTE_NAME)
        {
            config.remove("defaultModelSelection");
        }
    }
    write_atomic(
        &path,
        &serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.zcode_provider_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(rule) = document
        .get("config")
        .and_then(|config| config.get("providerConfigRules"))
        .and_then(|rules| rules.get("providerRules"))
        .and_then(Value::as_array)
        .and_then(|rules| {
            rules
                .iter()
                .find(|rule| rule.get("providerId").and_then(Value::as_str) == Some(ROUTE_NAME))
        })
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Zcode) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Zcode, &profile.name)
    );
    if rule
        .get("config")
        .and_then(|config| config.get("api"))
        .and_then(|api| api.get("baseUrl"))
        .and_then(Value::as_str)
        == Some(expected.as_str())
    {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
