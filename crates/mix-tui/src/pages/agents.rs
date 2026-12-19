//! Harness profiles: each harness can have several named configs. A profile
//! may be off, HTTP-only, or the single takeover config for that harness.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Page, Pane, Ui, state};
use crate::components::{self, RowSelection, Tone, badge, empty, key_value, list_row};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessRef {
    pub kind: mix_core::takeover::AgentKind,
    pub name: String,
}

pub fn icon(kind: mix_core::takeover::AgentKind) -> &'static str {
    kind.icon()
}

pub fn configs(
    kind: mix_core::takeover::AgentKind,
    config: &mix_core::config::Config,
) -> Option<&mix_core::config::HarnessConfigs> {
    config.agents.get(kind.key())
}

pub fn configs_mut(
    kind: mix_core::takeover::AgentKind,
    config: &mut mix_core::config::Config,
) -> &mut mix_core::config::HarnessConfigs {
    config.agents.get_or_insert_mut(kind.key())
}

/// Whether this harness has pre-defined role names beyond the unnamed
/// `default` slot (Claude Code: default/sonnet/opus/fable/haiku).
pub fn has_named_roles(kind: mix_core::takeover::AgentKind) -> bool {
    kind.roles().iter().any(|role| *role != "default")
}

/// The display name of a fixed role slot; `default` is the unnamed model.
pub fn role_label(role: &str) -> String {
    if role == "default" {
        "默认（无名）".into()
    } else {
        format!("{role} 角色")
    }
}

pub fn profile<'a>(
    config: &'a mix_core::config::Config,
    kind: mix_core::takeover::AgentKind,
    name: &str,
) -> Option<&'a mix_core::config::AgentConfig> {
    configs(kind, config)?.get(name)
}

pub fn profile_mut<'a>(
    config: &'a mut mix_core::config::Config,
    kind: mix_core::takeover::AgentKind,
    name: &str,
) -> Option<&'a mut mix_core::config::AgentConfig> {
    configs_mut(kind, config).get_mut(name)
}

pub fn refs(config: &mix_core::config::Config) -> Vec<HarnessRef> {
    let mut refs = Vec::new();
    for kind in mix_core::takeover::AgentKind::all() {
        let Some(configs) = configs(kind, config) else {
            continue;
        };
        for profile in &configs.configs {
            refs.push(HarnessRef {
                kind,
                name: profile.name.clone(),
            });
        }
    }
    refs
}

pub fn selected(ui: &Rc<Ui>) -> Option<(HarnessRef, mix_core::config::AgentConfig)> {
    let index = ui.selected_index(Page::Agents);
    ui.draft.with(|draft| {
        let refs = refs(&draft.config);
        let selected = refs.get(index)?.clone();
        let profile = profile(&draft.config, selected.kind, &selected.name)?.clone();
        Some((selected, profile))
    })
}

pub fn status_tone(status: mix_core::config::HarnessStatus) -> Tone {
    match status {
        mix_core::config::HarnessStatus::Off => Tone::Muted,
        mix_core::config::HarnessStatus::Http => Tone::Accent,
        mix_core::config::HarnessStatus::Takeover => Tone::Good,
    }
}

