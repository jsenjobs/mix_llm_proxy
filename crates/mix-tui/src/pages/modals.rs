//! Every popup in the app: the provider editor, the settings editor, the
//! agent editor and the log-detail modal, all drawn over the page body.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Page, Ui};
use crate::kit::{self, KitField, KitState};

/// The stack of popups, topmost last in draw order.
pub fn modal_root(ui: Rc<Ui>) -> impl IntoElement {
    let help = ui.help_open;
    let kit_state = ui.kit;
    let detail = ui.detail;
    dynamic(move || {
        if help.get() {
            return view().into_element();
        }
        if let Some(state) = kit_state.get() {
            let focus = state.focus;
            let mut body = view().flex_col().gap_2();
            for (index, field) in state.fields.iter().enumerate() {
                body = body.child(kit::field(index, field.clone(), focus));
            }
            let element = kit::modal(
                state.title.clone(),
                state.subtitle.clone(),
                560.0,
                body.child(kit::footer(state.error, state.hint.clone())),
            );
            return element.into_element();
        }
        if let Some((row, attempts)) = detail.get() {
            return detail_modal(row, attempts).into_element();
        }
        view().into_element()
    })
}

/// The log-detail modal: request summary, every attempt in order, errors.
pub fn detail_modal(
    row: mix_core::logstore::RequestRow,
    attempts: Vec<mix_core::logstore::AttemptRecord>,
) -> impl IntoElement {
    let ok = row.status_code > 0 && row.status_code < 400;
    let mut body = view().flex_col().gap_2();
    body = body.child(
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(crate::app::badge(
                row.status_code.to_string(),
                if ok {
                    crate::app::BadgeTone::Good
                } else {
                    crate::app::BadgeTone::Warn
                },
            ))
            .child(
                text(row.external_model.clone())
                    .text_size(px(14.0))
                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                    .text_color(nsh_base::theme().foreground),
            )
            .child(
                text(row.protocol.clone())
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().muted_foreground),
            )
            .child(view().flex_1())
            .child(
                text(format!(
                    "{}ms · 首字 {} · {} 次尝试{}",
                    row.duration_ms,
                    row.first_token_ms
                        .map(|ms| format!("{ms}ms"))
                        .unwrap_or_else(|| "—".into()),
                    row.attempts,
                    if row.failover { " · 发生故障转移" } else { "" }
                ))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
            ),
    );
    body = body.child(
        text(format!(
            "{}  →  {} / {}",
            row.request_id,
            row.final_provider.clone().unwrap_or_else(|| "—".into()),
            row.external_model
        ))
        .text_size(px(11.0))
        .text_color(nsh_base::theme().muted_foreground),
    );
    if let Some(error) = &row.error_message {
        body = body.child(
            text(error.clone())
                .text_size(px(12.0))
                .text_color(nsh_base::theme().destructive),
        );
    }
    body = body.child(
        text("尝试记录")
            .text_size(px(12.0))
            .font_weight(nsh_core::element::FontWeight::MEDIUM)
            .text_color(nsh_base::theme().muted_foreground),
    );
    if attempts.is_empty() {
        body = body.child(
            text("没有尝试记录")
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        );
    }
    for attempt in &attempts {
        let succeeded = attempt.outcome == "ok"
            || attempt.status_code.is_some_and(|code| code > 0 && code < 400);
        body = body.child(
            view()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(nsh_base::theme().muted)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(crate::app::badge(
                            format!("#{}", attempt.attempt),
                            if succeeded {
                                crate::app::BadgeTone::Good
                            } else {
                                crate::app::BadgeTone::Warn
                            },
                        ))
                        .child(
                            text(format!("{} / {}", attempt.provider, attempt.model))
                                .text_size(px(13.0))
                                .text_color(nsh_base::theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(format!(
                                "{} · {} · {}{}ms",
                                attempt.status_code.unwrap_or(0),
                                attempt.outcome,
                                attempt
                                    .first_token_ms
                                    .map(|ms| format!("首字 {ms}ms/"))
                                    .unwrap_or_default(),
                                attempt.duration_ms
                            ))
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                        ),
                )
                .child(
                    text(
                        attempt
                            .error_message
                            .clone()
                            .unwrap_or_else(|| "—".into()),
                    )
                    .text_size(px(11.0))
                    .text_color(if succeeded {
                        nsh_base::theme().muted_foreground
                    } else {
                        nsh_base::theme().destructive
                    }),
                ),
        );
    }
    kit::modal(
        "请求详情".into(),
        "按 Esc 或 Enter 关闭".into(),
        640.0,
        body,
    )
}

