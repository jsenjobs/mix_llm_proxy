//! Compact, locale-stable formatting shared by the request list and detail modal.

use chrono::{DateTime, Local};

pub fn clock(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|time| time.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".into())
}

pub fn datetime(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S%.3f")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

pub fn duration(ms: i64) -> String {
    if ms < 0 {
        return "—".into();
    }
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else {
        format!("{}m{:.0}s", ms / 60_000, (ms % 60_000) as f64 / 1_000.0)
    }
}

pub fn optional_duration(ms: Option<i64>) -> String {
    ms.map(duration).unwrap_or_else(|| "—".into())
}

pub fn tokens(value: i64) -> String {
    let absolute = value.unsigned_abs();
    if absolute >= 1_000_000_000 {
        format!("{:.1}B", value as f64 / 1_000_000_000.0)
    } else if absolute >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if absolute >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

pub fn optional_tokens(value: Option<i64>) -> String {
    value.map(tokens).unwrap_or_else(|| "—".into())
}

pub fn rate(value: Option<f64>) -> String {
    value
        .filter(|value| value.is_finite())
        .map(|value| format!("{value:.1}tps"))
        .unwrap_or_else(|| "—".into())
}

pub fn qps(value: Option<f64>) -> String {
    value
        .filter(|value| value.is_finite())
        .map(|value| format!("{value:.2}"))
        .unwrap_or_else(|| "—".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_metrics_are_human_readable() {
        assert_eq!(duration(850), "850ms");
        assert_eq!(duration(1_250), "1.2s");
        assert_eq!(tokens(9_876), "9.9k");
        assert_eq!(tokens(12_300_000), "12.3M");
        assert_eq!(tokens(2_500_000_000), "2.5B");
        assert_eq!(rate(Some(42.25)), "42.2tps");
        assert_eq!(rate(None), "—");
        assert_eq!(qps(Some(0.0167)), "0.02");
        assert_eq!(qps(None), "—");
    }
}
