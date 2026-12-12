//! Logs: a live request list, colored by outcome, clickable for detail.

use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

pub fn logs_page() -> impl IntoElement {
    let ui = state();
    let logs_paused = ui.logs_paused;
    let log_filter = ui.log_filter;
    let tick = signal(0u32);
    // Re-read the database twice a second unless paused.
    set_interval(std::time::Duration::from_millis(500), move || {
        if !logs_paused.get() {
            tick.update(|value| *value = value.wrapping_add(1));
        }
    });
    let gateway = ui.gateway.clone();
    let stats_gateway = gateway.clone();

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("请求日志")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(
                    text(move || {
                        if logs_paused.get() {
                            "已暂停 · space 继续"
                        } else {
                            "实时 · space 暂停"
                        }
                        .to_string()
                    })
                    .text_size(px(11.0))
                    .text_color(nsh_base::theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    text(move || {
                        let _ = tick.get();
                        let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                        match stats_gateway.logs.stats_since(since) {
                            Ok(stats) => format!(
                                "今日 {} · 成功 {} · 转移 {} · 首字 {}",
                                stats.total,
                                stats.ok,
                                stats.failover,
                                stats
                                    .avg_first_token_ms
                                    .map(|ms| format!("{ms:.0}ms"))
                                    .unwrap_or_else(|| "—".into())
                            ),
                            Err(_) => String::new(),
                        }
                    })
                    .text_size(px(11.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let _ = tick.get();
            let filter = log_filter.get();
            let rows = gateway.logs.recent(200, &filter).unwrap_or_default();
            if rows.is_empty() {
                return view()
                    .child(
                        text("还没有请求。")
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .into_element();
            }
            let mut list = view().flex_col().gap_1();
            for row in rows.into_iter().take(60) {
                let tone = if row.status_code >= 500 {
                    BadgeTone::Warn
                } else if row.status_code >= 400 {
                    BadgeTone::Muted
                } else {
                    BadgeTone::Good
                };
                list = list.child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded(px(8.0))
                        .bg(nsh_base::theme().card)
                        .child(badge(row.status_code.to_string(), tone))
                        .child(
                            text(row.external_model.clone())
                                .text_size(px(13.0))
                                .font_weight(nsh_core::element::FontWeight::MEDIUM)
                                .text_color(nsh_base::theme().foreground),
                        )
                        .child(
                            text(row.protocol.clone())
                                .text_size(px(11.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        )
                        .child(
                            text(row.final_provider.clone().unwrap_or_else(|| "—".into()))
                                .text_size(px(11.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(format!(
                                "{}{}ms",
                                if row.failover { "↻ " } else { "" },
                                row.duration_ms
                            ))
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                        ),
                );
            }
            list.into_element()
        }))
}
