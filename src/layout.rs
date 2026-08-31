use std::collections::HashMap;

use terminal_size::{Width, terminal_size, terminal_size_of};

use taffy::style_helpers::{auto as t_auto, length as t_length, percent as t_percent};

use crate::ansi::sanitize_text;
use crate::color::{Rgb, fg_rgb, reset, visible_width};
use crate::grid::Rect;
use crate::markup::NodeKind;
use crate::style::cascade::{LayoutProps, StyledTree};
use crate::style::value::{
    Align, BoxSizing, Display, Edges, FlexDirection, FlexWrap, Justify, Length, LengthAuto,
    Overflow, Position,
};
use crate::widgets::{Avail, Size2, WidgetMap};

// ─── Taffy adapter (Task 7) ─────────────────────────────────────────────────
//
// Bridges a cascaded `StyledTree` to taffy's flexbox solver: `solve()` walks
// the tree pre-order, builds a `taffy::TaffyTree<usize>` keyed by this
// engine's own node index, and reads the result back into absolute,
// cell-addressed `Rect`s. `Widget`/`Text` nodes are the taffy leaves that
// carry a node-index context; a zero-child `<row>`/`<box>` is also a taffy
// leaf (it just has no context — see the measure closure in `solve()`), and
// always measures zero. Either way, taffy calls back into the measure
// closure to size a leaf, which is the one place a widget's own content ever
// influences layout. This section is additive: the pre-taffy
// `ColumnDef`/`compute_layout*`/`fit_to_width`/`render_bordered_*` machinery
// further below (starting at `ColumnSizing`) is untouched here and stays
// until Task 13 deletes it.

/// The solved layout for one [`StyledTree`], indexed exactly like
/// `StyledTree::nodes` (pre-order; `rects[0]`/`content[0]` are the root).
#[derive(Debug)]
pub struct Solved {
    /// Absolute, border-box rect for every node. A `display: none` node —
    /// and its whole subtree — gets `Rect::default()`.
    pub rects: Vec<Rect>,
    /// Each node's `rects[i]` inset by its own border + padding.
    pub content: Vec<Rect>,
    /// The root's solved height — the statusline's row count.
    pub rows: usize,
    /// The last measure-closure result recorded for each widget/text leaf,
    /// by node index — for the debug line.
    pub measured: HashMap<usize, Size2>,
}

#[derive(Debug)]
pub struct LayoutError(pub String);

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for LayoutError {}

/// Solves `tree`'s flexbox layout at `root_width` cells wide, returning
/// absolute rects for every node. `widgets` supplies the measure function
/// for `<widget>` leaves; a `<widget>` with no entry (an unrecognized
/// `src`) measures as zero-size.
pub fn solve(
    tree: &StyledTree,
    widgets: &WidgetMap,
    root_width: usize,
) -> Result<Solved, LayoutError> {
    let mut ttree: taffy::TaffyTree<usize> = taffy::TaffyTree::new();
    let mut node_ids: Vec<Option<taffy::NodeId>> = vec![None; tree.nodes.len()];
    let root_id = build_taffy_node(&mut ttree, tree, 0, root_width, &mut node_ids)
        .map_err(|e| LayoutError(e.to_string()))?;

    let mut measured: HashMap<usize, Size2> = HashMap::new();

    ttree
        .compute_layout_with_measure(
            root_id,
            taffy::Size {
                width: taffy::AvailableSpace::Definite(root_width as f32),
                height: taffy::AvailableSpace::MaxContent,
            },
            |inputs, _node_id, node_context, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known_dimensions, available_space| {
                        // Every zero-child node routes through this measure
                        // path, not just `<widget>`/`<text>` leaves — an
                        // empty `<row>`/`<box>` does too (see the seam
                        // banner above) — but `build_taffy_node` only
                        // attaches a context to `Widget`/`Text` nodes, so a
                        // context-less node has no widget or text of its
                        // own and always measures zero.
                        let Some(&mut idx) = node_context else {
                            return taffy::Size {
                                width: 0.0,
                                height: 0.0,
                            };
                        };
                        let avail = Avail {
                            width: avail_dim(known_dimensions.width, available_space.width),
                            height: avail_dim(known_dimensions.height, available_space.height),
                        };
                        let size = measure_leaf(tree, widgets, idx, avail);
                        measured.insert(idx, size);
                        taffy::Size {
                            width: size.w as f32,
                            height: size.h as f32,
                        }
                    },
                )
            },
        )
        .map_err(|e| LayoutError(e.to_string()))?;

    let n = tree.nodes.len();
    let mut rects = vec![Rect::default(); n];
    let mut content = vec![Rect::default(); n];
    let accum_ctx = AccumCtx {
        ttree: &ttree,
        tree,
        node_ids: &node_ids,
    };
    accumulate_rects(&accum_ctx, 0, 0.0, 0.0, &mut rects, &mut content)
        .map_err(|e| LayoutError(e.to_string()))?;

    Ok(Solved {
        rows: rects[0].h,
        rects,
        content,
        measured,
    })
}

