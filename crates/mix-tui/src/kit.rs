//! The modal editor kit: a scrim, a centered card, form fields, a list
//! selector and a footer hint. Every editor in the app is one of these.

use std::collections::BTreeSet;

use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::app::state;

/// One form row of a modal.
#[derive(Clone, PartialEq)]
pub enum KitField {
    /// A single-line text input.
    Text {
        label: String,
        value: Signal<String>,
        placeholder: String,
    },
    /// A collapsed select control that expands into a scrollable menu while focused.
    Select {
        label: String,
        options: Vec<String>,
        index: Signal<usize>,
    },
    /// A two-state switch: the rows after it run while it is on.
    Toggle { label: String, on: Signal<bool> },
    /// A multi-select control: the form shows only the chosen options;
    /// Enter/Space opens a separate checklist chooser over every option.
    MultiSelect {
        label: String,
        options: Vec<String>,
        selected: Signal<BTreeSet<String>>,
    },
}

/// The open editor: a title, a subtitle and its fields.
#[derive(Clone, PartialEq)]
pub struct KitState {
    pub icon: Option<mix_core::takeover::AgentKind>,
    pub title: String,
    pub subtitle: String,
    pub fields: Vec<KitField>,
    /// The keyboard-focused field. Text fields mount with `auto_focus`.
    pub focus: Signal<usize>,
    /// What the footer says about the keys (e.g. "Enter 保存 · Esc 取消").
    pub hint: String,
    /// Shown in red above the footer when the last commit failed.
    pub error: Signal<String>,
}

/// The shared scrim + card frame. `body` fills the card under the title.
pub fn modal(
    icon: Option<mix_core::takeover::AgentKind>,
    title: String,
    subtitle: String,
    width: f32,
    body: impl IntoElement,
) -> impl IntoElement {
    // A `dialog` is nsh's modal layer: the TUI mounts it over the whole
    // surface (a plain absolute view is laid out in the page column).
    let theme = nsh_base::theme();
    let heading = view().flex_row().items_center().gap_2();
    let heading = match icon {
        Some(kind) => heading.child(crate::logos::harness_logo(
            kind,
            16.0,
            nsh_base::theme().foreground,
        )),
        None => heading,
    };
    nsh_core::element::modal().child(
        view()
            .flex_1()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(width))
                    .flex_col()
                    .p_4()
                    .gap_3()
                    .rounded(px(12.0))
                    .bg(theme.card)
                    .border_1()
                    .border_color(nsh_base::theme().ring)
                    .child(
                        view()
                            .flex_col()
                            .gap_1()
                            .child(heading.child(
                                text(title)
                                    .text_size(px(15.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            ))
                            .child(
                                text(subtitle)
                                    .text_size(px(12.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            ),
                    )
                    .child(body)
                    .child(ModalTabKeys::element(())),
            ),
    )
}

/// Modal fields bind Tab themselves. This owner mounts after the fields, so
/// its binding is the active one while the dialog is open, and it passes Tab
/// through to the platform after moving the form focus signal.
#[component]
fn ModalTabKeys() -> impl IntoElement {
    let ui = state();
    for (key, delta) in [("tab", 1isize), ("shift+tab", -1isize)] {
        let ui = ui.clone();
        on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                pass_through: true,
                ..Default::default()
            },
            move |_| crate::pages::modals::next_field(&ui, delta),
        );
    }
    let close = ui.clone();
    on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| crate::pages::cancel_editor(&close),
    );
    view()
}

/// A form row: a caption, then the control.
pub fn field_row(label: String, focused: bool, control: impl IntoElement) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .child(
            text(label)
                .text_size(px(12.0))
                .font_weight(nsh_core::element::FontWeight::MEDIUM)
                .text_color(move || {
                    if focused {
                        nsh_base::theme().primary
                    } else {
                        nsh_base::theme().muted_foreground
                    }
                }),
        )
        .child(control)
}

/// A styled text input bound to `value`.
pub fn text_input(
    value: Signal<String>,
    focused: bool,
    placeholder: String,
    reference: ElementRef,
) -> impl IntoElement {
    input()
        .py_1()
        .px_2()
        .rounded(px(6.0))
        .bg(nsh_base::theme().background)
        .border_1()
        .border_color(move || {
            if focused {
                nsh_base::theme().ring
            } else {
                nsh_base::theme().border
            }
        })
        .element_ref(&reference)
        .placeholder(placeholder)
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
}

