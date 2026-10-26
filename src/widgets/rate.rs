//! The rate primitives: `scanline.rate_5h` (5H usage/pace bar, or the
//! overage countdown bar when `rate.overage` is set) and `scanline.rate_7d`
//! (7D usage/pace bar) — ported cell-for-cell from the legacy `rate_limits`
//! column's two rows.

use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle, Rect};
use crate::values::{OverageValues, RateValues, WindowValues};
use crate::widgets::bar::{BarSpec, paint_bar};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// `scanline.rate_5h`: a standalone 1-row widget — the 5H usage/pace bar in
/// normal mode, or the overage countdown bar when `rate.overage` is set.
/// Shares [`paint_rate_top_row`] with [`Rate7dWidget`]'s row — this is a
/// thin wrapper, not a reimplementation.
///
/// **Cross-row coupling**: in normal mode, this row's text alignment is one
/// `consistent_text_align` decision computed from BOTH windows' marker-
/// collision state, shared with [`Rate7dWidget`]'s row so the pair reads
/// consistently — not derived from the 5H window alone. In overage mode
/// this row becomes the overage bar, which ignores alignment entirely. This
/// primitive therefore carries the WHOLE `rate` value (not just
/// `five_hour`) plus `now`, re-deriving alignment itself rather than
/// receiving it as an input — both this widget and [`Rate7dWidget`]
/// re-derive it identically, so the pair agrees.
pub struct Rate5hWidget {
    pub rate: RateValues,
    pub now: u64,
}

impl Widget for Rate5hWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_rate_top_row(canvas, 0, &self.rate, self.now, width, ctx.palette);
    }
}

/// `scanline.rate_7d`: a standalone 1-row widget — always the 7D usage/pace
/// bar, even in overage mode (the [`Rate5hWidget`] counterpart becomes the
/// overage bar; this one stays 7D). Shares [`paint_rate_bottom_row`] with
/// [`Rate5hWidget`]'s row — this is a thin wrapper, not a reimplementation.
///
/// **Cross-row coupling**: in normal mode, this row's text alignment is the
/// SAME `consistent_text_align` decision as [`Rate5hWidget`]'s row, computed
/// from BOTH windows — not derived from the 7D window alone. In overage
/// mode the derivation drops the (absent) 5H side and uses only the 7D
/// window (`consistent_text_align(None, Some(seven_day), width)`). This
/// primitive therefore also carries the WHOLE `rate` value (not just
/// `seven_day`) plus `now`, re-deriving alignment itself rather than
/// receiving it as an input.
pub struct Rate7dWidget {
    pub rate: RateValues,
    pub now: u64,
}

impl Widget for Rate7dWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_rate_bottom_row(canvas, 0, &self.rate, self.now, width, ctx.palette);
    }
}

/// Row logic backing the standalone [`Rate5hWidget`] primitive: the
/// overage countdown bar when
/// `rate.overage` is set, otherwise the 5H dual bar with alignment derived
/// from both windows (see the cross-row coupling note on [`Rate5hWidget`]).
fn paint_rate_top_row(
    canvas: &mut Canvas,
    y: usize,
    rate: &RateValues,
    now: u64,
    width: usize,
    palette: &ColorConfig,
) {
    let (five_pct, five_remaining) = window_pct_and_remaining(&rate.five_hour, now);

    if no_five_hour_window(rate) {
        let text = format!("{:^width$}", NO_5H_TEXT, width = width);
        paint_bar(
            canvas,
            y,
            &BarSpec {
                text: &text,
                filled: 0,
                fill: palette.green,
                fill_from_right: false,
                marker: None,
                marker_char: '▏',
                marker_fg: None,
            },
            palette,
        );
    } else if rate.overage {
        paint_overage_bar(
            canvas,
            y,
            rate.overage_amount.as_ref(),
            five_remaining,
            width,
            palette,
        );
    } else {
        let (seven_pct, seven_remaining) = window_pct_and_remaining(&rate.seven_day, now);
        let align = consistent_text_align(
            Some((five_pct, five_remaining)),
            Some((seven_pct, seven_remaining)),
            width,
        );
        paint_dual_bar(
            canvas,
            y,
            "5H",
            five_pct,
            five_remaining,
            width,
            palette,
            align,
        );
    }
}

/// Row logic backing the standalone [`Rate7dWidget`] primitive: always the
/// 7D dual bar, with alignment
/// derived from both windows in normal mode or from the 7D window alone in
/// overage mode (see the cross-row coupling note on [`Rate7dWidget`]).
fn paint_rate_bottom_row(
    canvas: &mut Canvas,
    y: usize,
    rate: &RateValues,
    now: u64,
    width: usize,
    palette: &ColorConfig,
) {
    let (seven_pct, seven_remaining) = window_pct_and_remaining(&rate.seven_day, now);
    let align = if rate.overage || no_five_hour_window(rate) {
        consistent_text_align(None, Some((seven_pct, seven_remaining)), width)
    } else {
        let (five_pct, five_remaining) = window_pct_and_remaining(&rate.five_hour, now);
        consistent_text_align(
            Some((five_pct, five_remaining)),
            Some((seven_pct, seven_remaining)),
            width,
        )
    };
    paint_dual_bar(
        canvas,
        y,
        "7D",
        seven_pct,
        seven_remaining,
        width,
        palette,
        align,
    );
}

