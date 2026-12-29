//! Logs: a live request list, windowed and colored by outcome, with an
//! errors-only filter and a detail modal for every attempt.

use nsh_core::prelude::*;

use crate::app::{Page, Pane, state};
use crate::components::{self, RowSelection, Tone, badge, empty, list_row};

/// How many log rows the query may return; the panel windows them.
pub const MAX_ROWS: usize = 500;

pub fn logs_page() -> impl IntoElement {
    let ui = state();
    let list_focused = ui.list_focused();
    let tick = ui.tick;
    let paused = ui.logs_paused;
    let filter = ui.log_filter;
    let gateway = ui.gateway.clone();
    let live_gateway = gateway.clone();
    let live_rows = ui.log_rows;
    let stats_gateway = gateway.clone();
    view()
        .flex_1()
        .flex_col()
        .min_h(px(0.0))
        .child(components::panel(
            "请求日志",
            list_focused,
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(dynamic(move || {
                    if paused.get() {
                        badge("日志已暂停".into(), Tone::Warn).into_element()
                    } else if filter.with(|filter| filter.min_status.is_some()) {
                        badge("仅错误".into(), Tone::Accent).into_element()
                    } else {
                        badge("实时".into(), Tone::Good).into_element()
                    }
                })),
            view()
                .flex_col()
                .flex_grow(1.0)
                .min_h(px(0.0))
                .child(dynamic(move || {
                    let _ = tick.get();
                    let since = mix_core::logstore::now_ms() - 24 * 3600 * 1000;
                    let Ok(stats) = stats_gateway.logs.stats_since(since) else {
                        return view().into_element();
                    };
                    let requests = format!(
                        "近24h {} · 成功 {} · 转移 {} · 总Token {}",
                        stats.total,
                        stats.ok,
                        stats.failover,
                        crate::format::tokens(stats.total_tokens),
                    );
                    let performance = format!(
                        "平均 {} · QPS {} · 首字 {} · {} · ↑{} ↓{}",
                        stats
                            .avg_duration_ms
                            .map(|ms| crate::format::duration(ms as i64))
                            .unwrap_or_else(|| "—".into()),
                        crate::format::qps(stats.qps),
                        stats
                            .avg_first_token_ms
                            .map(|ms| crate::format::duration(ms as i64))
                            .unwrap_or_else(|| "—".into()),
                        crate::format::rate(stats.output_tokens_per_sec),
                        crate::format::tokens(stats.input_tokens),
                        crate::format::tokens(stats.output_tokens),
                    );
                    view()
                        .flex_col()
                        .child(
                            text(requests)
                                .text_size(px(10.0))
                                .text_color(nsh_base::theme().muted_foreground)
                                .truncate(),
                        )
                        .child(
                            text(performance)
                                .text_size(px(10.0))
                                .text_color(nsh_base::theme().muted_foreground)
                                .truncate(),
                        )
                        .into_element()
                }))
                .child(log_header())
                .child(components::list_body(
                    ui.list_rows,
                    dynamic(move || {
                        let rows = if paused.get() {
                            live_rows.get()
                        } else {
                            let rows = live_gateway
                                .logs
                                .recent(MAX_ROWS, &filter.get())
                                .unwrap_or_default();
                            if live_rows.get_untracked() != rows {
                                live_rows.set(rows.clone());
                            }
                            rows
                        };
                        list_view(rows).into_element()
                    }),
                )),
        ))
}

fn log_header() -> View {
    let muted = || nsh_base::theme().muted_foreground;
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(15.0))
        .px_1()
        .child(
            text("时间")
                .w(px(72.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
        .child(
            text("状态")
                .w(px(50.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
        .child(
            text("模型")
                .flex_grow(1.0)
                .min_w(px(0.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
        .child(
            text("耗时")
                .w(px(50.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
        .child(
            text("速度")
                .w(px(72.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
        .child(
            text("Tokens")
                .w(px(92.0))
                .text_size(px(10.0))
                .text_color(muted()),
        )
}

#[allow(clippy::needless_range_loop)]
fn list_view(rows: Vec<mix_core::logstore::RequestRow>) -> impl IntoElement {
    let ui = state();
    let selected = ui.selected;
    let pane = ui.pane;
    let rows_signal = ui.list_rows;
    if rows.is_empty() {
        return empty("还没有请求。网关收到调用后会立即出现在这里。").into_element();
    }
    let cursor = selected
        .get()
        .get(&Page::Logs)
        .copied()
        .unwrap_or(0)
        .min(rows.len() - 1);
    let (start, end) = components::window(rows.len(), cursor, rows_signal.get().max(1));
    let mut list = view().flex_col();
    for position in start..end {
        let row = &rows[position];
        let attempts = ui
            .gateway
            .logs
            .attempts(&row.request_id)
            .unwrap_or_default();
        let circuit_skipped = row.circuit_skipped(&attempts);
        let stream_error = !circuit_skipped
            && row.status_code > 0
            && row.status_code < 400
            && row
                .error_message
                .as_deref()
                .is_some_and(|message| !message.is_empty());
        let cancelled = stream_error && row.error_message.as_deref() == Some("client disconnected");
        let tone = if circuit_skipped {
            Tone::HalfOpen
        } else if stream_error {
            if cancelled { Tone::Muted } else { Tone::Warn }
        } else if row.status_code >= 500 {
            Tone::Warn
        } else if row.status_code >= 400 {
            Tone::Muted
        } else {
            Tone::Good
        };
        let is_selected = position == cursor;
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
                    .gap_1()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        text(crate::format::clock(row.started_at_ms))
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(px(10.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .child(
                        text(if circuit_skipped {
                            "熔断".to_string()
                        } else if stream_error {
                            if cancelled { "取消" } else { "流断" }.to_string()
                        } else {
                            row.status_code.to_string()
                        })
                        .w(px(50.0))
                        .flex_shrink_0()
                        .text_size(px(10.0))
                        .text_color(match tone {
                            Tone::Good => nsh_base::theme().primary,
                            Tone::HalfOpen => nsh_base::theme().chart_3,
                            Tone::Warn => nsh_base::theme().destructive,
                            Tone::Accent | Tone::Muted => nsh_base::theme().muted_foreground,
                        }),
                    )
                    .child(
                        text(format!(
                            "{}{}{}/{}",
                            if row.failover { "↻" } else { "" },
                            if row.stream { "⇢ " } else { "" },
                            row.final_provider.as_deref().unwrap_or("—"),
                            row.external_model
                        ))
                        .truncate()
                        .flex_grow(1.0)
                        .min_w(px(0.0))
                        .text_size(px(12.0))
                        .font_weight(nsh_core::element::FontWeight::MEDIUM)
                        .text_color(nsh_base::theme().foreground),
                    )
                    .child(
                        text(crate::format::duration(row.duration_ms))
                            .w(px(50.0))
                            .flex_shrink_0()
                            .text_size(px(10.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .child(
                        text(crate::format::rate(row.output_tokens_per_sec()))
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(px(10.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .child(
                        text(format!(
                            "↑{} ↓{}",
                            crate::format::optional_tokens(row.input_tokens),
                            crate::format::optional_tokens(row.output_tokens)
                        ))
                        .w(px(92.0))
                        .flex_shrink_0()
                        .text_size(px(10.0))
                        .text_color(nsh_base::theme().muted_foreground),
                    ),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::List);
                    selection.update(|map| {
                        map.insert(Page::Logs, position);
                    });
                }
            })
            .focusable(false),
        );
    }
    list.into_element()
}
