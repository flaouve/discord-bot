use chrono::Duration;
use thiserror::Error;

const INVALID_DURATION_MSG: &str =
    "invalid duration: expected positive durations using w, d, h, m, s (e.g. 4d, 5h, 1w2d, 30m)";

const NS_PER_SECOND: i64 = 1_000_000_000;
const NS_PER_MINUTE: i64 = 60 * NS_PER_SECOND;
const NS_PER_HOUR: i64 = 60 * NS_PER_MINUTE;
const NS_PER_DAY: i64 = 24 * NS_PER_HOUR;
const NS_PER_WEEK: i64 = 7 * NS_PER_DAY;

const SECS_PER_MINUTE: i64 = 60;
const SECS_PER_HOUR: i64 = 60 * SECS_PER_MINUTE;
const SECS_PER_DAY: i64 = 24 * SECS_PER_HOUR;
const SECS_PER_WEEK: i64 = 7 * SECS_PER_DAY;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct DurationError(pub String);

/// Parses a positive duration composed of one or more `<integer><unit>` segments
/// where unit is `w` (7d), `d` (24h), `h`, `m`, or `s` (case-insensitive, trimmed).
/// Enforces 64-bit signed nanosecond bounds matching Go's `maximum supported range`.
pub fn parse_duration(raw: &str) -> Result<Duration, DurationError> {
    let s = raw.trim().as_bytes();
    if s.is_empty() {
        return Err(DurationError(INVALID_DURATION_MSG.to_string()));
    }

    let mut total_ns: i64 = 0;
    let mut i = 0;
    while i < s.len() {
        if !s[i].is_ascii_digit() {
            return Err(DurationError(INVALID_DURATION_MSG.to_string()));
        }

        let mut val: i64 = 0;
        while i < s.len() && s[i].is_ascii_digit() {
            let digit = (s[i] - b'0') as i64;
            if val > (i64::MAX - digit) / 10 {
                return Err(DurationError(format!(
                    "{INVALID_DURATION_MSG}: value overflows maximum supported range"
                )));
            }
            val = val * 10 + digit;
            i += 1;
        }

        if i >= s.len() {
            return Err(DurationError(INVALID_DURATION_MSG.to_string()));
        }

        let unit_ns = match s[i] {
            b'w' | b'W' => NS_PER_WEEK,
            b'd' | b'D' => NS_PER_DAY,
            b'h' | b'H' => NS_PER_HOUR,
            b'm' | b'M' => NS_PER_MINUTE,
            b's' | b'S' => NS_PER_SECOND,
            _ => return Err(DurationError(INVALID_DURATION_MSG.to_string())),
        };
        i += 1;

        if val > i64::MAX / unit_ns {
            return Err(DurationError(format!(
                "{INVALID_DURATION_MSG}: value overflows maximum supported range"
            )));
        }
        let seg = val * unit_ns;
        if total_ns > i64::MAX - seg {
            return Err(DurationError(format!(
                "{INVALID_DURATION_MSG}: total overflows maximum supported range"
            )));
        }
        total_ns += seg;
    }

    if total_ns <= 0 {
        return Err(DurationError(INVALID_DURATION_MSG.to_string()));
    }

    Ok(Duration::nanoseconds(total_ns))
}

/// Formats a duration concisely using `w`, `d`, `h`, `m`, `s` units.
pub fn format_duration(d: Duration) -> String {
    if d.is_zero() {
        return "0s".to_string();
    }
    if d < Duration::zero() {
        return d.to_string();
    }

    let mut secs = d.num_seconds();
    let subsec_nanos = (d - Duration::seconds(secs)).num_nanoseconds().unwrap_or(0);

    if secs == 0 && subsec_nanos != 0 {
        return format!("{subsec_nanos}ns");
    }

    let mut out = String::new();
    let mut write_unit = |unit: i64, suffix: &str| {
        if secs >= unit {
            let n = secs / unit;
            out.push_str(&n.to_string());
            out.push_str(suffix);
            secs %= unit;
        }
    };

    write_unit(SECS_PER_WEEK, "w");
    write_unit(SECS_PER_DAY, "d");
    write_unit(SECS_PER_HOUR, "h");
    write_unit(SECS_PER_MINUTE, "m");
    write_unit(1, "s");

    if subsec_nanos > 0 {
        out.push_str(&format!("{subsec_nanos}ns"));
    }

    if out.is_empty() {
        return "0s".to_string();
    }
    out
}
