//! Every popup in the app: provider / model / target editors, the settings
//! editor, the agent editor and the log-detail modal, all drawn over the page.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{Page, Pane, Ui};
use crate::components;
use crate::components::{Tone, badge};
use crate::kit::{self, KitField, KitState};
use crate::pages::agents;
use crate::pages::settings::{ROW_COUNT as SETTING_COUNT, ROWS as SETTING_ROWS};

/// The live save key for form footers, following the active key preset.
fn save_hint(ui: &Rc<Ui>) -> String {
    crate::keys::save_label(&ui.gateway.config.load().keys)
}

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
            return kit::modal(
                state.icon,
                state.title.clone(),
                state.subtitle.clone(),
                560.0,
                body.child(kit::footer(state.error, state.hint.clone())),
            )
            .into_element();
        }
        if let Some((row, attempts, circuits)) = detail.get() {
            return detail_modal(row, attempts, circuits).into_element();
        }
        view().into_element()
    })
}

/// The option chooser modal, when one is open over a form.
pub fn chooser_root(ui: Rc<Ui>) -> impl IntoElement {
    let chooser = ui.chooser;
    dynamic(move || match chooser.get() {
        Some(state) => kit::chooser_modal(state).into_element(),
        None => view().into_element(),
    })
}

/// The log-detail modal: request summary, every attempt in order, errors.
pub fn detail_modal(
    row: mix_core::logstore::RequestRow,
    attempts: Vec<mix_core::logstore::AttemptRecord>,
    target_circuits: Vec<mix_core::circuit::TargetHealth>,
) -> impl IntoElement {
    let ok = row.status_code > 0 && row.status_code < 400;
    let harness = match (
        row.harness.as_deref(),
        row.config_name.as_deref(),
        row.client.as_deref(),
    ) {
        (Some(kind), Some(profile), _) => format!("{kind}/{profile}"),
        (Some(kind), None, _) => kind.to_string(),
        (None, _, Some(client)) => client.to_string(),
        _ => "—".into(),
    };
    let route = format!(
        "{}  →  {} / {}",
        row.external_model,
        row.final_provider.as_deref().unwrap_or("—"),
        row.final_model.as_deref().unwrap_or("—")
    );
    let timing = format!(
        "{} 总耗时 · {} 首字 · {} 生成 · {}",
        crate::format::duration(row.duration_ms),
        crate::format::optional_duration(row.first_token_ms),
        crate::format::optional_duration(row.generation_ms()),
        crate::format::rate(row.output_tokens_per_sec())
    );
    let tokens = format!(
        "输入 {} · 输出 {} · 缓存读 {} · 缓存写 {}",
        crate::format::optional_tokens(row.input_tokens),
        crate::format::optional_tokens(row.output_tokens),
        crate::format::optional_tokens(row.cache_read_tokens),
        crate::format::optional_tokens(row.cache_creation_tokens)
    );
    let mut body = view().flex_col().gap_2();
    body = body.child(
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(badge(
                row.status_code.to_string(),
                if ok { Tone::Good } else { Tone::Warn },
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
                    "{} · {}",
                    crate::format::duration(row.duration_ms),
                    crate::format::rate(row.output_tokens_per_sec())
                ))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
            ),
    );
    body = body.child(
        text(format!(
            "{}  ·  {}",
            crate::format::datetime(row.started_at_ms),
            row.request_id
        ))
        .text_size(px(11.0))
        .text_color(nsh_base::theme().muted_foreground),
    );
    body = body
        .child(components::key_value(
            "Harness",
            text(harness).text_size(px(12.0)),
        ))
        .child(components::key_value(
            "会话",
            text(row.session_id.clone().unwrap_or_else(|| "—".into())).text_size(px(12.0)),
        ))
        .child(components::key_value(
            "模型",
            text(route).text_size(px(12.0)),
        ))
        .child(components::key_value(
            "协议",
            text(format!(
                "{}{}",
                row.protocol,
                if row.stream {
                    " · 流式"
                } else {
                    " · 非流式"
                }
            ))
            .text_size(px(12.0)),
        ))
        .child(components::key_value(
            "耗时",
            text(timing).text_size(px(12.0)),
        ))
        .child(components::key_value(
            "Tokens",
            text(tokens).text_size(px(12.0)),
        ));
    if row.reasoning_tokens.is_some() {
        body = body.child(components::key_value(
            "推理 Tokens",
            text(crate::format::optional_tokens(row.reasoning_tokens)).text_size(px(12.0)),
        ));
    }
    let skipped_targets = attempts
        .iter()
        .filter(|attempt| attempt.outcome == "circuit_open")
        .count();
    body = body.child(components::key_value(
        "尝试",
        text(format!(
            "{} 次{}{}",
            row.attempts,
            if row.failover {
                " · 发生故障转移"
            } else {
                " · 无故障转移"
            },
            if skipped_targets > 0 {
                format!(" · 熔断跳过 {skipped_targets} 个目标")
            } else {
                String::new()
            }
        ))
        .text_size(px(12.0)),
    ));
    let all_circuit_open = row.circuit_skipped(&attempts);
    if all_circuit_open {
        body = body.child(components::key_value(
            "跳过",
            text("全部目标熔断中，本次请求未发往任何上游")
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        ));
    }
    if let Some(error) = &row.error_message {
        body = body.child(components::key_value(
            "错误",
            text(error.chars().take(300).collect::<String>())
                .text_size(px(12.0))
                .text_color(nsh_base::theme().destructive),
        ));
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
    for (index, attempt) in attempts.iter().enumerate() {
        // A circuit-open attempt was skipped without touching the upstream:
        // it is neither a failure (red) nor a success (green).
        let circuit_skipped = attempt.outcome == "circuit_open";
        let cancelled = attempt.outcome == "cancelled";
        // A stream that broke after commit still has status 200; only an
        // explicit success outcome counts as succeeded.
        let succeeded = matches!(attempt.outcome.as_str(), "success" | "ok");
        let badge_tone = if circuit_skipped {
            Tone::HalfOpen
        } else if cancelled {
            Tone::Muted
        } else if succeeded {
            Tone::Good
        } else {
            Tone::Warn
        };
        let outcome_label = if circuit_skipped {
            "熔断跳过（冷却中，未请求上游）"
        } else {
            attempt.outcome.as_str()
        };
        let circuit_view = target_circuits.get(index);
        let mut detail_text = if circuit_skipped {
            outcome_label.to_string()
        } else {
            format!(
                "{} · {} · {}{}ms",
                attempt.status_code.unwrap_or(0),
                outcome_label,
                attempt
                    .first_token_ms
                    .map(|ms| format!("首字 {ms}ms/"))
                    .unwrap_or_default(),
                attempt.duration_ms
            )
        };
        if let Some(health) = circuit_view
            && !circuit_skipped
        {
            detail_text.push_str(&format!(
                " · 熔断 {}",
                crate::pages::health::target_label(*health)
            ));
        }
        let error_text = attempt.error_message.clone().unwrap_or_else(|| "—".into());
        let mut card = view()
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
                    .child(badge(format!("#{}", attempt.attempt), badge_tone))
                    .child(
                        text(format!("{} / {}", attempt.provider, attempt.model))
                            .text_size(px(13.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(
                        text(detail_text)
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    ),
            )
            .child(text(error_text).text_size(px(11.0)).text_color(
                if succeeded || circuit_skipped || cancelled {
                    nsh_base::theme().muted_foreground
                } else {
                    nsh_base::theme().destructive
                },
            ));
        if let Some(request) = &attempt.request_body {
            card = card.child(io_block("请求参数", request));
        }
        if let Some(response) = &attempt.response_body {
            card = card.child(io_block("响应参数", response));
        }
        body = body.child(card);
    }
    kit::modal(
        None,
        "请求详情".into(),
        "按 Esc 或 Enter 关闭".into(),
        640.0,
        body,
    )
}

fn io_block(label: &'static str, body: &str) -> View {
    let preview = body.chars().take(2000).collect::<String>();
    let suffix = if body.chars().count() > 2000 {
        "\n…（已截断显示，完整内容保存在日志数据库）"
    } else {
        ""
    };
    view()
        .flex_col()
        .gap_1()
        .mt_1()
        .child(
            text(label)
                .text_size(px(10.0))
                .font_weight(nsh_core::element::FontWeight::MEDIUM)
                .text_color(nsh_base::theme().primary),
        )
        .child(
            text(format!("{preview}{suffix}"))
                .text_size(px(10.0))
                .text_color(nsh_base::theme().foreground),
        )
}

// --- Which editor is open ----------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KitKind {
    Provider,
    Setting,
    Agent,
    Model,
    Target,
}

#[derive(Clone, Debug)]
enum ModelAction {
    New,
    Edit(String),
}

#[derive(Clone, Debug)]
enum AgentAction {
    New,
    Edit(agents::HarnessRef),
}

#[derive(Clone, Debug)]
struct TargetContext {
    model: String,
    index: Option<usize>,
}

thread_local! {
    static KIT_KIND: std::cell::Cell<KitKind> = const { std::cell::Cell::new(KitKind::Provider) };
    static PROVIDER_ORIGINAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static SETTING_ROW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static AGENT_ACTION: std::cell::RefCell<Option<AgentAction>> = const { std::cell::RefCell::new(None) };
    static MODEL_ACTION: std::cell::RefCell<Option<ModelAction>> = const { std::cell::RefCell::new(None) };
    static TARGET_CONTEXT: std::cell::RefCell<Option<TargetContext>> = const { std::cell::RefCell::new(None) };
}

fn set_kind(kind: KitKind) {
    KIT_KIND.with(|slot| slot.set(kind));
}

// --- Providers --------------------------------------------------------------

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
        ui.status.set("还没有供应商，按 a 新增".into());
        return;
    };
    let name_value = signal(name.clone());
    let base_value = signal(provider.base_url.clone());
    let key_value = signal(provider.api_key.clone());
    let headers_value = signal(if provider.headers.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&provider.headers).unwrap_or_default()
    });
    set_kind(KitKind::Provider);
    PROVIDER_ORIGINAL.with(|slot| *slot.borrow_mut() = Some(name.clone()));
    ui.kit.set(Some(KitState {
        icon: None,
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
            KitField::Text {
                label: "自定义 Headers（JSON）".into(),
                value: headers_value,
                placeholder: "{\"x-foo\":\"bar\"}".into(),
            },
        ],
        focus: signal(0),
        hint: format!("Tab 切换字段 · Enter / {} 保存 · Esc 取消", save_hint(ui)),
        error: signal(String::new()),
    }));
    ui.status
        .set("编辑供应商：Tab 切换字段，Enter 保存，Esc 取消".into());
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
    let headers_text = text_of(3);
    if new_name.is_empty() {
        state.error.set("供应商名称不能为空".into());
        return false;
    }
    let headers = match mix_core::config::parse_headers_json(&headers_text) {
        Ok(headers) => headers,
        Err(error) => {
            state.error.set(error);
            return false;
        }
    };
    let old_name = PROVIDER_ORIGINAL
        .with(|slot| slot.borrow().clone())
        .unwrap_or_default();
    let clash = ui
        .draft
        .with(|draft| draft.config.providers.contains_key(&new_name) && new_name != old_name);
    if clash {
        state.error.set(format!("供应商 {new_name} 已存在"));
        return false;
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        if let Some(mut provider) = draft.config.providers.remove(&old_name) {
            provider.base_url = base;
            provider.api_key = key;
            provider.headers = headers;
            draft.config.providers.insert(new_name.clone(), provider);
        }
        if new_name != old_name {
            for model in draft.config.mapped_models.values_mut() {
                for target in &mut model.targets {
                    if target.provider == old_name {
                        target.provider = new_name.clone();
                    }
                }
            }
        }
        draft.dirty = true;
    });
    let index = ui.draft.with(|draft| {
        draft
            .config
            .providers
            .keys()
            .position(|name| name == &new_name)
    });
    if let Some(index) = index {
        ui.select(Page::Providers, index);
    }
    close_form(ui);
    ui.status
        .set(format!("{new_name} 已修改，按保存键写入配置"));
    true
}

