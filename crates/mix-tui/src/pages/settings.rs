//! Settings: a selectable list of editable values — listener, timeouts,
//! circuit breaker, key preset, retention. Every row edits in place and
//! saves with the save key, like the provider page.

use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::app::{BadgeTone, badge, state};

/// The editable settings, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingRow {
    Listen,
    FirstByteTimeout,
    IdleTimeout,
    NonStreamTimeout,
    MaxAttempts,
    FailureThreshold,
    ErrorRate,
    Cooldown,
    KeyPreset,
    LogRetention,
}

pub const ROWS: [SettingRow; 10] = [
    SettingRow::Listen,
    SettingRow::FirstByteTimeout,
    SettingRow::IdleTimeout,
    SettingRow::NonStreamTimeout,
    SettingRow::MaxAttempts,
    SettingRow::FailureThreshold,
    SettingRow::ErrorRate,
    SettingRow::Cooldown,
    SettingRow::KeyPreset,
    SettingRow::LogRetention,
];

pub const ROW_COUNT: usize = ROWS.len();

impl SettingRow {
    fn label(self) -> &'static str {
        match self {
            SettingRow::Listen => "监听地址",
            SettingRow::FirstByteTimeout => "流式首字节超时",
            SettingRow::IdleTimeout => "流式空闲超时",
            SettingRow::NonStreamTimeout => "非流式超时",
            SettingRow::MaxAttempts => "最多尝试次数",
            SettingRow::FailureThreshold => "熔断：连续失败次数",
            SettingRow::ErrorRate => "熔断：错误率",
            SettingRow::Cooldown => "熔断：冷却秒数",
            SettingRow::KeyPreset => "按键预设",
            SettingRow::LogRetention => "日志保留天数",
        }
    }

    fn help(self) -> &'static str {
        match self {
            SettingRow::Listen => "HTTP 服务的地址，例如 127.0.0.1:15722；改端口后保存，重启生效",
            SettingRow::FirstByteTimeout => "上游迟迟不返回第一个数据块时放弃（毫秒）",
            SettingRow::IdleTimeout => "流式传输中两个数据块之间的最长间隔（毫秒）",
            SettingRow::NonStreamTimeout => "非流式请求的整体超时（毫秒）",
            SettingRow::MaxAttempts => "一次请求最多尝试几个供应商目标（0：整条链路都试）",
            SettingRow::FailureThreshold => "连续失败多少次后暂时熔断该供应商",
            SettingRow::ErrorRate => "统计窗口内错误率超过它时熔断（0–1）",
            SettingRow::Cooldown => "熔断后多久再试一次（秒）",
            SettingRow::KeyPreset => "traditional 或 vim",
            SettingRow::LogRetention => "超过天数的请求日志会在启动时清理（0：永不清理）",
        }
    }

    /// The current value as an editable string.
    fn value(self, config: &mix_core::config::Config) -> String {
        match self {
            SettingRow::Listen => config.server.listen.clone(),
            SettingRow::FirstByteTimeout => config.server.stream_first_byte_timeout_ms.to_string(),
            SettingRow::IdleTimeout => config.server.stream_idle_timeout_ms.to_string(),
            SettingRow::NonStreamTimeout => config.server.non_stream_timeout_ms.to_string(),
            SettingRow::MaxAttempts => config.failover.max_attempts.to_string(),
            SettingRow::FailureThreshold => config.failover.circuit_failure_threshold.to_string(),
            SettingRow::ErrorRate => format!("{:.2}", config.failover.circuit_error_rate),
            SettingRow::Cooldown => config.failover.circuit_cooldown_secs.to_string(),
            SettingRow::KeyPreset => match config.keys.preset {
                mix_core::config::KeyPreset::Traditional => "traditional".into(),
                mix_core::config::KeyPreset::Vim => "vim".into(),
            },
            SettingRow::LogRetention => config.server.log_retention_days.to_string(),
        }
    }

    /// Parse `text` into the config, or the message to show on failure.
    fn apply(self, config: &mut mix_core::config::Config, text: &str) -> Result<(), String> {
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
        match self {
            SettingRow::Listen => {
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
            SettingRow::FirstByteTimeout => config.server.stream_first_byte_timeout_ms = number(1)?,
            SettingRow::IdleTimeout => config.server.stream_idle_timeout_ms = number(1)?,
            SettingRow::NonStreamTimeout => config.server.non_stream_timeout_ms = number(1)?,
            SettingRow::MaxAttempts => config.failover.max_attempts = number(0)? as usize,
            SettingRow::FailureThreshold => {
                config.failover.circuit_failure_threshold = number(1)? as u32
            }
            SettingRow::ErrorRate => {
                let value: f64 = text
                    .parse()
                    .map_err(|_| "错误率需要是 0 到 1 之间的小数".to_string())?;
                if !(0.0..=1.0).contains(&value) {
                    return Err("错误率需要是 0 到 1 之间的小数".into());
                }
                config.failover.circuit_error_rate = value;
            }
            SettingRow::Cooldown => config.failover.circuit_cooldown_secs = number(0)?,
            SettingRow::KeyPreset => {
                config.keys.preset = match text.to_ascii_lowercase().as_str() {
                    "traditional" | "传统" => mix_core::config::KeyPreset::Traditional,
                    "vim" => mix_core::config::KeyPreset::Vim,
                    _ => return Err("按键预设只能是 traditional 或 vim".into()),
                }
            }
            SettingRow::LogRetention => config.server.log_retention_days = number(0)?,
        }
        Ok(())
    }
}

