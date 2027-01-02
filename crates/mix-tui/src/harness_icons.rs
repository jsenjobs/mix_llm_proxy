//! Embedded CC Switch harness logos as base64 PNG data URIs.

use std::sync::LazyLock;

use base64::Engine as _;
use mix_core::takeover::AgentKind;

macro_rules! icon_uri {
    ($name:ident, $file:literal) => {
        static $name: LazyLock<String> = LazyLock::new(|| {
            let bytes = include_bytes!(concat!("../assets/harness/", $file));
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        });
    };
}

icon_uri!(CLAUDE, "claude.png");
icon_uri!(CLAUDE_DESKTOP, "claude-desktop.png");
icon_uri!(CODEX, "codex.png");
icon_uri!(GEMINI, "gemini.png");
icon_uri!(GROKBUILD, "grokbuild.png");
icon_uri!(OPENCODE, "opencode.png");
icon_uri!(OPENCLAW, "openclaw.png");
icon_uri!(HERMES, "hermes.png");
icon_uri!(PI, "pi.png");
icon_uri!(MCODE, "mcode.png");
icon_uri!(KIMI_LIGHT, "kimi-light.png");
icon_uri!(KIMI_DARK, "kimi-dark.png");
icon_uri!(DSH, "dsh.png");
icon_uri!(QODER, "qoder.png");
icon_uri!(AGY, "agy.png");
icon_uri!(OMP, "omp.png");
icon_uri!(COPILOT, "copilot.png");
icon_uri!(WORKBUDDY, "workbuddy.png");
icon_uri!(CODEBUDDY, "codebuddy.png");
icon_uri!(ZCODE, "zcode.png");

/// Returns the embedded logo as a `data:image/png;base64,...` URI.
/// Only `kimi` varies with `dark`; every other harness ignores it.
pub fn logo_uri(kind: AgentKind, dark: bool) -> Option<&'static str> {
    Some(match kind.key() {
        "claude" => CLAUDE.as_str(),
        "claude-desktop" => CLAUDE_DESKTOP.as_str(),
        "codex" => CODEX.as_str(),
        "gemini" => GEMINI.as_str(),
        "grokbuild" => GROKBUILD.as_str(),
        "opencode" => OPENCODE.as_str(),
        "openclaw" => OPENCLAW.as_str(),
        "hermes" => HERMES.as_str(),
        "pi" => PI.as_str(),
        "mcode" => MCODE.as_str(),
        "kimi" => {
            if dark {
                KIMI_DARK.as_str()
            } else {
                KIMI_LIGHT.as_str()
            }
        }
        "dsh" => DSH.as_str(),
        "qoder" => QODER.as_str(),
        "agy" => AGY.as_str(),
        "omp" => OMP.as_str(),
        "copilot" => COPILOT.as_str(),
        "workbuddy" => WORKBUDDY.as_str(),
        "codebuddy" => CODEBUDDY.as_str(),
        "zcode" => ZCODE.as_str(),
        _ => return None,
    })
}

/// True for single-color logos that should be tinted at render time.
pub fn mono(kind: AgentKind) -> bool {
    matches!(
        kind.key(),
        "codex" | "grokbuild" | "qoder" | "copilot" | "codebuddy"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mix_core::takeover::AgentKind;

    fn png_size(uri: &str) -> (u32, u32) {
        let b64 = uri
            .strip_prefix("data:image/png;base64,")
            .expect("data uri");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        (w, h)
    }

    #[test]
    fn every_harness_has_a_128px_logo() {
        let mut count = 0;
        for kind in AgentKind::all() {
            for dark in [false, true] {
                let uri = logo_uri(kind, dark).unwrap_or_else(|| panic!("missing {}", kind.key()));
                assert_eq!(png_size(uri), (128, 128), "{}", kind.key());
            }
            count += 1;
        }
        assert_eq!(count, 19);
    }

    #[test]
    fn mono_and_variant_classification() {
        let mut mono_keys: Vec<_> = AgentKind::all()
            .filter(|k| mono(*k))
            .map(|k| k.key())
            .collect();
        mono_keys.sort_unstable();
        assert_eq!(
            mono_keys,
            ["codebuddy", "codex", "copilot", "grokbuild", "qoder"]
        );
        let kimi = AgentKind::from_key("kimi").unwrap();
        assert_ne!(logo_uri(kimi, false), logo_uri(kimi, true));
        let claude = AgentKind::from_key("claude").unwrap();
        assert_eq!(logo_uri(claude, false), logo_uri(claude, true));
    }
}
