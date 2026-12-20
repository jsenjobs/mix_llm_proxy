//! Overview: service status, today's stats, protocol routing, harness
//! takeover and the most recent errors, as rounded panels.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Ui, state};
use crate::components::{self, Tone, badge, key_value};

pub fn overview_page() -> impl IntoElement {
    let ui = state();
    let tick = ui.tick;
    let gateway = ui.gateway.clone();
    view()
        .flex_1()
        .flex_col()
        .gap_2()
        .min_h(px(0.0))
        .child(
            view()
                .flex_row()
                .gap_2()
                .h(px(88.0))
                .child(stat_card(
                    "监听地址",
                    {
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            gateway.config.load().server.listen.clone()
                        }
                    },
                    None,
                ))
                .child(stat_card(
                    "今日请求",
                    {
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => stats.total.to_string(),
                                Err(_) => "—".into(),
                            }
                        }
                    },
                    Some(dynamic({
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => view()
                                    .flex_col()
                                    .gap_1()
                                    .child(badge(format!("成功 {}", stats.ok), Tone::Good))
                                    .child(badge(format!("转移 {}", stats.failover), Tone::Muted))
                                    .into_element(),
                                Err(_) => view().into_element(),
                            }
                        }
                    })),
                ))
                .child(stat_card(
                    "24h Token",
                    {
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => crate::format::tokens(stats.total_tokens),
                                Err(_) => "—".into(),
                            }
                        }
                    },
                    Some(dynamic({
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => view()
                                    .flex_col()
                                    .gap_1()
                                    .child(badge(
                                        format!(
                                            "↑{} ↓{}",
                                            crate::format::tokens(stats.input_tokens),
                                            crate::format::tokens(stats.output_tokens)
                                        ),
                                        Tone::Muted,
                                    ))
                                    .child(badge(
                                        format!("QPS {}", crate::format::qps(stats.qps)),
                                        Tone::Muted,
                                    ))
                                    .into_element(),
                                Err(_) => view().into_element(),
                            }
                        }
                    })),
                ))
                .child(stat_card(
                    "平均耗时",
                    {
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => stats
                                    .avg_duration_ms
                                    .map(|ms| crate::format::duration(ms as i64))
                                    .unwrap_or_else(|| "—".into()),
                                Err(_) => "—".into(),
                            }
                        }
                    },
                    Some(dynamic({
                        let gateway = gateway.clone();
                        move || {
                            let _ = tick.get();
                            let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                            match gateway.logs.stats_since(since) {
                                Ok(stats) => badge(
                                    format!(
                                        "首字 {}",
                                        stats
                                            .avg_first_token_ms
                                            .map(|ms| crate::format::duration(ms as i64))
                                            .unwrap_or_else(|| "—".into())
                                    ),
                                    Tone::Muted,
                                )
                                .into_element(),
                                Err(_) => view().into_element(),
                            }
                        }
                    })),
                )),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_h(px(0.0))
                        .child(route_panel(ui.clone())),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_h(px(0.0))
                        .child(inventory_panel(ui.clone())),
                ),
        )
        .child(
            view()
                .h(px(132.0))
                .flex_row()
                .gap_2()
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_h(px(0.0))
                        .child(agent_panel(ui.clone())),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_h(px(0.0))
                        .child(errors_panel(ui.clone())),
                ),
        )
}

fn stat_card(
    title: &'static str,
    value: impl Fn() -> String + 'static,
    extra: Option<nsh_core::element::AnyElement>,
) -> impl IntoElement {
    let mut body = view().flex_col().gap_1().child(
        text(value)
            .text_size(px(20.0))
            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
            .text_color(nsh_base::theme().primary),
    );
    if let Some(extra) = extra {
        body = body.child(extra);
    }
    components::panel(title, false, view(), body)
}

