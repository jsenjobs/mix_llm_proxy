//! Shared terminal look: rounded panels, one-line list rows, badges and
//! the helpers that keep a keyboard selection inside the visible window.
//!
//! nsh's terminal painter draws borders as single-cell box drawing and
//! keeps the terminal palette, so the hierarchy here comes from rounded
//! borders, a focused border accent, one-line rows and generous padding —
//! the same vocabulary lazygit and btop use.

use nsh_core::element::{AnyElement, FontWeight, cell_size};
use nsh_core::prelude::*;

/// A semantic color for a badge or a status dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Muted,
    Accent,
    /// Yellow: used for the half-open circuit state (cooldown ended, the
    /// next request is a probe).
    HalfOpen,
}

impl Tone {
    /// The ink for this tone. Saturated tones become the terminal's ANSI
    /// accents and neutral tones become its default foreground, so the
    /// terminal's own theme keeps every label readable.
    fn color(self) -> AdaptiveColor {
        tone_color(self)
    }
}

/// The ink for a tone; shared with the status-dot helpers.
pub fn tone_color(tone: Tone) -> AdaptiveColor {
    let theme = nsh_base::theme();
    match tone {
        Tone::Good => theme.chart_2,
        Tone::Warn => theme.destructive,
        Tone::Accent => theme.primary,
        Tone::Muted => theme.muted_foreground,
        Tone::HalfOpen => theme.chart_3,
    }
}

/// A compact tone label: a colored dot and colored text, with no filled
/// block behind it (a filled block baked from one terminal theme is
/// unreadable when viewed with another).
pub fn badge(label: String, tone: Tone) -> View {
    let color = move || tone.color();
    let mut row = view().flex_shrink_0().flex_row().items_center().gap_1();
    if !matches!(tone, Tone::Muted) {
        row = row.child(text("●").text_size(px(9.0)).text_color(color));
    }
    row.child(
        text(label)
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color),
    )
}

/// A plain status dot.
pub fn dot(tone: Tone) -> View {
    view().flex_shrink_0().child(
        text("●")
            .text_size(px(9.0))
            .text_color(move || tone.color()),
    )
}

/// A panel: a rounded card with a header row, a hairline rule and padded
/// content. `focused` paints the border in the accent color.
pub fn panel(
    title: impl Into<String>,
    focused: bool,
    right: impl IntoElement,
    body: impl IntoElement,
) -> View {
    panel_inner(None, title.into(), focused, right, body)
}

/// Like [`panel`], with an icon element between the focus marker and the
/// title.
pub fn panel_with_icon(
    icon: impl IntoElement,
    title: impl Into<String>,
    focused: bool,
    right: impl IntoElement,
    body: impl IntoElement,
) -> View {
    panel_inner(
        Some(icon.into_element()),
        title.into(),
        focused,
        right,
        body,
    )
}

/// Like [`panel`], with a reactive title that updates with its signals.
pub fn panel_live_title(
    title: impl Fn() -> String + 'static,
    focused: bool,
    right: impl IntoElement,
    body: impl IntoElement,
) -> View {
    let title = text(move || title())
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || {
            if focused {
                nsh_base::theme().foreground
            } else {
                nsh_base::theme().muted_foreground
            }
        })
        .into_element();
    panel_inner_with_title(None, title, focused, right, body)
}

fn panel_inner(
    icon: Option<AnyElement>,
    title: String,
    focused: bool,
    right: impl IntoElement,
    body: impl IntoElement,
) -> View {
    let title = text(title)
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || {
            if focused {
                nsh_base::theme().foreground
            } else {
                nsh_base::theme().muted_foreground
            }
        })
        .into_element();
    panel_inner_with_title(icon, title, focused, right, body)
}