// --- Mapped models ----------------------------------------------------------

/// Open the editor for the selected mapped model.
pub fn edit_model(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Models);
    let Some((name, model)) = ui.draft.with(|d| {
        d.config
            .mapped_models
            .iter()
            .nth(index)
            .map(|(name, model)| (name.clone(), model.clone()))
    }) else {
        ui.status.set("还没有映射模型，按 a 新增".into());
        return;
    };
    set_kind(KitKind::Model);
    MODEL_ACTION.with(|slot| *slot.borrow_mut() = Some(ModelAction::Edit(name.clone())));
    ui.kit.set(Some(model_form(
        format!("编辑映射模型 · {name}"),
        name,
        model
            .context_window
            .map(|value| value.to_string())
            .unwrap_or_default(),
        model.request_script.clone().unwrap_or_default(),
        model.response_script.clone().unwrap_or_default(),
        save_hint(ui),
    )));
    ui.status
        .set("编辑映射模型：Tab 切换字段，Enter 保存，Esc 取消".into());
}

/// Create a mapped model; its target chain is added from the detail panel.
pub fn add_model(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        return;
    }
    let next = ui.draft.with(|draft| {
        let mut index = draft.config.mapped_models.len() + 1;
        let mut name = format!("model{index}");
        while draft.config.mapped_models.contains_key(&name) {
            index += 1;
            name = format!("model{index}");
        }
        name
    });
    set_kind(KitKind::Model);
    MODEL_ACTION.with(|slot| *slot.borrow_mut() = Some(ModelAction::New));
    ui.kit.set(Some(model_form(
        "新增映射模型".into(),
        next,
        String::new(),
        String::new(),
        String::new(),
        save_hint(ui),
    )));
    ui.status
        .set("新增映射模型：填好名称后 Enter 保存，再从详情面板加目标".into());
}

