//! Grok Build native TOML model registry (Responses backend).

use toml_edit::{DocumentMut, Item, Table, value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::Config;

fn alias(model: &str) -> String {
    format!("{ROUTE_NAME}/{model}")
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Grokbuild)?;
    let mut document = original
        .parse::<DocumentMut>()
        .map_err(|e| TakeoverError::Toml(e.to_string()))?;
    if !document.contains_key("models") {
        document["models"] = Item::Table(Table::new());
    }
    if !document.contains_key("model") {
        document["model"] = Item::Table(Table::new());
    }
    let base = gateway_profile_base(config, AgentKind::Grokbuild, &profile.name);
    {
        let models = document["models"]
            .as_table_mut()
            .ok_or_else(|| TakeoverError::Toml("models is not a table".into()))?;
        if let Some(model) = profile
            .roles
            .get("default")
            .or_else(|| profile.mapped_models.first())
        {
            models["default"] = value(alias(model));
        }
    }
    {
        let entries = document["model"]
            .as_table_mut()
            .ok_or_else(|| TakeoverError::Toml("model is not a table".into()))?;
        let old: Vec<String> = entries
            .iter()
            .filter(|(key, _)| key.starts_with(&format!("{ROUTE_NAME}/")))
            .map(|(key, _)| key.to_string())
            .collect();
        for key in old {
            entries.remove(&key);
        }
        for model in &profile.mapped_models {
            let Some(mapped) = config.mapped_models.get(model) else {
                continue;
            };
            let mut entry = Table::new();
            entry["model"] = value(model);
            entry["base_url"] = value(format!("{base}/v1"));
            entry["name"] = value(ROUTE_NAME);
            entry["api_key"] = value(inbound_token(config));
            entry["api_backend"] = value("responses");
            entry["context_window"] = value(mapped.context_window.unwrap_or(128_000) as i64);
            entries[&alias(model)] = Item::Table(entry);
        }
    }
    Ok(document.to_string())
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.grok_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "grokbuild", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.grok_config();
    if backup::restore(&paths.state, "grokbuild", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document = original
        .parse::<DocumentMut>()
        .map_err(|e| TakeoverError::Toml(e.to_string()))?;
    if let Some(entries) = document.get_mut("model").and_then(Item::as_table_mut) {
        let old: Vec<String> = entries
            .iter()
            .filter(|(key, _)| key.starts_with(&format!("{ROUTE_NAME}/")))
            .map(|(key, _)| key.to_string())
            .collect();
        for key in old {
            entries.remove(&key);
        }
    }
    write_atomic(&path, &document.to_string())?;
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.grok_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = text.parse::<DocumentMut>() else {
        return TakeoverStatus::Drifted;
    };
    let Some(default) = document
        .get("models")
        .and_then(Item::as_table)
        .and_then(|models| models.get("default"))
        .and_then(Item::as_str)
    else {
        return TakeoverStatus::PendingApply;
    };
    if !default.starts_with(&format!("{ROUTE_NAME}/")) {
        return TakeoverStatus::PendingApply;
    }
    let Some(entry) = document
        .get("model")
        .and_then(Item::as_table)
        .and_then(|models| models.get(default))
        .and_then(Item::as_table)
    else {
        return TakeoverStatus::Drifted;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Grokbuild) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Grokbuild, &profile.name)
    );
    if entry.get("base_url").and_then(Item::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