/// `known` if set, else `available_space` when it names a definite width —
/// `None` (max-content) otherwise.
fn avail_dim(known: Option<f32>, space: taffy::AvailableSpace) -> Option<usize> {
    if let Some(k) = known {
        return Some(k.round().max(0.0) as usize);
    }
    match space {
        taffy::AvailableSpace::Definite(w) => Some(w.round().max(0.0) as usize),
        // MinContent and MaxContent both fold to `None` here, deliberately:
        // neither names an actual cell count, so a widget sees the same
        // "unconstrained" signal either way and can treat `None` uniformly
        // as its own shrink floor (Task 11 note).
        _ => None,
    }
}

/// Measures one taffy leaf that carries a node-index context: a `<text>`
/// node sizes to its sanitized visible width and one row; a `<widget>` node
/// defers to the registry (an unrecognized `src`, absent from `widgets`,
/// measures zero). Never called for a context-less leaf — an empty
/// `<row>`/`<box>` is short-circuited by the measure closure in `solve()`
/// itself before this function is reached.
fn measure_leaf(tree: &StyledTree, widgets: &WidgetMap, idx: usize, avail: Avail) -> Size2 {
    let node = &tree.nodes[idx].node;
    if node.kind == NodeKind::Text {
        let text = node.text.as_deref().unwrap_or("");
        return Size2 {
            w: visible_width(&sanitize_text(text)),
            h: 1,
        };
    }
    widgets
        .get(&idx)
        .map(|w| w.measure(avail))
        .unwrap_or_default()
}

/// Builds the taffy node for `idx`, recursing into children first (taffy
/// needs a child's `NodeId` before it can build the parent). `Widget`/`Text`
/// nodes are taffy leaves with the node index as context; every other kind
/// is a container, even when it currently has no children.
fn build_taffy_node(
    ttree: &mut taffy::TaffyTree<usize>,
    tree: &StyledTree,
    idx: usize,
    root_width: usize,
    node_ids: &mut Vec<Option<taffy::NodeId>>,
) -> Result<taffy::NodeId, taffy::TaffyError> {
    let styled = &tree.nodes[idx];
    let mut style = layout_props_to_style(&styled.layout);
    if idx == 0 {
        // The root's width is the solve's own input, not whatever `width`
        // the stylesheet computed for it.
        style.size.width = t_length(root_width as f32);
    }
    let node_id = if matches!(styled.node.kind, NodeKind::Text | NodeKind::Widget) {
        ttree.new_leaf_with_context(style, idx)?
    } else {
        let mut children = Vec::with_capacity(styled.children.len());
        for &cidx in &styled.children {
            children.push(build_taffy_node(ttree, tree, cidx, root_width, node_ids)?);
        }
        ttree.new_with_children(style, &children)?
    };
    node_ids[idx] = Some(node_id);
    Ok(node_id)
}

/// The read-only handles [`accumulate_rects`] needs at every level of its
/// recursion, bundled so the recursive call stays under clippy's argument
/// count lint.
struct AccumCtx<'a> {
    ttree: &'a taffy::TaffyTree<usize>,
    tree: &'a StyledTree,
    node_ids: &'a [Option<taffy::NodeId>],
}

