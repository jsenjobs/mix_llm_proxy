//! Agents: enable proxying, pick mapped models, map built-in roles, apply/revert.

use nsh_core::prelude::*;

use crate::app::state;

pub fn agents_page() -> impl IntoElement {
    let draft = state().draft;
    let takeover = state().takeover;
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let config = draft.get().config;
                let takeover = takeover.get();
                let mut lines = Vec::new();
                for (kind, label, agent) in [
                    ("codex", "codex", &config.agents.codex),
                    ("dsh", "dsh", &config.agents.dsh),
                ] {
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
                    let status = takeover
                        .get(kind)
                        .cloned()
                        .unwrap_or_else(|| if agent.enabled { "待应用".into() } else { "未开启".into() });
                    lines.push(format!(
                        "{}  {}  ·  模型: {}  ·  默认角色: {}  ·  {}",
                        label,
                        if agent.enabled { "开" } else { "关" },
                        models,
                        role,
                        status
                    ));
                }
                lines.push("claude  不代理（本工具永不写入 Claude 配置）".into());
                lines.join("\n")
            })
            .text_size(px(13.0)),
        )
        .child(
            text(move || {
                let enabled = draft.get().config.agents.codex.enabled;
                format!("按 ctrl+a 应用 / ctrl+r 还原（当前 codex {}）", if enabled { "已开启" } else { "未开启" })
            })
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}
