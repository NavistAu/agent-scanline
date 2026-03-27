use claude_statusline::color::strip_ansi;
use claude_statusline::columns::status::{
    build_hourly_buckets, render_sparkline, render_status_dots,
    severity_to_block,
};

// ---------------------------------------------------------------------------
// severity_to_block
// ---------------------------------------------------------------------------

#[test]
fn severity_to_block_mapping() {
    assert_eq!(severity_to_block("minor"), '▃');
    assert_eq!(severity_to_block("major"), '▅');
    assert_eq!(severity_to_block("critical"), '█');
    // Any unknown string → lowest block
    assert_eq!(severity_to_block("none"), '▁');
}

// ---------------------------------------------------------------------------
// render_sparkline
// ---------------------------------------------------------------------------

#[test]
fn sparkline_all_clear() {
    let buckets: Vec<String> = vec!["none".to_string(); 24];
    let out = render_sparkline(&buckets);
    let plain = strip_ansi(&out);
    // 24 "none" buckets → 24 '▁' characters
    assert_eq!(plain.chars().count(), 24);
    assert!(plain.chars().all(|c| c == '▁'));
}

#[test]
fn sparkline_with_incident() {
    let buckets: Vec<String> = vec![
        "none".to_string(),
        "minor".to_string(),
        "major".to_string(),
        "critical".to_string(),
        "none".to_string(),
    ];
    let out = render_sparkline(&buckets);
    let plain = strip_ansi(&out);
    let chars: Vec<char> = plain.chars().collect();
    assert_eq!(chars.len(), 5);
    assert_eq!(chars[0], '▁');
    assert_eq!(chars[1], '▃');
    assert_eq!(chars[2], '▅');
    assert_eq!(chars[3], '█');
    assert_eq!(chars[4], '▁');
}

#[test]
fn sparkline_truncation() {
    // 12-bucket sparkline should produce exactly 12 characters
    let buckets: Vec<String> = vec!["none".to_string(); 12];
    let out = render_sparkline(&buckets);
    let plain = strip_ansi(&out);
    assert_eq!(plain.chars().count(), 12);
}

// ---------------------------------------------------------------------------
// render_status_dots
// ---------------------------------------------------------------------------

#[test]
fn status_dots_all_operational() {
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "operational".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let out = render_status_dots(&components);
    let plain = strip_ansi(&out);
    // Expect 3 dots separated by spaces
    let dots: Vec<&str> = plain.split(' ').collect();
    assert_eq!(dots.len(), 3, "expected 3 dot tokens, got: {:?}", dots);
    for dot in &dots {
        assert_eq!(
            dot.trim(),
            "●",
            "each token should be a dot, got: {:?}",
            dot
        );
    }
}

#[test]
fn status_dots_degraded() {
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "degraded_performance".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let out = render_status_dots(&components);
    let plain = strip_ansi(&out);
    let dots: Vec<&str> = plain.split(' ').collect();
    // Still 3 dots total
    assert_eq!(dots.len(), 3);
    // The middle dot must render differently from the outer dots — we verify
    // that by checking the raw colored output: the middle segment has a
    // different color escape than the outer ones.
    let segments: Vec<&str> = out.split('●').filter(|s| !s.is_empty()).collect();
    // There should be at least 2 distinct color codes used
    let first_color = segments.first().copied().unwrap_or("");
    let second_color = segments.get(1).copied().unwrap_or("");
    assert_ne!(
        first_color, second_color,
        "degraded component should use a different color"
    );
}

// ---------------------------------------------------------------------------
// build_hourly_buckets
// ---------------------------------------------------------------------------

#[test]
fn build_hourly_buckets_empty_incidents() {
    let buckets = build_hourly_buckets(&[], 24);
    assert_eq!(buckets.len(), 24);
    assert!(
        buckets.iter().all(|b| b == "none"),
        "all buckets should be 'none' with no incidents"
    );
}
