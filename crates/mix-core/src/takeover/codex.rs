//! codex takeover: a managed `[model_providers.mix-llm-proxy]` block and the
//! two top-level keys that select it.

use std::path::Path;

use serde_json::json;
use toml_edit::{DocumentMut, Item, value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};
use crate::protocol::Protocol;

const BEGIN: &str = "# BEGIN mix_llm_proxy managed";
const END: &str = "# END mix_llm_proxy managed";

fn managed_block(config: &Config, profile: &AgentConfig) -> String {
    let base = gateway_profile_base(config, AgentKind::Codex, &profile.name);
    let token = inbound_token(config);
    format!(
        "{BEGIN}\n\
[model_providers.{ROUTE_NAME}]\n\
name = \"{ROUTE_NAME}\"\n\
base_url = \"{base}/v1\"\n\
wire_api = \"responses\"\n\
requires_openai_auth = false\n\
experimental_bearer_token = \"{token}\"\n\
{END}\n"
    )
}

/// Codex's model-provider catalog: the models this profile exposes for
/// Responses. Codex does not discover models from `/v1/models`; it reads this
/// file via the top-level `model_catalog_json` setting.
fn model_catalog(config: &Config, profile: &AgentConfig) -> Result<String, TakeoverError> {
    let mut models = Vec::new();
    for (index, name) in profile.mapped_models.iter().enumerate() {
        let Some(model) = config.mapped_models.get(name) else {
            continue;
        };
        if !model.supports_protocol(config, Protocol::Responses) {
            continue;
        }
        let window = model.context_window_or_default();
        models.push(json!({
            "slug": name,
            "display_name": name,
            "description": name,
            "context_window": window,
            "max_context_window": window,
            "effective_context_window_percent": 95,
            "default_reasoning_level": "medium",
            "supported_reasoning_levels": [
                {"effort": "low", "description": "Fast responses with lighter reasoning"},
                {"effort": "medium", "description": "Balances speed and reasoning depth for everyday tasks"},
                {"effort": "high", "description": "Greater reasoning depth for complex problems"},
            ],
            "default_reasoning_summary": "none",
            "default_verbosity": "low",
            "supported_in_api": true,
            "visibility": "list",
            "priority": index,
            "shell_type": "shell_command",
            "apply_patch_tool_type": "freeform",
            "web_search_tool_type": "text",
            "supports_parallel_tool_calls": true,
            "supports_search_tool": true,
            "supports_reasoning_summaries": true,
            "support_verbosity": true,
            "supports_image_detail_original": false,
            "input_modalities": ["text"],
            "truncation_policy": {"mode": "tokens", "limit": 10000},
            "experimental_supported_tools": [],
            "additional_speed_tiers": [],
            "service_tiers": [],
            "availability_nux": null,
            "upgrade": null,
            "base_instructions": "You are Codex, a coding agent. You and the user share the same workspace and collaborate to complete the user's task. Inspect the repository and relevant files before changing them, follow existing patterns, keep edits focused, and verify changes with the available tools.",
        }));
    }
    serde_json::to_string_pretty(&json!({"models": models}))
        .map_err(|e| TakeoverError::Json(e.to_string()))
}

