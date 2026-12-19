//! Oh My Pi (`omp`) additive provider registry in `models.yml`.

use serde_yaml::{Mapping, Value};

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
        let mut entry = Mapping::new();
        entry.insert(Value::String("id".into()), Value::String(name.clone()));
        entry.insert(Value::String("name".into()), Value::String(name.clone()));
        if let Some(window) = model.context_window {
            entry.insert(Value::String("contextWindow".into()), Value::from(window));
        }
        models.push(Value::Mapping(entry));
    }
    Value::Sequence(models)
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Omp)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Mapping(Mapping::new())
    } else {
        serde_yaml::from_str(original).map_err(|e| TakeoverError::Yaml(e.to_string()))?
    };
    let root = document
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("models.yml root is not a mapping".into()))?;
    let providers = root
        .entry(Value::String("providers".into()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    let providers = providers
        .as_mapping_mut()
        .ok_or_else(|| TakeoverError::Yaml("providers is not a mapping".into()))?;
    let base = gateway_profile_base(config, AgentKind::Omp, &profile.name);
    let mut provider = Mapping::new();
    provider.insert(
        Value::String("baseUrl".into()),
        Value::String(format!("{base}/v1")),
    );
    provider.insert(
        Value::String("apiKey".into()),
        Value::String(inbound_token(config)),
    );
    provider.insert(
        Value::String("api".into()),
        Value::String("openai-completions".into()),
    );
    provider.insert(
        Value::String("models".into()),
        route_models(config, profile),
    );
    providers.insert(Value::String(ROUTE_NAME.into()), Value::Mapping(provider));
    serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.omp_models();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "omp", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.omp_models();
    if backup::restore(&paths.state, "omp", &path)? {
        return Ok(());
    }
    let Some(original) = read_to_string(&path)? else {
        return Ok(());
    };
    let mut document: Value =
        serde_yaml::from_str(&original).map_err(|e| TakeoverError::Yaml(e.to_string()))?;
    if let Some(providers) = document
        .get_mut("providers")
        .and_then(Value::as_mapping_mut)
    {
        providers.remove(Value::String(ROUTE_NAME.into()));
    }
    write_atomic(
        &path,
        &serde_yaml::to_string(&document).map_err(|e| TakeoverError::Yaml(e.to_string()))?,
    )
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.omp_models();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_yaml::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(provider) = document
        .get("providers")
        .and_then(Value::as_mapping)
        .and_then(|providers| providers.get(ROUTE_NAME))
    else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Omp) else {
        return TakeoverStatus::PendingApply;
    };
    let expected = format!(
        "{}/v1",
        gateway_profile_base(config, AgentKind::Omp, &profile.name)
    );
    if provider.get("baseUrl").and_then(Value::as_str) == Some(expected.as_str()) {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
