//! The pipeline: `layout.html` + `style.css` source strings in, ANSI rows
//! out (spec §3's diagram, §7 "two tiers").
//!
//! [`render`] runs the load (markup + stylesheet parse), the cascade, the
//! taffy solve, and paint, in that order — re-running cascade and solve
//! exactly once more when the first cascade reports
//! [`CascadeOutput::needs_tier2`] (a `@container` query against a box whose
//! width is itself flex-derived, unknowable before any solve runs). Two
//! solves, hard cap, never a loop: the second cascade is expected to report
//! `needs_tier2 == false`, since every container width the *first* cascade's
//! `@container` conditions could have needed is now in `widths`. A second
//! `true` is reachable from user config, not just a bug — a rule that sets
//! `container-type: inline-size` itself from inside a `@container` block
//! (rather than unconditionally) can introduce a *new* container the first
//! pass never saw, whose width is still unknown on the second pass. That
//! case is a load error, not a third solve.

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

/// Which of the two user-editable config files a [`LoadError`] names, per
/// [`LoadError::source_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFile {
    Layout,
    Style,
}

impl LoadError {
    /// The file this error's message names (matching its `Display` prefix),
    /// so a caller that knows whether that file came from a user's disk or
    /// the built-in default can say so — `main.rs` uses this to tell "your
    /// style.css" apart from "the built-in style.css" in the printed error.
    /// `None` for [`LoadError::Layout`]: a solve-time error isn't
    /// attributable to one file over the other.
    pub fn source_file(&self) -> Option<SourceFile> {
        match self {
            LoadError::Markup(_) => Some(SourceFile::Layout),
            LoadError::Style(e) => Some(match e.source {
                StyleSource::Stylesheet => SourceFile::Style,
                StyleSource::Inline => SourceFile::Layout,
            }),
            LoadError::Layout(_) => None,
        }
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

#[derive(Debug)]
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
        // Node indices are stable across the two cascades: `cascade::build_node`
        // walks `root`'s markup tree pre-order and pushes every node it visits
        // — display:none included, nothing skipped — so both calls to
        // `compute(&root, ...)` below produce a `StyledTree` with the exact
        // same index for the exact same markup node. That's what lets
        // `solved1.rects[idx]` (measured against cascade1's tree) key
        // `widths` for cascade2's tree without translation.
        //
        // Index 0 (the root) is excluded: its query width is `input.width`
        // by definition (spec §7 evaluates root queries against
        // `statusline_width`), already seeded above — overwriting it with
        // `solved1.rects[0].w` would substitute a stylesheet-clamped root
        // width (see the grid-sizing note below) for the real one.
        for (idx, node) in cascade1.tree.nodes.iter().enumerate() {
            if idx != 0 && node.container_type == ContainerType::InlineSize {
                widths.insert(idx, solved1.rects[idx].w);
            }
        }

        let t_cascade2 = Instant::now();
        let cascade2 = compute(&root, &sheet, input.defaults, &widths)?;
        // Second pass folds into the same buckets as the first — there's no
        // separate "tier2 time" reported; `tier2=true` in the totals line
        // below is the marker that these buckets cover two passes, not one.
        cascade_us += t_cascade2.elapsed().as_micros();
        if cascade2.needs_tier2 {
            return Err(LoadError::Layout(LayoutError(
                "a @container condition still resolves to a container of unknown width after \
                 two passes — a rule that sets container-type from inside a @container block \
                 can cause this"
                    .to_string(),
            )));
        }

        // Rebuilt rather than reused: `kind`/`src` come straight off the
        // markup node, so today's registry-lookup rebuild produces a map
        // identical to `widget_map1`. It stays a rebuild (matching the task's
        // literal instruction) because plan 2's `Bound::into_parts` may bind
        // per-tree instead of per-src, at which point reuse would be wrong.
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
        // The markup `id` when the author gave one — plan 2's own
        // acceptance criterion greps a debug line for `widget #chronoclaude`,
        // and `markup::parse_layout` enforces `id` uniqueness, so it's a
        // stable, meaningful handle. Falls back to the node index for an
        // unidentified `<widget>`.
        let id = node
            .node
            .id
            .as_deref()
            .map(str::to_string)
            .unwrap_or_else(|| idx.to_string());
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
            "widget #{id} src={src} source={source} measure=({},{}) rect=({},{},{},{}) cells={cells} error=none",
            measured.w,
            measured.h,
            rect.x,
            rect.y,
            rect.w,
            rect.h
        );
    }
}