/// Walks the solved taffy tree pre-order, accumulating each node's absolute
/// border-box rect from its parent's absolute origin plus its own solved
/// relative location. A `display: none` node — detected from our own
/// computed style, not taffy's (whose relative-zero location would
/// otherwise still inherit a nonzero absolute origin from its parent) —
/// leaves its whole subtree at the `Rect::default()` every entry starts at.
///
/// Returns taffy's own `TaffyResult` from `ttree.layout()` unchanged. Every
/// visible node here was just built into `ttree` by this same `solve()`
/// call, so that lookup should never actually fail — but propagating the
/// `Result` (matching `build_taffy_node`'s own `?` uses) costs nothing and
/// turns a violated invariant into a returned `LayoutError` instead of a
/// panic.
fn accumulate_rects(
    ctx: &AccumCtx,
    idx: usize,
    abs_x: f32,
    abs_y: f32,
    rects: &mut [Rect],
    content: &mut [Rect],
) -> Result<(), taffy::TaffyError> {
    let styled = &ctx.tree.nodes[idx];
    if styled.layout.display == Display::None {
        return Ok(());
    }
    let node_id =
        ctx.node_ids[idx].expect("every non-display:none node was built into the taffy tree");
    let layout = ctx.ttree.layout(node_id)?;
    let x = abs_x + layout.location.x;
    let y = abs_y + layout.location.y;
    let w = layout.size.width.round().max(0.0) as usize;
    let h = layout.size.height.round().max(0.0) as usize;
    rects[idx] = Rect {
        x: x.round().max(0.0) as usize,
        y: y.round().max(0.0) as usize,
        w,
        h,
    };
    let inset_top = (layout.border.top + layout.padding.top).round().max(0.0) as usize;
    let inset_right = (layout.border.right + layout.padding.right)
        .round()
        .max(0.0) as usize;
    let inset_bottom = (layout.border.bottom + layout.padding.bottom)
        .round()
        .max(0.0) as usize;
    let inset_left = (layout.border.left + layout.padding.left).round().max(0.0) as usize;
    content[idx] = rects[idx].inset(inset_top, inset_right, inset_bottom, inset_left);

    for &cidx in &styled.children {
        accumulate_rects(ctx, cidx, x, y, rects, content)?;
    }
    Ok(())
}

// ─── LayoutProps → taffy::Style ─────────────────────────────────────────────

fn layout_props_to_style(props: &LayoutProps) -> taffy::Style {
    taffy::Style {
        display: to_display(props.display),
        flex_direction: to_flex_direction(props.flex_direction),
        flex_wrap: to_flex_wrap(props.flex_wrap),
        flex_grow: props.flex_grow,
        flex_shrink: props.flex_shrink,
        flex_basis: to_dimension(props.flex_basis),
        justify_content: Some(to_justify_content(props.justify_content)),
        align_items: Some(to_align_items(props.align_items)),
        align_self: props.align_self.map(to_align_items),
        align_content: Some(to_align_content(props.align_content)),
        gap: taffy::Size {
            width: to_lp(props.column_gap),
            height: to_lp(props.row_gap),
        },
        size: taffy::Size {
            width: to_dimension(props.width),
            height: to_dimension(props.height),
        },
        min_size: taffy::Size {
            width: to_lpa(props.min_width),
            height: to_lpa(props.min_height),
        },
        max_size: taffy::Size {
            width: to_lpa(props.max_width),
            height: to_lpa(props.max_height),
        },
        padding: to_rect_lp(props.padding),
        margin: to_rect_lpa(props.margin),
        border: border_to_rect_lp(props.border),
        position: to_position(props.position),
        overflow: taffy::Point {
            x: to_overflow(props.overflow),
            y: to_overflow(props.overflow),
        },
        box_sizing: to_box_sizing(props.box_sizing),
        ..Default::default()
    }
}

fn to_display(d: Display) -> taffy::Display {
    match d {
        Display::Flex => taffy::Display::Flex,
        Display::None => taffy::Display::None,
    }
}

fn to_flex_direction(d: FlexDirection) -> taffy::FlexDirection {
    match d {
        FlexDirection::Row => taffy::FlexDirection::Row,
        FlexDirection::Column => taffy::FlexDirection::Column,
        FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
        FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
    }
}