/// A compact selector. Only the current value is shown in the form; focusing
/// it never changes the layout. Enter/Space or a click opens the dedicated
/// chooser modal.
pub fn selector(
    options: Vec<String>,
    index: Signal<usize>,
    focused: bool,
    reference: ElementRef,
    field_index: usize,
    focus: Signal<usize>,
) -> impl IntoElement {
    let count = options.len();
    let selected = index.get().min(count.saturating_sub(1));
    let selected_label = options.get(selected).cloned().unwrap_or_else(|| "—".into());
    let position = if count == 0 {
        "0 / 0".into()
    } else {
        format!("{} / {}", selected + 1, count)
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .bg(nsh_base::theme().background)
        .border_1()
        .border_color(if focused {
            nsh_base::theme().primary
        } else {
            nsh_base::theme().border
        })
        .focusable(true)
        .element_ref(&reference)
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Left) {
                let ui = state();
                open_chooser(&ui, field_index);
                focus.set(field_index);
            }
        })
        .child(
            text(selected_label)
                .truncate()
                .flex_grow(1.0)
                .min_w(px(0.0))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().foreground),
        )
        .child(
            text(format!("{position} ▾"))
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(nsh_base::theme().foreground),
        )
}

/// A multi-select control: a focusable "choose" row plus the selected
/// values laid out flat below it. Unselected values stay hidden until the
/// chooser opens.
pub fn multi_selector(
    options: Vec<String>,
    selected: Signal<BTreeSet<String>>,
    focused: bool,
    reference: ElementRef,
    field_index: usize,
    focus: Signal<usize>,
) -> impl IntoElement {
    let total = options.len();
    let options_for_count = options.clone();
    let options_for_chips = options;
    let control = view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .bg(nsh_base::theme().background)
        .border_1()
        .border_color(if focused {
            nsh_base::theme().primary
        } else {
            nsh_base::theme().border
        })
        .focusable(true)
        .element_ref(&reference)
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Left) {
                let ui = state();
                open_chooser(&ui, field_index);
                focus.set(field_index);
            }
        })
        .child(
            text("选择映射模型")
                .truncate()
                .flex_grow(1.0)
                .min_w(px(0.0))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().foreground),
        )
        .child(
            text(move || {
                let chosen = selected.get();
                let count = options_for_count
                    .iter()
                    .filter(|option| chosen.contains(*option))
                    .count();
                if total == 0 {
                    "0 个可选".into()
                } else {
                    format!("已选 {count} / {total} ▾")
                }
            })
            .flex_shrink_0()
            .text_size(px(11.0))
            .text_color(nsh_base::theme().foreground),
        );
    let chips = dynamic(move || {
        let chosen = selected.get();
        let shown: Vec<&String> = options_for_chips
            .iter()
            .filter(|option| chosen.contains(*option))
            .collect();
        if shown.is_empty() {
            return text("未选择映射模型")
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground)
                .into_element();
        }
        let mut row = view().flex_row().flex_wrap().gap_2().px_1();
        for model in shown {
            row = row.child(
                text(format!("● {model}"))
                    .text_size(px(11.0))
                    .text_color(nsh_base::theme().primary),
            );
        }
        row.into_element()
    });
    view().flex_col().gap_1().child(control).child(chips)
}

/// The open option chooser, rendered as its own modal above the form.
#[derive(Clone, PartialEq)]
pub enum ChooserValue {
    Single(Signal<usize>),
    Multi {
        target: Signal<BTreeSet<String>>,
        pending: Signal<BTreeSet<String>>,
    },
}

#[derive(Clone, PartialEq)]
pub struct ChooserState {
    pub label: String,
    pub options: Vec<String>,
    pub field: usize,
    pub value: ChooserValue,
    pub filter: Signal<String>,
    pub highlight: Signal<usize>,
}

