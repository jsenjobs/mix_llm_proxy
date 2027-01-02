//! Key presets and action bindings, both configurable.
//!
//! Presets only choose the navigation/action letters; the keys that must
//! work everywhere (arrows, Enter, Esc, Tab, digits, and Ctrl+S as a save fallback) are bound by
//! the app on top of the preset, so switching presets never takes away the
//! basic way around the UI.

use std::collections::BTreeMap;

use mix_core::config::{KeyPreset, KeysConfig};

/// Every bindable action. `[keys.bindings]` may only name these.
pub const ACTIONS: &[&str] = &[
    "list.up",
    "list.down",
    "list.top",
    "list.bottom",
    "focus.enter",
    "focus.back",
    "item.add",
    "item.edit",
    "item.delete",
    "item.move_up",
    "item.move_down",
    "item.toggle",
    "save",
    "undo",
    "redo",
    "refresh",
    "logs.pause",
    "logs.follow",
    "logs.errors",
    "overview.scroll_up",
    "overview.scroll_down",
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
        ("focus.enter", vec!["right"]),
        ("focus.back", vec!["left"]),
        ("item.add", vec!["a"]),
        ("item.edit", vec!["e"]),
        ("item.delete", vec!["d"]),
        ("item.move_up", vec!["shift+up"]),
        ("item.move_down", vec!["shift+down"]),
        ("item.toggle", vec!["space"]),
        ("save", vec!["s"]),
        ("undo", vec!["ctrl+z"]),
        ("redo", vec!["ctrl+shift+z"]),
        ("refresh", vec!["r"]),
        ("logs.pause", vec!["p"]),
        ("logs.follow", vec!["f"]),
        ("logs.errors", vec!["shift+1"]),
        ("overview.scroll_up", vec!["pageup"]),
        ("overview.scroll_down", vec!["pagedown"]),
        ("help", vec!["shift+/"]),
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
        ("focus.enter", vec!["l"]),
        ("focus.back", vec!["h"]),
        ("item.add", vec!["a"]),
        ("item.edit", vec!["e"]),
        ("item.delete", vec!["x"]),
        ("item.move_up", vec!["shift+k"]),
        ("item.move_down", vec!["shift+j"]),
        ("item.toggle", vec!["space"]),
        ("save", vec!["s"]),
        ("undo", vec!["u"]),
        ("redo", vec!["ctrl+r"]),
        ("refresh", vec!["r"]),
        ("logs.pause", vec!["p"]),
        ("logs.follow", vec!["f"]),
        ("logs.errors", vec!["shift+1"]),
        ("overview.scroll_up", vec!["pageup"]),
        ("overview.scroll_down", vec!["pagedown"]),
        ("help", vec!["shift+/"]),
        ("quit", vec!["q"]),
    ])
}

/// A human label for `action`, shown in the `?` overlay.
pub fn action_label(action: &str) -> &'static str {
    match action {
        "list.up" => "上移光标",
        "list.down" => "下移光标",
        "list.top" => "跳到第一行",
        "list.bottom" => "跳到最后一行",
        "focus.enter" => "深入一层（进入页面/详情）",
        "focus.back" => "返回上一层（列表/左侧菜单）",
        "item.add" => "新增（供应商 / 映射模型 / 目标）",
        "item.edit" => "编辑当前对象本身",
        "item.delete" => "删除选中项",
        "item.move_up" => "上移排序",
        "item.move_down" => "下移排序",
        "item.toggle" => "开关选中项",
        "save" => "保存配置",
        "undo" => "撤销未保存的修改",
        "redo" => "重做撤销的修改",
        "refresh" => "刷新供应商（协议 / 模型 / 用量）",
        "logs.pause" => "暂停/继续日志",
        "logs.follow" => "日志恢复实时",
        "logs.errors" => "只看错误日志",
        "overview.scroll_up" => "向上滚动概览底部",
        "overview.scroll_down" => "向下滚动概览底部",
        "help" => "显示/隐藏本帮助",
        "quit" => "退出",
        _ => "",
    }
}

