//! Cell-addressable render surface for the declarative layout engine.
//!
//! Widgets and the painter write into a [`CellGrid`] exclusively through a
//! [`Canvas`], which clips every write to a [`Rect`]. A widget has no way to
//! address a cell outside its clip because the `Canvas` API offers none —
//! this is the structural rect guarantee (spec §5). That clip is the node's
//! own nominal rect and may itself extend past the grid's physical bounds
//! (see [`Canvas::new`]); every write still lands only where the clip and
//! the grid both agree, never beyond. The one exception: a write at a clip
//! edge may blank the orphaned half of a wide character sitting in the
//! immediately adjacent cell (see `clear_wide_at`) — that cleanup only ever
//! writes a space over a dangling half, never content, so it cannot be used
//! to place a character outside the clip. The grid is flattened to
//! ANSI-styled row strings by [`CellGrid::to_ansi_rows`], coalescing runs of
//! identical style into a single SGR sequence.

use crate::color::Rgb;
use unicode_width::UnicodeWidthChar;

// ─── Rect ──────────────────────────────────────────────────────────────────

/// An axis-aligned region of the grid, in cell coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    /// Shrinks the rect by the given margins on each side (clamped at 0).
    pub fn inset(&self, top: usize, right: usize, bottom: usize, left: usize) -> Rect {
        Rect {
            x: self.x + left,
            y: self.y + top,
            w: self.w.saturating_sub(left + right),
            h: self.h.saturating_sub(top + bottom),
        }
    }

    /// True if the rect has zero area.
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

/// The overlap of two rects, or a zero-area rect if they don't overlap.
fn intersect(a: Rect, b: Rect) -> Rect {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.w).min(b.x + b.w);
    let y2 = (a.y + a.h).min(b.y + b.h);
    if x2 <= x1 || y2 <= y1 {
        Rect {
            x: x1,
            y: y1,
            w: 0,
            h: 0,
        }
    } else {
        Rect {
            x: x1,
            y: y1,
            w: x2 - x1,
            h: y2 - y1,
        }
    }
}

// ─── CellStyle / Cell ──────────────────────────────────────────────────────

/// SGR attributes for a single cell. `bg: None` means "transparent" — see
/// [`Canvas::put`] for how that interacts with writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CellStyle {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
}

/// One cell of the grid. `ch == '\0'` marks the continuation half of a wide
/// character occupying the previous cell.
///
/// Grid-wide invariant: a `'\0'` cell is always immediately preceded (same
/// row) by the width-2 character it continues; a width-2 character never
/// occupies the last column of a row; `'\0'` never occupies column 0. Every
/// mutation goes through [`Canvas::place`], which restores this invariant
/// via `CellGrid::clear_wide_at` before writing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: CellStyle,
}

// ─── CellGrid ──────────────────────────────────────────────────────────────

/// A row-major grid of cells, initialized to spaces with default style.
#[derive(Debug)]
pub struct CellGrid {
    w: usize,
    h: usize,
    cells: Vec<Cell>,
}

impl CellGrid {
    pub fn new(w: usize, h: usize) -> Self {
        CellGrid {
            w,
            h,
            cells: vec![
                Cell {
                    ch: ' ',
                    style: CellStyle::default(),
                };
                w * h
            ],
        }
    }

    pub fn width(&self) -> usize {
        self.w
    }

    pub fn height(&self) -> usize {
        self.h
    }

    pub fn get(&self, x: usize, y: usize) -> Option<Cell> {
        if x >= self.w || y >= self.h {
            return None;
        }
        Some(self.cells[y * self.w + x])
    }

    /// # Panics
    ///
    /// Panics (in debug builds, via `debug_assert!`) if `y >= height()`.
    pub fn row_cells(&self, y: usize) -> &[Cell] {
        debug_assert!(y < self.h, "CellGrid::row_cells: y out of bounds");
        &self.cells[y * self.w..(y + 1) * self.w]
    }

    /// Renders each row to a `String` of exactly `width()` visible cells,
    /// coalescing consecutive cells of identical style into one SGR run.
    pub fn to_ansi_rows(&self) -> Vec<String> {
        (0..self.h).map(|y| self.row_to_ansi(y)).collect()
    }

    fn row_to_ansi(&self, y: usize) -> String {
        let mut out = String::new();
        let mut current = CellStyle::default();
        let mut any_escape = false;
        for cell in self.row_cells(y) {
            if cell.ch == '\0' {
                continue;
            }
            if cell.style != current {
                out.push_str("\x1b[0m");
                any_escape = true;
                if cell.style != CellStyle::default() {
                    out.push_str(&sgr_for(cell.style));
                }
                current = cell.style;
            }
            out.push(cell.ch);
        }
        if any_escape {
            out.push_str("\x1b[0m");
        }
        out
    }

    /// Direct, unbounds-checked-past-edges cell write. Module-private: only
    /// `Canvas` may mutate a grid, and only through its clip.
    fn set(&mut self, x: usize, y: usize, cell: Cell) {
        if x < self.w && y < self.h {
            self.cells[y * self.w + x] = cell;
        }
    }

