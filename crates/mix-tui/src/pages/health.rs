//! Shared circuit-health rendering: one status dot per fault-tolerance chain
//! target, and a provider-level rollup dot.
//!
//! Target dot colors (mapped model + provider model):
//! - grey   `Unknown`     no request yet since startup
//! - green  `Closed`      requests are healthy
//! - red    `Open`        the circuit is open, requests are skipped
//! - yellow `HalfOpen`    cooling ended, the next request is a probe

use nsh_core::prelude::*;

use mix_core::circuit::{CircuitView, TargetHealth, TargetKey};

use crate::components::Tone;

/// Color of one target's circuit state.
pub fn target_tone(health: TargetHealth) -> Tone {
    match health.state {
        CircuitView::Unknown => Tone::Muted,
        CircuitView::Closed => Tone::Good,
        CircuitView::Open { .. } => Tone::Warn,
        CircuitView::HalfOpen => Tone::HalfOpen,
    }
}

/// Human label for one target's circuit state (used in tooltips/status).
pub fn target_label(health: TargetHealth) -> String {
    match health.state {
        CircuitView::Unknown => "未请求".into(),
        CircuitView::Closed => "正常".into(),
        CircuitView::Open { .. } => match health.cooldown_left {
            Some(left) => format!("熔断中 · {}s", left.as_secs()),
            None => "熔断中".into(),
        },
        CircuitView::HalfOpen => "半开校验".into(),
    }
}

/// Provider-level label: "健康" when every target is fine, "熔断 · Ns" when
/// one is cooling down, "半开校验" when one is probing.
pub fn provider_label(health: TargetHealth) -> String {
    match health.state {
        CircuitView::Unknown => "未请求".into(),
        CircuitView::Closed => "健康".into(),
        CircuitView::Open { .. } => match health.cooldown_left {
            Some(left) => format!("熔断中 · {}s", left.as_secs()),
            None => "熔断中".into(),
        },
        CircuitView::HalfOpen => "半开校验".into(),
    }
}

/// A single colored dot for a target's circuit state.
pub fn target_dot(health: TargetHealth) -> View {
    let color = target_tone(health);
    view()
        .flex_shrink_0()
        .child(
            text("●")
                .text_size(px(9.0))
                .text_color(move || crate::components::tone_color(color)),
        )
}

/// Provider-level rollup over all of its mapped-model targets.
pub fn provider_health(
    healths: &std::collections::BTreeMap<TargetKey, TargetHealth>,
    provider: &str,
) -> TargetHealth {
    let states: Vec<&TargetHealth> = healths
        .iter()
        .filter(|(key, _)| key.provider == provider)
        .map(|(_, health)| health)
        .collect();
    // Yellow as soon as any target is cooling down or probing; otherwise
    // green when at least one target has been requested; grey if none has.
    if let Some(open) = states
        .iter()
        .find(|health| matches!(health.state, CircuitView::Open { .. }))
    {
        return **open;
    }
    if let Some(half) = states
        .iter()
        .find(|health| matches!(health.state, CircuitView::HalfOpen))
    {
        return **half;
    }
    if states
        .iter()
        .any(|health| health.state == CircuitView::Closed)
    {
        return TargetHealth {
            state: CircuitView::Closed,
            cooldown_left: None,
        };
    }
    TargetHealth {
        state: CircuitView::Unknown,
        cooldown_left: None,
    }
}