fn model_form(
    title: String,
    name: String,
    context: String,
    request_script: String,
    response_script: String,
    save_key: String,
) -> KitState {
    KitState {
        icon: None,
        title,
        subtitle: "对外暴露的模型名；供应商模型目标在右侧详情面板添加".into(),
        fields: vec![
            KitField::Text {
                label: "对外模型名".into(),
                value: signal(name),
                placeholder: "deepseek-v4.1-flash".into(),
            },
            KitField::Text {
                label: "上下文窗口".into(),
                value: signal(context),
                placeholder: "可选，例如 128000".into(),
            },
            KitField::Text {
                label: "Req 请求拦截脚本".into(),
                value: signal(request_script),
                placeholder: "请求发出前执行，true 跳过当前目标；可用 request[\"字段\"]".into(),
            },
            KitField::Text {
                label: "Res 响应拦截脚本".into(),
                value: signal(response_script),
                placeholder: "请求返回后执行，true 触发故障转移".into(),
            },
        ],
        focus: signal(0),
        hint: format!("Tab 切换字段 · Enter / {save_key} 保存 · Esc 取消"),
        error: signal(String::new()),
    }
}

fn commit_model(ui: &Rc<Ui>, state: KitState) -> bool {
    let Some(action) = MODEL_ACTION.with(|slot| slot.borrow().clone()) else {
        return false;
    };
    let text_of = |index: usize| -> String {
        match state.fields.get(index) {
            Some(KitField::Text { value, .. }) => value.get().trim().to_string(),
            _ => String::new(),
        }
    };
    let name = text_of(0);
    if name.is_empty() {
        state.error.set("对外模型名不能为空".into());
        return false;
    }
    let context_text = text_of(1);
    let context = if context_text.is_empty() {
        None
    } else {
        match context_text.parse::<u64>() {
            Ok(value) => Some(value),
            Err(_) => {
                state.error.set("上下文窗口需要是整数".into());
                return false;
            }
        }
    };
    let request_text = text_of(2);
    let request_script = (!request_text.is_empty()).then_some(request_text);
    let response_text = text_of(3);
    let response_script = (!response_text.is_empty()).then_some(response_text);
    let old_name = match &action {
        ModelAction::New => None,
        ModelAction::Edit(old) => Some(old.clone()),
    };
    if let Some(old) = &old_name
        && old != &name
        && ui
            .draft
            .with(|draft| draft.config.mapped_models.contains_key(&name))
    {
        state.error.set(format!("映射模型 {name} 已存在"));
        return false;
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        let mut model = match &old_name {
            Some(old) => draft.config.mapped_models.remove(old).unwrap_or_default(),
            None => mix_core::config::MappedModel::default(),
        };
        model.context_window = context;
        model.request_script = request_script.clone();
        model.response_script = response_script.clone();
        draft.config.mapped_models.insert(name.clone(), model);
        if let Some(old) = &old_name
            && old != &name
        {
            for (_, configs) in draft.config.agents.iter_mut() {
                for profile in &mut configs.configs {
                    for model in profile.mapped_models.iter_mut() {
                        if model == old {
                            *model = name.clone();
                        }
                    }
                    for model in profile.roles.values_mut() {
                        if model == old {
                            *model = name.clone();
                        }
                    }
                }
            }
            draft.chain_cursor.remove(old);
        }
        draft.dirty = true;
    });
    let index = ui.draft.with(|draft| {
        draft
            .config
            .mapped_models
            .keys()
            .position(|key| key == &name)
    });
    if let Some(index) = index {
        ui.select(Page::Models, index);
    }
    close_form(ui);
    ui.status.set(format!("{name} 已修改，按保存键写入配置"));
    true
}

