//! codex takeover: a managed `[model_providers.mix-llm-proxy]` block and the
//! two top-level keys that select it.

use toml_edit::{DocumentMut, Item, value};

use super::{
    AgentKind, ROUTE_NAME, TakeoverError, TakeoverPaths, TakeoverStatus, backup,
    gateway_profile_base, inbound_token, read_to_string, takeover_config, write_atomic,
};
use crate::config::{AgentConfig, Config};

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

/// The textual content after applying our management, or a conflict.
fn managed_document(original: &str, config: &Config) -> Result<String, TakeoverError> {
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
    let managed = managed_document(&original, config)?;
    if managed == original {
        return Ok(());
    }
    backup::save(&paths.state, "codex", &path)?;
    write_atomic(&path, &managed)?;
    Ok(())
}

pub fn revert(paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    let path = paths.codex_config();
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
