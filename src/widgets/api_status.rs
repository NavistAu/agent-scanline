//! The api_status widget: hourly incident sparkline (row 0) and component
//! status — full sections at width >= 24, compact letters below — ported
//! cell-for-cell from the legacy `status` column. The widget picks its
//! variant from its own painted width, not from a fixed layout column.

use crate::color::Rgb;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::timeutil::parse_iso_to_unix_secs;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// The `scanline.api_status` aggregate (both rows). Renamed from
/// `ApiStatusWidget` when Task 3 introduced the row-1 primitive of that
/// spec name — see [`ApiStatusWidget`] below. Deleted in Task 5 once the
/// primitives replace it in the default layout.
pub struct ApiStatusAggregateWidget {
    pub components: Vec<(String, String)>,
    pub incidents: Vec<serde_json::Value>,
    pub now: u64,
}

impl Widget for ApiStatusAggregateWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        Size2 { w, h: 2 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_sparkline_row(canvas, 0, &self.incidents, self.now, width, ctx.palette);
        paint_status_row(canvas, 1, &self.components, width, ctx.palette);
    }
}

/// `scanline.api_sparkline`: row 0 of [`ApiStatusAggregateWidget`] (the
/// hourly incident sparkline) as a standalone 1-row widget. Shares
/// [`paint_sparkline_row`] with the aggregate — this is a thin wrapper, not
/// a reimplementation.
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

/// Row 1 of [`ApiStatusAggregateWidget`] (component status: full sections
/// at width >= 24, compact letters below) as a standalone 1-row widget.
/// Shares [`paint_status_row`] with the aggregate — this is a thin wrapper,
/// not a reimplementation.
///
/// Named for its eventual spec src (`scanline.api_status`), but registered
/// this task under the TEMPORARY src `scanline.api_status_row` — Task 5's
/// swap renames the registry entry to `scanline.api_status` once
/// [`ApiStatusAggregateWidget`] (which keeps that name until then) is
/// deleted. See the TODO on its `native()` match arm in `mod.rs`.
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

/// Row logic shared by [`ApiStatusAggregateWidget`]'s row 0 and the
/// standalone [`ApiSparklineWidget`] primitive: buckets `incidents` into
/// `width` hourly cells ending at `now` and paints each as a severity
/// block.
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

/// Row logic shared by [`ApiStatusAggregateWidget`]'s row 1 and the
/// standalone [`ApiStatusWidget`] primitive: full bg-colored sections at
/// `width >= 24`, compact letters below.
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

fn severity_block(severity: &str) -> char {
    match severity {
        "minor" => '▃',
        "major" => '▅',
        "critical" => '█',
        _ => '▁',
    }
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
