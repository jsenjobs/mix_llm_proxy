//! Agents: enable proxying, pick mapped models, map built-in roles, apply/revert.

use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

/// The page's row order. `pages::selected_agent` reads the same list.
pub const AGENT_ORDER: [mix_core::takeover::AgentKind; 4] = [
    mix_core::takeover::AgentKind::Codex,
    mix_core::takeover::AgentKind::Claude,
    mix_core::takeover::AgentKind::Opencode,
    mix_core::takeover::AgentKind::Dsh,
];

fn agent_of(
    kind: mix_core::takeover::AgentKind,
    config: &mix_core::config::Config,
) -> &mix_core::config::AgentConfig {
    match kind {
        mix_core::takeover::AgentKind::Codex => &config.agents.codex,
        mix_core::takeover::AgentKind::Claude => &config.agents.claude,
        mix_core::takeover::AgentKind::Opencode => &config.agents.opencode,
        mix_core::takeover::AgentKind::Dsh => &config.agents.dsh,
    }
}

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
        .child(agent_editor_panel(ui.agent_editor))
        .child(dynamic(move || {
            let config = draft.with(|d| d.config.clone());
            let takeover = takeover.get();
            let index = selected.get().get(&crate::app::Page::Agents).copied().unwrap_or(0);
            let mut list = view().flex_col().gap_2();
            for (i, kind) in AGENT_ORDER.into_iter().enumerate() {
                let agent = agent_of(kind, &config);
                let is_selected = i == index;
                let status = takeover.get(kind.key()).cloned().unwrap_or_else(|| {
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
                let roles = if agent.roles.is_empty() {
                    "—".to_string()
                } else {
                    agent
                        .roles
                        .iter()
                        .map(|(role, model)| format!("{role}→{model}"))
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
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
                                    text(kind.key().to_string())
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
                            text(format!("模型：{models}    ·    角色：{roles}"))
                                .text_size(px(12.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        ),
                );
            }
            list.into_element()
        }))
}

/// The inline editor for the selected agent: enable flag, mapped models,
/// role models — one input per field.
fn agent_editor_panel(editor: Signal<Option<crate::app::AgentEditor>>) -> impl IntoElement {
    dynamic(move || match editor.get() {
        Some(current) => {
            let mut panel = view()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(nsh_base::theme().card)
                .border_1()
                .border_color(nsh_base::theme().ring)
                .child(
                    text(format!("编辑 {}", current.kind.key()))
                        .text_size(px(13.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                );
            let focus = current.focus;
            for (index, field) in current.fields.iter().enumerate() {
                let value = field.value;
                panel = panel.child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(field.label)
                                .w(px(180.0))
                                .text_size(px(13.0))
                                .text_color(move || {
                                    if focus.get() == index {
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
                                .auto_focus(move || focus.get() == index)
                                .value(move || value.get())
                                .on_change(move |text: &str| value.set(text.to_owned())),
                        ),
                );
            }
            panel
                .child(
                    text("Tab 切换 · Enter 保存 · Esc 取消")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                )
                .into_element()
        }
        None => view().into_element(),
    })
}
