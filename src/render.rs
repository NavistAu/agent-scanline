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

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use crate::bind::{Binder, DeferredOutcome, MissRecord, Origin, WidgetMeta, bind};
use crate::comb::Fetch;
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

/// Everything one `render` pass needs.
pub struct RenderInput<'a> {
    pub layout_src: &'a str,
    pub style_src: &'a str,
    /// Config-derived custom properties, visible as the root's starting
    /// `vars` — see `cascade::compute`.
    pub defaults: &'a [(String, String)],
    /// The root's width in cells, forced onto `<statusline>`'s taffy node —
    /// see [`solve`].
    pub width: usize,
    /// Resolves every `<widget>` source, renders `<text>` templates, and
    /// expands `<widgets-auto/>` — see [`crate::bind::bind`].
    pub binder: &'a mut dyn Binder,
}

#[derive(Debug)]
pub struct RenderOutput {
    pub rows: Vec<String>,
    pub grid: CellGrid,
    pub tier2_used: bool,
}

/// Runs the full pipeline once. See the module doc for the two-solve
/// container-query protocol. `input.binder` runs (via [`bind`]) after
/// `parse_layout` and before the first cascade: every widget source,
/// `<text>` template and `<widgets-auto/>` slot is resolved before the
/// cascade ever sees the tree, since the cascade needs to know which
/// widgets collapsed (spec §3 "Collapses").
pub fn render(input: &mut RenderInput) -> Result<RenderOutput, LoadError> {
    let t_parse = Instant::now();
    let mut root = parse_layout(input.layout_src)?;
    let sheet = parse_stylesheet(input.style_src)?;
    let parse_us = t_parse.elapsed().as_micros();

    let t_bind = Instant::now();
    let bound = bind(&mut root, input.binder)?;
    let bind_us = t_bind.elapsed().as_micros();

    let (mut widget_boxes, metas, misses, deferred) = bound.into_parts();

    let mut widths: ContainerWidths = HashMap::new();
    widths.insert(0, input.width);

    let t_cascade = Instant::now();
    let cascade1 = compute(&root, &sheet, input.defaults, &widths)?;
    let mut cascade_us = t_cascade.elapsed().as_micros();

    // Built once, from `cascade1`'s tree, and reused for the tier-2 solve
    // below (if any): node indices are stable across the two cascades (see
    // the comment further down), and each widget box can only be moved out
    // of `widget_boxes` once — plan 1 Task 9's per-pass "rebuild" no longer
    // applies now that the boxes themselves are `bind`'s to hand out.
    let mut widget_map = build_widget_map(&cascade1.tree, &mut widget_boxes);

    let t_solve = Instant::now();
    let solved1 = solve(&cascade1.tree, &widget_map, input.width)?;
    let mut solve_us = t_solve.elapsed().as_micros();

    let (tree, solved, tier2_used) = if cascade1.needs_tier2 {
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

        let t_solve2 = Instant::now();
        let solved2 = solve(&cascade2.tree, &widget_map, input.width)?;
        solve_us += t_solve2.elapsed().as_micros();

        (cascade2.tree, solved2, true)
    } else {
        (cascade1.tree, solved1, false)
    };

    // The width-deferred pass (spec §3.1): every `<widget>` whose virtual
    // field references `widget.width` bound a flexible placeholder before
    // the cascade, since bind runs before any solve. Now that the *final*
    // solve is in — after tier 2, if tier 2 ran — each one is evaluated with
    // its solved content width bound and the result replaces its placeholder
    // in the map. Once, never a loop: same cap philosophy as tier 2, and
    // nothing downstream of paint can feed a width back in.
    //
    // A `display: none` node is skipped: it has no rect to render into,
    // paint would ignore it anyway, and an evaluation that can spawn a
    // process (and fail loudly) must not run for a widget nobody can see.
    let t_deferred = Instant::now();
    let mut deferred_fallbacks: HashSet<usize> = HashSet::new();
    for (idx, provider, field) in &deferred {
        let styled = &tree.nodes[*idx];
        if styled.layout.display == crate::style::value::Display::None {
            continue;
        }
        let width = solved.content[*idx].w;
        match input.binder.resolve_deferred(
            provider,
            field,
            width,
            styled.node.line,
            styled.node.col,
        )? {
            DeferredOutcome::Evaluated(widget) => {
                widget_map.insert(*idx, widget);
            }
            DeferredOutcome::Fallback(widget) => {
                // Recorded so the per-widget debug line reports what was
                // actually painted here rather than the bind-time
                // `comb-hit`/placeholder the `WidgetMeta` still describes.
                deferred_fallbacks.insert(*idx);
                // `None` — nothing to fall back to: the placeholder stays,
                // and paints nothing.
                if let Some(widget) = widget {
                    widget_map.insert(*idx, widget);
                }
            }
        }
    }
    let deferred_us = t_deferred.elapsed().as_micros();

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

    log_debug_lines(&tree, &solved, &stats, &metas, &misses, &deferred_fallbacks);
    crate::debug_log!(
        "render: parse={parse_us}µs bind={bind_us}µs cascade={cascade_us}µs solve={solve_us}µs deferred={deferred_us}µs({}) paint={paint_us}µs tier2={tier2_used}",
        deferred.len()
    );

    Ok(RenderOutput {
        rows,
        grid,
        tier2_used,
    })
}