    /// If `(x, y)` is one half of a wide character, blanks the other half so
    /// no dangling continuation or orphaned glyph is left behind.
    ///
    /// This is the one exception to a canvas write being confined to its
    /// clip: the other half may sit in a cell just outside the clip that is
    /// about to be edge-written. It only ever overwrites that cell with a
    /// space, never with content, so it cannot be used to place a character
    /// outside the clip.
    fn clear_wide_at(&mut self, x: usize, y: usize) {
        if x >= self.w || y >= self.h {
            return;
        }
        let cell = self.cells[y * self.w + x];
        if cell.ch == '\0' {
            if x > 0 {
                let prev = self.cells[y * self.w + x - 1];
                self.cells[y * self.w + x - 1] = Cell {
                    ch: ' ',
                    style: prev.style,
                };
            }
        } else if x + 1 < self.w {
            let next = self.cells[y * self.w + x + 1];
            if next.ch == '\0' {
                self.cells[y * self.w + x + 1] = Cell {
                    ch: ' ',
                    style: next.style,
                };
            }
        }
    }
}

/// Builds the SGR escape for a non-default style: `1` bold, `2` dim, `3`
/// italic, `4` underline, `38;2;r;g;b` fg, `48;2;r;g;b` bg — one CSI with
/// `;`-joined params.
fn sgr_for(style: CellStyle) -> String {
    let mut parts: Vec<String> = Vec::new();
    if style.bold {
        parts.push("1".to_string());
    }
    if style.dim {
        parts.push("2".to_string());
    }
    if style.italic {
        parts.push("3".to_string());
    }
    if style.underline {
        parts.push("4".to_string());
    }
    if let Some(Rgb(r, g, b)) = style.fg {
        parts.push(format!("38;2;{r};{g};{b}"));
    }
    if let Some(Rgb(r, g, b)) = style.bg {
        parts.push(format!("48;2;{r};{g};{b}"));
    }
    format!("\x1b[{}m", parts.join(";"))
}

/// `bg: None` is transparent — keep whatever bg is already on the cell.
/// Every other field always replaces, even to its zero value.
fn merge_style(existing: CellStyle, incoming: CellStyle) -> CellStyle {
    CellStyle {
        fg: incoming.fg,
        bg: incoming.bg.or(existing.bg),
        bold: incoming.bold,
        dim: incoming.dim,
        italic: incoming.italic,
        underline: incoming.underline,
    }
}

// ─── Canvas ────────────────────────────────────────────────────────────────

/// The only write path into a [`CellGrid`]. Every write is clip-relative and
/// silently dropped outside the clip — a widget cannot address a cell it
/// doesn't own. The clip itself may extend past the grid's physical bounds
/// (see [`Canvas::new`]); writes past the grid are silently dropped too.
pub struct Canvas<'a> {
    grid: &'a mut CellGrid,
    clip: Rect,
    written: usize,
}

impl<'a> Canvas<'a> {
    /// `clip` is in grid-absolute coordinates and is a node's own solved
    /// rect, taken as-is — *not* pre-intersected with the grid's own bounds.
    /// A node whose rect runs past the grid edge (flex-shrink: 0 content
    /// overflowing a too-narrow terminal, spec's `overflow: visible`
    /// default) must still see its full nominal width through
    /// [`Canvas::width`]/[`Canvas::height`] — that's what lets a widget like
    /// the rate bars lay out its content once, correctly, for its true
    /// width, exactly as the legacy renderer did before truncating the
    /// finished row string. `place` (and `set`/`clear_wide_at` beneath it)
    /// independently bounds-check every write against `self.grid`'s actual
    /// dimensions, so writes past the physical grid are silently dropped
    /// regardless — clamping `clip` here would only ever corrupt the width a
    /// widget measures itself against, never add any safety.
    pub fn new(grid: &'a mut CellGrid, clip: Rect) -> Self {
        Canvas {
            grid,
            clip,
            written: 0,
        }
    }

    pub fn width(&self) -> usize {
        self.clip.w
    }

    pub fn height(&self) -> usize {
        self.clip.h
    }

    /// `width()` bounded to what can actually land on the grid — `0` once
    /// `clip.x` is at or past the grid's right edge. Iteration helper only:
    /// nothing a widget calls, since a widget's own layout math wants the
    /// nominal [`Canvas::width`]. Used to keep loop counts proportional to
    /// visible work in [`Canvas::fill`] and `paint::paint_border`'s
    /// horizontal runs, where a large nominal width with a tiny visible
    /// sliver (a `flex-shrink: 0` node overflowing a narrow terminal) would
    /// otherwise iterate every no-op cell up to the full nominal size.
    pub(crate) fn visible_width(&self) -> usize {
        self.clip
            .w
            .min(self.grid.width().saturating_sub(self.clip.x))
    }

    /// The height counterpart of [`Canvas::visible_width`].
    pub(crate) fn visible_height(&self) -> usize {
        self.clip
            .h
            .min(self.grid.height().saturating_sub(self.clip.y))
    }