// --- Targets ----------------------------------------------------------------

fn target_options(
    config: &mix_core::config::Config,
) -> (Vec<String>, Vec<mix_core::config::Target>) {
    let mut labels = Vec::new();
    let mut targets = Vec::new();
    for (provider_name, provider) in &config.providers {
        for model in &provider.models {
            labels.push(format!("{provider_name} / {}", model.id));
            targets.push(mix_core::config::Target {
                provider: provider_name.clone(),
                model: model.id.clone(),
                ..Default::default()
            });
        }
    }
    (labels, targets)
}

/// Edit the target row under the cursor.
pub fn edit_target(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Models);
    let Some((name, target, cursor)) = ui.draft.with(|draft| {
        let name = draft.config.mapped_models.keys().nth(index)?.clone();
        let model = draft.config.mapped_models.get(&name)?;
        let cursor = draft.chain_cursor.get(&name).copied().unwrap_or(0);
        let target = model.targets.get(cursor)?.clone();
        Some((name, target, cursor))
    }) else {
        ui.status.set("先把详情面板的光标放到一个目标上".into());
        return;
    };
    let config = ui.draft.with(|draft| draft.config.clone());
    let (mut options, _) = target_options(&config);
    let current_label = format!("{} / {}", target.provider, target.model);
    let choice = if let Some(position) = options.iter().position(|option| option == &current_label)
    {
        position
    } else {
        options.insert(0, current_label);
        0
    };
    set_kind(KitKind::Target);
    TARGET_CONTEXT.with(|slot| {
        *slot.borrow_mut() = Some(TargetContext {
            model: name.clone(),
            index: Some(cursor),
        })
    });
    ui.kit.set(Some(KitState {
        icon: None,
        title: format!("编辑目标 · {name}"),
        subtitle: "从已探测的供应商模型中选择；协议能力随供应商模型走".into(),
        fields: vec![
            KitField::Select {
                label: "供应商模型".into(),
                options,
                index: signal(choice),
            },
            KitField::Toggle {
                label: "故障时记录详细出入参".into(),
                on: signal(target.log_io_on_failure),
            },
        ],
        focus: signal(0),
        hint: format!(
            "Enter 打开选择 · ←→ 快速切换 · Tab 切字段 · {} 保存 · Esc 取消",
            save_hint(ui)
        ),
        error: signal(String::new()),
    }));
}

/// Append a provider model to the selected mapped model's failover chain.
pub fn add_target(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        return;
    }
    let index = ui.selected_index(Page::Models);
    let Some(name) = ui
        .draft
        .with(|draft| draft.config.mapped_models.keys().nth(index).cloned())
    else {
        ui.status.set("先选中一个映射模型".into());
        return;
    };
    let config = ui.draft.with(|draft| draft.config.clone());
    let (options, _) = target_options(&config);
    if options.is_empty() {
        ui.status
            .set("没有可选的供应商模型：先到供应商页按 r 探测".into());
        return;
    }
    set_kind(KitKind::Target);
    TARGET_CONTEXT.with(|slot| {
        *slot.borrow_mut() = Some(TargetContext {
            model: name.clone(),
            index: None,
        })
    });
    ui.kit.set(Some(KitState {
        icon: None,
        title: format!("新增目标 · {name}"),
        subtitle: "从已探测的供应商模型中选择；顺序就是故障转移顺序".into(),
        fields: vec![
            KitField::Select {
                label: "供应商模型".into(),
                options,
                index: signal(0),
            },
            KitField::Toggle {
                label: "故障时记录详细出入参".into(),
                on: signal(false),
            },
        ],
        focus: signal(0),
        hint: format!(
            "Enter 打开选择 · ←→ 快速切换 · Tab 切字段 · {} 保存 · Esc 取消",
            save_hint(ui)
        ),
        error: signal(String::new()),
    }));
}

