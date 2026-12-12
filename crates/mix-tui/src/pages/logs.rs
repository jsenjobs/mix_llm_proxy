//! Logs: recent requests with filters and per-request attempts.

use nsh_core::prelude::*;

use crate::app::state;

pub fn logs_page() -> impl IntoElement {
    let ui = state();
    let logs_paused = ui.logs_paused;
    let log_filter = ui.log_filter;
    let tick = signal(0u32);
    set_interval(std::time::Duration::from_millis(500), move || {
        tick.update(|value| *value = value.wrapping_add(1));
    });
    let gateway = ui.gateway.clone();
    let stats_gateway = gateway.clone();
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                match stats_gateway.logs.stats_since(since) {
                    Ok(stats) => format!(
                        "今日 {} · 成功 {} · 转移 {} · 平均首字 {}",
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
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
        .child(
            text(move || {
                let _ = tick.get();
                if logs_paused.get() {
                    return String::from("（已暂停，按空格继续）");
                }
                let filter = log_filter.get();
                let rows = gateway.logs.recent(200, &filter).unwrap_or_default();
                if rows.is_empty() {
                    return String::from("没有请求记录");
                }
                rows.iter()
                    .take(40)
                    .map(|row| {
                        format!(
                            "{} {} {} {} {}ms{}",
                            row.protocol,
                            row.external_model,
                            row.status_code,
                            row.final_provider.clone().unwrap_or_else(|| "—".into()),
                            row.duration_ms,
                            if row.failover { " ↻" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .text_size(px(12.0)),
        )
}
