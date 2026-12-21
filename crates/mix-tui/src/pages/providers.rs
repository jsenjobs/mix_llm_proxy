//! Providers: a master list of upstreams and a detail panel with health,
//! probe results, usage and the mapped chains that route to them.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Page, Pane, Ui, state};
use crate::components::{
    self, RowSelection, Tone, badge, empty, key_value, key_value_lines, list_row,
};
use crate::pages::health as circuit_health;

pub fn providers_page() -> impl IntoElement {
    let ui = state();
    let list_focused = ui.list_focused();
    let rows = ui.list_rows;
    view()
        .flex_1()
        .flex_row()
        .gap_2()
        .min_h(px(0.0))
        .child(
            view()
                .w(px(300.0))
                .flex_col()
                .min_h(px(0.0))
                .child(components::panel(
                    "供应商",
                    list_focused,
                    dynamic({
                        let draft = ui.draft;
                        move || {
                            badge(
                                format!("{} 个", draft.with(|d| d.config.providers.len())),
                                Tone::Muted,
                            )
                            .into_element()
                        }
                    }),
                    components::list_body(
                        rows,
                        dynamic({
                            let ui = ui.clone();
                            move || list_view(ui.clone()).into_element()
                        }),
                    ),
                )),
        )
        .child(
            view()
                .flex_1()
                .flex_col()
                .min_h(px(0.0))
                .child(detail_panel(ui.clone())),
        )
}

#[allow(clippy::needless_range_loop)]
fn list_view(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    let selected = ui.selected;
    let health = ui.circuit_health;
    let pane = ui.pane;
    let rows = ui.list_rows;
    let config = draft.with(|draft| draft.config.clone());
    if config.providers.is_empty() {
        return empty("还没有供应商。按 a 新增，填入 Base URL 与 API Key。").into_element();
    }
    let health_map = health.get();
    let index = selected.get().get(&Page::Providers).copied().unwrap_or(0);
    let providers: Vec<(String, mix_core::config::Provider)> =
        config.providers.into_iter().collect();
    let (start, end) = components::window(providers.len(), index, rows.get().max(1));
    let mut list = view().flex_col();
    for position in start..end {
        let (name, provider) = &providers[position];
        let rollup = circuit_health::provider_health(&health_map, name);
        let key_ok = !provider.api_key.is_empty();
        let is_selected = position == index;
        let row_selection = if is_selected {
            ui.list_selection()
        } else {
            RowSelection::None
        };
        let selection = ui.selected;
        list = list.child(
            list_row(
                row_selection,
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        text(name.clone())
                            .text_size(px(12.0))
                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(dynamic(move || {
                        if key_ok {
                            view().into_element()
                        } else {
                            badge("无 key".into(), Tone::Warn).into_element()
                        }
                    }))
                    .child(circuit_health::target_dot(rollup)),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::List);
                    selection.update(|map| {
                        map.insert(Page::Providers, position);
                    });
                }
            })
            .focusable(false),
        );
    }
    list.into_element()
}

fn detail_panel(ui: Rc<Ui>) -> impl IntoElement {
    dynamic(move || {
        let draft = ui.draft;
        let cache = ui.probe_cache.get();
        let health_map = ui.circuit_health.get();
        let focused = ui.pane.get() == Pane::Detail;
        let index = ui.selected_index(Page::Providers);
        let config = draft.with(|draft| draft.config.clone());
        let Some((name, provider)) = config
            .providers
            .iter()
            .nth(index)
            .map(|(name, provider)| (name.clone(), provider.clone()))
        else {
            return components::panel(
                "供应商详情",
                focused,
                view(),
                empty("左侧还没有供应商。按 a 新增一个上游。"),
            )
            .into_element();
        };
        let rollup = circuit_health::provider_health(&health_map, &name);
        let health_text = circuit_health::provider_label(rollup);
        let report = cache.get(&name);
        let protocols = if !provider.protocols.is_empty() {
            provider
                .protocols
                .iter()
                .map(|protocol| protocol.key())
                .collect::<Vec<_>>()
                .join(" · ")
        } else if let Some(report) = report {
            if report.protocols.is_empty() {
                "未探测".to_string()
            } else {
                report
                    .protocols
                    .iter()
                    .map(|protocol| protocol.key())
                    .collect::<Vec<_>>()
                    .join(" · ")
            }
        } else {
            "未探测".into()
        };
        let usage_lines: Vec<String> = report
            .and_then(|report| report.usage.as_ref())
            .map(|usage| {
                let lines = usage.summary_lines();
                if lines.is_empty() {
                    vec!["无用量接口".into()]
                } else {
                    lines
                }
            })
            .unwrap_or_else(|| {
                vec![if report.is_some() {
                    "无用量接口".into()
                } else {
                    "按 r 刷新供应商".into()
                }]
            });
        let advertised = {
            let mut seen: Vec<&str> = Vec::new();
            for mapped in config.mapped_models.values() {
                for protocol in mix_core::protocol::Protocol::ALL {
                    if mapped
                        .targets_for_protocol(&config, protocol)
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
        let base_url = if provider.base_url.is_empty() {
            "（未填写）".to_string()
        } else {
            provider.base_url.clone()
        };
        let key_text = if provider.api_key.is_empty() {
            "缺失".to_string()
        } else {
            mask_key(&provider.api_key)
        };
        let refresh_ui = ui.clone();
        components::panel(
            format!("供应商 · {name}"),
            focused,
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(circuit_health::target_dot(rollup))
                .child(
                    text(health_text)
                        .text_size(px(10.0))
                        .text_color(nsh_base::theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .px_2()
                        .rounded(px(6.0))
                        .bg(nsh_base::theme().muted)
                        .on_mouse_up(move |event: &MouseEvent| {
                            if event.button == Some(MouseButton::Left) {
                                crate::pages::probe_selected(&refresh_ui);
                            }
                        })
                        .focusable(false)
                        .child(
                            text("r 刷新供应商")
                                .text_size(px(10.0))
                                .text_color(nsh_base::theme().primary),
                        ),
                ),
            view()
                .flex_col()
                .gap_2()
                .child(key_value(
                    "Base URL",
                    text(base_url)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ))
                .child(key_value(
                    "API Key",
                    text(key_text)
                        .text_size(px(12.0))
                        .text_color(if provider.api_key.is_empty() {
                            nsh_base::theme().destructive
                        } else {
                            nsh_base::theme().muted_foreground
                        }),
                ))
                .child(key_value(
                    "协议",
                    text(protocols)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ))
                .child(key_value(
                    "自定义 Headers",
                    text(if provider.headers.is_empty() {
                        "未设置".to_string()
                    } else {
                        provider
                            .headers
                            .keys()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ))
                .child(key_value(
                    "供应商模型",
                    text(format!("{} 个（映射页下拉可选）", provider.models.len()))
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ))
                .child(key_value_lines(
                    "用量",
                    usage_lines,
                    nsh_base::theme().muted_foreground,
                ))
                .child(key_value(
                    "路由",
                    text(advertised)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ))
                .child(view().flex_1())
                .child(
                    text(crate::keys::short_hint(
                        &ui.gateway.config.load().keys,
                        &[
                            ("focus.back", "返回"),
                            ("focus.enter", "编辑"),
                            ("refresh", "刷新协议 / 模型 / 用量"),
                        ],
                    ))
                    .text_size(px(11.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .into_element()
    })
}

/// Show only the head and tail of a secret.
fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "已配置".into();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}
