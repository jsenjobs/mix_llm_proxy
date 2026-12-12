//! Agents: enable proxying, pick mapped models, map built-in roles, apply/revert.

use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

pub fn agents_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let takeover = ui.takeover;
    let selected = ui.selected;
    view()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Agent 代理")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(view().flex_1())
                .child(
                    text("ctrl+a 应用 · ctrl+r 还原 · ↑↓ 选择")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let config = draft.with(|d| d.config.clone());
            let takeover = takeover.get();
            let index = selected.get().get(&crate::app::Page::Agents).copied().unwrap_or(0);
            let mut list = view().flex_col().gap_2();
            for (i, (kind, agent)) in [
                ("codex", &config.agents.codex),
                ("dsh", &config.agents.dsh),
            ]
            .into_iter()
            .enumerate()
            {
                let is_selected = i == index;
                let status = takeover.get(kind).cloned().unwrap_or_else(|| {
                    if agent.enabled {
                        "待应用".into()
                    } else {
                        "未开启".into()
                    }
                });
                let tone = if !agent.enabled {
                    BadgeTone::Muted
                } else if status.contains("已应用") || status.contains("已接管") {
                    BadgeTone::Good
                } else {
                    BadgeTone::Warn
                };
                let models = if agent.mapped_models.is_empty() {
                    "—".to_string()
                } else {
                    agent.mapped_models.join(", ")
                };
                let role = agent
                    .roles
                    .get("default")
                    .cloned()
                    .unwrap_or_else(|| "—".into());
                list = list.child(
                    view()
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
                        .on_press(move || {
                            selected.update(|map| {
                                map.insert(crate::app::Page::Agents, i);
                            });
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(kind.to_string())
                                        .text_size(px(14.0))
                                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                        .text_color(nsh_base::theme().foreground),
                                )
                                .child(badge(
                                    if agent.enabled { "代理已开启" } else { "代理已关闭" }
                                        .to_string(),
                                    if agent.enabled {
                                        BadgeTone::Good
                                    } else {
                                        BadgeTone::Muted
                                    },
                                ))
                                .child(view().flex_1())
                                .child(badge(status.clone(), tone)),
                        )
                        .child(
                            text(format!("模型：{models}    ·    默认角色：{role}"))
                                .text_size(px(12.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        ),
                );
            }
            // Claude is display-only, by design.
            list = list.child(
                view()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(nsh_base::theme().muted)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text("claude")
                                    .text_size(px(14.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(badge("不代理".to_string(), BadgeTone::Muted)),
                    )
                    .child(
                        text("本工具永不写入 Claude 配置")
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    ),
            );
            list.into_element()
        }))
}