fn to_flex_wrap(w: FlexWrap) -> taffy::FlexWrap {
    match w {
        FlexWrap::NoWrap => taffy::FlexWrap::NoWrap,
        FlexWrap::Wrap => taffy::FlexWrap::Wrap,
        FlexWrap::WrapReverse => taffy::FlexWrap::WrapReverse,
    }
}

fn to_justify_content(j: Justify) -> taffy::JustifyContent {
    match j {
        Justify::Start => taffy::JustifyContent::FLEX_START,
        Justify::End => taffy::JustifyContent::FLEX_END,
        Justify::Center => taffy::JustifyContent::CENTER,
        Justify::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
        Justify::SpaceAround => taffy::JustifyContent::SPACE_AROUND,
        Justify::SpaceEvenly => taffy::JustifyContent::SPACE_EVENLY,
    }
}

fn to_align_items(a: Align) -> taffy::AlignItems {
    match a {
        Align::Start => taffy::AlignItems::FLEX_START,
        Align::End => taffy::AlignItems::FLEX_END,
        Align::Center => taffy::AlignItems::CENTER,
        Align::Stretch => taffy::AlignItems::STRETCH,
    }
}

fn to_align_content(a: Align) -> taffy::AlignContent {
    match a {
        Align::Start => taffy::AlignContent::FLEX_START,
        Align::End => taffy::AlignContent::FLEX_END,
        Align::Center => taffy::AlignContent::CENTER,
        Align::Stretch => taffy::AlignContent::STRETCH,
    }
}

fn to_position(p: Position) -> taffy::Position {
    match p {
        Position::Relative => taffy::Position::Relative,
        Position::Absolute => taffy::Position::Absolute,
    }
}

fn to_overflow(o: Overflow) -> taffy::Overflow {
    match o {
        Overflow::Visible => taffy::Overflow::Visible,
        Overflow::Hidden => taffy::Overflow::Hidden,
    }
}

fn to_box_sizing(b: BoxSizing) -> taffy::BoxSizing {
    match b {
        BoxSizing::BorderBox => taffy::BoxSizing::BorderBox,
        BoxSizing::ContentBox => taffy::BoxSizing::ContentBox,
    }
}

fn to_dimension(l: LengthAuto) -> taffy::Dimension {
    match l {
        LengthAuto::Auto => t_auto(),
        LengthAuto::Len(Length::Cells(n)) => t_length(n as f32),
        LengthAuto::Len(Length::Percent(p)) => t_percent(p / 100.0),
    }
}

/// `Length` → taffy's `LengthPercentage` — no `auto` variant, for the
/// properties (padding, gap, border) that never allow one.
fn to_lp(l: Length) -> taffy::LengthPercentage {
    match l {
        Length::Cells(n) => t_length(n as f32),
        Length::Percent(p) => t_percent(p / 100.0),
    }
}

/// `LengthAuto` → taffy's `LengthPercentageAuto` — the `auto`-capable
/// counterpart to `LengthPercentage`, for margin/size/min-size/max-size.
fn to_lpa(l: LengthAuto) -> taffy::LengthPercentageAuto {
    match l {
        LengthAuto::Auto => t_auto(),
        LengthAuto::Len(Length::Cells(n)) => t_length(n as f32),
        LengthAuto::Len(Length::Percent(p)) => t_percent(p / 100.0),
    }
}

/// An `Edges<Length>` (padding) as taffy's `Rect<LengthPercentage>`.
fn to_rect_lp(e: Edges<Length>) -> taffy::Rect<taffy::LengthPercentage> {
    taffy::Rect {
        left: to_lp(e.left),
        right: to_lp(e.right),
        top: to_lp(e.top),
        bottom: to_lp(e.bottom),
    }
}

/// An `Edges<LengthAuto>` (margin) as taffy's `Rect<LengthPercentageAuto>`.
fn to_rect_lpa(e: Edges<LengthAuto>) -> taffy::Rect<taffy::LengthPercentageAuto> {
    taffy::Rect {
        left: to_lpa(e.left),
        right: to_lpa(e.right),
        top: to_lpa(e.top),
        bottom: to_lpa(e.bottom),
    }
}

