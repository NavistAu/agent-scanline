//! Shared fill-bar painting primitive, ported from the legacy
//! `render_bar_segment` column helper. Every widget that draws a
//! usage/time bar (`rate`, the `context` widget's model-quota row) goes
//! through [`paint_bar`] so the cell rules stay identical everywhere.

use unicode_width::UnicodeWidthChar;

use crate::color::Rgb;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};

/// One row of a fill bar: the text to overlay, how many cells (from the
/// appropriate edge) are filled, the fill color, and an optional pace-marker
/// cell index.
pub struct BarSpec<'a> {
    pub text: &'a str,
    pub filled: usize,
    pub fill: Rgb,
    pub fill_from_right: bool,
    pub marker: Option<usize>,
    /// Glyph drawn at `marker`'s cell. Every existing caller (the pace
    /// marker on the rate/quota bars) passes `'▏'`, its historical fixed
    /// glyph; the context bar's 65%-usage warning marker (spec 2026-09-02)
    /// is the first caller to pass something else (`'!'`).
    pub marker_char: char,
    /// Forces the marker cell's fg to this color instead of the usual
    /// fill/unfilled-region fg (`bar_dark_fg`/`bar_label_fg`) — `None`
    /// reproduces every existing caller's behavior unchanged. The marker's
    /// bg is never overridden either way: it still follows the cell's own
    /// filled/unfilled state, which is what lets a warning marker read
    /// correctly whichever region it lands in.
    pub marker_fg: Option<Rgb>,
}

/// Paints one bar row into `canvas` at row `y`; the bar spans
/// `canvas.width()` cells starting at column 0 (callers give the canvas
/// exactly the width they want the bar to cover, e.g. via `Canvas::sub`). If
/// `spec.text` is shorter than `canvas.width()`, the remainder is padded
/// with plain `bar_empty` cells rather than left unpainted — every widget
/// that builds `text` at exactly the canvas width is unaffected.
///
/// Cell rules are exactly `render_bar_segment`'s: filled cells `bg fill, fg
/// bar_dark_fg, bold`; empty cells `bg bar_empty`, with non-space text `fg
/// bar_label_fg, bold`; the marker cell shows `spec.marker_char` (bg still
/// whichever of the two rules above applies to its position; fg is
/// `spec.marker_fg` when set, else that same rule's usual fg).
///
/// `filled`/`marker` are cell (column) counts — so the column cursor (`col`)
/// both decides fill/marker status *and* is what every character is placed
/// at; the character index (`idx`) only walks `spec.text`. The quota bar's
/// name field can carry the width-2 fast/thinking glyphs (⚡/💭), so `col`
/// advances by each character's display width. A marker on either column of
/// a wide character keeps the row its width, as comb's `bar()` does: the
/// marker takes its column, a space the other.
pub fn paint_bar(canvas: &mut Canvas, y: usize, spec: &BarSpec, palette: &ColorConfig) {
    let chars: Vec<char> = spec.text.chars().collect();
    let width = canvas.width();
    // Column-axis clamp, not char-count: `text` may now render narrower in
    // char count than `width` in columns (a wide glyph costs one char slot
    // but two columns), so clamping against `chars.len()` would silently
    // shrink a legitimately larger `filled`/fill-from-right computation.
    let filled = spec.filled.min(width);

    // One column's style: its fill/unfilled rule, with the marker's fg.
    let style_of = |col: usize, display_ch: char, is_marker: bool| {
        let is_filled = if spec.fill_from_right {
            col >= width - filled
        } else {
            col < filled
        };
        let marker_fg = is_marker.then_some(spec.marker_fg).flatten();
        if is_filled {
            CellStyle {
                bg: Some(spec.fill),
                fg: Some(marker_fg.unwrap_or(palette.bar_dark_fg)),
                bold: true,
                ..Default::default()
            }
        } else if is_marker || display_ch != ' ' {
            CellStyle {
                bg: Some(palette.bar_empty),
                fg: Some(marker_fg.unwrap_or(palette.bar_label_fg)),
                bold: true,
                ..Default::default()
            }
        } else {
            CellStyle {
                bg: Some(palette.bar_empty),
                ..Default::default()
            }
        }
    };

    let mut col = 0usize;
    let mut idx = 0usize;
    while col < width {
        let Some(&ch) = chars.get(idx) else {
            canvas.put(
                col,
                y,
                ' ',
                CellStyle {
                    bg: Some(palette.bar_empty),
                    ..Default::default()
                },
            );
            col += 1;
            continue;
        };
        let wide = UnicodeWidthChar::width(ch) == Some(2);
        if wide && (spec.marker == Some(col) || spec.marker == Some(col + 1)) {
            for c in [col, col + 1].into_iter().filter(|c| *c < width) {
                let is_marker = spec.marker == Some(c);
                let glyph = if is_marker { spec.marker_char } else { ' ' };
                canvas.put(c, y, glyph, style_of(c, glyph, is_marker));
            }
            col += 2;
        } else {
            let is_marker = spec.marker == Some(col);
            let display_ch = if is_marker { spec.marker_char } else { ch };
            canvas.put(col, y, display_ch, style_of(col, display_ch, is_marker));
            col += UnicodeWidthChar::width(display_ch)
                .filter(|w| *w > 0)
                .unwrap_or(1);
        }
        idx += 1;
    }
}
