//! Gemini CLI takeover through `~/.gemini/.env` and `~/.gemini/settings.json`:
//! point the native Gemini endpoint at the gateway and select one exposed
//! mapped model. Gemini CLI only accepts the gateway overrides when the
//! selected auth type is `gemini-api-key`, so the settings file is managed too.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{
    AgentKind, TakeoverError, TakeoverPaths, TakeoverStatus, backup, gateway_profile_base,
    inbound_token, mapped_context_window, read_to_string, takeover_config, write_atomic,
};
use crate::config::Config;

const AUTH_TYPE: &str = "gemini-api-key";

const BASE_KEY: &str = "GOOGLE_GEMINI_BASE_URL";
const API_KEY: &str = "GEMINI_API_KEY";
const MODEL_KEY: &str = "GEMINI_MODEL";
const WINDOW_KEY: &str = "GEMINI_CONTEXT_WINDOW";

fn parse_env(content: &str) -> BTreeMap<String, String> {
    content
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(value);
            Some((key.trim().to_string(), value.to_string()))
        })
        .collect()
}

fn set_env(content: &str, values: &[(&str, &str)]) -> String {
    let wanted: BTreeMap<&str, &str> = values.iter().copied().collect();
    let mut seen = BTreeMap::new();
    let mut output = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let entry = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        let key = entry.split_once('=').map(|(key, _)| key.trim());
        if let Some(key) = key
            && let Some(value) = wanted.get(key)
        {
            output.push(format!("{key}={value}"));
            seen.insert(key, ());
        } else {
            output.push(line.to_string());
        }
    }
    for (key, value) in values {
        if !seen.contains_key(key) {
            output.push(format!("{key}={value}"));
        }
    }
    output.join("\n") + "\n"
}

fn default_model<'a>(profile: &'a crate::config::AgentConfig) -> Option<&'a String> {
    profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
}

fn managed_settings(original: &str) -> Result<String, TakeoverError> {
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("settings.json root is not an object".into()))?;
    let security = root
        .entry("security")
        .or_insert_with(|| Value::Object(Map::new()));
    let security = security
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("security is not an object".into()))?;
    let auth = security
        .entry("auth")
        .or_insert_with(|| Value::Object(Map::new()));
    let auth = auth
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("security.auth is not an object".into()))?;
    auth.insert("selectedType".into(), Value::String(AUTH_TYPE.into()));
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

fn settings_auth_type(paths: &TakeoverPaths) -> Option<String> {
    let text = read_to_string(&paths.gemini_settings()).ok().flatten()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    document
        .get("security")?
        .get("auth")?
        .get("selectedType")?
        .as_str()
        .map(str::to_string)
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let profile = takeover_config(config, AgentKind::Gemini)?;
    let path = paths.gemini_env();
    let original = read_to_string(&path)?.unwrap_or_default();
    let base = gateway_profile_base(config, AgentKind::Gemini, &profile.name);
    let model = default_model(profile)
        .ok_or_else(|| TakeoverError::Conflict("gemini has no mapped model".into()))?;
    let window = mapped_context_window(config, model).to_string();
    let token = inbound_token(config);
    let managed = set_env(
        &original,
        &[
            (BASE_KEY, base.as_str()),
            (API_KEY, token.as_str()),
            (MODEL_KEY, model),
            (WINDOW_KEY, window.as_str()),
        ],
    );
    if managed != original {
        backup::save(&paths.state, "gemini", &path)?;
        write_atomic(&path, &managed)?;
    }

    let settings_path = paths.gemini_settings();
    let settings_original = read_to_string(&settings_path)?.unwrap_or_default();
    let settings_managed = managed_settings(&settings_original)?;
    if settings_managed != settings_original {
        backup::save(&paths.state, "gemini", &settings_path)?;
        write_atomic(&settings_path, &settings_managed)?;
    }
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.gemini_env();
    if !backup::restore(&paths.state, "gemini", &path)? {
        if let Some(original) = read_to_string(&path)? {
            let mut values = parse_env(&original);
            for key in [BASE_KEY, API_KEY, MODEL_KEY, WINDOW_KEY] {
                values.remove(key);
            }
            let content = values
                .into_iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("\n");
            write_atomic(&path, &(content + "\n"))?;
        }
    }

    let settings_path = paths.gemini_settings();
    if !backup::restore(&paths.state, "gemini", &settings_path)? {
        if let Some(original) = read_to_string(&settings_path)? {
            let mut document: Value =
                serde_json::from_str(&original).map_err(|e| TakeoverError::Json(e.to_string()))?;
            if let Some(auth) = document
                .get_mut("security")
                .and_then(|security| security.get_mut("auth"))
                .and_then(Value::as_object_mut)
                && auth.get("selectedType").and_then(Value::as_str) == Some(AUTH_TYPE)
            {
                auth.remove("selectedType");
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
    let path = paths.gemini_env();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let values = parse_env(&text);
    let Ok(profile) = takeover_config(config, AgentKind::Gemini) else {
        return TakeoverStatus::PendingApply;
    };
    let expected_base = gateway_profile_base(config, AgentKind::Gemini, &profile.name);
    let expected_model = default_model(profile);
    let env_matches = values.get(BASE_KEY).map(String::as_str) == Some(expected_base.as_str())
        && values.get(API_KEY).map(String::as_str) == Some(inbound_token(config).as_str())
        && expected_model
            .is_none_or(|model| values.get(MODEL_KEY).map(String::as_str) == Some(model.as_str()));
    let settings_match = settings_auth_type(paths).as_deref() == Some(AUTH_TYPE);
    if env_matches && settings_match {
        TakeoverStatus::Applied
    } else if values.contains_key(BASE_KEY)
        || values.contains_key(API_KEY)
        || settings_auth_type(paths).is_some()
    {
        TakeoverStatus::Drifted
    } else {
        TakeoverStatus::PendingApply
    }
}