/// The effective binding table: preset, then per-action overrides.
pub fn bindings(config: &KeysConfig) -> BTreeMap<String, Vec<String>> {
    let preset = match config.preset {
        KeyPreset::Traditional => traditional(),
        KeyPreset::Vim => vim(),
    };
    let mut table: BTreeMap<String, Vec<String>> = preset
        .into_iter()
        .map(|(action, keys)| {
            (
                action.to_string(),
                keys.into_iter().map(str::to_string).collect(),
            )
        })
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

/// The preset's display name.
pub fn preset_label(config: &KeysConfig) -> &'static str {
    match config.preset {
        KeyPreset::Traditional => "TRAD",
        KeyPreset::Vim => "VIM",
    }
}

/// A configured key as people expect to read it in hints: arrows for the
/// cursor keys, `?`/`!` for shifted punctuation and `J`/`K` for Shift+letter.
pub fn key_label(key: &str) -> String {
    match key {
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "escape" => "esc".into(),
        "shift+up" => "Shift+↑".into(),
        "shift+down" => "Shift+↓".into(),
        "shift+left" => "Shift+←".into(),
        "shift+right" => "Shift+→".into(),
        "shift+/" => "?".into(),
        "shift+1" => "!".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        _ => {
            if let Some(rest) = key.strip_prefix("shift+")
                && rest.chars().count() == 1
                && rest.chars().all(|c| c.is_ascii_alphabetic())
            {
                rest.to_ascii_uppercase()
            } else {
                key.to_string()
            }
        }
    }
}

/// Join a set of keys for display, collapsing a shared `Shift+` prefix.
fn display_keys(keys: &[String]) -> String {
    let labels: Vec<String> = keys.iter().map(|key| key_label(key)).collect();
    if labels.len() > 1 && labels.iter().all(|label| label.starts_with("Shift+")) {
        let rest: Vec<&str> = labels
            .iter()
            .map(|label| &label["Shift+".len()..])
            .collect();
        return format!("Shift+{}", rest.join("/"));
    }
    labels.join("/")
}

/// The live save key shown in form footers and hints.
pub fn save_label(config: &KeysConfig) -> String {
    let keys = binding(config, "save");
    if keys.is_empty() {
        "s".into()
    } else {
        display_keys(&keys)
    }
}

/// Pair the down/up keys of a vertical action so hints show both directions.
fn pair_keys(table: &BTreeMap<String, Vec<String>>, primary: &str, secondary: &str) -> Vec<String> {
    let first = table.get(primary).cloned().unwrap_or_default();
    let second = table.get(secondary).cloned().unwrap_or_default();
    let one_letter = |keys: &[String]| {
        !keys.is_empty()
            && keys
                .iter()
                .all(|key| key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphabetic()))
    };
    let shifted_letter = |keys: &[String]| {
        !keys.is_empty()
            && keys.iter().all(|key| {
                key.strip_prefix("shift+").is_some_and(|rest| {
                    rest.chars().count() == 1 && rest.chars().all(|c| c.is_ascii_alphabetic())
                })
            })
    };
    // j/k and J/K read naturally down-then-up; arrow pairs read up-then-down.
    if one_letter(&first) || shifted_letter(&first) {
        first.into_iter().chain(second).collect()
    } else {
        second.into_iter().chain(first).collect()
    }
}

fn action_keys_in(table: &BTreeMap<String, Vec<String>>, action: &str) -> String {
    let keys = match action {
        "list.down" => pair_keys(table, "list.down", "list.up"),
        "item.move_down" => pair_keys(table, "item.move_down", "item.move_up"),
        "overview.scroll_down" => pair_keys(table, "overview.scroll_down", "overview.scroll_up"),
        _ => table.get(action).cloned().unwrap_or_default(),
    };
    if keys.is_empty() {
        return String::new();
    }
    let mut key_text = display_keys(&keys);
    if action == "focus.enter" && !keys.iter().any(|key| key == "enter") {
        key_text.push_str("/enter");
    }
    if action == "focus.back" && !keys.iter().any(|key| key == "escape") {
        key_text.push_str("/esc");
    }
    key_text
}

/// Display form of the keys bound to one action in the active preset.
pub fn action_keys(config: &KeysConfig, action: &str) -> String {
    action_keys_in(&bindings(config), action)
}

