//! The pipeline: `layout.html` + `style.css` source strings in, ANSI rows
//! out (spec §3's diagram, §7 "two tiers").
//!
//! [`render`] runs the load (markup + stylesheet parse), the cascade, the
//! taffy solve, and paint, in that order — re-running cascade and solve
//! exactly once more when the first cascade reports
//! [`CascadeOutput::needs_tier2`] (a `@container` query against a box whose
//! width is itself flex-derived, unknowable before any solve runs). Two
//! solves, hard cap, never a loop: the second cascade is required to report
//! `needs_tier2 == false`, since every container width it could have needed
//! is now in `widths` — a second `true` is a bug in the cascade's own lint
//! (`cascade.rs`'s load-time cycle lint is what makes this cap sound), not a
//! condition this pipeline retries.

use std::collections::HashMap;
use std::time::Instant;

use crate::grid::CellGrid;
use crate::layout::{LayoutError, Solved, solve};
use crate::markup::{MarkupError, NodeKind, parse_layout};
use crate::paint::{PaintStats, paint};
use crate::style::cascade::{ContainerWidths, StyledTree, compute};
use crate::style::parse::{StyleError, StyleSource, parse_stylesheet};
use crate::style::value::ContainerType;
use crate::widgets::{Widget, WidgetMap};

// ─── LoadError ────────────────────────────────────────────────────────────

/// Everything that can fail while turning `layout.html` + `style.css` source
/// into a [`RenderOutput`]. Every variant's [`Display`](std::fmt::Display)
/// names the file it came from, matching the position convention
/// `MarkupError`/`StyleError` already use (`{line}:{col}: {msg}`) with a
/// `layout.html:`/`style.css:` prefix — a `StyleError` with
/// [`StyleSource::Inline`] still reports `layout.html:`, since that's where
/// the offending `style="..."` attribute actually lives.
#[derive(Debug)]
pub enum LoadError {
    Markup(MarkupError),
    Style(StyleError),
    Layout(LayoutError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Markup(e) => write!(f, "layout.html:{e}"),
            LoadError::Style(e) => {
                let file = match e.source {
                    StyleSource::Stylesheet => "style.css",
                    StyleSource::Inline => "layout.html",
                };
                write!(f, "{file}:{e}")
            }
            LoadError::Layout(e) => write!(f, "layout: {e}"),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Markup(e) => Some(e),
            LoadError::Style(e) => Some(e),
            LoadError::Layout(e) => Some(e),
        }
    }
}

impl From<MarkupError> for LoadError {
    fn from(e: MarkupError) -> Self {
        LoadError::Markup(e)
    }
}

impl From<StyleError> for LoadError {
    fn from(e: StyleError) -> Self {
        LoadError::Style(e)
    }
}

impl From<LayoutError> for LoadError {
    fn from(e: LayoutError) -> Self {
        LoadError::Layout(e)
    }
}

// ─── render ─────────────────────────────────────────────────────────────

/// A widget lookup by `src`: `None` for an unrecognized `src` is not an
/// error in this plan — the `<widget>` node simply renders empty (plan 2
/// defines miss semantics per widget kind).
pub struct RenderInput<'a> {
    pub layout_src: &'a str,
    pub style_src: &'a str,
    /// Config-derived custom properties, visible as the root's starting
    /// `vars` — see `cascade::compute`.
    pub defaults: &'a [(String, String)],
    /// The root's width in cells, forced onto `<statusline>`'s taffy node —
    /// see [`solve`].
    pub width: usize,
    pub registry: &'a dyn Fn(&str) -> Option<Box<dyn Widget>>,
}

pub struct RenderOutput {
    pub rows: Vec<String>,
    pub grid: CellGrid,
    pub tier2_used: bool,
}

