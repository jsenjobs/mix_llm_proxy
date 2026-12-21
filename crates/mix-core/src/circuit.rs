//! Per-target circuit breaker: one circuit per (mapped model, provider model)
//! pair. The same provider model can be healthy for one external model and
//! cooling down for another.

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::FailoverConfig;

/// Identifies one fault-tolerance chain entry: the exposed model plus the
/// provider-side model it routes to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TargetKey {
    pub mapped_model: String,
    pub provider: String,
    pub model: String,
}

impl TargetKey {
    pub fn new(
        mapped_model: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            mapped_model: mapped_model.into(),
            provider: provider.into(),
            model: model.into(),
        }
    }
}

impl fmt::Display for TargetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.mapped_model, self.provider, self.model)
    }
}

/// What the UI shows for one target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CircuitView {
    /// Never requested (since the gateway started), so there is no state yet.
    Unknown,
    Closed,
    Open {
        until: Instant,
    },
    /// Cooldown ended; the next request is let through as a probe.
    HalfOpen,
}

impl CircuitView {
    pub fn is_open(&self) -> bool {
        matches!(self, CircuitView::Open { .. })
    }
}

/// What one target's circuit looks like to the TUI, with flattened labels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetHealth {
    pub state: CircuitView,
    /// Remaining cooldown (only for `Open`).
    pub cooldown_left: Option<Duration>,
}

/// Cap for exponential cooldown growth when a half-open probe keeps failing.
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// Cap for an upstream-supplied `Retry-After` in case it is absurdly large.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Default)]
struct Entry {
    has_outcome: bool,
    consecutive_failures: u32,
    /// (when, ok) outcomes in the sliding window.
    window: Vec<(Instant, bool)>,
    open_until: Option<Instant>,
    probing: bool,
    /// How many times in a row this circuit has opened without a success in
    /// between; drives the exponential cooldown backoff.
    reopens: u32,
    last_error: Option<String>,
}

pub struct Circuits {
    failure_threshold: u32,
    error_rate: f64,
    min_requests: u32,
    window: Duration,
    cooldown: Duration,
    entries: HashMap<TargetKey, Entry>,
}

impl Default for Circuits {
    fn default() -> Self {
        Self::new(&FailoverConfig::default())
    }
}

impl Circuits {
    pub fn new(config: &FailoverConfig) -> Self {
        Self {
            failure_threshold: config.circuit_failure_threshold.max(1),
            error_rate: config.circuit_error_rate,
            min_requests: config.circuit_min_requests.max(1),
            window: Duration::from_secs(config.circuit_window_secs),
            cooldown: Duration::from_secs(config.circuit_cooldown_secs),
            entries: HashMap::new(),
        }
    }

    /// Whether the target must be skipped now. A cooling circuit whose
    /// cooldown ended becomes half-open and lets one probe through.
    pub fn is_open(&mut self, key: &TargetKey, now: Instant) -> bool {
        let entry = self.entries.entry(key.clone()).or_default();
        match entry.open_until {
            Some(until) if now >= until => {
                if entry.probing {
                    // A probe is already in flight: skip.
                    true
                } else {
                    entry.probing = true;
                    false
                }
            }
            Some(_) => true,
            None => false,
        }
    }

    pub fn record_success(&mut self, key: &TargetKey, now: Instant) {
        let entry = self.entries.entry(key.clone()).or_default();
        entry.has_outcome = true;
        entry.consecutive_failures = 0;
        entry.open_until = None;
        entry.probing = false;
        entry.reopens = 0;
        entry.last_error = None;
        entry
            .window
            .retain(|(at, _)| now.duration_since(*at) < self.window);
        entry.window.push((now, true));
    }

    pub fn record_failure(&mut self, key: &TargetKey, now: Instant, error: Option<String>) {
        self.record_failure_with_retry(key, now, error, None);
    }