/// Builds the [`WidgetMap`] (keyed by styled-tree node index) by walking
/// `tree`'s [`crate::style::cascade::StyledNode::slot`]s and moving each
/// widget box out of `boxes` (slot-indexed) exactly once.
fn build_widget_map(tree: &StyledTree, boxes: &mut [Option<Box<dyn Widget>>]) -> WidgetMap {
    let mut map: WidgetMap = HashMap::new();
    for (idx, node) in tree.nodes.iter().enumerate() {
        if let Some(slot) = node.slot
            && let Some(widget) = boxes[slot].take()
        {
            map.insert(idx, widget);
        }
    }
    map
}

/// `source=` per spec §7: `fallback` for a native (`Origin::Fallback`,
/// regardless of `fetch` — that's where the value came from, comb or not);
/// otherwise `{plugin,comb}-{hit,stale,miss}` from `origin`/`fetch`, or
/// `unavailable` when the source itself couldn't be reached.
fn source_field(origin: Origin, fetch: &Fetch) -> &'static str {
    match origin {
        Origin::Fallback => "fallback",
        Origin::Plugin => match fetch {
            Fetch::Hit { stale: false, .. } => "plugin-hit",
            Fetch::Hit { stale: true, .. } => "plugin-stale",
            Fetch::Miss => "plugin-miss",
            Fetch::Unavailable => "unavailable",
        },
        Origin::Comb => match fetch {
            Fetch::Hit { stale: false, .. } => "comb-hit",
            Fetch::Hit { stale: true, .. } => "comb-stale",
            Fetch::Miss => "comb-miss",
            Fetch::Unavailable => "unavailable",
        },
    }
}

/// `comb_probe=` per spec §6: the debug-only native probe result, distinct
/// from `source=` (which stays `fallback` regardless).
fn probe_field(fetch: &Fetch) -> &'static str {
    match fetch {
        Fetch::Hit { stale: false, .. } => "hit",
        Fetch::Hit { stale: true, .. } => "stale",
        Fetch::Miss => "miss",
        Fetch::Unavailable => "unavailable",
    }
}

/// One `debug_log!` line per `<widget>` node, per spec §7's shape: source
/// resolved (and from where), measure result, rect assigned, cells painted,
/// and error status. A widget with a slot reads its `kind`/`origin`/`fetch`
/// from `metas` (indexed by slot); a collapsed widget reads its
/// `origin`/`fetch` from `misses` (indexed by node index) instead — a
/// broken `<text>` template never reaches this line, since `bind` aborts
/// the render with a positioned `MarkupError` before `render` gets here.
///
/// `deferred_fallbacks` (node indices) overrides both: a deferred node whose
/// post-solve evaluation hit the generated-default carve-out was painted by
/// its native, not by the widget its bind-time `WidgetMeta` describes, so
/// reporting that meta's `comb-hit` would be a lie.
fn log_debug_lines(
    tree: &StyledTree,
    solved: &Solved,
    stats: &PaintStats,
    metas: &[WidgetMeta],
    misses: &[MissRecord],
    deferred_fallbacks: &HashSet<usize>,
) {
    // Every `debug_log!` write below already no-ops when debug is off, but
    // everything upstream of a write — the `HashMap` build, a per-widget
    // `format!`, the (until now) `.expect()` — would still run on every
    // render regardless. Bail before any of it.
    if !crate::debug::is_enabled() {
        return;
    }

    let miss_by_node: HashMap<usize, (Origin, Fetch)> = misses
        .iter()
        // `_src` goes unused here — this per-widget debug line already has
        // the `src` off the markup node itself (`node.node.src`, below).
        // `MissRecord` still carries its own copy because `bind_test.rs`
        // asserts on it directly, and a future debug line elsewhere might
        // want it without re-deriving it from the tree.
        .map(|(idx, _src, origin, fetch)| (*idx, (*origin, fetch.clone())))
        .collect();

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

        let mut probe = String::new();
        let (source, error) = match node.slot {
            // The deferred pass replaced this node's widget with the native
            // (or with nothing) after the meta was recorded — see this
            // function's doc.
            Some(_) if deferred_fallbacks.contains(&idx) => ("deferred-fallback", "none"),
            Some(slot) => {
                let meta = &metas[slot];
                if let Some(p) = &meta.probe {
                    probe = format!(" comb_probe={}", probe_field(p));
                }
                (source_field(meta.origin, &meta.fetch), "none")
            }
            None => {
                // Downgraded from an `.expect(...)`: `bind_widget` always
                // does exactly one of "give this node a slot" or "record a
                // miss for it", so a node with neither is an internal
                // invariant break, not something a user action can trigger.
                // Degrade to a wrong-but-harmless debug line instead of
                // panicking the whole render over it.
                let (origin, fetch) = miss_by_node
                    .get(&idx)
                    .cloned()
                    .unwrap_or((Origin::Comb, Fetch::Unavailable));
                (source_field(origin, &fetch), "miss")
            }
        };

        let measured = solved.measured.get(&idx).copied().unwrap_or_default();
        let rect = solved.rects[idx];
        let cells = stats.cells.get(&idx).copied().unwrap_or(0);
        crate::debug_log!(
            "widget #{id} src={src} source={source} measure=({},{}) rect=({},{},{},{}) cells={cells} error={error}{probe}",
            measured.w,
            measured.h,
            rect.x,
            rect.y,
            rect.w,
            rect.h
        );
    }
}