// --- Opening and driving the forms -----------------------------------------

/// Open the provider editor over the selected provider.
pub fn edit_provider(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Providers);
    let Some((name, provider)) = ui.draft.with(|d| {
        d.config
            .providers
            .iter()
            .nth(index)
            .map(|(name, provider)| (name.clone(), provider.clone()))
    }) else {
        return;
    };
    let name_value = signal(name.clone());
    let base_value = signal(provider.base_url.clone());
    let key_value = signal(provider.api_key.clone());
    // Remember what we are editing on the kit itself.
    let state = KitState {
        title: format!("编辑供应商 · {name}"),
        subtitle: "名称唯一；Base URL 指向供应商的 OpenAI/Anthropic 兼容入口".into(),
        fields: vec![
            KitField::Text {
                label: "名称".into(),
                value: name_value,
                placeholder: "opendesign".into(),
            },
            KitField::Text {
                label: "Base URL".into(),
                value: base_value,
                placeholder: "https://host/v1".into(),
            },
            KitField::Text {
                label: "API Key".into(),
                value: key_value,
                placeholder: "sk-…".into(),
            },
        ],
        focus: signal(0),
        hint: "Tab 切换字段 · Ctrl+S 保存 · Esc 取消 · 点击字段聚焦".into(),
        error: signal(String::new()),
    };
    ui.kit.set(Some(state));
    PROVIDER_ORIGINAL.with(|slot| *slot.borrow_mut() = Some(name));
    ui.status.set("编辑供应商：Tab 切换字段，Enter 保存，Esc 取消".into());
}

