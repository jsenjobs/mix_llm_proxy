//! Providers: live health and usage in the list, inline editing of name / base / key.

use nsh_core::element::{input, Input};
use nsh_core::prelude::*;

use crate::app::{EditorField, state};

pub fn providers_page() -> impl IntoElement {
    let ui = state();
    let draft = ui.draft;
    let selected = ui.selected;
    let probe_cache = ui.probe_cache;
    let health = ui.health;
    let editor = ui.editor;
    let status = ui.status;
    let editor_field = ui.editor_field;

    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                let cache = probe_cache.get();
                let health = health.get();
                let rows: Vec<String> = draft.with(|d| {
                    let index = selected
                        .get()
                        .get(&crate::app::Page::Providers)
                        .copied()
                        .unwrap_or(0);
                    d.config
                        .providers
                        .iter()
                        .enumerate()
                        .map(|(i, (name, provider))| {
                            let key_hint = if provider.api_key.is_empty() {
                                "未设 key".to_string()
                            } else {
                                format!("key …{}", tail(&provider.api_key, 4))
                            };
                            let protocols = cache
                                .get(name)
                                .map(|report| {
                                    report
                                        .protocols
                                        .iter()
                                        .map(|p| p.key())
                                        .collect::<Vec<_>>()
                                        .join(",")
                                })
                                .unwrap_or_else(|| "未探测".into());
                            let usage = cache
                                .get(name)
                                .and_then(|report| report.usage.as_ref())
                                .map(|usage| usage.lines.join(" · "))
                                .unwrap_or_else(|| "无用量接口".into());
                            let state_text =
                                health.get(name).cloned().unwrap_or_else(|| "正常".into());
                            let marker = if i == index { "›" } else { " " };
                            format!(
                                "{marker} {name}  [{protocols}]  {key_hint}\n    {}\n    状态 {state_text} · 用量 {usage}",
                                provider.base_url
                            )
                        })
                        .collect()
                });
                if rows.is_empty() {
                    return "还没有供应商。按新增键添加，编辑键修改。".to_string();
                }
                rows.join("\n")
            })
            .text_size(px(13.0)),
        )
        .child(dynamic(move || match editor.get() {
            Some(current) => {
                let field_signals = [
                    (EditorField::Name, "名称", current.name_value),
                    (EditorField::BaseUrl, "Base URL", current.base_value),
                    (EditorField::ApiKey, "API Key", current.key_value),
                ];
                let mut panel = view().flex_col().gap_1().child(
                    text(format!("编辑 {}", current.name))
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                );
                for (kind, label, value) in field_signals {
                    panel = panel.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(label.to_string())
                                    .text_size(px(12.0))
                                    .text_color(move || {
                                        if editor_field.get() == kind {
                                            nsh_base::theme().primary
                                        } else {
                                            nsh_base::theme().muted_foreground
                                        }
                                    }),
                            )
                            .child(
                                input().flex_1().value(move || value.get()).on_change(
                                    move |text: &str| value.set(text.to_owned()),
                                ),
                            ),
                    );
                }
                panel
                    .child(
                        text("Tab 切换 · Enter 保存 · Esc 取消")
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .into_element()
            }
            None => view().into_element(),
        }))
        .child(
            text(move || status.get())
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

fn tail(text: &str, count: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(count);
    chars[start..].iter().collect()
}
