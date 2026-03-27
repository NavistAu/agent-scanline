use terminal_size::{Width, terminal_size, terminal_size_of};

use crate::color::{Rgb, fg_rgb, reset, strip_ansi, visible_width};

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
/// 1. `terminal_size` on stdout (this already probes stdout, stderr, stdin)
/// 2. `terminal_size_of` on stderr explicitly (handles piped stdout cases where
///    the crate's internal ordering might miss it)
/// 3. `$COLUMNS` environment variable
/// 4. Fallback: 80
pub fn terminal_width() -> usize {
    // 1. Try via the crate's built-in probe (stdout → stderr → stdin).
    if let Some((Width(w), _)) = terminal_size() {
        return w as usize;
    }

    // 2. Explicitly try stderr using a borrowed fd — no ownership transferred,
    //    so the fd is never closed.
    #[cfg(unix)]
    {
        use std::os::unix::io::BorrowedFd;
        // SAFETY: fd 2 (stderr) is valid and open for the entire process lifetime.
        let borrowed = unsafe { BorrowedFd::borrow_raw(2) };
        if let Some((Width(w), _)) = terminal_size_of(borrowed) {
            return w as usize;
        }
    }

    // 3. $COLUMNS
    if let Ok(val) = std::env::var("COLUMNS") {
        if let Ok(w) = val.trim().parse::<usize>() {
            if w > 0 {
                return w;
            }
        }
    }

    // 4. Hardcoded fallback.
    80
}

// ─── Layout computation ───────────────────────────────────────────────────────

/// Computes column widths that fit within `total_width`.
///
/// `min_padding` is the minimum number of spaces between adjacent columns.
pub fn compute_layout(cols: &[ColumnDef], total_width: usize, min_padding: usize) -> LayoutResult {
    // Reserve 2 characters for the left thick border (▐ is a 1-column wide
    // block element) and the right thin border (│).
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

// ─── String fitting ───────────────────────────────────────────────────────────

/// Fits `s` into exactly `width` visible columns.
///
/// - If the visible width is already `width`, returns the string unchanged.
/// - If shorter, pads with trailing spaces.
/// - If longer, strips ANSI codes, truncates the plain text to `width`, then
///   pads back to `width` (no re-coloring after truncation).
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

    // vw > width: strip ANSI, truncate by character until visible width fits,
    // then pad to `width` if necessary (wide chars can overshoot by 1).
    let plain = strip_ansi(s);
    let mut out = String::new();
    let mut current_width = 0usize;
    for ch in plain.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if current_width + cw > width {
            break;
        }
        out.push(ch);
        current_width += cw;
    }
    // If a wide character caused us to stop one short, pad with a space.
    while current_width < width {
        out.push(' ');
        current_width += 1;
    }
    out
}

// ─── Bordered frame rendering ─────────────────────────────────────────────────

/// Renders a two-row bordered frame.
///
/// Returns a 4-line string (each line terminated with `\n`):
///   1. Top border
///   2. First content row
///   3. Second content row
///   4. Bottom border
///
/// Border characters:
///   - Left:           `▐` (FULL RIGHT HALF BLOCK, colored with `border_color`)
///   - Top/bottom fill: `─`
///   - Top-right corner: `┐`
///   - Bottom-right corner: `┘`
///   - Right border:   `│`
pub fn render_bordered_frame(
    line1: &str,
    line2: &str,
    total_width: usize,
    border_color: Rgb,
) -> String {
    // inner_width is the space between the left border char and right border char.
    let inner_width = total_width.saturating_sub(2);

    let color = fg_rgb(border_color);
    let rst = reset();

    // Top border: color + ▐ + ─×inner + ┐ + reset
    let top_fill = "─".repeat(inner_width);
    let top = format!("{color}▐{top_fill}┐{rst}");

    // Bottom border: color + ▐ + ─×inner + ┘ + reset
    let bottom_fill = "─".repeat(inner_width);
    let bottom = format!("{color}▐{bottom_fill}┘{rst}");

    // Content rows: left border + padded content + right border
    let content1 = fit_to_width(line1, inner_width);
    let content2 = fit_to_width(line2, inner_width);

    let row1 = format!("{color}▐{rst}{content1}{color}│{rst}");
    let row2 = format!("{color}▐{rst}{content2}{color}│{rst}");

    format!("{top}\n{row1}\n{row2}\n{bottom}\n")
}