fn filtered_indices(options: &[String], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    options
        .iter()
        .enumerate()
        .filter(|(_, option)| needle.is_empty() || option.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect()
}

/// Open the chooser for `field` of the current form.
pub fn open_chooser(ui: &std::rc::Rc<crate::app::Ui>, field: usize) {
    let Some(state) = ui.kit.get() else {
        return;
    };
    let Some(kit_field) = state.fields.get(field) else {
        return;
    };
    match kit_field {
        KitField::Select {
            label,
            options,
            index,
        } => {
            if options.is_empty() {
                return;
            }
            let selected = index.get().min(options.len() - 1);
            ui.chooser.set(Some(ChooserState {
                label: label.clone(),
                options: options.clone(),
                field,
                value: ChooserValue::Single(*index),
                filter: signal(String::new()),
                highlight: signal(selected),
            }));
            ui.status.set(format!(
                "选择 {label}：输入关键字过滤 · ↑↓ 移动 · Enter 确认 · Esc 取消"
            ));
        }
        KitField::MultiSelect {
            label,
            options,
            selected,
        } => {
            if options.is_empty() {
                ui.status.set("还没有可选的映射模型：先在映射模型页新增".into());
                return;
            }
            let pending_value = selected.get();
            let highlight = options
                .iter()
                .position(|option| pending_value.contains(option))
                .unwrap_or(0);
            ui.chooser.set(Some(ChooserState {
                label: label.clone(),
                options: options.clone(),
                field,
                value: ChooserValue::Multi {
                    target: *selected,
                    pending: signal(pending_value),
                },
                filter: signal(String::new()),
                highlight: signal(highlight),
            }));
            ui.status.set(format!(
                "选择 {label}：输入关键字过滤 · ↑↓ 移动 · Space 勾选/取消 · Enter 确认 · Esc 取消"
            ));
        }
        _ => {}
    }
}

/// Move the chooser highlight by `delta` within the filtered options.
pub fn chooser_move(ui: &std::rc::Rc<crate::app::Ui>, delta: isize) {
    let Some(chooser) = ui.chooser.get() else {
        return;
    };
    let filtered = filtered_indices(&chooser.options, &chooser.filter.get());
    if filtered.is_empty() {
        return;
    }
    let current = chooser.highlight.get().min(filtered.len() - 1) as isize;
    let next = (current + delta).clamp(0, filtered.len() as isize - 1) as usize;
    chooser.highlight.set(next);
}

/// Jump the chooser highlight to the first or last filtered option.
pub fn chooser_jump(ui: &std::rc::Rc<crate::app::Ui>, first: bool) {
    let Some(chooser) = ui.chooser.get() else {
        return;
    };
    let filtered = filtered_indices(&chooser.options, &chooser.filter.get());
    if filtered.is_empty() {
        return;
    }
    chooser
        .highlight
        .set(if first { 0 } else { filtered.len() - 1 });
}

/// Confirm the chooser: set the single choice or commit the multi-select
/// checklist into the form field and close the chooser.
pub fn chooser_confirm(ui: &std::rc::Rc<crate::app::Ui>) -> bool {
    let Some(chooser) = ui.chooser.get() else {
        return false;
    };
    let filtered = filtered_indices(&chooser.options, &chooser.filter.get());
    if filtered.is_empty() {
        return false;
    }
    match &chooser.value {
        ChooserValue::Single(target) => {
            let Some(&original) = filtered.get(chooser.highlight.get()) else {
                return false;
            };
            target.set(original);
            ui.chooser.set(None);
            if let Some(option) = chooser.options.get(original) {
                ui.status.set(format!("已选择：{option}"));
            }
            true
        }
        ChooserValue::Multi { target, pending } => {
            let chosen = pending.get();
            target.set(chosen.clone());
            ui.chooser.set(None);
            if chosen.is_empty() {
                ui.status.set("已清空映射模型".into());
            } else {
                let names: Vec<String> = chooser
                    .options
                    .iter()
                    .filter(|option| chosen.contains(*option))
                    .cloned()
                    .collect();
                ui.status.set(format!("已选择：{}", names.join(", ")));
            }
            true
        }
    }
}

/// Toggle the highlighted option of a multi-select chooser without closing
/// it.
pub fn chooser_toggle(ui: &std::rc::Rc<crate::app::Ui>) -> bool {
    let Some(chooser) = ui.chooser.get() else {
        return false;
    };
    let ChooserValue::Multi { pending, .. } = chooser.value else {
        return false;
    };
    let filtered = filtered_indices(&chooser.options, &chooser.filter.get());
    let Some(&original) = filtered.get(chooser.highlight.get()) else {
        return false;
    };
    let Some(option) = chooser.options.get(original) else {
        return false;
    };
    let mut next = pending.get();
    let removed = next.remove(option);
    if !removed {
        next.insert(option.clone());
    }
    pending.set(next);
    ui.status.set(if removed {
        format!("已取消：{option}")
    } else {
        format!("已勾选：{option}")
    });
    true
}

/// Close the chooser without changing the form field.
pub fn chooser_cancel(ui: &std::rc::Rc<crate::app::Ui>) {
    if ui.chooser.get().is_some() {
        ui.chooser.set(None);
        ui.status.set("已取消选择".into());
    }
}

fn choose_option(ui: &std::rc::Rc<crate::app::Ui>, original: usize) {
    let Some(chooser) = ui.chooser.get() else {
        return;
    };
    if original >= chooser.options.len() {
        return;
    }
    match &chooser.value {
        ChooserValue::Single(target) => {
            target.set(original);
            ui.status
                .set(format!("已选择：{}", chooser.options[original]));
            ui.chooser.set(None);
        }
        ChooserValue::Multi { pending, .. } => {
            let option = chooser.options[original].clone();
            let mut next = pending.get();
            let removed = next.remove(&option);
            if !removed {
                next.insert(option.clone());
            }
            pending.set(next);
            let filtered = filtered_indices(&chooser.options, &chooser.filter.get());
            if let Some(position) = filtered.iter().position(|index| *index == original) {
                chooser.highlight.set(position);
            }
            ui.status.set(if removed {
                format!("已取消：{option}")
            } else {
                format!("已勾选：{option}")
            });
        }
    }
}

/// A key handler mounted only while a multi-select chooser is open: Space
/// toggles the highlighted option even though the filter input owns the
/// keyboard focus.
#[component]
fn MultiChooserKeys() -> impl IntoElement {
    let ui = state();
    on_key_with(
        "space",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            chooser_toggle(&ui);
        },
    );
    view()
}

