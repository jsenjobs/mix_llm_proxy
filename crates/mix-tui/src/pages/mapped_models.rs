//! Mapped models: one exposed model per card, one ordered chain per protocol.

use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

pub fn mapped_models_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let protocol_tab = ui.protocol_tab;
    let page = ui.page;
    view()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("映射模型")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(dynamic(move || {
                    let mut row = view().flex_row().items_center().gap_1();
                    for option in [
                        mix_core::protocol::Protocol::Messages,
                        mix_core::protocol::Protocol::Responses,
                        mix_core::protocol::Protocol::Chat,
                    ] {
                        row = row.child(
                            view()
                                .px_2()
                                .py(px(1.0))
                                .rounded(px(6.0))
                                .bg(move || {
                                    if protocol_tab.get() == option {
                                        nsh_base::theme().primary
                                    } else {
                                        nsh_base::theme().card
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if protocol_tab.get() == option {
                                        nsh_base::theme().primary
                                    } else {
                                        nsh_base::theme().border
                                    }
                                })
                                .on_press(move || protocol_tab.set(option))
                                .child(
                                    text(option.key().to_string())
                                        .text_size(px(12.0))
                                        .text_color(move || {
                                            if protocol_tab.get() == option {
                                                nsh_base::theme().primary_foreground
                                            } else {
                                                nsh_base::theme().muted_foreground
                                            }
                                        }),
                                ),
                        );
                    }
                    row.into_element()
                }))
                .child(view().flex_1())
                .child(
                    text("shift+↑/↓ 调整链路顺序")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let config = draft.with(|d| d.config.clone());
            let index = selected.get().get(&page.get()).copied().unwrap_or(0);
            let protocol = protocol_tab.get();
            let names: Vec<String> = config.mapped_models.keys().cloned().collect();
            if names.is_empty() {
                return view()
                    .child(
                        text("还没有映射模型。")
                            .text_size(px(13.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .into_element();
            }
            let mut list = view().flex_col().gap_2();
            for (i, name) in names.iter().enumerate() {
                let is_selected = i == index;
                let model = config.mapped_models.get(name);
                let chain = model.map(|m| m.chain(protocol).to_vec()).unwrap_or_default();
                let script = model
                    .and_then(|m| m.failover_script.clone())
                    .map(|script| format!("failover_script: {script}"))
                    .unwrap_or_else(|| "failover_script: 默认判定（5xx 等）".into());
                let mut card = view()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(move || {
                        if is_selected {
                            nsh_base::theme().accent
                        } else {
                            nsh_base::theme().card
                        }
                    })
                    .border_1()
                    .border_color(move || {
                        if is_selected {
                            nsh_base::theme().ring
                        } else {
                            nsh_base::theme().border
                        }
                    })
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(name.clone())
                                    .text_size(px(14.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(badge(
                                format!("{} 目标", chain.len()),
                                if chain.is_empty() {
                                    BadgeTone::Warn
                                } else {
                                    BadgeTone::Good
                                },
                            ))
                            .child(view().flex_1())
                            .child(
                                text(format!("[{}]", protocol.key()))
                                    .text_size(px(12.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            ),
                    );
                if chain.is_empty() {
                    card = card.child(
                        text(format!("没有 {} 协议的目标", protocol.key()))
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    );
                } else {
                    for (order, target) in chain.iter().enumerate() {
                        card = card.child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(format!("{}.", order + 1))
                                        .w(px(24.0))
                                        .text_size(px(12.0))
                                        .text_color(nsh_base::theme().muted_foreground),
                                )
                                .child(
                                    text(format!("{} / {}", target.provider, target.model))
                                        .text_size(px(13.0))
                                        .text_color(nsh_base::theme().foreground),
                                ),
                        );
                    }
                }
                card = card.child(
                    text(script)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                );
                list = list.child(card);
            }
            list.into_element()
        }))
}
