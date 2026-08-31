//! The context widget: context-window usage bar (row 0) plus, on row 1,
//! either a per-model quota bar (`render_model_quota_bar`) or the plain
//! model line (`render_model_line`) — ported cell-for-cell from the legacy
//! `context` column.

use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{ContextValues, ModelValues, SessionValues};
use crate::widgets::bar::{BarSpec, paint_bar};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct ContextWidget {
    pub context: ContextValues,
    pub model: ModelValues,
    pub session: SessionValues,
    pub now: u64,
}

impl Widget for ContextWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 2,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_context_bar(
            canvas,
            0,
            self.context.used_pct,
            self.context.exceeds_200k,
            width,
            ctx.palette,
        );

        // Name part is shared by both row-1 variants, so a quota meter never
        // hides the fast/thinking state.
        let mut name_part = self.model.short.clone();
        if self.model.fast {
            name_part.push('⚡');
        }
        if self.model.thinking {
            name_part.push('💭');
        }

        if let Some(quota) = &self.model.quota {
            let remaining = quota
                .resets_at
                .map(|r| (r.max(0) as u64).saturating_sub(self.now));
            paint_model_quota_bar(
                canvas,
                1,
                &name_part,
                quota.pct,
                remaining,
                width,
                ctx.palette,
            );
        } else {
            paint_model_line(
                canvas,
                1,
                &name_part,
                self.session.agent.as_deref(),
                self.session.name.as_deref(),
                self.model.effort.as_deref(),
            );
        }
    }
}

/// Ported from the legacy `render_context_bar`: the percentage label
/// tracks the right edge of the filled region. `exceeds_200k` (spec §9, no
/// legacy behaviour) swaps the label for a `⚠ NN% ` warning and forces the
/// fill to `palette.red` regardless of `used_pct` — the bar's threshold
/// colouring no longer means anything once the fixed 200k ceiling is passed.
fn paint_context_bar(
    canvas: &mut Canvas,
    y: usize,
    used_pct: f64,
    exceeds_200k: bool,
    width: usize,
    palette: &ColorConfig,
) {
    let pct_str = if exceeds_200k {
        format!("⚠ {:.0}% ", used_pct)
    } else {
        format!("{:.0}% ", used_pct)
    };
    let pct_chars: Vec<char> = pct_str.chars().collect();
    let pct_len = pct_chars.len();

    let filled = ((used_pct / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);

    let pct_start = filled.saturating_sub(pct_len);
    let pct_end = (pct_start + pct_len).min(width);

    let color = if exceeds_200k {
        palette.red
    } else {
        palette.threshold(used_pct)
    };

    for i in 0..width {
        let is_filled = i < filled;
        let ch = if i >= pct_start && i < pct_end {
            pct_chars[i - pct_start]
        } else {
            ' '
        };

        let style = if is_filled {
            CellStyle {
                bg: Some(color),
                fg: Some(palette.bar_dark_fg),
                bold: true,
                ..Default::default()
            }
        } else if ch != ' ' {
            CellStyle {
                bg: Some(palette.bar_empty),
                fg: Some(color),
                bold: true,
                ..Default::default()
            }
        } else {
            CellStyle {
                bg: Some(palette.bar_empty),
                ..Default::default()
            }
        };
        canvas.put(i, y, ch, style);
    }
}

/// Ported from the legacy `render_model_quota_bar`: model name (left)
/// and usage percentage (right) inside a bar that fills left-to-right, with
/// a pace marker at the expected-usage position for the 7-day window. The
/// percentage moves next to the name when it would collide with the marker.
/// Without a reset time, the bar falls back to threshold coloring and no
/// marker.
fn paint_model_quota_bar(
    canvas: &mut Canvas,
    y: usize,
    model_name: &str,
    usage_pct: f64,
    remaining_secs: Option<u64>,
    width: usize,
    palette: &ColorConfig,
) {
    if width == 0 {
        return;
    }

    const WINDOW_SECS: u64 = 7 * 86400;
    let time_pct = remaining_secs.map(|rem| {
        let elapsed = WINDOW_SECS.saturating_sub(rem.min(WINDOW_SECS));
        (elapsed as f64 / WINDOW_SECS as f64) * 100.0
    });

    let color = match time_pct {
        Some(t) => palette.usage_color(usage_pct, t),
        None => palette.threshold(usage_pct),
    };

    let filled = (((usage_pct / 100.0) * width as f64).round() as usize).min(width);
    let marker = time_pct.and_then(|t| {
        let idx = ((t / 100.0) * width as f64).round() as usize;
        if t > 0.0 {
            Some(idx.min(width - 1))
        } else {
            None
        }
    });

    let pct_str = format!("{:.0}%", usage_pct);
    let mut row: Vec<char> = vec![' '; width];

    let name_max = width.saturating_sub(pct_str.chars().count() + 3);
    let name: String = model_name.chars().take(name_max).collect();
    for (i, ch) in name.chars().enumerate() {
        row[1 + i] = ch;
    }

    let pct_len = pct_str.chars().count();
    let right_start = width.saturating_sub(pct_len + 1);
    let collides = marker.is_some_and(|m| m >= right_start && m < right_start + pct_len);
    let pct_start = if collides {
        (name.chars().count() + 2).min(right_start)
    } else {
        right_start
    };
    for (i, ch) in pct_str.chars().enumerate() {
        if pct_start + i < width {
            row[pct_start + i] = ch;
        }
    }

    let text: String = row.into_iter().collect();
    paint_bar(
        canvas,
        y,
        &BarSpec {
            text: &text,
            filled,
            fill: color,
            fill_from_right: false,
            marker,
        },
        palette,
    );
}

/// Ported from the legacy `render_model_line`: `model_name` already carries
/// the fast/thinking glyphs (⚡/💭, appended by the caller) since that name
/// part is shared with the quota bar. The effort tag (` ·<level>`, dim) is
/// new (spec §9, no legacy behaviour) and paints right after the glyphs,
/// before agent/session — the quota bar never gets it, its name field is
/// already tight.
fn paint_model_line(
    canvas: &mut Canvas,
    y: usize,
    model_name: &str,
    agent_name: Option<&str>,
    session_name: Option<&str>,
    effort: Option<&str>,
) {
    let mut x = canvas.put_str(0, y, model_name, CellStyle::default());

    if let Some(level) = effort.filter(|l| *l != "medium") {
        let tag = format!(" ·{level}");
        x += canvas.put_str(
            x,
            y,
            &tag,
            CellStyle {
                dim: true,
                ..Default::default()
            },
        );
    }

    if let Some(agent) = agent_name.filter(|a| !a.is_empty()) {
        // char-based, not byte-slicing: the ported original's `&agent[..7]`
        // panics on a multibyte agent name that isn't ASCII in its first 7
        // bytes.
        let short = if agent.chars().count() > 8 {
            format!("{}…", agent.chars().take(7).collect::<String>())
        } else {
            agent.to_string()
        };
        x += canvas.put_str(x, y, " ", CellStyle::default());
        x += canvas.put_str(x, y, &short, CellStyle::default());
    }

    if let Some(session) = session_name.filter(|s| !s.is_empty()) {
        x += canvas.put_str(x, y, " ", CellStyle::default());
        canvas.put_str(
            x,
            y,
            session,
            CellStyle {
                bold: true,
                ..Default::default()
            },
        );
    }
}
