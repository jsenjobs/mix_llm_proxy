//! Gemini CLI takeover through `~/.gemini/.env`: point the native Gemini
//! endpoint at the gateway and select one exposed mapped model.

use std::collections::BTreeMap;

use super::{
    AgentKind, TakeoverError, TakeoverPaths, TakeoverStatus, backup, gateway_profile_base,
    inbound_token, mapped_context_window, read_to_string, takeover_config, write_atomic,
};
use crate::config::Config;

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

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let profile = takeover_config(config, AgentKind::Gemini)?;
    let path = paths.gemini_env();
    let original = read_to_string(&path)?.unwrap_or_default();
    let base = gateway_profile_base(config, AgentKind::Gemini, &profile.name);
    let model = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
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
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "gemini", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.gemini_env();
    if backup::restore(&paths.state, "gemini", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut values = parse_env(&original);
    for key in [BASE_KEY, API_KEY, MODEL_KEY] {
        values.remove(key);
    }
    let content = values
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    write_atomic(&path, &(content + "\n"))?;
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
    let expected_model = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first());
    let matches = values.get(BASE_KEY).map(String::as_str) == Some(expected_base.as_str())
        && values.get(API_KEY).map(String::as_str) == Some(inbound_token(config).as_str())
        && expected_model
            .is_none_or(|model| values.get(MODEL_KEY).map(String::as_str) == Some(model.as_str()));
    if matches {
        TakeoverStatus::Applied
    } else if values.contains_key(BASE_KEY) || values.contains_key(API_KEY) {
        TakeoverStatus::Drifted
    } else {
        TakeoverStatus::PendingApply
    }
}