thread_local! {
    static PROVIDER_ORIGINAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static SETTING_ROW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static AGENT_KIND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub const AGENT_KINDS: [mix_core::takeover::AgentKind; 4] = [
    mix_core::takeover::AgentKind::Codex,
    mix_core::takeover::AgentKind::Claude,
    mix_core::takeover::AgentKind::Opencode,
    mix_core::takeover::AgentKind::Dsh,
];

/// The editable settings, in display order.
pub const SETTING_ROWS: &[(&str, &str, &str)] = &[
    ("监听地址", "设置 · 服务", "HTTP 服务的地址，例如 127.0.0.1:15722"),
    ("流式首字节超时", "设置 · 服务", "上游迟迟不返回第一个数据块时放弃（毫秒）"),
    ("流式空闲超时", "设置 · 服务", "流式传输中两个数据块之间的最长间隔（毫秒）"),
    ("非流式超时", "设置 · 服务", "非流式请求的整体超时（毫秒）"),
    ("最多尝试次数", "设置 · 故障转移", "一次请求最多尝试几个供应商目标（0：整条链路都试）"),
    ("熔断：连续失败次数", "设置 · 故障转移", "连续失败多少次后暂时熔断该供应商"),
    ("熔断：错误率", "设置 · 故障转移", "统计窗口内错误率超过它时熔断（0–1）"),
    ("熔断：冷却秒数", "设置 · 故障转移", "熔断后多久再试一次（秒）"),
    ("按键预设", "设置 · 界面", "传统模式用方向键，Vim 模式用 hjkl"),
    ("日志保留天数", "设置 · 日志", "超过天数的请求日志会在启动时清理（0：永不清理）"),
];

/// Open the text form for a numeric/string setting.
pub fn edit_setting(ui: &Rc<Ui>) {
    let index = ui
        .selected_index(Page::Settings)
        .min(SETTING_ROWS.len() - 1);
    let (label, group, help) = SETTING_ROWS[index];
    SETTING_ROW.with(|slot| slot.set(index));
    let config = ui.draft.with(|d| d.config.clone());
    let value = setting_value(index, &config);
    // The key preset is a choice, not text.
    if index == 8 {
        let choice = signal(match config.keys.preset {
            mix_core::config::KeyPreset::Traditional => 0,
            mix_core::config::KeyPreset::Vim => 1,
        });
        ui.kit.set(Some(KitState {
            title: label.into(),
            subtitle: help.into(),
            fields: vec![KitField::Select {
                label: "预设".into(),
                options: vec!["traditional（方向键）".into(), "vim（hjkl）".into()],
                index: choice,
            }],
            focus: signal(0),
            hint: "←→ 或点击选择 · Ctrl+S 保存 · Esc 取消".into(),
            error: signal(String::new()),
        }));
        ui.status.set(format!("{group} · {label}：←→ 选择，Enter 保存，Esc 取消"));
        return;
    }
    ui.kit.set(Some(KitState {
        title: label.into(),
        subtitle: format!("{group} · {help}"),
        fields: vec![KitField::Text {
            label: label.into(),
            value: signal(value),
            placeholder: String::new(),
        }],
        focus: signal(0),
        hint: "Ctrl+S 保存 · Esc 取消".into(),
        error: signal(String::new()),
    }));
    ui.status.set(format!("{group} · {label}：Enter 保存，Esc 取消"));
}

fn setting_value(index: usize, config: &mix_core::config::Config) -> String {
    match index {
        0 => config.server.listen.clone(),
        1 => config.server.stream_first_byte_timeout_ms.to_string(),
        2 => config.server.stream_idle_timeout_ms.to_string(),
        3 => config.server.non_stream_timeout_ms.to_string(),
        4 => config.failover.max_attempts.to_string(),
        5 => config.failover.circuit_failure_threshold.to_string(),
        6 => format!("{:.2}", config.failover.circuit_error_rate),
        7 => config.failover.circuit_cooldown_secs.to_string(),
        8 => match config.keys.preset {
            mix_core::config::KeyPreset::Traditional => "traditional".into(),
            mix_core::config::KeyPreset::Vim => "vim".into(),
        },
        _ => config.server.log_retention_days.to_string(),
    }
}

/// Apply a numeric/string setting; error text on failure.
pub fn apply_setting(
    index: usize,
    text: &str,
    config: &mut mix_core::config::Config,
) -> Result<(), String> {
    let text = text.trim();
    let number = |minimum: u64| -> Result<u64, String> {
        let value: u64 = text
            .parse()
            .map_err(|_| format!("需要一个不小于 {minimum} 的整数"))?;
        if value < minimum {
            return Err(format!("需要一个不小于 {minimum} 的整数"));
        }
        Ok(value)
    };
    match index {
        0 => {
            let (host, port) = text
                .rsplit_once(':')
                .ok_or_else(|| "格式应为 host:port，例如 127.0.0.1:15722".to_string())?;
            port.parse::<u16>()
                .map_err(|_| format!("端口 {port} 不是 0–65535 的数字"))?;
            if host.is_empty() {
                return Err("主机部分不能为空".into());
            }
            config.server.listen = text.to_string();
        }
        1 => config.server.stream_first_byte_timeout_ms = number(1)?,
        2 => config.server.stream_idle_timeout_ms = number(1)?,
        3 => config.server.non_stream_timeout_ms = number(1)?,
        4 => config.failover.max_attempts = number(0)? as usize,
        5 => config.failover.circuit_failure_threshold = number(1)? as u32,
        6 => {
            let value: f64 = text
                .parse()
                .map_err(|_| "错误率需要是 0 到 1 之间的小数".to_string())?;
            if !(0.0..=1.0).contains(&value) {
                return Err("错误率需要是 0 到 1 之间的小数".into());
            }
            config.failover.circuit_error_rate = value;
        }
        7 => config.failover.circuit_cooldown_secs = number(0)?,
        8 => {
            config.keys.preset = if text.starts_with("vim") {
                mix_core::config::KeyPreset::Vim
            } else {
                mix_core::config::KeyPreset::Traditional
            }
        }
        _ => config.server.log_retention_days = number(0)?,
    }
    Ok(())
}

/// Open the agent form: on/off switch, multi-select mapped models and roles.
pub fn edit_agent(ui: &Rc<Ui>) {
    let kind_index = ui
        .selected_index(Page::Agents)
        .min(AGENT_KINDS.len() - 1);
    let kind = AGENT_KINDS[kind_index];
    AGENT_KIND.with(|slot| slot.set(kind_index));
    let config = ui.draft.with(|d| d.config.clone());
    let agent = agent_of(kind, &config);
    let model_names: Vec<String> = config.mapped_models.keys().cloned().collect();
    if model_names.is_empty() {
        ui.status
            .set("还没有映射模型：先在「映射模型」页创建，再回来给 Agent 选择".into());
        return;
    }
    let enabled = signal(agent.enabled);
    let mut fields = vec![KitField::Toggle {
        label: "开启代理（接管该 Agent 的配置）".into(),
        on: enabled,
    }];
    // Every mapped model is a row with a checkbox; ↑↓ moves, space toggles.
    for model in &model_names {
        let on = signal(agent.mapped_models.contains(model));
        fields.push(KitField::Toggle {
            label: format!("暴露 {model}"),
            on,
        });
    }
    let role_names: &[&str] = match kind {
        mix_core::takeover::AgentKind::Claude => &["sonnet", "opus", "fable", "haiku"],
        _ => &["default"],
    };
    for role in role_names {
        let current = agent
            .roles
            .get(*role)
            .and_then(|model| model_names.iter().position(|name| name == model))
            .unwrap_or(0);
        fields.push(KitField::Select {
            label: format!("{role} 角色 → 映射模型"),
            options: model_names.clone(),
            index: signal(current),
        });
    }
    ui.kit.set(Some(KitState {
        title: format!("编辑 Agent · {}", kind.key()),
        subtitle: "选择要暴露的映射模型，并为每个内置角色指定模型".into(),
        fields,
        focus: signal(0),
        hint: "↑↓ 移动 · Space 开关 · ←→ 切角色模型 · Ctrl+S 保存 · Esc 取消".into(),
        error: signal(String::new()),
    }));
}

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

/// Commit the open form into the draft. `Enter` from anywhere calls this;
/// it returns true when the form closed.
pub fn commit(ui: &Rc<Ui>) -> bool {
    let Some(state) = ui.kit.get() else {
        return false;
    };
    match ui.page.get() {
        Page::Providers => commit_provider(ui, state),
        Page::Settings => commit_setting(ui, state),
        Page::Agents => commit_agent(ui, state),
        _ => {
            ui.kit.set(None);
            false
        }
    }
}

fn commit_provider(ui: &Rc<Ui>, state: KitState) -> bool {
    let text_of = |index: usize| -> String {
        match state.fields.get(index) {
            Some(KitField::Text { value, .. }) => value.get().trim().to_string(),
            _ => String::new(),
        }
    };
    let new_name = text_of(0);
    let base = text_of(1);
    let key = text_of(2);
    if new_name.is_empty() {
        state.error.set("供应商名称不能为空".into());
        return false;
    }
    let old_name = PROVIDER_ORIGINAL
        .with(|slot| slot.borrow().clone())
        .unwrap_or_default();
    ui.draft.update(|draft| {
        if let Some(mut provider) = draft.config.providers.remove(&old_name) {
            provider.base_url = base;
            provider.api_key = key;
            draft.config.providers.insert(new_name.clone(), provider);
        }
        draft.dirty = true;
    });
    ui.kit.set(None);
    ui.status
        .set(format!("{new_name} 已修改，按保存键写入配置"));
    true
}

fn commit_setting(ui: &Rc<Ui>, state: KitState) -> bool {
    let index = SETTING_ROW.with(|slot| slot.get());
    let mut config = ui.draft.with(|draft| draft.config.clone());
    if let Some(KitField::Select { options, index: choice, .. }) = state.fields.first() {
        let text = options
            .get(choice.get())
            .cloned()
            .unwrap_or_else(|| "traditional".into());
        if let Err(error) = apply_setting(index, &text, &mut config) {
            state.error.set(error);
            return false;
        }
    } else if let Some(KitField::Text { value, .. }) = state.fields.first() {
        if let Err(error) = apply_setting(index, &value.get(), &mut config) {
            state.error.set(error);
            return false;
        }
    }
    ui.draft.update(|draft| {
        draft.config = config;
        draft.dirty = true;
    });
    ui.kit.set(None);
    ui.status.set(format!(
        "{} 已修改，按保存键写入配置",
        SETTING_ROWS[index.min(SETTING_ROWS.len() - 1)].0
    ));
    true
}

fn commit_agent(ui: &Rc<Ui>, state: KitState) -> bool {
    let kind_index = AGENT_KIND.with(|slot| slot.get());
    let kind = AGENT_KINDS[kind_index.min(AGENT_KINDS.len() - 1)];
    let mut enabled = false;
    let mut models = Vec::new();
    let mut roles = std::collections::BTreeMap::new();
    let mut role_names: Vec<String> = Vec::new();
    for field in &state.fields {
        match field {
            KitField::Toggle { label, on } if label.starts_with("开启代理") => {
                enabled = on.get();
            }
            KitField::Toggle { label, on } => {
                if on.get()
                    && let Some(model) = label.strip_prefix("暴露 ")
                {
                    models.push(model.to_string());
                }
            }
            KitField::Select { label, options, index } => {
                let role = label.split_once(' ').map(|(role, _)| role.to_string());
                if let (Some(role), Some(model)) = (role, options.get(index.get())) {
                    roles.insert(role.clone(), model.clone());
                    role_names.push(role);
                }
            }
            _ => {}
        }
    }
    ui.draft.update(|draft| {
        let agent = match kind {
            mix_core::takeover::AgentKind::Codex => &mut draft.config.agents.codex,
            mix_core::takeover::AgentKind::Dsh => &mut draft.config.agents.dsh,
            mix_core::takeover::AgentKind::Claude => &mut draft.config.agents.claude,
            mix_core::takeover::AgentKind::Opencode => &mut draft.config.agents.opencode,
        };
        agent.enabled = enabled;
        agent.mapped_models = models;
        agent.roles = roles;
        draft.dirty = true;
    });
    let _ = role_names;
    ui.kit.set(None);
    ui.status
        .set(format!("{} 已修改，按保存键写入配置", kind.key()));
    true
}

/// Leave the open modal without saving.
pub fn cancel(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        ui.kit.set(None);
        ui.status.set("已取消编辑".into());
        return;
    }
    if ui.detail.with(|detail| detail.is_some()) {
        ui.detail.set(None);
    }
}