/// Runs the full pipeline once. See the module doc for the two-solve
/// container-query protocol.
pub fn render(input: &RenderInput) -> Result<RenderOutput, LoadError> {
    let t_parse = Instant::now();
    let root = parse_layout(input.layout_src)?;
    let sheet = parse_stylesheet(input.style_src)?;
    let parse_us = t_parse.elapsed().as_micros();

    let mut widths: ContainerWidths = HashMap::new();
    widths.insert(0, input.width);

    let t_cascade = Instant::now();
    let cascade1 = compute(&root, &sheet, input.defaults, &widths)?;
    let mut cascade_us = t_cascade.elapsed().as_micros();

    let widget_map1 = build_widget_map(&cascade1.tree, input.registry);

    let t_solve = Instant::now();
    let solved1 = solve(&cascade1.tree, &widget_map1, input.width)?;
    let mut solve_us = t_solve.elapsed().as_micros();

    let (tree, solved, widget_map, tier2_used) = if cascade1.needs_tier2 {
        for (idx, node) in cascade1.tree.nodes.iter().enumerate() {
            if node.container_type == ContainerType::InlineSize {
                widths.insert(idx, solved1.rects[idx].w);
            }
        }

        let t_cascade2 = Instant::now();
        let cascade2 = compute(&root, &sheet, input.defaults, &widths)?;
        cascade_us += t_cascade2.elapsed().as_micros();
        if cascade2.needs_tier2 {
            return Err(LoadError::Layout(LayoutError(
                "cascade still needs tier 2 after every container width was resolved — bug"
                    .to_string(),
            )));
        }

        let widget_map2 = build_widget_map(&cascade2.tree, input.registry);

        let t_solve2 = Instant::now();
        let solved2 = solve(&cascade2.tree, &widget_map2, input.width)?;
        solve_us += t_solve2.elapsed().as_micros();

        (cascade2.tree, solved2, widget_map2, true)
    } else {
        (cascade1.tree, solved1, widget_map1, false)
    };

    let t_paint = Instant::now();
    // The grid is always exactly `input.width` cells, regardless of what
    // `rects[0].w` came out of the solve: `solve()` forces the root taffy
    // node's `size.width` to `input.width`, but a stylesheet `min-width`/
    // `max-width` on `<statusline>` still clamps the *computed* width taffy
    // solves against, so `rects[0].w` can come out smaller. That's fine —
    // the layout just occupies the left part of the full-width grid; see
    // Task 9's spec for why this isn't special-cased.
    let mut grid = CellGrid::new(input.width, solved.rows.max(1));
    let stats = paint(&tree, &solved, &widget_map, &mut grid);
    let paint_us = t_paint.elapsed().as_micros();

    let rows = grid.to_ansi_rows();

    log_debug_lines(&tree, &solved, &widget_map, &stats);
    crate::debug_log!(
        "render: parse={parse_us}µs cascade={cascade_us}µs solve={solve_us}µs paint={paint_us}µs tier2={tier2_used}"
    );

    Ok(RenderOutput {
        rows,
        grid,
        tier2_used,
    })
}

/// Looks up a [`Widget`] instance for every `<widget>` node in `tree` via
/// `registry`, keyed by node index. A node whose `src` the registry doesn't
/// recognize gets no entry.
fn build_widget_map(
    tree: &StyledTree,
    registry: &dyn Fn(&str) -> Option<Box<dyn Widget>>,
) -> WidgetMap {
    let mut map: WidgetMap = HashMap::new();
    for (idx, node) in tree.nodes.iter().enumerate() {
        if node.node.kind != NodeKind::Widget {
            continue;
        }
        let src = node.node.src.as_deref().unwrap_or("");
        if let Some(widget) = registry(src) {
            map.insert(idx, widget);
        }
    }
    map
}

/// One `debug_log!` line per `<widget>` node, per spec §7's shape. Native
/// widgets in this plan always resolve from in-memory values, so `source` is
/// `fallback` when the registry recognized the `src` and `missing`
/// otherwise, and `error` is always `none` — natives cannot fail.
fn log_debug_lines(tree: &StyledTree, solved: &Solved, widget_map: &WidgetMap, stats: &PaintStats) {
    for (idx, node) in tree.nodes.iter().enumerate() {
        if node.node.kind != NodeKind::Widget {
            continue;
        }
        let src = node.node.src.as_deref().unwrap_or("");
        let source = if widget_map.contains_key(&idx) {
            "fallback"
        } else {
            "missing"
        };
        let measured = solved.measured.get(&idx).copied().unwrap_or_default();
        let rect = solved.rects[idx];
        let cells = stats.cells.get(&idx).copied().unwrap_or(0);
        crate::debug_log!(
            "widget #{idx} src={src} source={source} measure=({},{}) rect=({},{},{},{}) cells={cells} error=none",
            measured.w,
            measured.h,
            rect.x,
            rect.y,
            rect.w,
            rect.h
        );
    }
}
