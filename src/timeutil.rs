//! Small pure time helpers shared across the crate — top-level (not under
//! `widgets/`) so `collect.rs` doesn't need to reach into the widget layer
//! for a helper that has nothing to do with painting.

/// Parses an RFC 3339 / ISO 8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS...`) to
/// Unix epoch seconds. Ignores any fractional seconds or offset suffix.
pub fn parse_iso_to_unix_secs(ts: &str) -> Option<i64> {
    let ts = ts.trim();
    if ts.len() < 19 {
        return None;
    }
    let year: i64 = ts[0..4].parse().ok()?;
    let month: i64 = ts[5..7].parse().ok()?;
    let day: i64 = ts[8..10].parse().ok()?;
    let hour: i64 = ts[11..13].parse().ok()?;
    let min: i64 = ts[14..16].parse().ok()?;
    let sec: i64 = ts[17..19].parse().ok()?;

    let months = [31i64, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);

    let mut days =
        (year - 1970) * 365 + (year - 1969) / 4 - (year - 1901) / 100 + (year - 1601) / 400;

    for (m, &month_days) in months.iter().enumerate().take((month - 1) as usize) {
        days += month_days;
        if m == 1 && is_leap {
            days += 1;
        }
    }
    days += day - 1;

    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}