const NO_5H_TEXT: &str = "5H  no limit";

/// A 7-day window with no 5-hour one: the plan has no 5H limit (Ultra,
/// formerly Max 20x). Both absent is an API-key session, not this case.
fn no_five_hour_window(rate: &RateValues) -> bool {
    rate.five_hour.is_none() && rate.seven_day.is_some()
}

fn window_pct_and_remaining(w: &Option<WindowValues>, now: u64) -> (f64, u64) {
    let pct = w.as_ref().map(|w| w.used_pct).unwrap_or(0.0);
    let resets_at = w.as_ref().map(|w| w.resets_at).unwrap_or(0);
    (pct, resets_at.saturating_sub(now))
}

/// Controls horizontal placement of the percentage label in the usage bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAlign {
    /// Right-aligned with trailing space (default): `"  75% "`
    Right,
    /// Left-aligned with leading space: `" 75%  "`
    Left,
}

/// Formats a duration in seconds to a human-readable string.
/// The time left as comb's `duration(floor="m")` writes it: two units from
/// the largest one that is not zero, a zero second unit dropped (`3d4h`,
/// `3d`, `2h5m`, `2h`, `42m`, `0m`).
fn format_time_remaining(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    let part = |n: u64, unit: &str| {
        if n > 0 {
            format!("{n}{unit}")
        } else {
            String::new()
        }
    };

    if days > 0 {
        format!("{days}d{}", part(hours, "h"))
    } else if hours > 0 {
        format!("{hours}h{}", part(mins, "m"))
    } else {
        format!("{mins}m")
    }
}

fn window_duration_secs(label: &str) -> u64 {
    match label {
        "5H" => 5 * 3600,
        "7D" => 7 * 86400,
        _ => 5 * 3600,
    }
}

fn pace_marker_idx(left_width: usize, time_pct: f64) -> Option<usize> {
    if left_width > 0 && time_pct > 0.0 {
        let expected_filled = ((time_pct / 100.0) * left_width as f64).round() as usize;
        let idx = left_width.saturating_sub(expected_filled);
        Some(idx.min(left_width.saturating_sub(1)))
    } else {
        None
    }
}

/// Left-pads a single-digit percentage (`"4%"`, 2 chars) with one leading
/// space (`" 4%"`, 3 chars) so its digit and `%` line up with a two- (or
/// more-) digit sibling (`"19%"`) when both appear in LEFT-aligned mode —
/// operator decision 2026-09-02. Right-aligned mode needs no such padding:
/// right-justification already lines up every percentage's trailing digit
/// and `%` at the same column regardless of digit count, which is why
/// [`format_bar_text`] only calls this from its `Left` arm. A percentage
/// string is always ASCII digits + `%`, so `.len()` (bytes) and char count
/// agree.
fn pad_single_digit_pct(pct_str: &str) -> String {
    if pct_str.len() == 2 {
        format!(" {pct_str}")
    } else {
        pct_str.to_string()
    }
}

fn format_bar_text(text: &str, width: usize, align: TextAlign) -> String {
    if width == 0 {
        return String::new();
    }
    match align {
        TextAlign::Right => format!("{:>width$} ", text, width = width.saturating_sub(1)),
        TextAlign::Left => {
            let text = pad_single_digit_pct(text);
            format!(" {:<width$}", text, width = width.saturating_sub(1))
        }
    }
}

/// Checks whether either of two dual bars needs left-aligned text due to
/// marker collision. Returns the alignment that both bars should use for
/// visual consistency.
fn consistent_text_align(
    five_hour: Option<(f64, u64)>, // (usage_pct, time_remaining_secs)
    seven_day: Option<(f64, u64)>,
    total_width: usize,
) -> TextAlign {
    let center_len = 6; // "  XX  "
    let available = total_width.saturating_sub(center_len);
    let left_width = available / 2;

    let check = |usage_pct: f64, time_remaining_secs: u64, label: &str| -> bool {
        let window_secs = window_duration_secs(label);
        let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
        let time_pct = if window_secs > 0 {
            (elapsed_secs as f64 / window_secs as f64) * 100.0
        } else {
            0.0
        };
        let pct_str = format!("{:.0}%", usage_pct);
        let marker = pace_marker_idx(left_width, time_pct);
        marker_collides_with_text(&pct_str, left_width, marker)
    };

    let fh_collides = five_hour.map_or(false, |(u, t)| check(u, t, "5H"));
    let sd_collides = seven_day.map_or(false, |(u, t)| check(u, t, "7D"));

    if fh_collides || sd_collides {
        TextAlign::Left
    } else {
        TextAlign::Right
    }
}