/// Remove the target row under the cursor.
pub fn delete_target(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Models);
    let Some((name, len)) = ui.draft.with(|draft| {
        let name = draft.config.mapped_models.keys().nth(index)?.clone();
        let len = draft.config.mapped_models.get(&name)?.targets.len();
        Some((name, len))
    }) else {
        return;
    };
    if len == 0 {
        ui.status.set("当前映射模型没有目标可删除".into());
        return;
    }
    let cursor = crate::pages::chain_cursor(ui, &name).min(len - 1);
    let removed = ui.draft.with(|draft| {
        draft
            .config
            .mapped_models
            .get(&name)
            .and_then(|model| model.targets.get(cursor))
            .cloned()
    });
    ui.draft.update(|draft| {
        draft.checkpoint();
        if let Some(model) = draft.config.mapped_models.get_mut(&name)
            && cursor < model.targets.len()
        {
            model.targets.remove(cursor);
        }
        let next = cursor.min(len.saturating_sub(2));
        draft.chain_cursor.insert(name.clone(), next);
        draft.dirty = true;
    });
    ui.status.set(format!(
        "已从 {name} 删除目标 {}（按保存键写入配置）",
        removed
            .map(|target| format!("{} / {} ", target.provider, target.model))
            .unwrap_or_default(),
    ));
}

fn commit_target(ui: &Rc<Ui>, state: KitState) -> bool {
    let Some(context) = TARGET_CONTEXT.with(|slot| slot.borrow().clone()) else {
        return false;
    };
    let selected = match state.fields.first() {
        Some(KitField::Select { options, index, .. }) => {
            options.get(index.get()).cloned().unwrap_or_default()
        }
        _ => String::new(),
    };
    let Some((provider, model)) = selected.split_once(" / ") else {
        state.error.set("先选择一个供应商模型".into());
        return false;
    };
    let log_io_on_failure = matches!(
        state.fields.get(1),
        Some(KitField::Toggle { on, .. }) if on.get()
    );
    let target = mix_core::config::Target {
        provider: provider.to_string(),
        model: model.to_string(),
        log_io_on_failure,
    };
    let mut next_cursor = 0;
    ui.draft.update(|draft| {
        draft.checkpoint();
        if let Some(mapped) = draft.config.mapped_models.get_mut(&context.model) {
            match context.index {
                Some(index) if index < mapped.targets.len() => {
                    mapped.targets[index] = target;
                    next_cursor = index;
                }
                _ => {
                    mapped.targets.push(target);
                    next_cursor = mapped.targets.len().saturating_sub(1);
                }
            }
        }
        draft
            .chain_cursor
            .insert(context.model.clone(), next_cursor);
        draft.dirty = true;
    });
    close_form(ui);
    ui.status
        .set(format!("{} 目标已更新，按保存键写入配置", context.model));
    true
}

// --- Settings ---------------------------------------------------------------

/// Open the text form for the selected setting.
pub fn edit_setting(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Settings).min(SETTING_COUNT - 1);
    let row = SETTING_ROWS[index];
    SETTING_ROW.with(|slot| slot.set(index));
    set_kind(KitKind::Setting);
    let config = ui.draft.with(|draft| draft.config.clone());
    let value = row.value(&config);
    if row == crate::pages::settings::SettingRow::KeyPreset {
        let choice = signal(match config.keys.preset {
            mix_core::config::KeyPreset::Traditional => 0,
            mix_core::config::KeyPreset::Vim => 1,
        });
        ui.kit.set(Some(KitState {
            icon: None,
            title: row.label().into(),
            subtitle: format!("{} · {}", row.group(), row.help()),
            fields: vec![KitField::Select {
                label: "预设".into(),
                options: vec!["traditional（方向键）".into(), "vim（hjkl）".into()],
                index: choice,
            }],
            focus: signal(0),
            hint: format!(
                "Enter 打开选择 · ←→ 快速切换 · {} 保存 · Esc 取消",
                save_hint(ui)
            ),
            error: signal(String::new()),
        }));
        return;
    }
    ui.kit.set(Some(KitState {
        icon: None,
        title: row.label().into(),
        subtitle: format!("{} · {}", row.group(), row.help()),
        fields: vec![KitField::Text {
            label: row.label().into(),
            value: signal(value),
            placeholder: String::new(),
        }],
        focus: signal(0),
        hint: format!("Enter / {} 保存 · Esc 取消", save_hint(ui)),
        error: signal(String::new()),
    }));
}

