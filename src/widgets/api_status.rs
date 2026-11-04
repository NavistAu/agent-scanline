//! The api_status primitives: `scanline.api_sparkline` (hourly incident
//! sparkline) and `scanline.api_status` (component status — full sections
//! at width >= 24, compact letters below). Each reads the daemon's
//! `claude_status` exactly as its template does (the drop-in's
//! `status_page` constants mirror [`COMPONENTS`] and the rank and colour
//! tables below), and picks its status variant from its own painted width,
//! not from a fixed layout column.

use crate::color::Rgb;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{ApiStatusValues, Incident};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// The components shown, in order: status-page id, icon, abbreviation and
/// compact letter. A component the page does not list is not shown.
const COMPONENTS: &[(&str, &str, &str, char)] = &[
    ("rwppv331jlwc", "●", "WEB", 'W'),
    ("k8w3r06qmzrp", "◆", "API", 'A'),
    ("yyzkbfz2thpt", "■", "CLI", 'C'),
];

/// `scanline.api_sparkline`: the hourly incident sparkline, as a standalone
/// 1-row widget.
pub struct ApiSparklineWidget {
    pub incidents: Vec<Incident>,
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
        let ranks = hourly_ranks(&self.incidents, width, self.now as i64);
        for (i, rank) in ranks.into_iter().enumerate() {
            let style = CellStyle {
                fg: Some(rank_color(rank, ctx.palette)),
                ..Default::default()
            };
            canvas.put(i, 0, spark_glyph(rank), style);
        }
    }
}

/// `scanline.api_status`: component status (full sections at width >= 24,
/// compact letters below), as a standalone 1-row widget.
pub struct ApiStatusWidget {
    pub status: ApiStatusValues,
}

impl Widget for ApiStatusWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let wide = canvas.width() >= 24;
        let mut x = 0;
        let mut last = None;
        // Before the status page has answered: every component, in no status's colour.
        let waiting = self.status.status.is_empty();
        for (id, icon, abbr, letter) in COMPONENTS {
            let (bg, fg) = match self.status.status.get(*id) {
                Some(status) => (
                    component_status_color(status, ctx.palette),
                    ctx.palette.bar_dark_fg,
                ),
                None if waiting => (ctx.palette.bar_empty, ctx.palette.bar_label_fg),
                None => continue,
            };
            let style = CellStyle {
                bg: Some(bg),
                fg: Some(fg),
                bold: true,
                ..Default::default()
            };
            // Full: icon + 3-char label centred in 8, so three sections are
            // 24 columns (the sparkline's width). Compact: a space and a
            // bold letter per component, then one trailing space in the last
            // one's colour, so the block fills the sparkline's 7 columns.
            let label = if wide {
                format!("  {icon}{abbr}  ")
            } else {
                format!(" {letter}")
            };
            x += canvas.put_str(x, 0, &label, style);
            last = Some(style);
        }
        if let (false, Some(style)) = (wide, last) {
            canvas.put(x, 0, ' ', style);
        }
    }
}

/// The four-level sparkline glyph ramp (0 = quietest .. 3 = most severe).
/// Shared with the generic `render spark` CLI command (`render_cli.rs`) —
/// one place the glyph set is defined.
pub(crate) fn spark_glyph(level: u8) -> char {
    match level {
        0 => '▁',
        1 => '▃',
        2 => '▅',
        _ => '█',
    }
}

/// A rank's colour, as the drop-in's `status_page.spark` names it.
fn rank_color(rank: u8, palette: &ColorConfig) -> Rgb {
    match rank {
        0 => palette.green,
        1 => palette.yellow,
        2 => palette.orange,
        _ => palette.red,
    }
}

/// A component status's colour, as the drop-in's `status_page.colour`
/// names it; anything else is green.
fn component_status_color(status: &str, palette: &ColorConfig) -> Rgb {
    match status {
        "operational" => palette.green,
        "degraded_performance" => palette.yellow,
        "partial_outage" => palette.orange,
        "major_outage" => palette.red,
        _ => palette.green,
    }
}

/// An impact's rank, as the drop-in's `status_page.rank` gives it.
fn impact_rank(impact: &str) -> u8 {
    match impact {
        "minor" => 1,
        "major" => 2,
        "critical" => 3,
        _ => 0,
    }
}

/// The worst rank in each of `hours` hourly buckets ending at `now`: an
/// incident with no start or end is open at that end (it runs to `now`).
fn hourly_ranks(incidents: &[Incident], hours: usize, now: i64) -> Vec<u8> {
    let mut ranks = vec![0u8; hours];
    if hours == 0 {
        return ranks;
    }
    let window_start = now - (hours as i64) * 3600;
    for inc in incidents {
        let rank = impact_rank(&inc.impact);
        let start = inc.start.unwrap_or(now).max(window_start);
        let end = inc.end.unwrap_or(now).min(now);
        if rank == 0 || start > end {
            continue;
        }
        let first = ((start - window_start) / 3600) as usize;
        let last = (((end - window_start) / 3600) as usize).min(hours - 1);
        for bucket in ranks.iter_mut().take(last + 1).skip(first) {
            *bucket = (*bucket).max(rank);
        }
    }
    ranks
}