fn route_panel(ui: Rc<Ui>) -> impl IntoElement {
    let tick = ui.tick;
    let draft = ui.draft;
    dynamic(move || {
        let _ = tick.get();
        let config = draft.with(|draft| draft.config.clone());
        let mut body = view().flex_col().gap_2();
        for protocol in mix_core::protocol::Protocol::ALL {
            let count = mix_core::route::exposed_models_for(&config, protocol).len();
            body = body.child(key_value(
                protocol.display_name(),
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text(format!("{count} 个模型"))
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(badge(
                        if count == 0 { "未暴露" } else { "已暴露" }.to_string(),
                        if count == 0 { Tone::Muted } else { Tone::Good },
                    )),
            ));
        }
        body = body.child(view().flex_1()).child(
            text("协议能力来自供应商模型；故障转移只在同协议目标间发生")
                .text_size(px(10.0))
                .text_color(nsh_base::theme().muted_foreground),
        );
        components::panel("协议路由", false, view(), body).into_element()
    })
}

fn inventory_panel(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    dynamic(move || {
        let config = draft.with(|draft| draft.config.clone());
        let exposed = mix_core::route::exposed_models(&config).len();
        let harnesses = config
            .agents
            .iter()
            .flat_map(|(_, configs)| configs.active())
            .count();
        let body = view()
            .flex_col()
            .gap_2()
            .child(key_value(
                "供应商",
                text(format!("{} 个上游", config.providers.len()))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "供应商模型",
                text(format!(
                    "{} 个",
                    config
                        .providers
                        .values()
                        .map(|provider| provider.models.len())
                        .sum::<usize>()
                ))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "映射模型",
                text(format!("{} 个对外模型", config.mapped_models.len()))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "已暴露",
                text(format!("{exposed} 个"))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "Harness HTTP",
                text(format!("{harnesses} 套开启"))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ));
        components::panel("资源概览", false, view(), body).into_element()
    })
}

fn agent_panel(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    dynamic(move || {
        let config = draft.with(|draft| draft.config.clone());
        let mut body = view().flex_col().gap_2();
        for kind in mix_core::takeover::AgentKind::all() {
            let configs = config.agents.get(kind.key());
            let active = configs.map(|configs| configs.active().count()).unwrap_or(0);
            let status = match configs {
                None => "未配置".into(),
                Some(configs) => match configs.takeover() {
                    Some(profile) => format!("接管 {}", profile.name),
                    None if active > 0 => format!("{active} 套 HTTP"),
                    None => "关闭".into(),
                },
            };
            let tone = match configs {
                Some(configs) if configs.takeover().is_some() => Tone::Good,
                Some(_) if active > 0 => Tone::Accent,
                _ => Tone::Muted,
            };
            body = body.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        view()
                            .w(px(120.0))
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(crate::pages::agents::icon(kind))
                                    .text_size(px(12.0))
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(
                                text(kind.key())
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            ),
                    )
                    .child(view().flex_1())
                    .child(badge(status.to_string(), tone)),
            );
        }
        let keys = crate::keys::short_hint(
            &ui.gateway.config.load().keys,
            &[("focus.enter", "进入"), ("focus.back", "返回")],
        );
        body = body.child(view().flex_1()).child(
            text(keys)
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
        );
        components::panel("Harness 接管", false, view(), body).into_element()
    })
}

fn errors_panel(ui: Rc<Ui>) -> impl IntoElement {
    let tick = ui.tick;
    let gateway = ui.gateway.clone();
    dynamic(move || {
        let _ = tick.get();
        let filter = mix_core::logstore::LogFilter {
            min_status: Some(400),
            ..Default::default()
        };
        let rows = gateway.logs.recent(4, &filter).unwrap_or_default();
        if rows.is_empty() {
            return components::panel(
                "最近错误",
                false,
                view(),
                view().items_center().justify_center().flex_grow(1.0).child(
                    text("没有错误")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
            )
            .into_element();
        }
        let mut body = view().flex_col().gap_1();
        for row in rows {
            body = body.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(badge(
                        row.status_code.to_string(),
                        if row.status_code >= 500 {
                            Tone::Warn
                        } else {
                            Tone::Muted
                        },
                    ))
                    .child(
                        text(row.external_model)
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(
                        text(row.error_message.unwrap_or_default())
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().destructive),
                    )
                    .child(view().flex_1())
                    .child(
                        text(format!("{}ms", row.duration_ms))
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    ),
            );
        }
        components::panel("最近错误", false, view(), body).into_element()
    })
}