    /// Count of in-clip write operations that landed on the grid, performed
    /// through this canvas so far (for the debug line) — not a count of
    /// cells. A wide character counts once: `put_str("中中中")` consumes 6
    /// cells but counts 3. Writes made through a sub-canvas are counted on
    /// that sub-canvas, not here.
    pub fn cells_written(&self) -> usize {
        self.written
    }

    /// Writes one character at clip-relative `(x, y)`. Ignored outside the
    /// clip, for control characters, and for zero-width characters. A wide
    /// character occupies two cells (glyph + `'\0'` continuation); if only
    /// one cell remains before the clip's right edge, a space is written
    /// instead. `style.bg == None` keeps the cell's existing bg; every other
    /// field always replaces.
    pub fn put(&mut self, x: usize, y: usize, ch: char, style: CellStyle) {
        self.place(x, y, ch, style, true);
    }

    /// Writes `s` starting at clip-relative `(x, y)`, stopping at the clip's
    /// right edge. Control characters are skipped without consuming a cell;
    /// this is not an ANSI parser — whole escape sequences are not
    /// recognized as a unit. Returns the number of cells consumed.
    pub fn put_str(&mut self, x: usize, y: usize, s: &str, style: CellStyle) -> usize {
        let mut consumed = 0usize;
        let mut cx = x;
        for ch in s.chars() {
            if cx >= self.clip.w {
                break;
            }
            let used = self.place(cx, y, ch, style, true);
            cx += used;
            consumed += used;
        }
        consumed
    }

    /// Fills the whole clip with `ch`/`style`. Unlike `put`, `bg` is always
    /// replaced (even by `None`) — there is no existing content to merge
    /// with, this call defines it.
    ///
    /// Iterates [`Canvas::visible_width`]/[`Canvas::visible_height`], not
    /// the nominal `width()`/`height()` — `place` would no-op every cell
    /// past the grid anyway, so bounding the loop changes nothing about
    /// which cells get written, only how many no-op iterations it takes to
    /// find that out (measurably slow otherwise for a large nominal clip
    /// with a tiny visible sliver).
    pub fn fill(&mut self, ch: char, style: CellStyle) {
        let max_x = self.visible_width();
        let max_y = self.visible_height();
        for y in 0..max_y {
            let mut x = 0usize;
            while x < max_x {
                let used = self.place(x, y, ch, style, false);
                x += used.max(1);
            }
        }
    }

    /// A child canvas over `rect` (clip-relative to this canvas), clipped to
    /// both `rect` and this canvas's own clip.
    pub fn sub(&mut self, rect: Rect) -> Canvas<'_> {
        let abs = Rect {
            x: self.clip.x + rect.x,
            y: self.clip.y + rect.y,
            w: rect.w,
            h: rect.h,
        };
        let clip = intersect(abs, self.clip);
        Canvas {
            grid: self.grid,
            clip,
            written: 0,
        }
    }

    /// Places one character at clip-relative `(x, y)`, handling clip bounds,
    /// control/zero-width filtering, wide-character layout, and dangling
    /// half-cleanup. `merge` selects `put`/`put_str` bg semantics (true) vs.
    /// `fill`'s unconditional replace (false). Returns cells consumed.
    fn place(&mut self, x: usize, y: usize, ch: char, style: CellStyle, merge: bool) -> usize {
        if x >= self.clip.w || y >= self.clip.h {
            return 0;
        }
        if ch.is_control() {
            return 0;
        }
        let width = match UnicodeWidthChar::width(ch) {
            Some(w) => w,
            None => return 0,
        };
        if width == 0 {
            return 0;
        }
        let abs_x = self.clip.x + x;
        let abs_y = self.clip.y + y;
        if abs_x >= self.grid.width() || abs_y >= self.grid.height() {
            return 0;
        }

        let fits_two = width == 2 && x + 1 < self.clip.w && abs_x + 1 < self.grid.width();

        if !fits_two {
            let out_ch = if width == 2 { ' ' } else { ch };
            self.grid.clear_wide_at(abs_x, abs_y);
            let existing = self.grid.get(abs_x, abs_y).unwrap().style;
            let out_style = if merge {
                merge_style(existing, style)
            } else {
                style
            };
            self.grid.set(
                abs_x,
                abs_y,
                Cell {
                    ch: out_ch,
                    style: out_style,
                },
            );
            self.written += 1;
            1
        } else {
            self.grid.clear_wide_at(abs_x, abs_y);
            self.grid.clear_wide_at(abs_x + 1, abs_y);

            let existing0 = self.grid.get(abs_x, abs_y).unwrap().style;
            let style0 = if merge {
                merge_style(existing0, style)
            } else {
                style
            };
            self.grid.set(abs_x, abs_y, Cell { ch, style: style0 });

            let existing1 = self.grid.get(abs_x + 1, abs_y).unwrap().style;
            let style1 = if merge {
                merge_style(existing1, style)
            } else {
                style
            };
            self.grid.set(
                abs_x + 1,
                abs_y,
                Cell {
                    ch: '\0',
                    style: style1,
                },
            );

            self.written += 1;
            2
        }
    }
}
