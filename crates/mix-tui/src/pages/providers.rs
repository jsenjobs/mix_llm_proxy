//! Providers: list, add, edit, delete, re-probe.

use nsh_core::prelude::*;

use crate::app::state;

pub fn providers_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let status = ui.status;
    let probe_cache = ui.probe_cache;
    let selected_names = move || -> Vec<String> {
        draft.with(|d| d.config.providers.keys().cloned().collect())
    };
    let selected_names_second = selected_names.clone();

    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let cache = probe_cache.get();
                let names = selected_names();
                if names.is_empty() {
                    return "还没有供应商。按新增键添加，用 base URL 和 API key 配置。".to_string();
                }
                let index = selected.get().get(&crate::app::Page::Providers).copied().unwrap_or(0);
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let provider = draft
                            .with(|d| d.config.providers.get(name).cloned())
                            .unwrap_or_default();
                        let protocols = cache
                            .get(name)
                            .map(|report| {
                                report
                                    .protocols
                                    .iter()
                                    .map(|p| p.key())
                                    .collect::<Vec<_>>()
                                    .join(",")
                            })
                            .unwrap_or_else(|| "未探测".into());
                        let marker = if i == index { "›" } else { " " };
                        format!("{marker} {name}  {}  [{protocols}]", provider.base_url)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .text_size(px(13.0)),
        )
        .child(
            text(move || ceremony(status.get()))
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}

fn ceremony(message: String) -> String {
    message
}
