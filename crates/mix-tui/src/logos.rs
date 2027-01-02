//! Harness logo element: an embedded image on terminals that show kitty
//! graphics placeholders, the harness's text glyph everywhere else.

use mix_core::takeover::AgentKind;
use nsh_core::ResizeMode;
use nsh_core::element::{AdaptiveColor, AnyElement, Image};
use nsh_core::prelude::*;

use crate::harness_icons;

/// Render a harness logo at `size_px`. Mono logos take `color`; colored
/// logos keep their own palette. Falls back to the text glyph when images
/// are unavailable (non-kitty terminals, lower color depths, unknown kinds).
pub fn harness_logo(kind: AgentKind, size_px: f32, color: AdaptiveColor) -> AnyElement {
    if !crate::app::state().logos {
        return text_logo(kind, size_px, color);
    }
    let Some(light) = harness_icons::logo_uri(kind, false) else {
        return text_logo(kind, size_px, color);
    };
    let picture: Image = if kind.key() == "kimi" {
        let dark = harness_icons::logo_uri(kind, true).unwrap_or(light);
        image(move || {
            if nsh_core::element::dark() {
                dark
            } else {
                light
            }
        })
    } else {
        image(light)
    };
    // nsh's terminal layout drops images whose explicit width AND height
    // are both at most 20pt (`LeftOut::Picture`), even where kitty
    // placeholders could draw them. Only the width is pinned; the square
    // aspect keeps the box at 2 Cells × 1 row.
    let picture = picture
        .w(px(size_px))
        .aspect_ratio(1.0)
        .object_fit(ResizeMode::Contain);
    if harness_icons::mono(kind) {
        picture.tint_color(color).into_element()
    } else {
        picture.into_element()
    }
}

fn text_logo(kind: AgentKind, size_px: f32, color: AdaptiveColor) -> AnyElement {
    text(kind.icon())
        .w(px(size_px))
        .text_size(px(12.0))
        .text_color(color)
        .into_element()
}
