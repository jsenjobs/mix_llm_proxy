//! Kimi Code native TOML provider/model registry.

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
    let profile = takeover_config(config, AgentKind::Kimi)?;
    let mut document = original
        .parse::<DocumentMut>()
        .map_err(|e| TakeoverError::Toml(e.to_string()))?;
    if !document.contains_key("providers") {
        document["providers"] = Item::Table(Table::new());
    }
    if !document.contains_key("models") {
        document["models"] = Item::Table(Table::new());
    }
    let base = gateway_profile_base(config, AgentKind::Kimi, &profile.name);
    {
        let providers = document["providers"]
            .as_table_mut()
            .ok_or_else(|| TakeoverError::Toml("providers is not a table".into()))?;
        providers.remove(ROUTE_NAME);
        let mut provider = Table::new();
        provider["type"] = value("openai");
        provider["base_url"] = value(format!("{base}/v1"));
        provider["api_key"] = value(inbound_token(config));
        providers[ROUTE_NAME] = Item::Table(provider);
    }
    {
        let models = document["models"]
            .as_table_mut()
            .ok_or_else(|| TakeoverError::Toml("models is not a table".into()))?;
        let old: Vec<String> = models
            .iter()
            .filter(|(key, _)| key.starts_with(&format!("{ROUTE_NAME}/")))
            .map(|(key, _)| key.to_string())
            .collect();
        for key in old {
            models.remove(&key);
        }
        for model in &profile.mapped_models {
            let Some(mapped) = config.mapped_models.get(model) else {
                continue;
            };
            let mut entry = Table::new();
            entry["provider"] = value(ROUTE_NAME);
            entry["model"] = value(model);
            entry["max_context_size"] = value(mapped.context_window.unwrap_or(128_000) as i64);
            models[&alias(model)] = Item::Table(entry);
        }
    }
    if let Some(model) = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
    {
        document["default_model"] = value(alias(model));
    }
    Ok(document.to_string())
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.kimi_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "kimi", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.kimi_config();
    if backup::restore(&paths.state, "kimi", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document = original
        .parse::<DocumentMut>()
        .map_err(|e| TakeoverError::Toml(e.to_string()))?;
    if let Some(providers) = document.get_mut("providers").and_then(Item::as_table_mut) {
        providers.remove(ROUTE_NAME);
    }
    if let Some(models) = document.get_mut("models").and_then(Item::as_table_mut) {
        let old: Vec<String> = models
            .iter()
            .filter(|(key, _)| key.starts_with(&format!("{ROUTE_NAME}/")))
            .map(|(key, _)| key.to_string())
            .collect();
        for key in old {
            models.remove(&key);
        }
    }
    write_atomic(&path, &document.to_string())?;
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.kimi_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = text.parse::<DocumentMut>() else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("providers")
        .and_then(Item::as_table)
        .and_then(|providers| providers.get(ROUTE_NAME))
        .and_then(Item::as_table)
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Kimi) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Kimi, &profile.name)
    );
    if provider.get("base_url").and_then(Item::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