/// The chooser modal: a filter input above a windowed list of options.
pub fn chooser_modal(chooser: ChooserState) -> impl IntoElement {
    let ui = state();
    let theme = nsh_base::theme();
    let filter = chooser.filter;
    let highlight = chooser.highlight;
    let value = chooser.value;
    let is_multi = matches!(&value, ChooserValue::Multi { .. });
    let options_for_filter = chooser.options.clone();
    let value_for_filter = value.clone();
    let filter_box = input()
        .auto_focus(true)
        .py_1()
        .px_2()
        .rounded(px(6.0))
        .bg(theme.background)
        .border_1()
        .border_color(theme.ring)
        .placeholder("输入关键字过滤…")
        .value(move || filter.get())
        .on_change(move |text: &str| {
            filter.set(text.to_owned());
            let filtered = filtered_indices(&options_for_filter, text);
            let position = match &value_for_filter {
                ChooserValue::Single(target) => filtered
                    .iter()
                    .position(|index| *index == target.get_untracked())
                    .unwrap_or(0),
                ChooserValue::Multi { pending, .. } => {
                    let chosen = pending.get_untracked();
                    filtered
                        .iter()
                        .position(|index| chosen.contains(&options_for_filter[*index]))
                        .unwrap_or(0)
                }
            };
            highlight.set(position);
        });
    let options = chooser.options.clone();
    let value_for_list = value.clone();
    let list_ui = ui.clone();
    let list = dynamic(move || {
        let filtered = filtered_indices(&options, &filter.get());
        let current = highlight.get();
        let count_text = match &value_for_list {
            ChooserValue::Single(_) => format!("{} / {} 项", filtered.len(), options.len()),
            ChooserValue::Multi { pending, .. } => format!(
                "{} / {} 项 · 已选 {} 个",
                filtered.len(),
                options.len(),
                pending.get().len()
            ),
        };
        let mut body = view().flex_col().gap_1().child(
            text(count_text)
                .text_size(px(11.0))
                .text_color(nsh_base::theme().foreground),
        );
        if filtered.is_empty() {
            body = body.child(
                view().h(px(21.0)).px_2().flex_row().items_center().child(
                    text("没有匹配的选项")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().foreground),
                ),
            );
        }
        let (start, end) = crate::components::window(filtered.len(), current, 7);
        for position in start..end {
            let original = filtered[position];
            let is_highlight = position == current;
            let selected = match &value_for_list {
                ChooserValue::Single(target) => original == target.get(),
                ChooserValue::Multi { pending, .. } => {
                    pending.get().contains(&options[original])
                }
            };
            let label = options[original].clone();
            let pick_ui = list_ui.clone();
            let marker = if is_highlight {
                "▌"
            } else if !is_multi && selected {
                "●"
            } else {
                " "
            };
            let mut row = view()
                .flex_row()
                .items_center()
                .gap_2()
                .h(px(21.0))
                .px_2()
                .rounded(px(4.0))
                .bg(if is_highlight {
                    nsh_base::theme().accent
                } else {
                    nsh_base::theme().background
                })
                .on_mouse_up(move |event: &MouseEvent| {
                    if event.button == Some(MouseButton::Left) {
                        choose_option(&pick_ui, original);
                    }
                })
                .focusable(false)
                .child(
                    text(marker)
                        .text_size(px(11.0))
                        .text_color(if is_highlight || selected {
                            nsh_base::theme().primary
                        } else {
                            nsh_base::theme().foreground
                        }),
                );
            if is_multi {
                row = row.child(
                    text(if selected { "●" } else { "○" })
                        .text_size(px(11.0))
                        .text_color(if selected {
                            nsh_base::theme().primary
                        } else {
                            nsh_base::theme().muted_foreground
                        }),
                );
            }
            row = row.child(
                text(label)
                    .truncate()
                    .flex_grow(1.0)
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .font_weight(if is_highlight {
                        nsh_core::element::FontWeight::SEMIBOLD
                    } else {
                        nsh_core::element::FontWeight::NORMAL
                    })
                    .text_color(nsh_base::theme().foreground),
            );
            body = body.child(row);
        }
        body.into_element()
    });
    let guide = if is_multi {
        "输入关键字过滤 · ↑↓ 移动 · Space 勾选/取消 · Enter 确认 · Esc 取消"
    } else {
        "输入关键字过滤 · ↑↓ 移动 · Enter 确认 · Esc 取消"
    };
    let mut card = view()
        .w(px(560.0))
        .flex_col()
        .p_4()
        .gap_3()
        .rounded(px(12.0))
        .bg(theme.card)
        .border_1()
        .border_color(theme.primary)
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(
                    text(format!("选择 · {}", chooser.label))
                        .text_size(px(15.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(theme.foreground),
                )
                .child(
                    text(guide)
                        .text_size(px(11.0))
                        .text_color(nsh_base::theme().foreground),
                ),
        )
        .child(filter_box)
        .child(list);
    if is_multi {
        card = card.child(MultiChooserKeys::element(()));
    }
    nsh_core::element::modal().child(
        view()
            .flex_1()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .child(card),
    )
}

