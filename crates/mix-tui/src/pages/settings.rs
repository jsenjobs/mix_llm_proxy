//! Settings: a selectable list of editable values — listener, timeouts,
//! circuit breaker, key preset, retention. The right panel explains the
//! selected row; Enter opens it in the shared modal editor.

use nsh_core::prelude::*;

use crate::app::{Page, Pane, state};
use crate::components::{self, RowSelection, Tone, badge, key_value, list_row};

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
    /// The section this setting belongs to.
    pub fn group(self) -> &'static str {
        match self {
            SettingRow::Listen
            | SettingRow::FirstByteTimeout
            | SettingRow::IdleTimeout
            | SettingRow::NonStreamTimeout => "服务",
            SettingRow::MaxAttempts
            | SettingRow::FailureThreshold
            | SettingRow::ErrorRate
            | SettingRow::Cooldown => "故障转移",
            SettingRow::KeyPreset => "界面",
            SettingRow::LogRetention => "日志",
        }
    }

    pub fn label(self) -> &'static str {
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

    pub fn help(self) -> &'static str {
        match self {
            SettingRow::Listen => "HTTP 服务的地址，例如 127.0.0.1:15722；改端口后保存，重启生效",
            SettingRow::FirstByteTimeout => "上游迟迟不返回第一个数据块时放弃（毫秒）",
            SettingRow::IdleTimeout => "流式传输中两个数据块之间的最长间隔（毫秒）",
            SettingRow::NonStreamTimeout => "非流式请求的整体超时（毫秒）",
            SettingRow::MaxAttempts => "一次请求最多尝试几个供应商目标（0：整条链路都试）",
            SettingRow::FailureThreshold => "连续失败多少次后暂时熔断该供应商",
            SettingRow::ErrorRate => "统计窗口内错误率超过它时熔断（0–1）",
            SettingRow::Cooldown => "熔断后多久再试一次（秒）",
            SettingRow::KeyPreset => "traditional 用方向键，vim 用 hjkl",
            SettingRow::LogRetention => "超过天数的请求日志会在启动时清理（0：永不清理）",
        }
    }

    /// The current value as an editable string.
    pub fn value(self, config: &mix_core::config::Config) -> String {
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
    pub fn apply(self, config: &mut mix_core::config::Config, text: &str) -> Result<(), String> {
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

pub fn settings_page() -> impl IntoElement {
    let ui = state();
    let selected = ui.selected;
    let draft = ui.draft;
    let page = ui.page;
    let rows_rows = ui.list_rows;
    let list_focused = ui.list_focused();
    view()
        .flex_1()
        .flex_row()
        .gap_2()
        .min_h(px(0.0))
        .child(
            view()
                .w(px(330.0))
                .flex_col()
                .min_h(px(0.0))
                .child(components::panel(
                    "设置",
                    list_focused,
                    dynamic(move || {
                        let count = ROWS.len();
                        let dirty = draft.with(|draft| draft.dirty);
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(badge(format!("{count} 项"), Tone::Muted))
                            .child(dynamic(move || {
                                if dirty {
                                    badge("未保存".into(), Tone::Warn).into_element()
                                } else {
                                    view().into_element()
                                }
                            }))
                            .into_element()
                    }),
                    components::list_body(rows_rows, dynamic(move || rows_view(ui.clone()))),
                )),
        )
        .child(
            view()
                .flex_1()
                .flex_col()
                .min_h(px(0.0))
                .child(settings_detail(page, selected, draft)),
        )
}

#[allow(clippy::needless_range_loop)]
fn rows_view(ui: std::rc::Rc<crate::app::Ui>) -> impl IntoElement {
    let draft = ui.draft;
    let selected = ui.selected;
    let rows_rows = ui.list_rows;
    let config = draft.with(|draft| draft.config.clone());
    let selected = selected.get().get(&Page::Settings).copied().unwrap_or(0);
    let pane = ui.pane;
    let rows = rows_rows.get().max(1);
    let (start, end) = components::window(ROWS.len(), selected, rows);
    let mut list = view().flex_col();
    for index in start..end {
        let row = ROWS[index];
        let is_selected = index == selected;
        let value = row.value(&config);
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
                    .gap_2()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        text(row.label().to_string())
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(
                        text(value)
                            .text_size(px(12.0))
                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                            .text_color(nsh_base::theme().primary),
                    ),
            )
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Left) {
                    pane.set(Pane::List);
                    selection.update(|map| {
                        map.insert(Page::Settings, index);
                    });
                }
            })
            .focusable(false),
        );
    }
    list
}

fn settings_detail(
    page: Signal<Page>,
    selected: Signal<std::collections::BTreeMap<Page, usize>>,
    draft: Signal<crate::app::ConfigDraft>,
) -> impl IntoElement {
    dynamic(move || {
        let _ = page.get();
        let config = draft.with(|draft| draft.config.clone());
        let index = selected.get().get(&Page::Settings).copied().unwrap_or(0);
        let row = ROWS[index.min(ROW_COUNT - 1)];
        components::panel(
            format!("{} · {}", row.group(), "说明"),
            false,
            badge(row.label().to_string(), Tone::Accent),
            view()
                .flex_col()
                .gap_2()
                .child(key_value("当前值", text(row.value(&config)).text_size(px(13.0)).text_color(nsh_base::theme().primary)))
                .child(
                    text(row.help().to_string())
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    text(format!(
                        "对外协议：messages · responses · chat    供应商 {}    暴露模型 {}    今日日志由 SQLite 保存",
                        config.providers.len(),
                        mix_core::route::exposed_models(&config).len()
                    ))
                    .text_size(px(11.0))
                    .text_color(nsh_base::theme().muted_foreground),
                ),
        )
    })
}