    /// Release a half-open probe slot without recording an outcome (used when
    /// the client disconnects before the upstream stream finishes).
    pub fn release_probe(&mut self, key: &TargetKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.probing = false;
        }
    }

    /// Record a failed attempt. `retry_after` (from an upstream header) and
    /// repeated reopens extend the cooldown: 1x, 2x, 4x ... capped, so a
    /// long-lived outage (quota exhausted for a day) is not probed every
    /// base cooldown.
    pub fn record_failure_with_retry(
        &mut self,
        key: &TargetKey,
        now: Instant,
        error: Option<String>,
        retry_after: Option<Duration>,
    ) {
        let entry = self.entries.entry(key.clone()).or_default();
        entry.has_outcome = true;
        entry.consecutive_failures += 1;
        entry.probing = false;
        if let Some(error) = error {
            entry.last_error = Some(error);
        }
        entry
            .window
            .retain(|(at, _)| now.duration_since(*at) < self.window);
        entry.window.push((now, false));
        let consecutive = entry.consecutive_failures >= self.failure_threshold;
        let rate = {
            let samples = entry.window.len();
            if samples >= self.min_requests as usize {
                let failures = entry.window.iter().filter(|(_, ok)| !ok).count();
                (failures as f64 / samples as f64) >= self.error_rate
            } else {
                false
            }
        };
        if consecutive || rate {
            entry.reopens = entry.reopens.saturating_add(1);
            let shift = (entry.reopens - 1).min(4);
            let backoff = self.cooldown.saturating_mul(1u32 << shift).min(MAX_BACKOFF);
            let cooldown = retry_after
                .unwrap_or(Duration::ZERO)
                .min(MAX_RETRY_AFTER)
                .max(backoff);
            entry.open_until = Some(now + cooldown);
            entry.probing = false;
        }
    }

    /// The state to draw for `key`. A target that was never requested is
    /// `Unknown`; one whose cooldown has ended is `HalfOpen` even before the
    /// probe request arrives, so the UI can show it is being checked.
    pub fn state(&self, key: &TargetKey, now: Instant) -> CircuitView {
        match self.entries.get(key) {
            Some(entry) => match entry.open_until {
                Some(until) if now >= until => CircuitView::HalfOpen,
                Some(until) => CircuitView::Open { until },
                None if entry.has_outcome => CircuitView::Closed,
                None => CircuitView::Unknown,
            },
            None => CircuitView::Unknown,
        }
    }

    pub fn last_error(&self, key: &TargetKey) -> Option<String> {
        self.entries.get(key).and_then(|e| e.last_error.clone())
    }

    /// Health of one target, for the TUI's status dots.
    pub fn health(&self, key: &TargetKey, now: Instant) -> TargetHealth {
        let state = self.state(key, now);
        let cooldown_left = match &state {
            CircuitView::Open { until } => Some(until.saturating_duration_since(now)),
            _ => None,
        };
        TargetHealth {
            state,
            cooldown_left,
        }
    }

    /// Every recorded key, for callers that need the full set.
    pub fn keys(&self) -> Vec<TargetKey> {
        self.entries.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> FailoverConfig {
        FailoverConfig {
            circuit_failure_threshold: 4,
            circuit_error_rate: 0.6,
            circuit_min_requests: 10,
            circuit_window_secs: 90,
            circuit_cooldown_secs: 60,
            ..FailoverConfig::default()
        }
    }

    fn key() -> TargetKey {
        TargetKey::new("m", "p1", "m1")
    }

    #[test]
    fn unknown_until_first_outcome() {
        let mut circuits = Circuits::new(&config());
        let now = Instant::now();
        assert_eq!(circuits.state(&key(), now), CircuitView::Unknown);
        assert!(!circuits.is_open(&key(), now));
    }

    #[test]
    fn opens_after_consecutive_failures_and_recovers_half_open() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        let key = key();
        for i in 0..4 {
            assert!(!circuits.is_open(&key, start + Duration::from_secs(i)));
            circuits.record_failure(&key, start + Duration::from_secs(i), Some("e".into()));
        }
        assert_eq!(
            circuits.state(&key, start + Duration::from_secs(5)),
            CircuitView::Open {
                until: start + Duration::from_secs(3) + Duration::from_secs(60)
            }
        );
        assert!(circuits.is_open(&key, start + Duration::from_secs(5)));
        // Cooldown over: the first check is the half-open probe, the second is skipped.
        let after_cooldown = start + Duration::from_secs(70);
        assert_eq!(circuits.state(&key, after_cooldown), CircuitView::HalfOpen);
        assert!(!circuits.is_open(&key, after_cooldown));
        assert!(circuits.is_open(&key, after_cooldown));
        // Probe failed: open again, now with a doubled cooldown (2 * 60s).
        circuits.record_failure(&key, after_cooldown, None);
        assert!(circuits.is_open(&key, after_cooldown + Duration::from_secs(1)));
        let later = after_cooldown + Duration::from_secs(121);
        assert_eq!(circuits.state(&key, later), CircuitView::HalfOpen);
        assert!(!circuits.is_open(&key, later));
        circuits.record_success(&key, later);
        assert_eq!(circuits.state(&key, later), CircuitView::Closed);
        assert!(!circuits.is_open(&key, later + Duration::from_secs(1)));
        // A success resets the backoff for the next outage.
        for i in 0..4 {
            circuits.record_failure(&key, later + Duration::from_secs(2 + i), None);
        }
        assert!(circuits.is_open(&key, later + Duration::from_secs(6)));
        let first_until = later + Duration::from_secs(5) + Duration::from_secs(60);
        assert_eq!(
            circuits.state(&key, later + Duration::from_secs(6)),
            CircuitView::Open { until: first_until }
        );
    }

    #[test]
    fn opens_on_error_rate_with_min_requests() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        let key = key();
        // Fail, fail, succeed: max 2 consecutive failures, so only the rate
        // path can open the circuit. Nine samples stay below min_requests.
        let pattern = [false, false, true];
        for (i, ok) in pattern.iter().cycle().take(9).enumerate() {
            let at = start + Duration::from_secs(i as u64);
            if *ok {
                circuits.record_success(&key, at);
            } else {
                circuits.record_failure(&key, at, None);
            }
        }
        assert_eq!(
            circuits.state(&key, start + Duration::from_secs(9)),
            CircuitView::Closed
        );
        // The 10th sample: 7/10 failures exceed the 0.6 rate.
        circuits.record_failure(&key, start + Duration::from_secs(9), None);
        assert!(circuits.is_open(&key, start + Duration::from_secs(10)));
    }

    #[test]
    fn repeated_reopens_back_off_and_retry_after_extends_cooldown() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        let key = key();
        // First open: base 60s.
        for i in 0..4 {
            circuits.record_failure(&key, start + Duration::from_secs(i), Some("429".into()));
        }
        let until = |c: &Circuits, now: Instant| match c.state(&key, now) {
            CircuitView::Open { until } => until.duration_since(now),
            other => panic!("expected open, got {other:?}"),
        };
        assert_eq!(
            until(&circuits, start + Duration::from_secs(5)),
            Duration::from_secs(58)
        );
        // Probe fails at t=70 -> second open is 120s (t=190).
        let t = start + Duration::from_secs(70);
        assert_eq!(circuits.state(&key, t), CircuitView::HalfOpen);
        circuits.record_failure(&key, t, Some("429".into()));
        assert_eq!(until(&circuits, t), Duration::from_secs(120));
        // A Retry-After larger than the backoff wins (here 1000s).
        let t2 = t + Duration::from_secs(120);
        assert_eq!(circuits.state(&key, t2), CircuitView::HalfOpen);
        circuits.record_failure_with_retry(
            &key,
            t2,
            Some("429".into()),
            Some(Duration::from_secs(1000)),
        );
        assert_eq!(until(&circuits, t2), Duration::from_secs(1000));
        // A success resets the reopen counter.
        let t3 = t2 + Duration::from_secs(1000);
        circuits.record_success(&key, t3);
        for i in 0..4 {
            circuits.record_failure(&key, t3 + Duration::from_secs(i), None);
        }
        assert_eq!(
            until(&circuits, t3 + Duration::from_secs(5)),
            Duration::from_secs(58)
        );
    }

    #[test]
    fn same_provider_model_has_independent_circuits_per_mapped_model() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        let a = TargetKey::new("model-a", "p1", "remote");
        let b = TargetKey::new("model-b", "p1", "remote");
        for i in 0..4 {
            circuits.record_failure(&a, start + Duration::from_secs(i), Some("boom".into()));
        }
        assert!(circuits.state(&a, start + Duration::from_secs(5)).is_open());
        assert_eq!(
            circuits.state(&b, start + Duration::from_secs(5)),
            CircuitView::Unknown
        );
        circuits.record_success(&b, start + Duration::from_secs(5));
        assert_eq!(
            circuits.state(&b, start + Duration::from_secs(5)),
            CircuitView::Closed
        );
    }
}