/// Returns true if the right-aligned percentage text would collide with the marker.
fn marker_collides_with_text(pct_str: &str, left_width: usize, marker: Option<usize>) -> bool {
    marker.map_or(false, |m| {
        let text_len = pct_str.len();
        let start = left_width.saturating_sub(1).saturating_sub(text_len);
        let end = start + text_len;
        m >= start && m < end
    })
}

/// Ported from the legacy `render_dual_bar`.
///
/// Left half: usage fill grows right-to-left, with a `│` pace marker showing
/// where usage *should* be based on elapsed time. Color reflects deviation:
/// green (on pace), orange/red (overuse), cyan/purple (underuse).
///
/// Center: `  LABEL  ` with 2-space padding, bold dark text on usage color.
///
/// Right half: time elapsed fill grows left-to-right. Color is inverted —
/// green near reset (good), red when far from reset.
#[allow(clippy::too_many_arguments)]
fn paint_dual_bar(
    canvas: &mut Canvas,
    y: usize,
    label: &str,
    usage_pct: f64,
    time_remaining_secs: u64,
    total_width: usize,
    palette: &ColorConfig,
    text_align: TextAlign,
) {
    let time_str = format_time_remaining(time_remaining_secs);
    let pct_str = format!("{:.0}%", usage_pct);

    let center = format!("  {label}  ");
    let center_len = center.chars().count();

    let available = total_width.saturating_sub(center_len);
    let left_width = available / 2;
    let right_width = available - left_width;

    let window_secs = window_duration_secs(label);
    let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
    let time_pct = if window_secs > 0 {
        (elapsed_secs as f64 / window_secs as f64) * 100.0
    } else {
        0.0
    };
    let remaining_pct = 100.0 - time_pct;

    let usage_color = palette.usage_color(usage_pct, time_pct);
    let left_filled = ((usage_pct / 100.0) * left_width as f64).round() as usize;
    let marker = pace_marker_idx(left_width, time_pct);
    let left_text = format_bar_text(&pct_str, left_width, text_align);
    {
        let mut left_canvas = canvas.sub(Rect {
            x: 0,
            y,
            w: left_width,
            h: 1,
        });
        paint_bar(
            &mut left_canvas,
            0,
            &BarSpec {
                text: &left_text,
                filled: left_filled,
                fill: usage_color,
                fill_from_right: true,
                marker,
                marker_char: '▏',
                marker_fg: None,
            },
            palette,
        );
    }

    let center_style = CellStyle {
        bg: Some(palette.bar_empty),
        fg: Some(palette.bar_label_fg),
        bold: true,
        ..Default::default()
    };
    canvas.put_str(left_width, y, &center, center_style);

    let time_color = palette.time_remaining_color(remaining_pct);
    let right_filled = ((time_pct / 100.0) * right_width as f64).round() as usize;
    let right_text = format!(
        " {:<width$}",
        time_str,
        width = right_width.saturating_sub(1)
    );
    {
        let mut right_canvas = canvas.sub(Rect {
            x: left_width + center_len,
            y,
            w: right_width,
            h: 1,
        });
        paint_bar(
            &mut right_canvas,
            0,
            &BarSpec {
                text: &right_text,
                filled: right_filled,
                fill: time_color,
                fill_from_right: false,
                marker: None,
                marker_char: '▏',
                marker_fg: None,
            },
            palette,
        );
    }
}

/// Ported from the legacy `render_overage_bar`.
fn paint_overage_bar(
    canvas: &mut Canvas,
    y: usize,
    amount: Option<&OverageValues>,
    time_remaining_secs: u64,
    total_width: usize,
    palette: &ColorConfig,
) {
    let label = match amount {
        Some(ov) if ov.kind == "balance" => format!(" OVER: ${:.2}{} ", ov.value, ov.currency),
        Some(ov) if ov.kind == "spent" => {
            format!(" OVER: ${:.2}{} spent ", ov.value, ov.currency)
        }
        _ => " OVER ".to_string(),
    };
    let label_len = label.chars().count();

    let label_style = CellStyle {
        fg: Some(palette.red),
        bold: true,
        ..Default::default()
    };
    canvas.put_str(0, y, &label, label_style);

    let right_width = total_width.saturating_sub(label_len);
    if right_width == 0 {
        return;
    }

    let time_str = format_time_remaining(time_remaining_secs);
    let window_secs = 5 * 3600u64;
    let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
    let elapsed_pct = (elapsed_secs as f64 / window_secs as f64).clamp(0.0, 1.0);
    let right_filled = (elapsed_pct * right_width as f64).round() as usize;
    let right_text = format!("{:^width$}", time_str, width = right_width);

    let mut right_canvas = canvas.sub(Rect {
        x: label_len,
        y,
        w: right_width,
        h: 1,
    });
    paint_bar(
        &mut right_canvas,
        0,
        &BarSpec {
            text: &right_text,
            filled: right_filled,
            fill: palette.green,
            fill_from_right: false,
            marker: None,
            marker_char: '▏',
            marker_fg: None,
        },
        palette,
    );
}
