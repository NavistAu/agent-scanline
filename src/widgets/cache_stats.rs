//! `scanline.cache_hit`/`scanline.cache_churn`: prompt-cache hit rate and
//! churn from the transcript's most recent usage block. Originally one
//! combined primitive (`scanline.cache`, comb-model-correction plan Task 4:
//! `▹99% +1.2k`), split into a two-widget column pair so a layout can place
//! them in separate rows and align them like any other coupled column.
//!
//! `cache_hit` paints the dim gauge glyph (`▹`) then the hit percentage,
//! coloured by [`hit_color`] (the OPPOSITE sense from `ColorConfig::
//! threshold`: a high hit rate is GOOD). `cache_churn` paints the last
//! call's cache-creation churn, dim, k/M-abbreviated, with a leading `+`.
//!
//! Both render NOTHING (zero cells, `measure` 0) when no usage has been
//! seen yet — mirrors `GitChangesWidget`'s blank-collapse convention for
//! "nothing to show" (`git::delta_runs`). `CacheValues::hit_pct`/`churn` are
//! `None` together only (never one without the other), so each widget's own
//! field is a sufficient blank check.
//!
//! **Cross-row measure coupling**: `cache_hit`/`cache_churn` are meant to sit
//! one per body row, forming a column — same pattern as `claude_changes`/
//! `git_changes` (see `widgets::workspace`/`widgets::git`'s module docs):
//! each `measure` returns `max(own, sibling)`, computed from the SAME
//! `CacheValues` (both widgets always render the same session's cache
//! stats), so the two rows solve to the same width without a real
//! cross-widget reference.

use crate::color::{Rgb, visible_width};
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::CacheValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// A run of same-styled text, in paint order.
type Run = (String, CellStyle);

/// `scanline.cache_hit`: the dim gauge glyph + coloured hit percentage.
pub struct CacheHitWidget {
    pub cache: CacheValues,
}

impl Widget for CacheHitWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let own = runs_width(&hit_runs(&self.cache, &palette));
        let sibling = churn_width(&self.cache);
        Size2 {
            w: own.max(sibling),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        paint_runs(canvas, &hit_runs(&self.cache, ctx.palette));
    }
}

/// `scanline.cache_churn`: the dim, k/M-abbreviated cache-creation churn.
pub struct CacheChurnWidget {
    pub cache: CacheValues,
}

impl Widget for CacheChurnWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let own = runs_width(&churn_runs(&self.cache));
        let sibling = hit_width(&self.cache, &palette);
        Size2 {
            w: own.max(sibling),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, _ctx: &PaintCtx) {
        paint_runs(canvas, &churn_runs(&self.cache));
    }
}

fn runs_width(runs: &[Run]) -> usize {
    runs.iter().map(|(s, _)| visible_width(s)).sum()
}

fn paint_runs(canvas: &mut Canvas, runs: &[Run]) {
    let mut x = 0;
    for (text, style) in runs {
        x += canvas.put_str(x, 0, text, *style);
    }
}

/// `cache_hit`'s own content width, independent of its `cache_churn`
/// sibling — the other half of the cross-widget coupling.
fn hit_width(cache: &CacheValues, palette: &ColorConfig) -> usize {
    runs_width(&hit_runs(cache, palette))
}

/// `cache_churn`'s own content width, independent of its `cache_hit`
/// sibling.
fn churn_width(cache: &CacheValues) -> usize {
    runs_width(&churn_runs(cache))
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

fn hit_runs(cache: &CacheValues, palette: &ColorConfig) -> Vec<Run> {
    let Some(hit_pct) = cache.hit_pct else {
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
    ]
}

fn churn_runs(cache: &CacheValues) -> Vec<Run> {
    let Some(churn) = cache.churn else {
        return Vec::new();
    };
    let dim = CellStyle {
        dim: true,
        ..Default::default()
    };
    vec![(format!("+{}", abbreviate(churn)), dim)]
}
