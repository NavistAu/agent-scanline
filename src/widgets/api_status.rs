//! The api_status primitives: `scanline.api_sparkline` (hourly incident
//! sparkline) and `scanline.api_status` (component status — full sections
//! at width >= 24, compact letters below) — ported cell-for-cell from the
//! legacy `status` column's two rows. Each widget picks its status variant
//! from its own painted width, not from a fixed layout column.

use crate::color::Rgb;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::timeutil::parse_iso_to_unix_secs;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// `scanline.api_sparkline`: the hourly incident sparkline, as a standalone
/// 1-row widget. Shares [`paint_sparkline_row`] with [`ApiStatusWidget`] —
/// this is a thin wrapper, not a reimplementation.
pub struct ApiSparklineWidget {
    pub incidents: Vec<serde_json::Value>,
    pub now: u64,
}

impl Widget for ApiSparklineWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_sparkline_row(canvas, 0, &self.incidents, self.now, width, ctx.palette);
    }
}

/// `scanline.api_status`: component status (full sections at width >= 24,
/// compact letters below), as a standalone 1-row widget. Shares
/// [`paint_status_row`] with [`ApiSparklineWidget`] — this is a thin
/// wrapper, not a reimplementation.
pub struct ApiStatusWidget {
    pub components: Vec<(String, String)>,
}

impl Widget for ApiStatusWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_status_row(canvas, 0, &self.components, width, ctx.palette);
    }
}

/// Row logic backing the standalone [`ApiSparklineWidget`] primitive:
/// buckets `incidents` into `width` hourly cells ending at `now` and paints
/// each as a severity block.
fn paint_sparkline_row(
    canvas: &mut Canvas,
    y: usize,
    incidents: &[serde_json::Value],
    now: u64,
    width: usize,
    palette: &ColorConfig,
) {
    let buckets = build_hourly_buckets(incidents, width, now);
    for (i, severity) in buckets.iter().enumerate() {
        let ch = severity_block(severity);
        let style = CellStyle {
            fg: Some(severity_color(severity, palette)),
            ..Default::default()
        };
        canvas.put(i, y, ch, style);
    }
}

/// Row logic backing the standalone [`ApiStatusWidget`] primitive: full
/// bg-colored sections at `width >= 24`, compact letters below.
fn paint_status_row(
    canvas: &mut Canvas,
    y: usize,
    components: &[(String, String)],
    width: usize,
    palette: &ColorConfig,
) {
    if width >= 24 {
        paint_status_sections(canvas, y, components, palette);
    } else {
        paint_status_compact(canvas, y, components, palette);
    }
}

/// The four-level sparkline glyph ramp (0 = quietest .. 3 = most severe).
/// Shared between this module's severity mapping ([`severity_block`]) and
/// the generic `render spark` CLI command (`render_cli.rs`) — one place
/// the glyph set is defined, so the two stay identical by construction
/// rather than by convention.
pub(crate) fn spark_glyph(level: u8) -> char {
    match level {
        0 => '▁',
        1 => '▃',
        2 => '▅',
        _ => '█',
    }
}

fn severity_block(severity: &str) -> char {
    spark_glyph(match severity {
        "minor" => 1,
        "major" => 2,
        "critical" => 3,
        _ => 0,
    })
}

fn severity_color(severity: &str, palette: &ColorConfig) -> Rgb {
    match severity {
        "none" => palette.green,
        "minor" => palette.yellow,
        "major" => palette.orange,
        "critical" => palette.red,
        _ => palette.green,
    }
}

fn component_status_color(status: &str, palette: &ColorConfig) -> Rgb {
    match status {
        "operational" => palette.green,
        "degraded_performance" => palette.yellow,
        "partial_outage" => palette.orange,
        "major_outage" => palette.red,
        _ => palette.green,
    }
}

fn severity_rank(s: &str) -> u8 {
    match s {
        "critical" => 3,
        "major" => 2,
        "minor" => 1,
        _ => 0,
    }
}

/// Ported from the legacy `build_hourly_buckets`, with `now` threaded
/// in explicitly instead of reading the clock.
fn build_hourly_buckets(incidents: &[serde_json::Value], hours: usize, now: u64) -> Vec<String> {
    let mut buckets: Vec<String> = vec!["none".to_string(); hours];

    if hours == 0 {
        return buckets;
    }

    let now_secs = now as i64;
    if now_secs == 0 {
        return buckets;
    }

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

        let start = created.max(window_start);
        let end = resolved.min(now_secs);

        if start > end {
            continue;
        }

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

/// Ported from the legacy `render_status_sections`: bg-colored text
/// sections, one per component, each colored by its status.
fn paint_status_sections(
    canvas: &mut Canvas,
    y: usize,
    components: &[(String, String)],
    palette: &ColorConfig,
) {
    if components.is_empty() {
        return;
    }
    let mut x = 0;
    for (name, status) in components {
        let color = component_status_color(status, palette);
        let (icon, abbr) = match name.as_str() {
            "claude.ai" => ("●", "WEB"),
            "API" => ("◆", "API"),
            "CC" => ("■", "CLI"),
            other => ("●", other),
        };
        // icon + 3-char label = 4 chars, centered in 8 = " ●WEB  "
        // 3 sections of 8 = 24 chars (matching the sparkline width).
        let label = format!("  {icon}{abbr}  ");
        let style = CellStyle {
            bg: Some(color),
            fg: Some(palette.bar_dark_fg),
            bold: true,
            ..Default::default()
        };
        x += canvas.put_str(x, y, &label, style);
    }
}

/// Ported from the legacy `render_status_compact`: a compact " W A C "
/// (7 visible cols) for narrow layouts — each component is a 2-char segment
/// (space + bold letter) whose background carries the status color, a
/// miniature of the full bg-strip widget, followed by one plain trailing
/// space.
fn paint_status_compact(
    canvas: &mut Canvas,
    y: usize,
    components: &[(String, String)],
    palette: &ColorConfig,
) {
    if components.is_empty() {
        return;
    }
    let mut x = 0;
    for (name, status) in components {
        let color = component_status_color(status, palette);
        let letter = match name.as_str() {
            "claude.ai" => 'W',
            "API" => 'A',
            "CC" => 'C',
            other => other.chars().next().unwrap_or('?').to_ascii_uppercase(),
        };
        let style = CellStyle {
            bg: Some(color),
            fg: Some(palette.bar_dark_fg),
            bold: true,
            ..Default::default()
        };
        x += canvas.put_str(x, y, &format!(" {letter}"), style);
    }
    canvas.put(x, y, ' ', CellStyle::default());
}
