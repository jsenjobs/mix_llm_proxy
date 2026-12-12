//! Mapped models: one exposed model per row, one ordered chain per protocol.

use nsh_core::prelude::*;

use crate::app::state;

pub fn mapped_models_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let protocol_tab = ui.protocol_tab;
    let names = move || -> Vec<String> {
        draft.with(|d| d.config.mapped_models.keys().cloned().collect())
    };
    let names_second = names.clone();
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let index = selected.get().get(&crate::app::Page::Models).copied().unwrap_or(0);
                let names = names();
                if names.is_empty() {
                    return "还没有映射模型。用新增键创建一个。".to_string();
                }
                let protocol = protocol_tab.get();
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let chain = draft
                            .with(|d| {
                                d.config
                                    .mapped_models
                                    .get(name)
                                    .map(|m| m.chain(protocol).to_vec())
                            })
                            .unwrap_or_default();
                        let marker = if i == index { "›" } else { " " };
                        let targets = if chain.is_empty() {
                            format!("[{}] —", protocol.key())
                        } else {
                            format!(
                                "[{}] {}",
                                protocol.key(),
                                chain
                                    .iter()
                                    .map(|t| format!("{} / {}", t.provider, t.model))
                                    .collect::<Vec<_>>()
                                    .join("  →  ")
                            )
                        };
                        format!("{marker} {name}  {targets}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .text_size(px(13.0)),
        )
        .child(
            text(move || {
                let name = {
                    let names = names_second();
                    names
                        .get(selected.get().get(&crate::app::Page::Models).copied().unwrap_or(0))
                        .cloned()
                        .unwrap_or_default()
                };
                draft
                    .with(|d| d.config.mapped_models.get(&name).and_then(|m| m.failover_script.clone()))
                    .map(|script| format!("failover_script: {script}"))
                    .unwrap_or_else(|| "failover_script: （未设置，使用默认判定）".into())
            })
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}
