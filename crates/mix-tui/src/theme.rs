//! A modern, slightly cool theme over shadcn's defaults: a teal primary,
//! soft cards, and a larger corner radius than nsh's 10px.

use nsh_base::Theme;
use nsh_core::element::Tokens;

/// The theme file: shadcn's `cssVars` form, so the same tokens desktop,
/// web and the TUI draw with.
const THEME_JSON: &str = r##"{
  "name": "Mix",
  "cssVars": {
    "theme": { "radius": "0.75rem" },
    "light": {
      "background": "oklch(0.985 0.002 240)",
      "foreground": "oklch(0.16 0.01 260)",
      "card": "oklch(1 0 0)",
      "card-foreground": "oklch(0.16 0.01 260)",
      "popover": "oklch(1 0 0)",
      "popover-foreground": "oklch(0.16 0.01 260)",
      "primary": "oklch(0.52 0.12 200)",
      "primary-foreground": "oklch(0.99 0 0)",
      "secondary": "oklch(0.955 0.005 240)",
      "secondary-foreground": "oklch(0.22 0.01 260)",
      "muted": "oklch(0.965 0.004 240)",
      "muted-foreground": "oklch(0.50 0.012 240)",
      "accent": "oklch(0.945 0.015 200)",
      "accent-foreground": "oklch(0.24 0.03 220)",
      "destructive": "oklch(0.58 0.21 27)",
      "border": "oklch(0.905 0.006 240)",
      "input": "oklch(0.905 0.006 240)",
      "ring": "oklch(0.60 0.11 200)",
      "chart-1": "oklch(0.62 0.12 200)",
      "chart-2": "oklch(0.64 0.14 160)",
      "chart-3": "oklch(0.66 0.15 80)",
      "chart-4": "oklch(0.60 0.16 300)",
      "chart-5": "oklch(0.62 0.18 20)"
    },
    "dark": {
      "background": "oklch(0.175 0.008 260)",
      "foreground": "oklch(0.965 0.004 260)",
      "card": "oklch(0.215 0.009 260)",
      "card-foreground": "oklch(0.965 0.004 260)",
      "popover": "oklch(0.23 0.009 260)",
      "popover-foreground": "oklch(0.965 0.004 260)",
      "primary": "oklch(0.76 0.10 200)",
      "primary-foreground": "oklch(0.16 0.015 220)",
      "secondary": "oklch(0.27 0.01 260)",
      "secondary-foreground": "oklch(0.965 0.004 260)",
      "muted": "oklch(0.265 0.009 260)",
      "muted-foreground": "oklch(0.715 0.01 260)",
      "accent": "oklch(0.30 0.025 210)",
      "accent-foreground": "oklch(0.93 0.02 200)",
      "destructive": "oklch(0.68 0.17 22)",
      "border": "oklch(0.30 0.01 260)",
      "input": "oklch(0.32 0.01 260)",
      "ring": "oklch(0.68 0.10 200)",
      "chart-1": "oklch(0.76 0.10 200)",
      "chart-2": "oklch(0.74 0.12 160)",
      "chart-3": "oklch(0.78 0.13 80)",
      "chart-4": "oklch(0.70 0.14 300)",
      "chart-5": "oklch(0.72 0.15 20)"
    }
  }
}"##;

/// The app's design tokens.
pub fn tokens() -> Tokens {
    match Theme::from_json(THEME_JSON) {
        Ok(theme) => theme.into_tokens(),
        Err(error) => {
            tracing::warn!("theme: {error}");
            Theme::default().into_tokens()
        }
    }
}
