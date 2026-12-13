//! The modal editor kit: a scrim, a centered card, form fields, a list
//! selector and a footer hint. Every editor in the app is one of these.

use nsh_core::element::input;
use nsh_core::prelude::*;

/// One form row of a modal.
#[derive(Clone, PartialEq)]
pub enum KitField {
    /// A single-line text input.
    Text {
        label: String,
        value: Signal<String>,
        placeholder: String,
    },
    /// A list selector: mount with [`selector`], cycle with the arrow keys.
    Select {
        label: String,
        options: Vec<String>,
        index: Signal<usize>,
    },
    /// A two-state switch: the rows after it run while it is on.
    Toggle {
        label: String,
        on: Signal<bool>,
    },
}

/// The open editor: a title, a subtitle and its fields.
#[derive(Clone, PartialEq)]
pub struct KitState {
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
pub fn modal(title: String, subtitle: String, width: f32, body: impl IntoElement) -> impl IntoElement {
    // A `dialog` is nsh's modal layer: the TUI mounts it over the whole
    // surface (a plain absolute view is laid out in the page column).
    let theme = nsh_base::theme();
    nsh_core::element::modal().child(
        view()
            .size_full()
            // Terminals do not composite alpha: a translucent scrim would
            // let the page show through the card. A solid wash reads as
            // focus without pretending to blend.
            .bg(nsh_core::element::AdaptiveColor::from(theme.background))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(width))
                    .flex_col()
                    .p_4()
                    .gap_3()
                    .rounded(px(12.0))
                    .bg(nsh_core::element::AdaptiveColor::from(theme.card))
                    .border_1()
                    .border_color(nsh_base::theme().ring)
                    .child(
                        view()
                            .flex_col()
                            .gap_1()
                            .child(
                                text(title)
                                    .text_size(px(15.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(
                                text(subtitle)
                                    .text_size(px(12.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            ),
                    )
                    .child(body),
            ),
    )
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
pub fn text_input(value: Signal<String>, focused: bool, placeholder: String) -> impl IntoElement {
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
        .auto_focus(focused)
        .placeholder(placeholder)
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
}

/// A selector: every option as a pill, the chosen one filled. Clicking a
/// pill chooses it; ◀ ▶ (bound by the page) cycle it too.
pub fn selector(options: Vec<String>, index: Signal<usize>) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_1().flex_wrap();
    for (i, option) in options.into_iter().enumerate() {
        row = row.child(
            view()
                .px_3()
                .py_1()
                .rounded(px(6.0))
                .bg(move || {
                    if index.get() == i {
                        nsh_base::theme().primary
                    } else {
                        nsh_base::theme().muted
                    }
                })
                .on_press(move || index.set(i))
                .child(
                    text(option)
                        .text_size(px(12.0))
                        .text_color(move || {
                            if index.get() == i {
                                nsh_base::theme().primary_foreground
                            } else {
                                nsh_base::theme().muted_foreground
                            }
                        }),
                ),
        );
    }
    row
}

/// A switch: [开] 状态.
pub fn toggle(on: Signal<bool>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .px_2()
        .py_1()
        .bg(move || {
            if on.get() {
                nsh_base::theme().primary
            } else {
                nsh_base::theme().muted
            }
        })
        .on_press(move || on.update(|value| *value = !*value))
        .child(
            text(move || if on.get() { "已开启" } else { "已关闭" }.to_string())
                .text_size(px(12.0))
                .font_weight(nsh_core::element::FontWeight::MEDIUM)
                .text_color(move || {
                    if on.get() {
                        nsh_base::theme().primary_foreground
                    } else {
                        nsh_base::theme().muted_foreground
                    }
                }),
        )
}

/// Render one field of a form. `index` is the field's position (focus).
pub fn field(index: usize, field: KitField, focus: Signal<usize>) -> impl IntoElement {
    match field {
        KitField::Text {
            label,
            value,
            placeholder,
        } => dynamic(move || {
            field_row(
                label.clone(),
                focus.get() == index,
                text_input(value, focus.get() == index, placeholder.clone()),
            )
            .into_element()
        })
        .into_element(),
        KitField::Select {
            label,
            options,
            index: choice,
        } => dynamic(move || {
            field_row(label.clone(), focus.get() == index, selector(options.clone(), choice))
                .into_element()
        })
        .into_element(),
        KitField::Toggle { label, on } => dynamic(move || {
            field_row(label.clone(), focus.get() == index, toggle(on)).into_element()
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