/// The textual content after applying our management, or a conflict.
fn managed_document(
    original: &str,
    config: &Config,
    catalog_path: &Path,
) -> Result<String, TakeoverError> {
    let profile = takeover_config(config, AgentKind::Codex)?;
    // Strip a previous managed block first so the result is idempotent.
    let text: String = original
        .lines()
        .scan(false, |inside, line| {
            if line.trim() == BEGIN {
                *inside = true;
                return Some(None);
            }
            if line.trim() == END {
                *inside = false;
                return Some(None);
            }
            Some(if *inside { None } else { Some(line) })
        })
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    // Removing the block leaves the blank line that separated it; collapse
    // leading blank lines so a second apply produces identical bytes.
    let text = text.trim_start_matches('\n').to_string();
    let mut text = text;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| TakeoverError::Toml(e.to_string()))?;
    // Top-level conflicts: an existing provider/model pointing somewhere else.
    if let Some(existing) = doc.get("model_provider").and_then(|item| item.as_str())
        && existing != ROUTE_NAME
    {
        return Err(TakeoverError::Conflict(format!(
            "top-level model_provider is `{existing}`"
        )));
    }
    if let Some(existing) = doc.get("model").and_then(|item| item.as_str())
        && profile
            .roles
            .get("default")
            .is_some_and(|want| want != existing)
    {
        return Err(TakeoverError::Conflict(format!(
            "top-level model is `{existing}`"
        )));
    }
    let catalog = catalog_path.to_string_lossy().to_string();
    if let Some(existing) = doc
        .get("model_catalog_json")
        .and_then(|item| item.as_str())
        && existing != catalog
    {
        return Err(TakeoverError::Conflict(format!(
            "top-level model_catalog_json is `{existing}`"
        )));
    }
    if let Some(existing) = doc
        .get("model_providers")
        .and_then(|item| item.get(ROUTE_NAME))
    {
        let _ = existing;
        // Ours: replaced below.
        if let Some(providers) = doc.get_mut("model_providers").and_then(Item::as_table_mut) {
            providers.remove(ROUTE_NAME);
        }
    }
    doc["model_provider"] = value(ROUTE_NAME);
    doc["model_catalog_json"] = value(catalog);
    if let Some(model) = profile
        .roles
        .get("default")
        .or_else(|| profile.mapped_models.first())
    {
        doc["model"] = value(model.clone());
    }
    // Serialize the user's document (including the new top-level keys) first;
    // toml_edit emits root keys before tables. The managed provider table goes
    // last so its `[model_providers...]` header cannot swallow keys emitted
    // after it.
    let mut output = doc.to_string();
    output.push_str(&managed_block(config, profile));
    Ok(output)
}

pub fn apply(paths: &TakeoverPaths, config: &Config) -> Result<(), TakeoverError> {
    let path = paths.codex_config();
    let original = read_to_string(&path)?.unwrap_or_default();
    let catalog_path = paths.codex_model_catalog();
    let managed = managed_document(&original, config, &catalog_path)?;
    let profile = takeover_config(config, AgentKind::Codex)?;
    let catalog = model_catalog(config, profile)?;
    let current_catalog = read_to_string(&catalog_path)?;
    if managed == original && current_catalog.as_deref() == Some(catalog.as_str()) {
        return Ok(());
    }
    backup::save(&paths.state, "codex", &path)?;
    backup::save(&paths.state, "codex-catalog", &catalog_path)?;
    write_atomic(&catalog_path, &catalog)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.codex_config();
    let catalog_path = paths.codex_model_catalog();
    if backup::restore(&paths.state, "codex-catalog", &catalog_path)? {
        // Previously absent marker: restore already removed the file we created.
    }
    if !backup::restore(&paths.state, "codex", &path)? {
        // No backup: at least remove what we own.
        if let Some(original) = read_to_string(&path)?
            && original.contains(BEGIN)
        {
            let stripped: String = original
                .lines()
                .scan(false, |inside, line| {
                    if line.trim() == BEGIN {
                        *inside = true;
                        return Some(None);
                    }
                    if line.trim() == END {
                        *inside = false;
                        return Some(None);
                    }
                    Some(if *inside { None } else { Some(line) })
                })
                .flatten()
                .collect::<Vec<_>>()
                .join("\n");
            write_atomic(&path, &stripped)?;
        }
    }
    Ok(())
}

/// Whether the file carries our management and points at this gateway.
pub fn status(paths: &TakeoverPaths, config: &Config) -> TakeoverStatus {
    let path = paths.codex_config();
    let Ok(Some(text)) = read_to_string(&path) else {
        return TakeoverStatus::NotInstalled;
    };
    if !text.contains(BEGIN) {
        return TakeoverStatus::PendingApply;
    }
    let Ok(profile) = takeover_config(config, AgentKind::Codex) else {
        return TakeoverStatus::PendingApply;
    };
    let base = gateway_profile_base(config, AgentKind::Codex, &profile.name);
    let points_at_us = text.contains(&format!("base_url = \"{base}/v1\""));
    if points_at_us {
        TakeoverStatus::Applied
    } else {
        TakeoverStatus::Drifted
    }
}