fn border_to_rect_lp(e: Edges<u8>) -> taffy::Rect<taffy::LengthPercentage> {
    taffy::Rect {
        left: t_length(e.left as f32),
        right: t_length(e.right as f32),
        top: t_length(e.top as f32),
        bottom: t_length(e.bottom as f32),
    }
}

// ─── Column sizing types ──────────────────────────────────────────────────────

/// How a column's width is determined during layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnSizing {
    /// Always exactly this many characters wide.
    Fixed(usize),
    /// Expands to fill available space.
    Flex,
    /// Like Fixed but may be dropped when the terminal is too narrow.
    Droppable(usize),
}

/// Definition of a single column passed to the layout engine.
#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub sizing: ColumnSizing,
    /// Minimum width; a Flex column will never be allocated less than this.
    pub min: usize,
}

/// Result returned by `compute_layout`.
#[derive(Debug, Clone)]
pub struct LayoutResult {
    /// Allocated width for each column (in the same order as the input slice).
    /// Dropped columns have width 0.
    pub widths: Vec<usize>,
    /// Indices of columns that were dropped to make the layout fit.
    pub dropped: Vec<usize>,
    /// Padding (spaces) inserted between consecutive non-dropped columns.
    pub padding: usize,
}

// ─── Terminal width detection ─────────────────────────────────────────────────

/// Returns the current terminal width in columns.
///
/// Detection order:
/// 1. `$COLUMNS` — preferred because Claude Code sets this to the statusline
///    area width; `/dev/tty` would return the outer terminal (tmux pane) width,
///    which is wider than the statusline area and causes line wrapping.
/// 2. `terminal_size` on stdout/stderr/stdin (works for direct terminal use).
/// 3. `terminal_size_of` on stderr explicitly.
/// 4. `/dev/tty` as last resort when all fds are pipes.
/// 5. Fallback: 80
pub fn terminal_width() -> usize {
    // 1. $COLUMNS — Claude Code sets this for statusline commands.
    if let Ok(val) = std::env::var("COLUMNS") {
        if let Ok(w) = val.trim().parse::<usize>() {
            if w > 0 {
                return w;
            }
        }
    }

    // 2. Try via the crate's built-in probe (stdout → stderr → stdin).
    if let Some((Width(w), _)) = terminal_size() {
        return w as usize;
    }

    // 3. Explicitly try stderr using a borrowed fd.
    #[cfg(unix)]
    {
        use std::os::unix::io::BorrowedFd;
        let borrowed = unsafe { BorrowedFd::borrow_raw(2) };
        if let Some((Width(w), _)) = terminal_size_of(borrowed) {
            return w as usize;
        }
    }

    // 4. Open /dev/tty directly — works when all fds are pipes (e.g. Claude
    //    Code statusline commands where stdin/stdout/stderr are all piped).
    #[cfg(unix)]
    {
        use std::fs::File;
        use std::os::unix::io::AsRawFd;
        if let Ok(tty) = File::open("/dev/tty") {
            let borrowed = unsafe { std::os::unix::io::BorrowedFd::borrow_raw(tty.as_raw_fd()) };
            if let Some((Width(w), _)) = terminal_size_of(borrowed) {
                return w as usize;
            }
        }
    }

    // 5. Hardcoded fallback.
    80
}

/// Columns Claude Code's statusline frame consumes: a 2-column left indent
/// plus a 2-column right margin. Claude Code truncates any statusline content
/// longer than `$COLUMNS - CC_STATUSLINE_INSET` with an ellipsis, so the
/// right-most column is cut off if the render path spends the full width.
pub const CC_STATUSLINE_INSET: usize = 4;

/// Usable statusline width for a terminal of `terminal_width` columns.
///
/// Kept separate from [`terminal_width`] so the budget arithmetic is testable
/// without touching `$COLUMNS`.
pub fn statusline_width(terminal_width: usize) -> usize {
    terminal_width.saturating_sub(CC_STATUSLINE_INSET)
}

// ─── Layout computation ───────────────────────────────────────────────────────

