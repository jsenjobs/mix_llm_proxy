//! Overview: gateway status, exposed models and today's stats.

use nsh_core::prelude::*;

use crate::app::state;

pub fn overview_page() -> impl IntoElement {
    let ui = state();
    let gateway = ui.gateway.clone();
    let takeover_signal = ui.takeover;
    let tick = signal(0u32);
    let service_gateway = gateway.clone();
    let today_gateway = gateway.clone();
    let agents_gateway = gateway.clone();
    let errors_gateway = gateway.clone();
    // Refresh the visible statistics twice a second.
    set_interval(std::time::Duration::from_millis(500), move || {
        tick.update(|value| *value = value.wrapping_add(1));
    });
    view()
        .flex_col()
        .gap_2()
        .child(section("服务"))
        .child(
            text(move || {
                let _ = tick.get();
                let config = service_gateway.config.load();
                let exposed = mix_core::route::exposed_models(&config);
                let protocols = [mix_core::protocol::Protocol::Messages, mix_core::protocol::Protocol::Responses, mix_core::protocol::Protocol::Chat]
                    .iter()
                    .filter(|p| !mix_core::route::exposed_models_for(&config, **p).is_empty())
                    .map(|p| p.key())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "监听 {}  ·  供应商 {}  ·  暴露模型 {}  ·  协议 {}",
                    config.server.listen,
                    config.providers.len(),
                    exposed.len(),
                    if protocols.is_empty() { "—".to_string() } else { protocols }
                )
            })
            .text_size(px(13.0)),
        )
        .child(section("今日"))
        .child(
            text(move || {
                let _ = tick.get();
                let since = mix_server::forward::now_ms() - 24 * 3600 * 1000;
                match today_gateway.logs.stats_since(since) {
                    Ok(stats) => format!(
                        "请求 {}  ·  成功 {}  ·  转移 {}  ·  平均首字 {}",
                        stats.total,
                        stats.ok,
                        stats.failover,
                        stats
                            .avg_first_token_ms
                            .map(|ms| format!("{ms:.0} ms"))
                            .unwrap_or_else(|| "—".into())
                    ),
                    Err(error) => format!("统计不可用: {error}"),
                }
            })
            .text_size(px(13.0)),
        )
        .child(section("Agent"))
        .child(
            text(move || {
                let takeover = takeover_signal.get();
                let config = agents_gateway.config.load();
                let mut lines = Vec::new();
                for (kind, agent) in [
                    ("codex", &config.agents.codex),
                    ("dsh", &config.agents.dsh),
                ] {
                    let agent_status = takeover.get(kind).cloned().unwrap_or_else(|| {
                        if agent.enabled {
                            "待应用".into()
                        } else {
                            "未开启".into()
                        }
                    });
                    lines.push(format!("{kind}: {agent_status}"));
                }
                lines.push("claude: 不代理".into());
                lines.join("  ·  ")
            })
            .text_size(px(13.0)),
        )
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
            .text_size(px(12.0)),
        )
}

pub fn section(title: &str) -> impl IntoElement {
    text(title.to_string())
        .text_size(px(12.0))
        .text_color(nsh_base::theme().muted_foreground)
}
