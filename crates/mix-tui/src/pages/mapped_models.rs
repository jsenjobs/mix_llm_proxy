//! Mapped models: the exposed model list and one ordered provider-model
//! failover chain. Protocol support is derived from the provider-side model,
//! so this page never asks the user to assign a protocol to a mapping.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Page, Pane, Ui, state};
use crate::components::{self, RowSelection, Tone, badge, empty, list_row};
use crate::pages::health as circuit_health;

pub fn mapped_models_page() -> impl IntoElement {
    let ui = state();
    let list_focused = ui.list_focused();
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
                    "映射模型",
                    list_focused,
                    dynamic({
                        let draft = ui.draft;
                        move || {
                            badge(
                                format!("{} 个", draft.with(|d| d.config.mapped_models.len())),
                                Tone::Muted,
                            )
                            .into_element()
                        }
                    }),
                    components::list_body(
                        ui.list_rows,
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
    let pane = ui.pane;
    let rows = ui.list_rows;
    let config = draft.with(|draft| draft.config.clone());
    if config.mapped_models.is_empty() {
        return empty("还没有映射模型。按 a 新增一个对外模型。").into_element();
    }
    let index = selected.get().get(&Page::Models).copied().unwrap_or(0);
    let names: Vec<(String, mix_core::config::MappedModel)> =
        config.mapped_models.clone().into_iter().collect();
    let (start, end) = components::window(names.len(), index, rows.get().max(1));
    let mut list = view().flex_col();
    for position in start..end {
        let (name, model) = &names[position];
        let targets = model.targets.len();
        let protocols = model.protocols(&config);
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
                    .child(badge(
                        format!("{targets} 目标"),
                        if targets == 0 {
                            Tone::Warn
                        } else {
                            Tone::Muted
                        },
                    ))
                    .child(badge(
                        format!("{} 协议", protocols.len()),
                        if protocols.is_empty() {
                            Tone::Warn
                        } else {
                            Tone::Good
                        },
                    )),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::List);
                    selection.update(|map| {
                        map.insert(Page::Models, position);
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
        let focused = ui.pane.get() == Pane::Detail;
        let index = ui.selected_index(Page::Models);
        let config = draft.with(|draft| draft.config.clone());
        let Some((name, model)) = config
            .mapped_models
            .iter()
            .nth(index)
            .map(|(name, model)| (name.clone(), model.clone()))
        else {
            return components::panel(
                "故障转移链",
                focused,
                view(),
                empty("左侧还没有映射模型。按 a 新增一个对外模型。"),
            )
            .into_element();
        };
        let protocols = model.protocols(&config);
        let protocol_text = if protocols.is_empty() {
            "无可用协议".to_string()
        } else {
            protocols
                .iter()
                .map(|protocol| protocol.key())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let request_script = model.request_script.is_some();
        let response_script = model.response_script.is_some();
        let script = match (request_script, response_script) {
            (true, true) => "Req + Res 拦截".to_string(),
            (true, false) => "Req 拦截".to_string(),
            (false, true) => "Res 拦截".to_string(),
            (false, false) => "默认故障转移判定".to_string(),
        };
        let chain_ui = ui.clone();
        let body = view()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(components::list_body(
                ui.detail_rows,
                dynamic(move || chain_view(chain_ui.clone()).into_element()),
            ))
            .child(
                text(format!(
                    "{} 个目标 · 对外协议 {} · {}",
                    model.targets.len(),
                    protocol_text,
                    script
                ))
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
            )
            .child(
                text(crate::keys::short_hint(
                    &ui.gateway.config.load().keys,
                    &[
                        ("item.edit", "编辑外部模型"),
                        ("focus.back", "返回"),
                        ("focus.enter", "编辑目标"),
                        ("item.add", "添加"),
                        ("item.delete", "删除"),
                        ("item.move_down", "排序"),
                    ],
                ))
                .text_size(px(10.0))
                .text_color(nsh_base::theme().muted_foreground),
            );
        components::panel(format!("故障转移链 · {name}"), focused, view(), body).into_element()
    })
}

#[allow(clippy::needless_range_loop)]
fn chain_view(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    let rows = ui.detail_rows;
    let index = ui.selected_index(Page::Models);
    let focused = ui.pane.get() == Pane::Detail;
    let snapshot = draft.with(|draft| {
        let name = draft.config.mapped_models.keys().nth(index)?.clone();
        let model = draft.config.mapped_models.get(&name)?;
        let cursor = draft.chain_cursor.get(&name).copied().unwrap_or(0);
        Some((name, draft.config.clone(), model.targets.clone(), cursor))
    });
    let Some((name, config, chain, cursor)) = snapshot else {
        return empty("没有可显示的故障转移链").into_element();
    };
    if chain.is_empty() {
        return empty("还没有目标。按 a 从供应商模型中选择一个。").into_element();
    }
    let (start, end) = components::window(chain.len(), cursor, rows.get().max(1));
    let health_map = ui.circuit_health.get();
    let mut list = view().flex_col();
    for position in start..end {
        let target = &chain[position];
        let protocols = config
            .providers
            .get(&target.provider)
            .map(|provider| provider.protocols_for_model(&target.model))
            .unwrap_or_default();
        let protocol_text = if protocols.is_empty() {
            "协议未知".to_string()
        } else {
            protocols
                .iter()
                .map(|protocol| protocol.key())
                .collect::<Vec<_>>()
                .join("/")
        };
        let is_cursor = position == cursor;
        let row_selection = if is_cursor && focused {
            RowSelection::Active
        } else {
            RowSelection::None
        };
        let draft_cursor = ui.draft;
        let pane = ui.pane;
        let model = name.clone();
        let circuit_key = mix_core::circuit::TargetKey::new(
            name.clone(),
            target.provider.clone(),
            target.model.clone(),
        );
        let circuit_health =
            health_map
                .get(&circuit_key)
                .copied()
                .unwrap_or(mix_core::circuit::TargetHealth {
                    state: mix_core::circuit::CircuitView::Unknown,
                    cooldown_left: None,
                });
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
                        text(format!("{}.", position + 1))
                            .w(px(20.0))
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .child(circuit_health::target_dot(circuit_health))
                    .child(
                        text(format!("{}/{}", target.provider, target.model))
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(badge(
                        protocol_text,
                        if protocols.is_empty() {
                            Tone::Warn
                        } else {
                            Tone::Muted
                        },
                    ))
                    .child(badge(
                        if position == 0 { "首选" } else { "备选" }.to_string(),
                        if position == 0 {
                            Tone::Good
                        } else {
                            Tone::Muted
                        },
                    )),
            )
            .child(
                text(if target.log_io_on_failure { "IO" } else { "" })
                    .w(px(18.0))
                    .text_size(px(9.0))
                    .text_color(nsh_base::theme().primary),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::Detail);
                    draft_cursor.update(|draft| {
                        draft.chain_cursor.insert(model.clone(), position);
                    });
                }
            })
            .focusable(false),
        );
    }
    list.into_element()
}
