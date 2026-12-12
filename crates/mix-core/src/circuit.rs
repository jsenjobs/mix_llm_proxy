//! Per-provider circuit breaker.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::config::FailoverConfig;

/// What the TUI shows for one provider.
#[derive(Clone, Debug, PartialEq)]
pub enum CircuitView {
    Closed,
    Open { until: Instant },
    HalfOpen,
}

#[derive(Debug)]
struct Entry {
    consecutive_failures: u32,
    /// (when, ok) outcomes in the sliding window.
    window: Vec<(Instant, bool)>,
    open_until: Option<Instant>,
    probing: bool,
    last_error: Option<String>,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            consecutive_failures: 0,
            window: Vec::new(),
            open_until: None,
            probing: false,
            last_error: None,
        }
    }
}

pub struct Circuits {
    failure_threshold: u32,
    error_rate: f64,
    min_requests: u32,
    window: Duration,
    cooldown: Duration,
    entries: HashMap<String, Entry>,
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

    /// Whether the provider must be skipped now. A cooling circuit whose
    /// cooldown ended becomes half-open and lets one probe through.
    pub fn is_open(&mut self, provider: &str, now: Instant) -> bool {
        let entry = self.entries.entry(provider.to_string()).or_default();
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

    pub fn record_success(&mut self, provider: &str, now: Instant) {
        let entry = self.entries.entry(provider.to_string()).or_default();
        entry.consecutive_failures = 0;
        entry.open_until = None;
        entry.probing = false;
        entry.last_error = None;
        entry.window.retain(|(at, _)| now.duration_since(*at) < self.window);
        entry.window.push((now, true));
    }

    pub fn record_failure(&mut self, provider: &str, now: Instant, error: Option<String>) {
        let entry = self.entries.entry(provider.to_string()).or_default();
        entry.consecutive_failures += 1;
        entry.probing = false;
        if let Some(error) = error {
            entry.last_error = Some(error);
        }
        entry.window.retain(|(at, _)| now.duration_since(*at) < self.window);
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
            entry.open_until = Some(now + self.cooldown);
            entry.probing = false;
        }
    }

    pub fn state(&self, provider: &str, now: Instant) -> CircuitView {
        match self.entries.get(provider) {
            Some(entry) => match entry.open_until {
                Some(until) if now >= until => CircuitView::HalfOpen,
                Some(until) => CircuitView::Open { until },
                None => CircuitView::Closed,
            },
            None => CircuitView::Closed,
        }
    }

    pub fn last_error(&self, provider: &str) -> Option<String> {
        self.entries.get(provider).and_then(|e| e.last_error.clone())
    }

    /// The providers with any recorded outcome, for the UI's health column.
    pub fn providers(&self) -> Vec<String> {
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

    #[test]
    fn opens_after_consecutive_failures_and_recovers_half_open() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        for i in 0..4 {
            assert!(!circuits.is_open("p1", start + Duration::from_secs(i)));
            circuits.record_failure("p1", start + Duration::from_secs(i), Some("e".into()));
        }
        assert!(circuits.is_open("p1", start + Duration::from_secs(5)));
        // Cooldown over: the first check is the half-open probe, the second is skipped.
        let after_cooldown = start + Duration::from_secs(70);
        assert!(!circuits.is_open("p1", after_cooldown));
        assert!(circuits.is_open("p1", after_cooldown));
        // Probe failed: open again.
        circuits.record_failure("p1", after_cooldown, None);
        assert!(circuits.is_open("p1", after_cooldown + Duration::from_secs(1)));
        // Probe succeeded after the next cooldown: closed.
        let later = after_cooldown + Duration::from_secs(61);
        assert_eq!(circuits.state("p1", later), CircuitView::HalfOpen);
        assert!(!circuits.is_open("p1", later));
        circuits.record_success("p1", later);
        assert_eq!(circuits.state("p1", later), CircuitView::Closed);
        assert!(!circuits.is_open("p1", later + Duration::from_secs(1)));
    }

    #[test]
    fn opens_on_error_rate_with_min_requests() {
        let mut circuits = Circuits::new(&config());
        let start = Instant::now();
        // Fail, fail, succeed: max 2 consecutive failures, so only the rate
        // path can open the circuit. Nine samples stay below min_requests.
        let pattern = [false, false, true];
        for (i, ok) in pattern.iter().cycle().take(9).enumerate() {
            let at = start + Duration::from_secs(i as u64);
            if *ok {
                circuits.record_success("p2", at);
            } else {
                circuits.record_failure("p2", at, None);
            }
        }
        assert_eq!(circuits.state("p2", start + Duration::from_secs(9)), CircuitView::Closed);
        // The 10th sample: 7/10 failures exceed the 0.6 rate.
        circuits.record_failure("p2", start + Duration::from_secs(9), None);
        assert!(circuits.is_open("p2", start + Duration::from_secs(10)));
    }
}