fn panel_inner_with_title(
    icon: Option<AnyElement>,
    title: AnyElement,
    focused: bool,
    right: impl IntoElement,
    body: impl IntoElement,
) -> View {
    let border = move || {
        if focused {
            nsh_base::theme().primary
        } else {
            nsh_base::theme().border
        }
    };
    let mut header = view()
        .flex_shrink_0()
        .h(px(24.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            view()
                .flex_shrink_0()
                .w(px(3.0))
                .h(px(11.0))
                .rounded(px(2.0))
                .bg(move || {
                    if focused {
                        nsh_base::theme().primary
                    } else {
                        nsh_base::theme().muted_foreground
                    }
                }),
        );
    if let Some(icon) = icon {
        header = header.child(icon);
    }
    let header = header.child(title).child(view().flex_1()).child(right);
    view()
        .flex_col()
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .min_h(px(0.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(border)
        .bg(nsh_base::theme().background)
        .overflow_hidden()
        .child(header)
        .child(
            view()
                .flex_shrink_0()
                .h(px(1.0))
                .bg(nsh_base::theme().border),
        )
        .child(
            view()
                .flex_col()
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .px_2()
                .py_1()
                .child(body),
        )
}

/// The list container inside a panel: measures its visible row count into
/// `rows` so pages can window long lists.
pub fn list_body(rows: Signal<usize>, body: impl IntoElement) -> View {
    view()
        .flex_col()
        .flex_grow(1.0)
        .min_h(px(0.0))
        .overflow_hidden()
        .on_layout(measure_rows(rows))
        .child(body)
}

/// An `on_layout` listener that stores how many whole cells `rows` has.
pub fn measure_rows(rows: Signal<usize>) -> impl Fn(&Bounds<Points>) + 'static {
    move |frame: &Bounds<Points>| {
        let height = cell_size().map(|size| size.height.0).unwrap_or(16.0);
        let count = if height > 0.0 {
            (frame.size.height.0 / height).floor() as usize
        } else {
            0
        };
        let count = count.max(1);
        if rows.get_untracked() != count {
            rows.set(count);
        }
    }
}

/// How a row is selected relative to the pane that owns the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSelection {
    /// The row is not selected, or its panel is neither active nor an
    /// ancestor of the active pane.
    None,
    /// The row is selected in an ancestor panel while a child pane owns
    /// the keyboard (for example the page list while the detail pane is
    /// active). Kept quieter than the active selection.
    Parent,
    /// The row is selected in the active panel.
    Active,
}

/// A one-line row. Only the active pane and its ancestors style their
/// selected row: active uses a bright bar, an ancestor uses a small muted
/// chevron, and everything else is unmarked.
pub fn list_row(selection: RowSelection, body: impl IntoElement) -> View {
    let marker = match selection {
        RowSelection::Active => "▌",
        RowSelection::Parent => "›",
        RowSelection::None => " ",
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .h(px(16.0))
        .px_1()
        .rounded(px(5.0))
        .bg(nsh_base::theme().background)
        .child(
            text(marker)
                .text_size(px(11.0))
                .text_color(move || match selection {
                    RowSelection::Active => nsh_base::theme().primary,
                    RowSelection::Parent | RowSelection::None => nsh_base::theme().muted_foreground,
                }),
        )
        .child(body)
}

/// A section caption inside a panel.
pub fn section(title: &'static str) -> impl IntoElement {
    text(title.to_string())
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(nsh_base::theme().muted_foreground)
}

/// A label/value line for a detail panel.
pub fn key_value(label: &'static str, value: impl IntoElement) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .child(
            text(label.to_string())
                .w(px(76.0))
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_grow(1.0)
                .min_w(px(0.0))
                .child(value),
        )
}

/// A label/value block for a detail panel: the value is one line per entry,
/// and the label sits with the first line instead of the block's center.
pub fn key_value_lines(label: &'static str, lines: Vec<String>, color: AdaptiveColor) -> View {
    let mut value = view().flex_col().gap_1().flex_grow(1.0).min_w(px(0.0));
    for line in lines {
        value = value.child(text(line).text_size(px(12.0)).text_color(color));
    }
    view()
        .flex_row()
        .items_start()
        .gap_2()
        .flex_shrink_0()
        .child(
            text(label.to_string())
                .w(px(76.0))
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(value)
}

/// A muted one-line hint.
pub fn hint(text_value: impl Into<String>) -> impl IntoElement {
    text(text_value.into())
        .text_size(px(11.0))
        .text_color(nsh_base::theme().muted_foreground)
}

/// The empty state of a panel.
pub fn empty(message: impl Into<String>) -> View {
    view()
        .flex_col()
        .items_center()
        .justify_center()
        .flex_grow(1.0)
        .p_3()
        .child(
            text(message.into())
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

/// The entries a list shows: `(start, end)` of the visible window, with
/// the selected row kept inside and roughly centered.
pub fn window(total: usize, selected: usize, rows: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let rows = rows.max(1);
    let selected = selected.min(total - 1);
    let max_start = total.saturating_sub(rows);
    let start = selected.saturating_sub(rows / 2).min(max_start);
    (start, (start + rows).min(total))
}

/// A "3–14 / 41" range caption for a panel header.
pub fn range_label(start: usize, end: usize, total: usize) -> String {
    if total == 0 {
        "0 / 0".into()
    } else {
        format!("{}–{} / {}", start + 1, end, total)
    }
}
