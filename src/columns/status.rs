use crate::color::{Rgb, dim, fg_rgb, reset};

/// Map a severity string to a block character for the sparkline.
pub fn severity_to_block(severity: &str) -> char {
    match severity {
        "minor" => '▃',
        "major" => '▅',
        "critical" => '█',
        _ => '▁',
    }
}

/// Map a severity string to a display color.
fn severity_color(severity: &str) -> Rgb {
    match severity {
        "none" => Rgb(0x4e, 0xc9, 0xb0),     // green — all clear
        "minor" => Rgb(0xe5, 0xc0, 0x7b),    // yellow
        "major" => Rgb(0xd1, 0x9a, 0x66),    // orange
        "critical" => Rgb(0xf4, 0x47, 0x47), // red
        _ => Rgb(0x4e, 0xc9, 0xb0),          // default green
    }
}

/// Map a component status string to a display color.
fn component_status_color(status: &str) -> Rgb {
    match status {
        "operational" => Rgb(0x4e, 0xc9, 0xb0),          // green
        "degraded_performance" => Rgb(0xe5, 0xc0, 0x7b), // yellow
        "partial_outage" => Rgb(0xd1, 0x9a, 0x66),       // orange
        "major_outage" => Rgb(0xf4, 0x47, 0x47),         // red
        _ => Rgb(0x4e, 0xc9, 0xb0),                      // default green
    }
}

/// Render a sparkline from a slice of severity strings.
/// Each bucket is mapped to a colored block character.
pub fn render_sparkline(buckets: &[String]) -> String {
    let mut out = String::new();
    for severity in buckets {
        let color = severity_color(severity);
        let block = severity_to_block(severity);
        out.push_str(&fg_rgb(color));
        out.push(block);
    }
    if !buckets.is_empty() {
        out.push_str(reset());
    }
    out
}

/// Render colored status dots for a list of (name, status) component pairs.
/// Each component is shown as a colored '●', space-separated.
pub fn render_status_dots(components: &[(String, String)]) -> String {
    let r = reset();
    let d = dim();
    let parts: Vec<String> = components
        .iter()
        .map(|(_name, status)| {
            let color = component_status_color(status);
            format!("{}●{}{}", fg_rgb(color), r, d)
        })
        .collect();
    let joined = parts.join(" ");
    if joined.is_empty() {
        joined
    } else {
        format!("{}{}", joined, r)
    }
}

/// Severity ordering for keeping the highest severity in a bucket.
fn severity_rank(s: &str) -> u8 {
    match s {
        "critical" => 3,
        "major" => 2,
        "minor" => 1,
        _ => 0,
    }
}

/// Parse an ISO 8601 timestamp (e.g. "2024-01-15T14:30:00.000Z") into hours since
/// an arbitrary epoch. We only need relative offsets for bucket assignment so we
/// convert to a Unix-like hour count (approximate, ignores leap seconds/DST).
fn parse_iso_to_unix_secs(ts: &str) -> Option<i64> {
    // Accept "YYYY-MM-DDTHH:MM:SS..." — grab the date/time prefix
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

    // Days from 1970-01-01 using a simple approximation (Gregorian)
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

/// Build hourly severity buckets from a list of incidents.
///
/// Returns a `Vec<String>` of length `hours` where each element is the highest
/// severity that occurred in that hour window relative to now. Index 0 is the
/// oldest hour; index `hours - 1` is the most recent (current) hour.
pub fn build_hourly_buckets(incidents: &[serde_json::Value], hours: usize) -> Vec<String> {
    let mut buckets: Vec<String> = vec!["none".to_string(); hours];

    // We need a "now" reference. Since we have no system time dependency injected,
    // we use the latest resolved_at or created_at across all incidents as a proxy,
    // falling back to a hardcoded value of 0 when no incidents exist.
    // For the purpose of bucket placement we only need relative offsets from the
    // most-recent event so this gives accurate sparklines.
    let now_secs: i64 = {
        let mut latest = 0i64;
        for inc in incidents {
            for field in &["resolved_at", "created_at", "updated_at"] {
                if let Some(ts) = inc[field].as_str() {
                    if let Some(s) = parse_iso_to_unix_secs(ts) {
                        if s > latest {
                            latest = s;
                        }
                    }
                }
            }
        }
        if latest == 0 {
            // No parseable timestamps — nothing to place
            return buckets;
        }
        latest
    };

    let window_secs = (hours as i64) * 3600;
    let window_start = now_secs - window_secs;

    for inc in incidents {
        let impact = inc["impact"].as_str().unwrap_or("none");
        if impact == "none" || severity_rank(impact) == 0 {
            continue;
        }

        let created = inc["created_at"]
            .as_str()
            .and_then(parse_iso_to_unix_secs)
            .unwrap_or(now_secs);

        let resolved = inc["resolved_at"]
            .as_str()
            .and_then(parse_iso_to_unix_secs)
            .unwrap_or(now_secs);

        // Clamp to the window
        let start = created.max(window_start);
        let end = resolved.min(now_secs);

        if start > end {
            continue;
        }

        // Assign to buckets
        let start_bucket = ((start - window_start) / 3600) as usize;
        let end_bucket = ((end - window_start) / 3600) as usize;

        for bucket in buckets
            .iter_mut()
            .take(end_bucket.min(hours - 1) + 1)
            .skip(start_bucket)
        {
            if severity_rank(impact) > severity_rank(bucket) {
                *bucket = impact.to_string();
            }
        }
    }

    buckets
}

/// Extract known component statuses from a status page JSON payload.
///
/// Looks for the three Anthropic component IDs:
/// - "rwppv331jlwc" → "claude.ai"
/// - "k8w3r06qmzrp" → "API"
/// - "yyzkbfz2thpt" → "CC" (Claude Code)
///
/// Returns a vec of (label, status) tuples in the order found.
pub fn extract_components(data: &serde_json::Value) -> Vec<(String, String)> {
    const KNOWN: &[(&str, &str)] = &[
        ("rwppv331jlwc", "claude.ai"),
        ("k8w3r06qmzrp", "API"),
        ("yyzkbfz2thpt", "CC"),
    ];

    let components = match data["components"].as_array() {
        Some(arr) => arr,
        None => return vec![],
    };

    let mut results: Vec<(String, String)> = Vec::new();

    for (id, label) in KNOWN {
        for comp in components {
            if comp["id"].as_str() == Some(id) {
                let status = comp["status"].as_str().unwrap_or("operational").to_string();
                results.push((label.to_string(), status));
                break;
            }
        }
    }

    results
}
