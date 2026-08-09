use terminal_size::{Width, terminal_size, terminal_size_of};

use crate::color::{Rgb, fg_rgb, reset, visible_width};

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