fn commit_setting(ui: &Rc<Ui>, state: KitState) -> bool {
    let index = SETTING_ROW.with(|slot| slot.get()).min(SETTING_COUNT - 1);
    let row = SETTING_ROWS[index];
    let text_value = match state.fields.first() {
        Some(KitField::Select { index, .. }) => {
            if index.get() == 1 {
                "vim".to_string()
            } else {
                "traditional".to_string()
            }
        }
        Some(KitField::Text { value, .. }) => value.get(),
        _ => String::new(),
    };
    let mut config = ui.draft.with(|draft| draft.config.clone());
    if let Err(error) = row.apply(&mut config, &text_value) {
        state.error.set(error);
        return false;
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        draft.config = config;
        draft.dirty = true;
    });
    close_form(ui);
    ui.status
        .set(format!("{} 已修改，按保存键写入配置", row.label()));
    true
}

// --- Harness profiles -------------------------------------------------------

fn agent_roles(kind: mix_core::takeover::AgentKind) -> &'static [&'static str] {
    kind.roles()
}

fn status_index(status: mix_core::config::HarnessStatus) -> usize {
    match status {
        mix_core::config::HarnessStatus::Off => 0,
        mix_core::config::HarnessStatus::Http => 1,
        mix_core::config::HarnessStatus::Takeover => 2,
    }
}

fn status_from_index(index: usize) -> mix_core::config::HarnessStatus {
    match index {
        1 => mix_core::config::HarnessStatus::Http,
        2 => mix_core::config::HarnessStatus::Takeover,
        _ => mix_core::config::HarnessStatus::Off,
    }
}

/// Create a new named profile for one of the four harness kinds.
pub fn add_agent(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        return;
    }
    let config = ui.draft.with(|draft| draft.config.clone());
    let default_name = {
        let mut index = 1;
        loop {
            let name = format!("config{index}");
            if !agents::refs(&config).iter().any(|item| item.name == name) {
                break name;
            }
            index += 1;
        }
    };
    AGENT_ACTION.with(|slot| *slot.borrow_mut() = Some(AgentAction::New));
    set_kind(KitKind::Agent);
    ui.kit.set(Some(KitState {
        icon: None,
        title: "新增 Harness 配置".into(),
        subtitle: "同一个 Harness 可以有多套命名配置；配置名会进入 HTTP 路径".into(),
        fields: vec![
            KitField::Select {
                label: "Harness".into(),
                options: mix_core::takeover::AgentKind::all()
                    .map(|kind| kind.key().to_string())
                    .collect(),
                index: signal(0),
            },
            KitField::Text {
                label: "配置名（ASCII）".into(),
                value: signal(default_name),
                placeholder: "work".into(),
            },
        ],
        focus: signal(0),
        hint: format!(
            "Tab 切字段 · Enter 打开选择 · ←→ 快速切换 · {} 保存 · Esc 取消",
            save_hint(ui)
        ),
        error: signal(String::new()),
    }));
}

/// Edit the selected harness profile.
pub fn edit_agent(ui: &Rc<Ui>) {
    let Some((selected, agent)) = agents::selected(ui) else {
        ui.status.set("先按 a 新增一套 Harness 配置".into());
        return;
    };
    let config = ui.draft.with(|draft| draft.config.clone());
    let model_names: Vec<String> = config.mapped_models.keys().cloned().collect();
    AGENT_ACTION.with(|slot| *slot.borrow_mut() = Some(AgentAction::Edit(selected.clone())));
    set_kind(KitKind::Agent);
    let status_options = if selected.kind.supports_takeover() {
        vec!["关闭".into(), "仅提供 HTTP".into(), "接管".into()]
    } else {
        vec!["关闭".into(), "仅提供 HTTP".into()]
    };
    let named = agents::has_named_roles(selected.kind);
    let mut fields = vec![KitField::Select {
        label: "状态".into(),
        options: status_options,
        index: signal(status_index(agent.status)),
    }];
    if named {
        // Fixed, pre-defined role names: only the mapped model is chosen.
        for role in agent_roles(selected.kind) {
            let mut options = vec!["不映射".to_string()];
            options.extend(model_names.clone());
            let current = agent
                .roles
                .get(*role)
                .and_then(|model| model_names.iter().position(|name| name == model))
                .map(|index| index + 1)
                .unwrap_or(0);
            fields.push(KitField::Select {
                label: agents::role_label(role),
                options,
                index: signal(current),
            });
        }
    } else {
        let selected_models: std::collections::BTreeSet<String> =
            agent.mapped_models.iter().cloned().collect();
        fields.push(KitField::MultiSelect {
            label: "映射模型".into(),
            options: model_names.clone(),
            selected: signal(selected_models),
        });
    }
    ui.kit.set(Some(KitState {
        icon: Some(selected.kind),
        title: format!("编辑 Harness · {}", selected.name),
        subtitle: if named {
            "角色名由 Harness 预定义；为每个角色选择一个映射模型，不映射的角色不会暴露".into()
        } else {
            "关闭不提供 HTTP；仅 HTTP 只开放路径；接管同时覆盖 Harness 默认配置".into()
        },
        fields,
        focus: signal(0),
        hint: if named {
            format!(
                "Enter 打开选择 · ←→ 快速切换 · Tab 切字段 · {} 保存 · Esc 取消",
                save_hint(ui)
            )
        } else {
            format!(
                "Tab 切字段 · Enter / Space 选择映射模型 · ←→ 切换状态 · {} 保存 · Esc 取消",
                save_hint(ui)
            )
        },
        error: signal(String::new()),
    }));
}

fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn commit_agent(ui: &Rc<Ui>, state: KitState) -> bool {
    let Some(action) = AGENT_ACTION.with(|slot| slot.borrow().clone()) else {
        return false;
    };
    if matches!(action, AgentAction::New) {
        let kind = match state.fields.first() {
            Some(KitField::Select { options, index, .. }) => options
                .get(index.get())
                .and_then(|name| mix_core::takeover::AgentKind::from_key(name))
                .unwrap_or(mix_core::takeover::AgentKind::Codex),
            _ => mix_core::takeover::AgentKind::Codex,
        };
        let name = match state.fields.get(1) {
            Some(KitField::Text { value, .. }) => value.get().trim().to_string(),
            _ => String::new(),
        };
        if !valid_profile_name(&name) {
            state
                .error
                .set("配置名只能包含 ASCII 字母、数字、-、_、.".into());
            return false;
        }
        let duplicate = ui
            .draft
            .with(|draft| agents::profile(&draft.config, kind, &name).is_some());
        if duplicate {
            state
                .error
                .set(format!("{} 配置 {name} 已存在", kind.key()));
            return false;
        }
        ui.draft.update(|draft| {
            draft.checkpoint();
            agents::configs_mut(kind, &mut draft.config).configs.push(
                mix_core::config::AgentConfig {
                    name: name.clone(),
                    status: mix_core::config::HarnessStatus::Off,
                    ..Default::default()
                },
            );
            draft.dirty = true;
        });
        let index = ui.draft.with(|draft| {
            agents::refs(&draft.config)
                .iter()
                .position(|item| item.kind == kind && item.name == name)
        });
        if let Some(index) = index {
            ui.select(Page::Agents, index);
        }
        close_form(ui);
        ui.status
            .set(format!("已新增 {}/{}，按 Space 设置状态", kind.key(), name));
        return true;
    }

    let AgentAction::Edit(selected) = action else {
        return false;
    };
    let status = match state.fields.first() {
        Some(KitField::Select { index, .. }) => status_from_index(index.get()),
        _ => mix_core::config::HarnessStatus::Off,
    };
    let model_names: Vec<String> = ui
        .draft
        .with(|draft| draft.config.mapped_models.keys().cloned().collect());
    let models: Vec<String>;
    let mut roles = std::collections::BTreeMap::new();
    if agents::has_named_roles(selected.kind) {
        // Role names are fixed; the exposed list is derived from the
        // selected mapped models so it can never drift from the roles.
        for (position, role) in agent_roles(selected.kind).iter().enumerate() {
            if let Some(KitField::Select { options, index, .. }) = state.fields.get(1 + position)
                && index.get() > 0
                && let Some(model) = options.get(index.get())
            {
                roles.insert((*role).to_string(), model.clone());
            }
        }
        let referenced: std::collections::BTreeSet<&String> = roles.values().collect();
        models = model_names
            .into_iter()
            .filter(|name| referenced.contains(name))
            .collect();
    } else {
        let chosen = state
            .fields
            .iter()
            .find_map(|field| match field {
                KitField::MultiSelect { selected, .. } => Some(selected.get()),
                _ => None,
            })
            .unwrap_or_default();
        models = model_names
            .into_iter()
            .filter(|name| chosen.contains(name))
            .collect();
        if !models.is_empty() && selected.kind.roles().contains(&"default") {
            let existing = ui.draft.with(|draft| {
                agents::profile(&draft.config, selected.kind, &selected.name)
                    .and_then(|profile| profile.roles.get("default").cloned())
            });
            let default = existing
                .filter(|model| models.contains(model))
                .unwrap_or_else(|| models[0].clone());
            roles.insert("default".to_string(), default);
        }
    }
    let previous = ui
        .draft
        .with(|draft| {
            agents::profile(&draft.config, selected.kind, &selected.name)
                .map(|profile| profile.status)
        })
        .unwrap_or(mix_core::config::HarnessStatus::Off);
    let mut config = ui.draft.with(|draft| draft.config.clone());
    if status == mix_core::config::HarnessStatus::Takeover {
        for profile in &mut agents::configs_mut(selected.kind, &mut config).configs {
            if profile.name != selected.name
                && profile.status == mix_core::config::HarnessStatus::Takeover
            {
                profile.status = mix_core::config::HarnessStatus::Http;
            }
        }
    }
    if let Some(profile) = agents::profile_mut(&mut config, selected.kind, &selected.name) {
        profile.status = status;
        profile.mapped_models = models;
        profile.roles = roles;
    }
    if let Some(error) = config.validate().into_iter().next() {
        ui.status.set(format!(
            "无法保存 {}/{}: {} — {}",
            selected.kind.key(),
            selected.name,
            error.field,
            error.message
        ));
        return false;
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        draft.config = config.clone();
        draft.dirty = true;
    });
    crate::pages::save(ui);
    let paths = mix_core::takeover::TakeoverPaths::system();
    let result = if status == mix_core::config::HarnessStatus::Takeover {
        mix_core::takeover::apply(&paths, &config, selected.kind)
    } else if previous == mix_core::config::HarnessStatus::Takeover {
        mix_core::takeover::revert(&paths, selected.kind)
    } else {
        Ok(())
    };
    if let Err(error) = result {
        ui.status.set(format!(
            "{}/{} 已保存，但接管操作失败: {error}",
            selected.kind.key(),
            selected.name
        ));
    } else {
        crate::pages::refresh_takeover(ui);
        ui.status.set(format!(
            "{}/{}: {}",
            selected.kind.key(),
            selected.name,
            status.label()
        ));
    }
    close_form(ui);
    true
}

