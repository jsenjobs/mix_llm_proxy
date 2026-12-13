//! Providers: clickable rows with health, usage and protocol badges; inline editing.

use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::app::{BadgeTone, EditorField, badge, state};

#[allow(clippy::too_many_arguments)]
fn provider_row(
    name: String,
    base_url: String,
    key_ok: bool,
    protocols: String,
    advertised: String,
    usage: String,
    health: String,
    tone: BadgeTone,
    selected: bool,
    index: usize,
) -> impl IntoElement {
    let ui = state();
    let selection = ui.selected;
    let page = ui.page;
    view()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .rounded(px(10.0))
        .bg(move || {
            if selected {
                nsh_base::theme().accent
            } else {
                nsh_base::theme().card
            }
        })
        .border_1()
        .border_color(move || {
            if selected {
                nsh_base::theme().ring
            } else {
                nsh_base::theme().border
            }
        })
        .on_press(move || {
            selection.update(|map| {
                map.insert(page.get(), index);
            });
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(name)
                        .text_size(px(14.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(move || nsh_base::theme().foreground),
                )
                .child(badge(
                    if key_ok { "key" } else { "无 key" }.to_string(),
                    if key_ok {
                        BadgeTone::Muted
                    } else {
                        BadgeTone::Warn
                    },
                ))
                .child(badge(protocols, BadgeTone::Muted))
                .child(
                    text(advertised)
                        .text_size(px(11.0))
                        .text_color(move || nsh_base::theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(badge(health, tone)),
        )
        .child(
            text(base_url)
                .text_size(px(12.0))
                .text_color(move || nsh_base::theme().muted_foreground),
        )
        .child(
            text(usage)
                .text_size(px(12.0))
                .text_color(move || nsh_base::theme().muted_foreground),
        )
}

pub fn providers_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let probe_cache = ui.probe_cache;
    let health = ui.health;
    let editor = ui.editor;
    let status = ui.status;
    let editor_field = ui.editor_field;

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("供应商")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(
                    text(move || format!("{} 个", draft.with(|d| d.config.providers.len())))
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    text("a 新增 · Enter 编辑 · r 探测 · d 删除")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let cache = probe_cache.get();
            let health_map = health.get();
            let index = selected
                .get()
                .get(&crate::app::Page::Providers)
                .copied()
                .unwrap_or(0);
            let providers: Vec<(String, mix_core::config::Provider)> = draft.with(|d| {
                d.config
                    .providers
                    .iter()
                    .map(|(name, provider)| (name.clone(), provider.clone()))
                    .collect()
            });
            if providers.is_empty() {
                return view()
                    .child(
                        text("还没有供应商。按 a 新增，填入 base URL 与 API key。")
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .into_element();
            }
            let mut list = view().flex_col().gap_1();
            for (i, (name, provider)) in providers.into_iter().enumerate() {
                let is_selected = i == index;
                let key_ok = !provider.api_key.is_empty();
                let health_text = health_map
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| "正常".into());
                let tone = if health_text.contains("冷却") {
                    BadgeTone::Warn
                } else if health_text.contains("半开") {
                    BadgeTone::Muted
                } else {
                    BadgeTone::Good
                };
                let protocols = cache
                    .get(&name)
                    .map(|report| {
                        if report.protocols.is_empty() {
                            "未探测".to_string()
                        } else {
                            report
                                .protocols
                                .iter()
                                .map(|p| p.key())
                                .collect::<Vec<_>>()
                                .join(",")
                        }
                    })
                    .unwrap_or_else(|| "未探测".into());
                let usage = cache
                    .get(&name)
                    .and_then(|report| report.usage.as_ref())
                    .map(|usage| usage.lines.join("  ·  "))
                    .unwrap_or_else(|| match cache.get(&name) {
                        Some(_) => "无用量接口".into(),
                        None => "按 r 探测用量与协议".into(),
                    });
                // Which protocols some mapped model routes to this provider on.
                let advertised = {
                    let mut seen: Vec<&str> = Vec::new();
                    for mapped in draft
                        .with(|d| d.config.mapped_models.clone())
                        .values()
                    {
                        for protocol in [
                            mix_core::protocol::Protocol::Messages,
                            mix_core::protocol::Protocol::Responses,
                            mix_core::protocol::Protocol::Chat,
                        ] {
                            if mapped
                                .chain(protocol)
                                .iter()
                                .any(|target| target.provider == name)
                                && !seen.contains(&protocol.key())
                            {
                                seen.push(protocol.key());
                            }
                        }
                    }
                    if seen.is_empty() {
                        "未在任何映射链路中".to_string()
                    } else {
                        format!("链路：{}", seen.join(" · "))
                    }
                };
                list = list.child(provider_row(
                    name,
                    provider.base_url,
                    key_ok,
                    protocols,
                    advertised,
                    usage,
                    health_text,
                    tone,
                    is_selected,
                    i,
                ));
            }
            list.into_element()
        }))
        .child(editor_panel(editor, editor_field))
        .child(
            text(move || status.get())
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

fn editor_panel(editor: Signal<Option<crate::app::Editor>>, editor_field: Signal<EditorField>) -> impl IntoElement {
    view().flex_col().child(dynamic(move || match editor.get() {
        Some(current) => {
            let rows = [
                (EditorField::Name, "名称", current.name_value),
                (EditorField::BaseUrl, "Base URL", current.base_value),
                (EditorField::ApiKey, "API Key", current.key_value),
            ];
            let mut panel = view()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(nsh_base::theme().card)
                .border_1()
                .border_color(nsh_base::theme().ring)
                .child(
                    text(format!("编辑 {}", current.name))
                        .text_size(px(13.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                );
            for (kind, label, value) in rows {
                panel = panel.child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(label.to_string())
                                .w(px(90.0))
                                .text_size(px(13.0))
                                .text_color(move || {
                                    if editor_field.get() == kind {
                                        nsh_base::theme().primary
                                    } else {
                                        nsh_base::theme().muted_foreground
                                    }
                                }),
                        )
                        .child(
                            input()
                                .flex_1()
                                .py_1()
                                .px_2()
                                .rounded(px(6.0))
                                .bg(nsh_base::theme().background)
                                .auto_focus(move || editor_field.get() == kind)
                                .value(move || value.get())
                                .on_change(move |text: &str| value.set(text.to_owned())),
                        ),
                );
            }
            panel
                .child(
                    text("Tab 切换 · Enter 保存 · Esc 取消")
                        .text_size(px(11.0))
                        .text_color(nsh_base::theme().muted_foreground),
                )
                .into_element()
        }
        None => view().into_element(),
    }))
}
