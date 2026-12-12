//! Overview: gateway status, today's stats and agent state as stat cards.

use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

pub fn overview_page() -> impl IntoElement {
    let ui = state();
    let gateway = ui.gateway.clone();
    let takeover_signal = ui.takeover;
    let tick = signal(0u32);
    let service_gateway = gateway.clone();
    let service_header = gateway.clone();
    let today_gateway = gateway.clone();
    let today_ok = gateway.clone();
    let failover_gateway = gateway.clone();
    let first_token_gateway = gateway.clone();
    let agents_gateway = gateway.clone();
    let codex_gateway = gateway.clone();
    let errors_gateway = gateway.clone();
    // Refresh the visible statistics twice a second.
    set_interval(std::time::Duration::from_millis(500), move || {
        tick.update(|value| *value = value.wrapping_add(1));
    });
    view()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("概览")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(view().flex_1())
                .child(
                    text(move || {
                        let _ = tick.get();
                        let config = service_header.config.load();
                        let protocols = [mix_core::protocol::Protocol::Messages, mix_core::protocol::Protocol::Responses, mix_core::protocol::Protocol::Chat]
                            .iter()
                            .filter(|p| !mix_core::route::exposed_models_for(&config, **p).is_empty())
                            .map(|p| p.key())
                            .collect::<Vec<_>>();
                        if protocols.is_empty() {
                            "尚未暴露任何协议".into()
                        } else {
                            format!("已暴露协议 {}", protocols.join(" · "))
                        }
                    })
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        // A row of stat cards.
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(stat_card(
                    "监听地址",
                    move || {
                        let _ = tick.get();
                        service_gateway.config.load().server.listen.clone()
                    },
                    None,
                ))
                .child(stat_card(
                    "今日请求",
                    move || {
                        let _ = tick.get();
                        let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                        match today_gateway.logs.stats_since(since) {
                            Ok(stats) => stats.total.to_string(),
                            Err(_) => "—".into(),
                        }
                    },
                    Some(Box::new(move || {
                        let _ = tick.get();
                        let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                        today_ok
                            .logs
                            .stats_since(since)
                            .map(|stats| (format!("成功 {}", stats.ok), BadgeTone::Good))
                            .ok()
                    })),
                ))
                .child(stat_card(
                    "故障转移",
                    move || {
                        let _ = tick.get();
                        let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                        match failover_gateway.logs.stats_since(since) {
                            Ok(stats) => stats.failover.to_string(),
                            Err(_) => "—".into(),
                        }
                    },
                    None,
                ))
                .child(stat_card(
                    "平均首字",
                    move || {
                        let _ = tick.get();
                        let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                        match first_token_gateway.logs.stats_since(since) {
                            Ok(stats) => stats
                                .avg_first_token_ms
                                .map(|ms| format!("{ms:.0} ms"))
                                .unwrap_or_else(|| "—".into()),
                            Err(_) => "—".into(),
                        }
                    },
                    None,
                )),
        )
        .child(
            view()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(nsh_base::theme().card)
                .border_1()
                .border_color(nsh_base::theme().border)
                .child(section("Agent 代理"))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(
                            text(move || {
                                let takeover = takeover_signal.get();
                                let config = agents_gateway.config.load();
                                let status = takeover.get("codex").cloned().unwrap_or_else(|| {
                                    if config.agents.codex.enabled {
                                        "待应用".into()
                                    } else {
                                        "未开启".into()
                                    }
                                });
                                format!("codex：{status}")
                            })
                            .text_size(px(13.0))
                            .text_color(nsh_base::theme().foreground),
                        )
                        .child(
                            text(move || {
                                let takeover = takeover_signal.get();
                                let config = codex_gateway.config.load();
                                let status = takeover.get("dsh").cloned().unwrap_or_else(|| {
                                    if config.agents.dsh.enabled {
                                        "待应用".into()
                                    } else {
                                        "未开启".into()
                                    }
                                });
                                format!("dsh：{status}")
                            })
                            .text_size(px(13.0))
                            .text_color(nsh_base::theme().foreground),
                        )
                        .child(
                            text("claude：不代理")
                                .text_size(px(13.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(nsh_base::theme().card)
                .border_1()
                .border_color(nsh_base::theme().border)
                .child(section("最近错误"))
                .child(
                    text(move || {
                        let _ = tick.get();
                        let rows = errors_gateway
                            .logs
                            .recent(3, &mix_core::logstore::LogFilter { since_ms: None, ..Default::default() })
                            .unwrap_or_default();
                        let errors: Vec<String> = rows
                            .into_iter()
                            .filter(|row| row.status_code >= 400)
                            .map(|row| {
                                format!(
                                    "{} {} {} {}",
                                    row.external_model,
                                    row.status_code,
                                    row.error_message.unwrap_or_default(),
                                    row.duration_ms
                                )
                            })
                            .collect();
                        if errors.is_empty() {
                            "没有错误".into()
                        } else {
                            errors.join("\n")
                        }
                    })
                    .text_size(px(13.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ),
        )
}

/// A card with a caption, a big value and an optional badge.
fn stat_card(
    title: &'static str,
    value: impl Fn() -> String + 'static,
    badge_value: Option<Box<dyn Fn() -> Option<(String, BadgeTone)>>>,
) -> impl IntoElement {
    let mut card = view()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .flex_1()
        .rounded(px(10.0))
        .bg(nsh_base::theme().card)
        .border_1()
        .border_color(nsh_base::theme().border)
        .child(
            text(title)
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(
            text(value)
                .text_size(px(18.0))
                .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                .text_color(nsh_base::theme().foreground),
        );
    if let Some(badge_value) = badge_value {
        card = card.child(dynamic(move || match badge_value() {
            Some((label, tone)) => badge(label, tone).into_element(),
            None => view().into_element(),
        }));
    }
    card
}

pub fn section(title: &str) -> impl IntoElement {
    text(title.to_string())
        .text_size(px(12.0))
        .font_weight(nsh_core::element::FontWeight::MEDIUM)
        .text_color(nsh_base::theme().muted_foreground)
}