pub fn agents_page() -> impl IntoElement {
    let ui = state();
    let list_focused = ui.list_focused();
    view()
        .flex_1()
        .flex_row()
        .gap_2()
        .min_h(px(0.0))
        .child(
            view()
                .w(px(330.0))
                .flex_col()
                .min_h(px(0.0))
                .child(components::panel(
                    "Harness 配置",
                    list_focused,
                    dynamic({
                        let draft = ui.draft;
                        move || {
                            let (total, takeover) = draft.with(|draft| {
                                let mut total = 0;
                                let mut takeover = 0;
                                for kind in mix_core::takeover::AgentKind::all() {
                                    let Some(configs) = configs(kind, &draft.config) else {
                                        continue;
                                    };
                                    for profile in &configs.configs {
                                        total += 1;
                                        if profile.status
                                            == mix_core::config::HarnessStatus::Takeover
                                        {
                                            takeover += 1;
                                        }
                                    }
                                }
                                (total, takeover)
                            });
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(badge(format!("{total} 套"), Tone::Muted))
                                .child(badge(format!("{takeover} 接管"), Tone::Good))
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
    let selected_signal = ui.selected;
    let pane = ui.pane;
    let rows = ui.list_rows;
    let config = draft.with(|draft| draft.config.clone());
    let refs = refs(&config);
    if refs.is_empty() {
        return empty("还没有 Harness 配置。按 a 新增一套。").into_element();
    }
    let index = selected_signal
        .get()
        .get(&Page::Agents)
        .copied()
        .unwrap_or(0);
    let (start, end) = components::window(refs.len(), index, rows.get().max(1));
    let mut list = view().flex_col();
    for position in start..end {
        let selected_ref = &refs[position];
        let profile =
            profile(&config, selected_ref.kind, &selected_ref.name).expect("listed profile");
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
                        text(icon(selected_ref.kind))
                            .w(px(14.0))
                            .text_size(px(12.0))
                            .text_color(if profile.status.is_http() {
                                nsh_base::theme().primary
                            } else {
                                nsh_base::theme().muted_foreground
                            }),
                    )
                    .child(
                        text(format!("{}/{}", selected_ref.kind.key(), selected_ref.name))
                            .text_size(px(12.0))
                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(badge(
                        profile.status.label().to_string(),
                        status_tone(profile.status),
                    )),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::List);
                    selection.update(|map| {
                        map.insert(Page::Agents, position);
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
        let focused = ui.pane.get() == Pane::Detail;
        let Some((selected, profile)) = selected(&ui) else {
            return components::panel(
                "Harness 配置详情",
                focused,
                view(),
                empty("按 a 新增一套 Harness 配置。"),
            )
            .into_element();
        };
        let named = has_named_roles(selected.kind);
        let models = if profile.mapped_models.is_empty() {
            "—".to_string()
        } else {
            profile.mapped_models.join("  ·  ")
        };
        let roles = selected
            .kind
            .roles()
            .iter()
            .map(|role| {
                let value = profile
                    .roles
                    .get(*role)
                    .map(String::as_str)
                    .unwrap_or("未映射");
                format!("{} → {}", role_label(role), value)
            })
            .collect::<Vec<_>>()
            .join("    ");
        let default_model = profile
            .roles
            .get("default")
            .cloned()
            .unwrap_or_else(|| "—".into());
        let path = format!("/{}/{}/v1", selected.kind.key(), selected.name);
        let mut body = view()
            .flex_col()
            .gap_2()
            .child(key_value(
                "配置名",
                text(selected.name.clone())
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "HTTP 路径",
                text(path)
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().primary),
            ))
            .child(key_value(
                "状态",
                text(profile.status.label().to_string())
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ));
        if named {
            body = body
                .child(key_value(
                    "角色映射",
                    text(roles)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ))
                .child(key_value(
                    "暴露模型",
                    text(models)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ));
        } else {
            body = body
                .child(key_value(
                    "暴露模型",
                    text(models)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ))
                .child(key_value(
                    "默认模型",
                    text(default_model)
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ));
        }
        let footer = crate::keys::short_hint(
            &ui.gateway.config.load().keys,
            &[
                ("focus.enter", "编辑"),
                ("focus.back", "返回"),
                ("item.toggle", "切换状态"),
                ("item.add", "新增配置"),
                ("item.delete", "删除"),
            ],
        );
        body = body.child(view().flex_1()).child(empty(footer));
        components::panel(
            format!("{} Harness · {}", icon(selected.kind), selected.kind.key()),
            focused,
            badge(
                profile.status.label().to_string(),
                status_tone(profile.status),
            ),
            body,
        )
        .into_element()
    })
}
