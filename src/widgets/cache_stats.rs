//! `scanline.cache`: prompt-cache hit rate + churn from the transcript's most
//! recent usage block (comb-model-correction plan Task 4). Compact one-row
//! primitive: `▹99% +1.2k` — a dim gauge glyph, the hit percentage coloured
//! by [`hit_color`] (the OPPOSITE sense from `ColorConfig::threshold`: a
//! high hit rate is GOOD), then a space, then the last call's cache-creation
//! churn, dim, k/M-abbreviated.
//!
//! Renders NOTHING (zero cells, `measure` 0) when no usage has been seen
//! yet — mirrors `GitChangesWidget`'s blank-collapse convention for
//! "nothing to show" (`git::delta_runs`).

use crate::color::{Rgb, visible_width};
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::CacheValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// A run of same-styled text, in paint order.
type Run = (String, CellStyle);

pub struct CacheStatsWidget {
    pub cache: CacheValues,
}

impl Widget for CacheStatsWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let runs = runs(&self.cache, &ColorConfig::default());
        Size2 {
            w: runs.iter().map(|(s, _)| visible_width(s)).sum(),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let mut x = 0;
        for (text, style) in runs(&self.cache, ctx.palette) {
            x += canvas.put_str(x, 0, &text, style);
        }
    }
}

/// Colour for the hit-rate percentage — the OPPOSITE sense from
/// `ColorConfig::threshold` (which colours a HIGH percentage as bad): a high
/// cache hit rate is good, so green is the top band here, not the bottom
/// one. Deliberately not built on `threshold()` — abusing it by inverting
/// the input percentage would obscure the actual bands (80/50 here vs.
/// `threshold`'s 50/80) behind a subtraction nobody reading the call site
/// would notice.
fn hit_color(pct: f64, palette: &ColorConfig) -> Rgb {
    if pct >= 80.0 {
        palette.green
    } else if pct >= 50.0 {
        palette.orange
    } else {
        palette.red
    }
}

/// `1234 -> "1.2k"`, `2_500_000 -> "2.5M"`; below 1000, plain digits.
fn abbreviate(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn runs(cache: &CacheValues, palette: &ColorConfig) -> Vec<Run> {
    let (Some(hit_pct), Some(churn)) = (cache.hit_pct, cache.churn) else {
        return Vec::new();
    };
    let dim = CellStyle {
        dim: true,
        ..Default::default()
    };
    vec![
        ("\u{25b9}".to_string(), dim),
        (
            format!("{:.0}%", hit_pct),
            CellStyle {
                fg: Some(hit_color(hit_pct, palette)),
                ..Default::default()
            },
        ),
        (" ".to_string(), CellStyle::default()),
        (format!("+{}", abbreviate(churn)), dim),
    ]
}
