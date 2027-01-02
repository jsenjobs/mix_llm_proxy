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

/// Local hour:minute label, e.g. `14:30`.
pub fn hour_minute(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|time| time.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_else(|| "--:--".into())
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

/// Human-readable elapsed uptime with units adapted to its magnitude:
/// seconds below a minute, minutes/seconds below an hour, hours/minutes
/// below a day, then days, months and years with the remaining smaller
/// units (months use 30 days, years 365 days).
pub fn uptime(seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const MONTH: u64 = 30 * DAY;
    const YEAR: u64 = 365 * DAY;
    if seconds < MINUTE {
        return format!("{seconds}秒");
    }
    let mut remaining = seconds;
    let mut parts = Vec::new();
    for (unit_seconds, suffix) in [
        (YEAR, "年"),
        (MONTH, "个月"),
        (DAY, "天"),
        (HOUR, "小时"),
        (MINUTE, "分钟"),
    ] {
        let value = remaining / unit_seconds;
        remaining %= unit_seconds;
        if value > 0 {
            parts.push(format!("{value}{suffix}"));
        }
    }
    if seconds < HOUR && remaining > 0 {
        parts.push(format!("{remaining}秒"));
    }
    parts.concat()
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

/// Like [`tokens`] but without a trailing `.0` so narrow panels fit.
pub fn tokens_compact(value: i64) -> String {
    let formatted = tokens(value);
    for suffix in ["k", "M", "B"] {
        if let Some(number) = formatted.strip_suffix(suffix) {
            if let Some(whole) = number.strip_suffix(".0") {
                return format!("{whole}{suffix}");
            }
        }
    }
    formatted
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
        assert_eq!(tokens_compact(9_000), "9k");
        assert_eq!(tokens_compact(12_300), "12.3k");
        assert_eq!(tokens_compact(500), "500");
        assert_eq!(rate(Some(42.25)), "42.2tps");
        assert_eq!(rate(None), "—");
        assert_eq!(qps(Some(0.0167)), "0.02");
        assert_eq!(qps(None), "—");
    }

    #[test]
    fn uptime_adapts_units_to_elapsed_time() {
        assert_eq!(uptime(0), "0秒");
        assert_eq!(uptime(45), "45秒");
        assert_eq!(uptime(60), "1分钟");
        assert_eq!(uptime(65), "1分钟5秒");
        assert_eq!(uptime(3_600), "1小时");
        assert_eq!(uptime(3_600 + 2 * 60), "1小时2分钟");
        assert_eq!(
            uptime(2 * 86_400 + 3 * 3_600 + 4 * 60 + 59),
            "2天3小时4分钟"
        );
        assert_eq!(
            uptime(30 * 86_400 + 2 * 86_400 + 3 * 3_600 + 4 * 60),
            "1个月2天3小时4分钟"
        );
        assert_eq!(
            uptime(365 * 86_400 + 2 * 30 * 86_400 + 3 * 86_400),
            "1年2个月3天"
        );
    }
}
