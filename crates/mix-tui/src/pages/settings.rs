//! Settings: listener, timeouts, circuit breaker, key preset, retention.

use nsh_core::prelude::*;

use crate::app::state;

pub fn settings_page() -> impl IntoElement {
    let draft = state().draft;
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let config = draft.get().config;
                format!(
                    "监听: {}\n首字超时: {} ms\n空闲超时: {} ms\n非流式超时: {} ms\n熔断: 连续 {} 次 / 错误率 {:.1} / 冷却 {} s\n按键预设: {:?}\n语言: {}\n日志保留: {} 天",
                    config.server.listen,
                    config.server.stream_first_byte_timeout_ms,
                    config.server.stream_idle_timeout_ms,
                    config.server.non_stream_timeout_ms,
                    config.failover.circuit_failure_threshold,
                    config.failover.circuit_error_rate,
                    config.failover.circuit_cooldown_secs,
                    config.keys.preset,
                    config.ui.language,
                    config.server.log_retention_days
                )
            })
            .text_size(px(13.0)),
        )
        .child(
            text(move || {
                if draft.get().dirty {
                    "有未保存的修改，按保存键写入配置".into()
                } else {
                    String::new()
                }
            })
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}
