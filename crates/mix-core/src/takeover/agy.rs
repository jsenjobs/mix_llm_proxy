//! Antigravity Enterprise Gateway (`~/.gemini/config/config.json`) takeover.

use serde_json::{Map, Value};

use super::{
    AgentKind, TakeoverError, TakeoverPaths, TakeoverStatus, backup, gateway_profile_base,
    inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::Config;

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Agy)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("config.json root is not an object".into()))?;
    root.insert(
        "gateway".into(),
        serde_json::json!({
            "enabled": true,
            "url": gateway_profile_base(config, AgentKind::Agy, &profile.name),
            "apiKey": inbound_token(config),
            "wireProtocol": "genai",
            "customHeaders": {"x-goog-api-key": inbound_token(config)},
        }),
    );
    // genai gateway discovery uses the gateway's model list; stale direct-mode
    // model tables would override that list.
    root.remove("models");
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.agy_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "agy", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.agy_config();
    if backup::restore(&paths.state, "agy", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
    if let Some(root) = document.as_object_mut() {
        root.remove("gateway");
    }
    write_atomic(
        &path,
        &serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.agy_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(gateway) = document.get("gateway") else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Agy) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = gateway_profile_base(config, AgentKind::Agy, &profile.name);
    if gateway.get("url").and_then(Value::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