/// Tab: move focus to the next field.
pub fn next_field(ui: &Rc<Ui>) {
    let Some(state) = ui.kit.get() else {
        return;
    };
    let count = state.fields.len().max(1);
    state.focus.update(|focus| *focus = (*focus + 1) % count);
}

/// ↑/↓ in a form: move focus between rows.
pub fn move_focus(ui: &Rc<Ui>, delta: isize) {
    let Some(state) = ui.kit.get() else {
        return;
    };
    let count = state.fields.len().max(1) as isize;
    state
        .focus
        .update(|focus| *focus = ((*focus as isize + delta).clamp(0, count - 1)) as usize);
}

/// ←/→ on a selector row: cycle its choice.
pub fn cycle_choice(ui: &Rc<Ui>, delta: isize) {
    let Some(state) = ui.kit.get() else {
        return;
    };
    let focus = state.focus.get();
    if let Some(KitField::Select { options, index, .. }) = state.fields.get(focus)
        && !options.is_empty()
    {
        let count = options.len() as isize;
        index.update(|current| *current = ((*current as isize + delta).rem_euclid(count)) as usize);
    }
}

/// Space/Enter on a toggle row: flip it.
pub fn toggle_focused(ui: &Rc<Ui>) {
    let Some(state) = ui.kit.get() else {
        return;
    };
    let focus = state.focus.get();
    if let Some(KitField::Toggle { on, .. }) = state.fields.get(focus) {
        on.update(|value| *value = !*value);
    }
}