/// Build a compact `key label · key label` footer for the active preset.
pub fn short_hint(config: &KeysConfig, pairs: &[(&str, &str)]) -> String {
    let table = bindings(config);
    pairs
        .iter()
        .filter_map(|(action, label)| {
            let keys = action_keys_in(&table, action);
            (!keys.is_empty()).then(|| format!("{keys} {label}"))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The status-bar hint for the current preset and page.
pub fn hint(config: &KeysConfig, page: crate::app::Page, pane: crate::app::Pane) -> String {
    use crate::app::{Page, Pane};
    let table = bindings(config);
    let pairs: &[(&str, &str)] = match pane {
        Pane::Sidebar => &[
            ("list.down", "上下选页面"),
            ("focus.enter", "进入页面"),
            ("help", "帮助"),
            ("quit", "退出"),
        ],
        Pane::List => match page {
            Page::Providers => &[
                ("list.down", "移动"),
                ("focus.enter", "进入详情"),
                ("focus.back", "返回菜单"),
                ("item.add", "新增"),
                ("refresh", "刷新供应商"),
                ("item.delete", "删除"),
            ],
            Page::Models => &[
                ("list.down", "移动"),
                ("focus.enter", "进入详情"),
                ("item.edit", "编辑外部模型"),
                ("focus.back", "返回菜单"),
                ("item.add", "新增"),
            ],
            Page::Agents => &[
                ("list.down", "移动"),
                ("focus.enter", "进入详情"),
                ("focus.back", "返回菜单"),
                ("item.add", "配置模型"),
                ("item.toggle", "状态切换"),
            ],
            Page::Logs => &[
                ("list.down", "移动"),
                ("logs.pause", "暂停/继续"),
                ("logs.follow", "实时"),
                ("logs.errors", "错误"),
                ("focus.enter", "查看详情"),
                ("focus.back", "返回菜单"),
            ],
            Page::Settings => &[
                ("list.down", "移动"),
                ("focus.enter", "编辑"),
                ("focus.back", "返回菜单"),
                ("save", "保存"),
            ],
            Page::Overview => &[
                ("list.down", "选小时"),
                ("focus.enter", "固定/取消"),
                ("overview.scroll_down", "滚动底部"),
                ("focus.back", "返回菜单"),
            ],
        },
        Pane::Detail => match page {
            Page::Providers => &[
                ("list.down", "移动"),
                ("focus.enter", "编辑"),
                ("focus.back", "返回列表"),
                ("refresh", "刷新供应商"),
                ("item.delete", "删除"),
            ],
            Page::Models => &[
                ("list.down", "移动"),
                ("item.edit", "编辑外部模型"),
                ("focus.enter", "编辑目标"),
                ("focus.back", "返回列表"),
                ("item.add", "新增目标"),
                ("item.delete", "删除目标"),
                ("item.move_down", "排序"),
            ],
            Page::Agents => &[
                ("list.down", "移动"),
                ("focus.enter", "编辑"),
                ("focus.back", "返回列表"),
                ("item.toggle", "状态切换"),
            ],
            Page::Overview | Page::Logs | Page::Settings => &[("focus.back", "返回列表")],
        },
    };
    let mut parts: Vec<String> = pairs
        .iter()
        .filter_map(|(action, label)| {
            let keys = action_keys_in(&table, action);
            (!keys.is_empty()).then(|| format!("{keys} {label}"))
        })
        .collect();
    parts.push("? 帮助".to_string());
    parts.join("  ·  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_distinct_navigation() {
        let traditional = KeysConfig::default();
        assert_eq!(binding(&traditional, "list.down"), vec!["down"]);
        assert_eq!(binding(&traditional, "focus.enter"), vec!["right"]);
        assert_eq!(binding(&traditional, "item.toggle"), vec!["space"]);
        assert_eq!(binding(&traditional, "logs.pause"), vec!["p"]);
        let vim = KeysConfig {
            preset: KeyPreset::Vim,
            ..KeysConfig::default()
        };
        assert_eq!(binding(&vim, "list.down"), vec!["j"]);
        assert_eq!(binding(&vim, "list.up"), vec!["k"]);
        assert_eq!(binding(&vim, "focus.enter"), vec!["l"]);
        assert_eq!(binding(&vim, "focus.back"), vec!["h"]);
        assert_eq!(binding(&vim, "item.toggle"), vec!["space"]);
        assert_eq!(binding(&vim, "logs.pause"), vec!["p"]);
    }

    #[test]
    fn explicit_bindings_override_the_preset() {
        let mut config = KeysConfig::default();
        config
            .bindings
            .insert("list.down".into(), vec!["x".into(), "n".into()]);
        assert_eq!(binding(&config, "list.down"), vec!["x", "n"]);
        // Unknown actions are ignored, not added.
        config
            .bindings
            .insert("not.an.action".into(), vec!["z".into()]);
        assert!(!bindings(&config).contains_key("not.an.action"));
    }

    #[test]
    fn every_action_is_bound_in_both_presets() {
        for preset in [traditional(), vim()] {
            for action in ACTIONS {
                assert!(preset.contains_key(action), "unbound action {action}");
            }
        }
    }

    #[test]
    fn preset_keys_do_not_collide_with_another_action() {
        // Two actions on one physical key make the newest binding win and
        // leave one action silently dead; keep the table unambiguous.
        for preset in [traditional(), vim()] {
            let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
            for (action, keys) in preset {
                for key in keys {
                    if let Some(other) = seen.insert(key, action) {
                        // The same action on several keys is fine.
                        assert_eq!(other, action, "key {key:?} binds both {other} and {action}");
                    }
                }
            }
        }
    }

    #[test]
    fn hints_match_each_page_and_level() {
        use crate::app::{Page, Pane};
        let vim = KeysConfig {
            preset: KeyPreset::Vim,
            ..KeysConfig::default()
        };
        let sidebar = hint(&vim, Page::Overview, Pane::Sidebar);
        assert!(sidebar.contains("j/k 上下选页面"), "{sidebar}");
        assert!(sidebar.contains("l/enter 进入页面"), "{sidebar}");

        let traditional = KeysConfig::default();
        let traditional_sidebar = hint(&traditional, Page::Overview, Pane::Sidebar);
        assert!(
            traditional_sidebar.contains("↑/↓ 上下选页面"),
            "{traditional_sidebar}"
        );
        assert!(
            traditional_sidebar.contains("→/enter 进入页面"),
            "{traditional_sidebar}"
        );

        let models_list = hint(&vim, Page::Models, Pane::List);
        assert!(models_list.contains("j/k 移动"), "{models_list}");
        assert!(models_list.contains("l/enter 进入详情"), "{models_list}");
        assert!(!models_list.contains("排序"), "{models_list}");
        let models_detail = hint(&vim, Page::Models, Pane::Detail);
        assert!(
            models_detail.contains("l/enter 编辑目标"),
            "{models_detail}"
        );
        assert!(models_detail.contains("J/K 排序"), "{models_detail}");
        assert_eq!(save_label(&vim), "s");
        assert_eq!(save_label(&traditional), "s");
        assert_eq!(action_keys(&vim, "list.down"), "j/k");
        assert_eq!(action_keys(&vim, "item.move_down"), "J/K");
        assert_eq!(action_keys(&traditional, "list.down"), "↑/↓");
        assert_eq!(action_keys(&traditional, "item.move_down"), "Shift+↑/↓");
        assert_eq!(
            short_hint(
                &traditional,
                &[("focus.enter", "进入"), ("focus.back", "返回")]
            ),
            "→/enter 进入 · ←/esc 返回"
        );

        let overview_list = hint(&vim, Page::Overview, Pane::List);
        assert!(overview_list.contains("j/k 选小时"), "{overview_list}");
        assert!(
            overview_list.contains("PgUp/PgDn 滚动底部"),
            "{overview_list}"
        );
        assert_eq!(key_label("pageup"), "PgUp");
        assert_eq!(key_label("pagedown"), "PgDn");

        let providers_detail = hint(&vim, Page::Providers, Pane::Detail);
        assert!(
            providers_detail.contains("r 刷新供应商"),
            "{providers_detail}"
        );
        let harness_detail = hint(&vim, Page::Agents, Pane::Detail);
        assert!(
            harness_detail.contains("space 状态切换"),
            "{harness_detail}"
        );
    }
}