/// Computes column widths that fit within `total_width`.
///
/// `min_padding` is the minimum number of spaces between adjacent columns.
pub fn compute_layout(cols: &[ColumnDef], total_width: usize, min_padding: usize) -> LayoutResult {
    // Reserve 2 chars for leading indent. Per-column borders (│ │) are
    // handled separately — each column costs +2 for its left/right borders,
    // plus 1 space between adjacent columns. With N columns:
    // overhead = 2 (indent) + 2*N (borders) + (N-1) (gaps)
    // This is accounted for here by reserving a generous base and letting
    // the column count determine the rest.
    let inner_width = total_width.saturating_sub(2);

    // Build the working set — we may progressively drop Droppable columns.
    // Track which original indices are still active.
    let mut active: Vec<usize> = (0..cols.len()).collect();

    // Attempt to fit columns, dropping Droppable ones from the end if needed.
    loop {
        if let Some(result) = try_fit(cols, &active, inner_width, min_padding) {
            return result;
        }

        // Find the last Droppable column in the active set.
        let drop_pos = active
            .iter()
            .rposition(|&i| matches!(cols[i].sizing, ColumnSizing::Droppable(_)));

        match drop_pos {
            Some(pos) => {
                active.remove(pos);
            }
            None => {
                // Nothing left to drop — return a best-effort layout with all
                // remaining columns at their minimum widths.
                return force_fit(cols, &active, inner_width, min_padding);
            }
        }
    }
}

/// Attempts to allocate widths for the active columns.  Returns `None` if the
/// columns don't fit within `inner_width`.
fn try_fit(
    cols: &[ColumnDef],
    active: &[usize],
    inner_width: usize,
    min_padding: usize,
) -> Option<LayoutResult> {
    let num_active = active.len();
    if num_active == 0 {
        return Some(LayoutResult {
            widths: vec![0; cols.len()],
            dropped: (0..cols.len()).collect(),
            padding: min_padding,
        });
    }

    // Padding gaps between columns (num_active - 1 gaps).
    let total_padding = min_padding * num_active.saturating_sub(1);

    // Fixed/Droppable columns take their prescribed width; Flex columns take
    // at least their minimum.
    let mut fixed_total: usize = 0;
    let mut flex_min_total: usize = 0;
    let mut flex_count: usize = 0;

    for &i in active {
        match cols[i].sizing {
            ColumnSizing::Fixed(w) | ColumnSizing::Droppable(w) => fixed_total += w,
            ColumnSizing::Flex => {
                flex_min_total += cols[i].min;
                flex_count += 1;
            }
        }
    }

    let needed = fixed_total + flex_min_total + total_padding;
    if needed > inner_width {
        return None;
    }

    // Distribute surplus space equally among Flex columns.
    let surplus = inner_width - needed;
    let flex_bonus = if flex_count > 0 {
        surplus / flex_count
    } else {
        0
    };

    // Build the final widths vector (dropped columns have width 0).
    let mut widths = vec![0usize; cols.len()];
    for &i in active {
        widths[i] = match cols[i].sizing {
            ColumnSizing::Fixed(w) | ColumnSizing::Droppable(w) => w,
            ColumnSizing::Flex => cols[i].min + flex_bonus,
        };
    }

    let dropped: Vec<usize> = (0..cols.len()).filter(|i| !active.contains(i)).collect();

    Some(LayoutResult {
        widths,
        dropped,
        padding: min_padding,
    })
}

/// Force-fits the remaining active columns into `inner_width` even if they
/// don't fully fit — used as a last resort when nothing can be dropped.
fn force_fit(
    cols: &[ColumnDef],
    active: &[usize],
    _inner_width: usize,
    min_padding: usize,
) -> LayoutResult {
    let mut widths = vec![0usize; cols.len()];
    for &i in active {
        widths[i] = match cols[i].sizing {
            ColumnSizing::Fixed(w) | ColumnSizing::Droppable(w) => w,
            ColumnSizing::Flex => cols[i].min,
        };
    }
    let dropped: Vec<usize> = (0..cols.len()).filter(|i| !active.contains(i)).collect();
    LayoutResult {
        widths,
        dropped,
        padding: min_padding,
    }
}

