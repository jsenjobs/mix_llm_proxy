//! Key presets and action bindings, both configurable.

use std::collections::BTreeMap;

use mix_core::config::{KeyPreset, KeysConfig};

/// Every bindable action. `[keys.bindings]` may only name these.
pub const ACTIONS: &[&str] = &[
    "list.up",
    "list.down",
    "list.top",
    "list.bottom",
    "page.next",
    "page.prev",
    "item.edit",
    "item.add",
    "item.delete",
    "item.move_up",
    "item.move_down",
    "save",
    "refresh",
    "agent.apply",
    "agent.revert",
    "logs.pause",
    "logs.follow",
    "help",
    "quit",
];

/// The traditional preset: arrows and function keys.
pub fn traditional() -> BTreeMap<&'static str, Vec<&'static str>> {
    BTreeMap::from([
        ("list.up", vec!["up"]),
        ("list.down", vec!["down"]),
        ("list.top", vec!["home"]),
        ("list.bottom", vec!["end"]),
        ("page.next", vec!["pagedown"]),
        ("page.prev", vec!["pageup"]),
        ("item.edit", vec!["enter"]),
        ("item.add", vec!["a"]),
        ("item.delete", vec!["d"]),
        ("item.move_up", vec!["shift+up"]),
        ("item.move_down", vec!["shift+down"]),
        ("save", vec!["s"]),
        ("refresh", vec!["r"]),
        ("agent.apply", vec!["ctrl+a"]),
        ("agent.revert", vec!["ctrl+r"]),
        ("logs.pause", vec!["space"]),
        ("logs.follow", vec!["f"]),
        ("help", vec!["?"]),
        ("quit", vec!["q"]),
    ])
}

/// The vim preset: modal-flavoured single letters.
pub fn vim() -> BTreeMap<&'static str, Vec<&'static str>> {
    BTreeMap::from([
        ("list.up", vec!["k"]),
        ("list.down", vec!["j"]),
        ("list.top", vec!["g"]),
        ("list.bottom", vec!["shift+g"]),
        ("page.next", vec!["ctrl+d"]),
        ("page.prev", vec!["ctrl+u"]),
        ("item.edit", vec!["i", "enter"]),
        ("item.add", vec!["a"]),
        ("item.delete", vec!["x"]),
        ("item.move_up", vec!["shift+k"]),
        ("item.move_down", vec!["shift+j"]),
        ("save", vec!["s"]),
        ("refresh", vec!["r"]),
        ("agent.apply", vec!["ctrl+a"]),
        ("agent.revert", vec!["ctrl+r"]),
        ("logs.pause", vec!["space"]),
        ("logs.follow", vec!["f"]),
        ("help", vec!["?"]),
        ("quit", vec!["q"]),
    ])
}

/// The effective binding table: preset, then per-action overrides.
pub fn bindings(config: &KeysConfig) -> BTreeMap<String, Vec<String>> {
    let preset = match config.preset {
        KeyPreset::Traditional => traditional(),
        KeyPreset::Vim => vim(),
    };
    let mut table: BTreeMap<String, Vec<String>> = preset
        .into_iter()
        .map(|(action, keys)| (action.to_string(), keys.into_iter().map(str::to_string).collect()))
        .collect();
    for (action, keys) in &config.bindings {
        if ACTIONS.contains(&action.as_str()) && !keys.is_empty() {
            table.insert(action.clone(), keys.clone());
        }
    }
    table
}

/// Keys bound to `action` under `config`.
pub fn binding(config: &KeysConfig, action: &str) -> Vec<String> {
    bindings(config).remove(action).unwrap_or_default()
}

/// The status-bar hint for the current preset.
pub fn hint(config: &KeysConfig) -> String {
    let table = bindings(config);
    let pairs: &[(&str, &str)] = &[
        ("list.down", "移动"),
        ("item.edit", "编辑"),
        ("item.add", "新增"),
        ("save", "保存"),
        ("help", "帮助"),
        ("quit", "退出"),
    ];
    pairs
        .iter()
        .filter_map(|(action, label)| {
            let keys = table.get(*action)?;
            Some(format!("{} {label}", keys.join("/")))
        })
        .collect::<Vec<_>>()
        .join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_distinct_navigation() {
        let traditional = KeysConfig::default();
        assert_eq!(binding(&traditional, "list.down"), vec!["down"]);
        let vim = KeysConfig {
            preset: KeyPreset::Vim,
            ..KeysConfig::default()
        };
        assert_eq!(binding(&vim, "list.down"), vec!["j"]);
        assert_eq!(binding(&vim, "list.up"), vec!["k"]);
    }

    #[test]
    fn explicit_bindings_override_the_preset() {
        let mut config = KeysConfig::default();
        config.bindings.insert("list.down".into(), vec!["x".into(), "n".into()]);
        assert_eq!(binding(&config, "list.down"), vec!["x", "n"]);
        // Unknown actions are ignored, not added.
        config.bindings.insert("not.an.action".into(), vec!["z".into()]);
        assert!(bindings(&config).get("not.an.action").is_none());
    }

    #[test]
    fn every_action_is_bound_in_both_presets() {
        for preset in [traditional(), vim()] {
            for action in ACTIONS {
                assert!(preset.contains_key(action), "unbound action {action}");
            }
        }
    }
}
