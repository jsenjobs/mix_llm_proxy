//! Claude takeover: the `env` block of `~/.claude/settings.json` — the base
//! URL, the managed auth token and the built-in role models.
//!
//! Nothing is written until the user enables Claude proxying and presses
//! apply; the original file is backed up first and `revert` restores it
//! byte for byte. The gateway itself never touches a running Claude.

use serde_json::{Map, Value};

use super::{
    AgentKind, TakeoverError, TakeoverPaths, TakeoverStatus, backup, gateway_profile_base,
    inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};

/// The role env var names Claude Code reads (`sonnet` → `…_SONNET_MODEL`).
const ROLES: [&str; 4] = ["sonnet", "opus", "fable", "haiku"];

/// The role a mapped model fills when `roles` names none: there is exactly
/// one choice, or a `default` role was configured.
fn role_model(profile: &AgentConfig, role: &str) -> Option<String> {
    profile
        .roles
        .get(role)
        .cloned()
        .or_else(|| profile.roles.get("default").cloned())
        .or_else(|| {
            // One model, or a single choice, stands for every role.
            let models = &profile.mapped_models;
            (models.len() == 1).then(|| models[0].clone())
        })
}

fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Claude)?;
    let mut document: Value = if original.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(original).map_err(|e| TakeoverError::Json(e.to_string()))?
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("settings.json root is not an object".into()))?;
    let env = root
        .entry("env")
        .or_insert_with(|| Value::Object(Map::new()));
    let env = env
        .as_object_mut()
        .ok_or_else(|| TakeoverError::Json("settings.json env is not an object".into()))?;
    let base = gateway_profile_base(config, AgentKind::Claude, &profile.name);
    let token = inbound_token(config);
    env.insert("ANTHROPIC_BASE_URL".into(), Value::String(base));
    env.insert("ANTHROPIC_AUTH_TOKEN".into(), Value::String(token));
    // The message protocol is the only one Claude Code speaks; the gateway
    // routes it to whichever mapped targets carry a `messages` chain.
    for role in ROLES {
        let Some(model) = role_model(profile, role) else {
            continue;
        };
        // The upstream model id, as Claude Code appends a context suffix
        // like `[1m]` to whatever is set: write the bare id.
        env.insert(
            format!("ANTHROPIC_DEFAULT_{}_MODEL", role.to_uppercase()),
            Value::String(model),
        );
    }
    serde_json::to_string_pretty(&document).map_err(|e| TakeoverError::Json(e.to_string()))
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.claude_settings();
    let original = read_to_string(&path)?.unwrap_or_default();
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "claude", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    backup::restore(&paths.state, "claude", &paths.claude_settings())?;
    Ok(())
}

pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.claude_settings();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return TakeoverStatus::Drifted;
    };
    let Some(env) = document.get("env") else {
        return TakeoverStatus::PendingApply;
    };
    let Ok(profile) = takeover_config(config, AgentKind::Claude) else {
        return TakeoverStatus::PendingApply;
    };
    let base = gateway_profile_base(config, AgentKind::Claude, &profile.name);
    let ours = env
        .get("ANTHROPIC_BASE_URL")
        .and_then(Value::as_str)
        .is_some_and(|url| url == base);
    let token = env
        .get("ANTHROPIC_AUTH_TOKEN")
        .and_then(Value::as_str)
        .is_some_and(|value| value == inbound_token(config));
    if ours && token {
        TakeoverStatus::Applied
    } else if env.get("ANTHROPIC_BASE_URL").is_some() {
        TakeoverStatus::Drifted
    } else {
        TakeoverStatus::PendingApply
    }
}