/// Like `compute_layout`, but when the column at `adapt_idx` would be
/// dropped, retries the layout with that column shrunk to `compact_width`
/// before giving up on it. Returns the layout plus whether the compact
/// variant is in effect (callers render different content for it).
pub fn compute_layout_adaptive(
    cols: &[ColumnDef],
    total_width: usize,
    min_padding: usize,
    adapt_idx: usize,
    compact_width: usize,
) -> (LayoutResult, bool) {
    let first = compute_layout(cols, total_width, min_padding);
    if !first.dropped.contains(&adapt_idx) {
        return (first, false);
    }

    let mut compact_cols = cols.to_vec();
    compact_cols[adapt_idx] = ColumnDef {
        sizing: ColumnSizing::Droppable(compact_width),
        min: compact_width,
    };
    let second = compute_layout(&compact_cols, total_width, min_padding);
    let used_compact = !second.dropped.contains(&adapt_idx);
    (second, used_compact)
}

// ─── String fitting ───────────────────────────────────────────────────────────

/// Fits `s` into exactly `width` visible columns.
///
/// - If the visible width is already `width`, returns the string unchanged.
/// - If shorter, pads with trailing spaces.
/// - If longer, truncates to `width` visible columns while copying ANSI
///   escape sequences through verbatim (colors survive truncation), then
///   appends a reset so an open color never bleeds past the cut.
pub fn fit_to_width(s: &str, width: usize) -> String {
    let vw = visible_width(s);
    if vw == width {
        return s.to_string();
    }
    if vw < width {
        // Pad to the right.
        let pad = width - vw;
        let mut out = s.to_string();
        for _ in 0..pad {
            out.push(' ');
        }
        return out;
    }

    // vw > width: walk the string, copying escape sequences (zero visible
    // width) and counting printable chars until the budget is spent. Escape
    // parsing mirrors `strip_ansi`.
    let mut out = String::new();
    let mut current_width = 0usize;
    let mut had_ansi = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            had_ansi = true;
            out.push(c);
            if chars.peek() == Some(&'[') {
                out.push(chars.next().unwrap()); // '['
                for ch in chars.by_ref() {
                    out.push(ch);
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            } else if let Some(ch) = chars.next() {
                // Non-CSI: ESC plus a single byte (e.g. ESC c)
                out.push(ch);
            }
            continue;
        }
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if current_width + cw > width {
            break;
        }
        out.push(c);
        current_width += cw;
    }
    // If a wide character caused us to stop one short, pad with a space.
    while current_width < width {
        out.push(' ');
        current_width += 1;
    }
    if had_ansi {
        out.push_str(reset());
    }
    out
}

// ─── Bordered frame rendering ─────────────────────────────────────────────────

/// Renders a two-row frame with only a left accent border.
///
/// Returns a 2-line string (each line terminated with `\n`):
///   1. First content row
///   2. Second content row
///
/// The left border is `▐` (FULL RIGHT HALF BLOCK) colored with `border_color`.
/// Content fills to the terminal edge with no right/top/bottom borders.
pub fn render_bordered_frame(
    line1: &str,
    line2: &str,
    total_width: usize,
    border_color: Rgb,
) -> String {
    let inner_width = total_width.saturating_sub(1);

    let color = fg_rgb(border_color);
    let rst = reset();

    let content1 = fit_to_width(line1, inner_width);
    let content2 = fit_to_width(line2, inner_width);

    let row1 = format!("{color}▐{rst}{content1}");
    let row2 = format!("{color}▐{rst}{content2}");

    format!("{row1}\n{row2}\n")
}

/// Like `render_bordered_frame` but returns the two rows separately.
///
/// This is used when each row must be written via a separate `println!`
/// call (Claude Code counts each print statement as a separate status row).
pub fn render_bordered_rows(
    line1: &str,
    line2: &str,
    total_width: usize,
    border_color: Rgb,
) -> (String, String) {
    let inner_width = total_width.saturating_sub(1);

    let color = fg_rgb(border_color);
    let rst = reset();

    let content1 = fit_to_width(line1, inner_width);
    let content2 = fit_to_width(line2, inner_width);

    (
        format!("{color}▐{rst}{content1}"),
        format!("{color}▐{rst}{content2}"),
    )
}