// --- Driving the open form --------------------------------------------------

fn close_form(ui: &Rc<Ui>) {
    ui.chooser.set(None);
    ui.kit.set(None);
}

/// Commit the open form into the draft. Returns true when the form closed.
pub fn commit(ui: &Rc<Ui>) -> bool {
    // The chooser owns the keys while open; Enter confirms it instead.
    if ui.chooser.get().is_some() {
        return false;
    }
    let Some(state) = ui.kit.get() else {
        return false;
    };
    match KIT_KIND.with(|slot| slot.get()) {
        KitKind::Provider => commit_provider(ui, state),
        KitKind::Setting => commit_setting(ui, state),
        KitKind::Agent => commit_agent(ui, state),
        KitKind::Model => commit_model(ui, state),
        KitKind::Target => commit_target(ui, state),
    }
}

/// Enter in an open form: confirm the chooser, open it for a select field,
/// or commit the form.
pub fn enter_focused(ui: &Rc<Ui>) -> bool {
    if ui.chooser.get().is_some() {
        return kit::chooser_confirm(ui);
    }
    let Some(state) = ui.kit.get() else {
        return false;
    };
    let focus = state.focus.get();
    if matches!(
        state.fields.get(focus),
        Some(KitField::Select { .. } | KitField::MultiSelect { .. })
    ) {
        kit::open_chooser(ui, focus);
        return false;
    }
    commit(ui)
}

/// Leave the open modal without saving.
pub fn cancel(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        if ui.chooser.get().is_some() {
            kit::chooser_cancel(ui);
            return;
        }
        close_form(ui);
        ui.status.set("已取消编辑".into());
        return;
    }
    if ui.detail.with(|detail| detail.is_some()) {
        ui.detail.set(None);
        ui.pane.set(Pane::List);
    }
}

/// Tab / Shift+Tab: move focus by `delta`, wrapping around the form.
pub fn next_field(ui: &Rc<Ui>, delta: isize) {
    if ui.chooser.get().is_some() {
        return;
    }
    let Some(state) = ui.kit.get() else {
        return;
    };
    let count = state.fields.len().max(1) as isize;
    state
        .focus
        .update(|focus| *focus = (*focus as isize + delta).rem_euclid(count) as usize);
    ui.status.set(format!(
        "表单焦点：{} / {}",
        state.focus.get() + 1,
        state.fields.len().max(1)
    ));
}

/// ↑/↓ in a form: move the chooser highlight while it is open, otherwise
/// move focus between rows.
pub fn move_focus(ui: &Rc<Ui>, delta: isize) {
    if ui.chooser.get().is_some() {
        kit::chooser_move(ui, delta);
        return;
    }
    let Some(state) = ui.kit.get() else {
        return;
    };
    let count = state.fields.len().max(1) as isize;
    let focus = state.focus.get();
    let next = (focus as isize + delta).clamp(0, count - 1) as usize;
    state.focus.set(next);
}

/// Home/End in a form: jump to the first or last field.
pub fn jump_focus(ui: &Rc<Ui>, first: bool) {
    if ui.chooser.get().is_some() {
        kit::chooser_jump(ui, first);
        return;
    }
    let Some(state) = ui.kit.get() else {
        return;
    };
    let count = state.fields.len();
    state
        .focus
        .set(if first { 0 } else { count.saturating_sub(1) });
}

/// ←/→ on a selector row: cycle its choice.
pub fn cycle_choice(ui: &Rc<Ui>, delta: isize) {
    if ui.chooser.get().is_some() {
        return;
    }
    let Some(state) = ui.kit.get() else {
        return;
    };
    let focus = state.focus.get();
    if let Some(KitField::Select { options, index, .. }) = state.fields.get(focus)
        && !options.is_empty()
    {
        let last = options.len().saturating_sub(1) as isize;
        index.update(|current| *current = ((*current as isize + delta).clamp(0, last)) as usize);
        if let Some(option) = options.get(index.get()) {
            ui.status.set(format!("已选择：{option}"));
        }
    }
}

/// Space on a toggle row: flip it; on a multi-select chooser, toggle the
/// highlighted option; on select controls, open the chooser.
pub fn toggle_focused(ui: &Rc<Ui>) {
    if let Some(chooser) = ui.chooser.get() {
        if matches!(chooser.value, kit::ChooserValue::Multi { .. }) {
            kit::chooser_toggle(ui);
        } else {
            kit::chooser_confirm(ui);
        }
        return;
    }
    let Some(state) = ui.kit.get() else {
        return;
    };
    let focus = state.focus.get();
    match state.fields.get(focus) {
        Some(KitField::Toggle { on, .. }) => on.update(|value| *value = !*value),
        Some(KitField::Select { .. } | KitField::MultiSelect { .. }) => {
            kit::open_chooser(ui, focus)
        }
        _ => {}
    }
}