/// Open the selected row for editing.
pub fn edit_selected(ui: &std::rc::Rc<crate::app::Ui>) {
    if ui.setting_editor.with(|editor| editor.is_some()) {
        commit_editor(ui);
        return;
    }
    let index = ui
        .selected_index(crate::app::Page::Settings)
        .min(ROW_COUNT - 1);
    let row = ROWS[index];
    let value = row.value(&ui.draft.with(|draft| draft.config.clone()));
    ui.setting_editor.set(Some((index, signal(value))));
    ui.status
        .set(format!("编辑 {}：Enter 保存到草稿，Esc 取消", row.label()));
}

/// Write the settings editor back into the draft.
pub fn commit_editor(ui: &std::rc::Rc<crate::app::Ui>) {
    let Some((index, value)) = ui.setting_editor.get() else {
        return;
    };
    let text = value.get();
    let row = ROWS[index.min(ROW_COUNT - 1)];
    let mut config = ui.draft.with(|draft| draft.config.clone());
    match row.apply(&mut config, &text) {
        Ok(()) => {
            ui.draft.update(|draft| {
                draft.config = config;
                draft.dirty = true;
            });
            ui.setting_editor.set(None);
            ui.status
                .set(format!("{} 已修改，按保存键写入配置", row.label()));
        }
        Err(error) => ui.status.set(format!("{}：{error}", row.label())),
    }
}

pub fn settings_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let setting_editor = ui.setting_editor;
    let page = ui.page;
    let selection = selected;
    view()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("设置")
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().foreground),
                )
                .child(
                    text(move || {
                        if draft.with(|d| d.dirty) {
                            "有未保存的修改"
                        } else {
                            "全部已保存"
                        }
                        .to_string()
                    })
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    text("↑↓ 选择 · Enter 编辑 · s 保存")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let config = draft.with(|d| d.config.clone());
            let index = selected.get().get(&page.get()).copied().unwrap_or(0);
            let editing = setting_editor.get();
            let mut list = view().flex_col().gap_1();
            for (i, row) in ROWS.iter().enumerate() {
                let is_selected = i == index;
                let mut card = view()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .bg(move || {
                        if is_selected {
                            nsh_base::theme().accent
                        } else {
                            nsh_base::theme().card
                        }
                    })
                    .border_1()
                    .border_color(move || {
                        if is_selected {
                            nsh_base::theme().ring
                        } else {
                            nsh_base::theme().border
                        }
                    })
                    .on_press(move || {
                        selection.update(|map| {
                            map.insert(crate::app::Page::Settings, i);
                        });
                    })
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(row.label())
                                    .text_size(px(14.0))
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(view().flex_1())
                            .child(match editing {
                                Some((editing_index, _)) if editing_index == i => {
                                    badge("编辑中".to_string(), BadgeTone::Good).into_element()
                                }
                                _ => text(row.value(&config))
                                    .text_size(px(14.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().primary)
                                    .into_element(),
                            }),
                    )
                    .child(
                        text(row.help())
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    );
                if let Some((editing_index, value)) = editing
                    && editing_index == i
                {
                    card = card.child(
                        input()
                            .py_1()
                            .px_2()
                            .rounded(px(6.0))
                            .bg(nsh_base::theme().background)
                            .auto_focus(true)
                            .value(move || value.get())
                            .on_change(move |text: &str| value.set(text.to_owned())),
                    );
                }
                list = list.child(card);
            }
            list.into_element()
        }))
        .child(
            text(move || {
                let config = draft.with(|d| d.config.clone());
                format!(
                    "对外协议：messages · responses · chat    ·    供应商 {}    ·    暴露模型 {}",
                    config.providers.len(),
                    mix_core::route::exposed_models(&config).len()
                )
            })
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}