/// A switch: a colored state marker and label, no filled block.
pub fn toggle(on: Signal<bool>, reference: ElementRef) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .px_2()
        .py_1()
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Left) {
                on.update(|value| *value = !*value);
            }
        })
        .focusable(true)
        .element_ref(&reference)
        .child(
            text(move || {
                if on.get() {
                    "● 已开启"
                } else {
                    "○ 已关闭"
                }
                .to_string()
            })
            .text_size(px(12.0))
            .font_weight(nsh_core::element::FontWeight::MEDIUM)
            .text_color(move || {
                if on.get() {
                    nsh_base::theme().primary
                } else {
                    nsh_base::theme().foreground
                }
            }),
        )
}

/// Render one field of a form. `index` is the field's position (focus).
pub fn field(index: usize, field: KitField, focus: Signal<usize>) -> impl IntoElement {
    let reference = element_ref();
    let focus_target = reference;
    let chooser = state().chooser;
    effect(move || {
        let focused = focus.get() == index;
        let chooser_open = chooser.get().is_some();
        if focused && !chooser_open {
            focus_target.focus();
        }
    });
    cleanup(move || reference.blur());
    match field {
        KitField::Text {
            label,
            value,
            placeholder,
        } => dynamic(move || {
            field_row(
                label.clone(),
                focus.get() == index,
                text_input(value, focus.get() == index, placeholder.clone(), reference),
            )
            .into_element()
        })
        .into_element(),
        KitField::Select {
            label,
            options,
            index: choice,
        } => dynamic(move || {
            let focused = focus.get() == index;
            field_row(
                label.clone(),
                focused,
                selector(options.clone(), choice, focused, reference, index, focus),
            )
            .into_element()
        })
        .into_element(),
        KitField::Toggle { label, on } => dynamic(move || {
            field_row(label.clone(), focus.get() == index, toggle(on, reference)).into_element()
        })
        .into_element(),
        KitField::MultiSelect {
            label,
            options,
            selected,
        } => dynamic(move || {
            let focused = focus.get() == index;
            field_row(
                label.clone(),
                focused,
                multi_selector(
                    options.clone(),
                    selected,
                    focused,
                    reference,
                    index,
                    focus,
                ),
            )
            .into_element()
        })
        .into_element(),
    }
}

/// The card footer: error (red, when any) and the key hint.
pub fn footer(error: Signal<String>, hint: String) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .child(dynamic(move || {
            let text_value = error.get();
            if text_value.is_empty() {
                view().into_element()
            } else {
                view()
                    .child(
                        text(text_value)
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().destructive),
                    )
                    .into_element()
            }
        }))
        .child(
            text(hint)
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}
