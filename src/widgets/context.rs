//! The context primitives: `scanline.context_bar` (context-window usage
//! bar) and `scanline.model` (either a per-model quota bar,
//! `render_model_quota_bar`, or the plain model line, `render_model_line`)
//! — ported cell-for-cell from the legacy `context` column's two rows.

use unicode_width::UnicodeWidthChar;

use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{ContextValues, ModelValues, SessionValues};
use crate::widgets::bar::{BarSpec, paint_bar};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// `scanline.context_bar`: the context-window usage bar, as a standalone
/// 1-row widget. Shares [`paint_context_bar`] with [`ModelWidget`]'s row —
/// this is a thin wrapper, not a reimplementation.
pub struct ContextBarWidget {
    pub context: ContextValues,
}

impl Widget for ContextBarWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_context_bar(canvas, 0, self.context.used_pct, width, ctx.palette);
    }
}

/// `scanline.model`: the model name plus, when a quota is known, its usage
/// bar, as a standalone 1-row widget. Shares [`paint_model_row`] with
/// [`ContextBarWidget`]'s row — this is a thin wrapper, not a
/// reimplementation.
pub struct ModelWidget {
    pub model: ModelValues,
    pub session: SessionValues,
    pub now: u64,
}

impl Widget for ModelWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        paint_model_row(
            canvas,
            0,
            &self.model,
            &self.session,
            self.now,
            width,
            ctx.palette,
        );
    }
}

/// Row logic backing the standalone [`ModelWidget`] primitive: builds the
/// name part (fast/thinking glyphs, shared so a quota meter never hides
/// that state), then picks the quota bar or the plain model line depending
/// on whether a quota is known.
fn paint_model_row(
    canvas: &mut Canvas,
    y: usize,
    model: &ModelValues,
    session: &SessionValues,
    now: u64,
    width: usize,
    palette: &ColorConfig,
) {
    if let Some(quota) = &model.quota {
        let remaining = quota
            .resets_at
            .map(|r| (r.max(0) as u64).saturating_sub(now));
        let pct_len = format!("{:.0}%", quota.pct).chars().count();
        let budget = width.saturating_sub(pct_len + 3);
        let name = fit_model_name(model, budget);
        paint_model_quota_bar(
            canvas,
            y,
            &name.text(),
            quota.pct,
            remaining,
            width,
            palette,
        );
    } else {
        let name = fit_model_name(model, width);
        paint_model_line(
            canvas,
            y,
            &name,
            session.agent.as_deref(),
            session.name.as_deref(),
        );
    }
}

/// The effort level in each form, longest first (the words capitalised): the
/// word, a short form, a letter (`S` for max, as M is medium's). An unknown level gets its
/// first three characters and its first, upper-cased.
fn effort_forms(level: &str) -> [String; 3] {
    let cap = |s: &str| {
        let mut c = s.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect())
            .unwrap_or_default()
    };
    let known = |a: &str, b: &str, c: &str| [cap(a), cap(b), c.to_string()];
    match level {
        "low" => known("low", "low", "L"),
        "medium" => known("medium", "med", "M"),
        "high" => known("high", "high", "H"),
        "xhigh" => known("xhigh", "xhi", "X"),
        "max" => known("max", "max", "S"),
        other => [
            cap(other),
            cap(&other.chars().take(3).collect::<String>()),
            other.chars().take(1).collect::<String>().to_uppercase(),
        ],
    }
}

fn str_cols(s: &str) -> usize {
    s.chars().map(char_cols).sum()
}

/// The model name's parts after fitting, in paint order: `💭 `, `name`,
/// dim `/effort` and `/style`, ` ⚡`.
struct ModelName {
    think: bool,
    name: String,
    effort: String,
    style: String,
    fast: bool,
}

impl ModelName {
    fn text(&self) -> String {
        format!(
            "{}{}{}{}{}",
            if self.think { "💭 " } else { "" },
            self.name,
            self.effort,
            self.style,
            if self.fast { " ⚡" } else { "" }
        )
    }
}

/// Fits the name into `budget` columns. Given up in this order: the output
/// style (truncated with `…` to no fewer than 3 visible characters, then
/// dropped), `⚡`, the effort (mid form → letter → dropped), `💭`, and last
/// the name itself truncates. The style shows only while everything else
/// does. Mirrored by `macro.model.jinja`; keep them identical.
fn fit_model_name(model: &ModelValues, budget: usize) -> ModelName {
    let forms = model
        .effort
        .as_deref()
        .map(|l| effort_forms(&l.to_lowercase()));
    let tag = |i: usize| {
        forms
            .as_ref()
            .map_or(String::new(), |f| format!("/{}", f[i]))
    };
    let (mid, letter) = (tag(1), tag(2));
    let name_w = str_cols(&model.short);
    // (thinking, effort, fast), most to least.
    let steps = [
        (model.thinking, &mid, model.fast),
        (model.thinking, &mid, false),
        (model.thinking, &letter, false),
        (model.thinking, &String::new(), false),
        (false, &String::new(), false),
    ];
    let width = |(think, effort, fast): &(bool, &String, bool)| {
        name_w + str_cols(effort) + if *think { 3 } else { 0 } + if *fast { 3 } else { 0 }
    };
    let Some((i, &(think, effort, fast))) =
        steps.iter().enumerate().find(|(_, s)| width(s) <= budget)
    else {
        let mut name = String::new();
        for ch in model.short.chars() {
            if str_cols(&name) + char_cols(ch) > budget {
                break;
            }
            name.push(ch);
        }
        return ModelName {
            think: false,
            name,
            effort: String::new(),
            style: String::new(),
            fast: false,
        };
    };
    // Only the first, complete step has room to spare for the style.
    let style = match model.output_style.as_deref() {
        Some(st) if i == 0 && !st.is_empty() => {
            let room = budget - width(&steps[0]);
            if str_cols(st) < room {
                format!("/{st}")
            } else if room >= 4 {
                format!("/{}…", st.chars().take(room - 2).collect::<String>())
            } else {
                String::new()
            }
        }
        _ => String::new(),
    };
    ModelName {
        think,
        name: model.short.clone(),
        effort: effort.clone(),
        style,
        fast,
    }
}

/// The context-window usage percentage, of the model's actual window (not
/// the fixed 200k-token ceiling `exceeds_200k` used to track), at which the
/// context bar shows a `!` warning marker. Operator decision, 2026-09-02:
/// replaces the earlier `exceeds_200k`-driven behaviour (a `⚠ NN% ` label
/// swap and a fill forced to `palette.red`, both regardless of `used_pct`)
/// — see [`paint_context_bar`].
pub const CONTEXT_WARN_PCT: f64 = 65.0;

/// Ported from the legacy `render_context_bar`, with two changes (operator
/// decision 2026-09-02):
///
/// The percentage label right-aligns to the BAR's right edge (matching
/// [`paint_model_quota_bar`]'s own right-edge convention — one column of
/// trailing space baked into `pct_str` itself, same as that function's
/// separate `col < width` pad loop produces), not the fill edge as before
/// (which read as floating mid-bar once the fill fell well short of the
/// bar's own end). The fill colour is always `palette.threshold(used_pct)`
/// (spec §9's `exceeds_200k` forced-red coupling is removed — the widget no
/// longer reads `exceeds_200k` at all).
///
/// When the `!` warning marker's column would otherwise fall inside the
/// label's span — only possible on a narrow bar, where the label is a
/// bigger fraction of `width` — the label shifts left so it ends exactly
/// one cell short of the marker, instead of the marker just overwriting
/// whatever label character was there. Mirrors `widgets::rate::
/// marker_collides_with_text`'s span-overlap check (adapted to a shift
/// instead of that function's switch to a whole different alignment).
///
/// The `!` marker is a PERSISTENT threshold tick (operator correction,
/// 2026-09-02): it is painted at the cell `(CONTEXT_WARN_PCT / 100.0 *
/// width) as usize` (clamped to `width - 1`) at every usage level, so the
/// bar always shows where the warning line sits and the fill can be read
/// against it: red fg, bold, over whatever bg that cell already has
/// (filled or empty region) — it overwrites whatever label/fill character
/// would otherwise be there, the same "marker wins" rule `paint_bar`'s own
/// pace marker uses. Every char in `pct_str` (digits, `%`, spaces, and `!`)
/// is unicode-width 1 — verified with `UnicodeWidthChar::width`, unlike the
/// fast/thinking glyphs used in row 1 — so this function's char-index ==
/// column assumption holds and needs no display-width accounting.
fn paint_context_bar(
    canvas: &mut Canvas,
    y: usize,
    used_pct: f64,
    width: usize,
    palette: &ColorConfig,
) {
    let pct_str = format!("{:.0}% ", used_pct);
    let pct_chars: Vec<char> = pct_str.chars().collect();
    let pct_len = pct_chars.len();

    let filled = ((used_pct / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);

    let color = palette.threshold(used_pct);

    let marker_col =
        (width > 0).then(|| (((CONTEXT_WARN_PCT / 100.0) * width as f64) as usize).min(width - 1));

    // Right-aligned to the bar's edge by default; when that would put the
    // marker's column inside the label's span, shift the label left to end
    // one cell short of the marker instead.
    let right_start = width.saturating_sub(pct_len);
    let collides = marker_col.is_some_and(|m| m >= right_start && m < width);
    let pct_start = if collides {
        marker_col.unwrap().saturating_sub(pct_len)
    } else {
        right_start
    };
    let pct_end = if collides {
        marker_col.unwrap()
    } else {
        (pct_start + pct_len).min(width)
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

        if marker_col == Some(i) {
            canvas.put(
                i,
                y,
                '!',
                CellStyle {
                    bg: style.bg,
                    fg: Some(palette.red),
                    bold: true,
                    ..Default::default()
                },
            );
        } else {
            canvas.put(i, y, ch, style);
        }
    }
}

/// Display width of one character, floored at 1 (matches `paint_bar`'s own
/// column-advance rule: a zero/None-width char still consumes a column here
/// since it's about to be placed literally, not skipped).
fn char_cols(ch: char) -> usize {
    UnicodeWidthChar::width(ch).unwrap_or(1).max(1)
}

/// Ported from the legacy `render_model_quota_bar`: model name (left)
/// and usage percentage (right) inside a bar that fills left-to-right, with
/// a pace marker at the expected-usage position for the 7-day window. The
/// percentage moves next to the name when it would collide with the marker.
/// Without a reset time, the bar falls back to threshold coloring and no
/// marker.
///
/// `model_name` may carry the width-2 fast/thinking glyphs (⚡/💭) — the
/// legacy layout assumed 1 char == 1 column throughout (a fixed-size
/// `Vec<char>` row indexed by name's raw char position), which overflows
/// the bar's actual column budget whenever a wide glyph is present, pushing
/// later content (the `%` label) past `width` where `paint_bar` silently
/// drops it. So the row is built by DISPLAY WIDTH, not char count: `name` is
/// truncated by cumulative column width, and the text is assembled by
/// appending explicit runs (never indexing into a fixed-size array by char
/// position) so its own total column width lands on exactly `width` — every
/// column gets a real character, preserving `paint_bar`'s "marker can land
/// anywhere in the full width" behaviour instead of falling into its
/// padding-for-missing-chars fallback.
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
    let pct_len = pct_str.chars().count(); // ASCII digits + '%': char count == display width.

    // Name budget in columns, not chars — truncate model_name by cumulative
    // display width so it never overruns the bar regardless of how many
    // width-2 glyphs it carries.
    let name_budget = width.saturating_sub(pct_len + 3);
    let mut name = String::new();
    let mut name_width = 0usize;
    for ch in model_name.chars() {
        let w = char_cols(ch);
        if name_width + w > name_budget {
            break;
        }
        name.push(ch);
        name_width += w;
    }

    let right_start = width.saturating_sub(pct_len + 1);
    let collides = marker.is_some_and(|m| m >= right_start && m < right_start + pct_len);
    let pct_start = if collides {
        (name_width + 2).min(right_start)
    } else {
        right_start
    };

    let mut text = String::new();
    let mut col = 0usize;
    text.push(' ');
    col += 1;
    text.push_str(&name);
    col += name_width;
    while col < pct_start {
        text.push(' ');
        col += 1;
    }
    text.push_str(&pct_str);
    col += pct_len;
    while col < width {
        text.push(' ');
        col += 1;
    }

    paint_bar(
        canvas,
        y,
        &BarSpec {
            text: &text,
            filled,
            fill: color,
            fill_from_right: false,
            marker,
            marker_char: '▏',
            marker_fg: None,
        },
        palette,
    );
}

/// Ported from the legacy `render_model_line`: `💭 `, the name, the dim
/// effort and output-style tags and ` ⚡`, then agent and session.
fn paint_model_line(
    canvas: &mut Canvas,
    y: usize,
    name: &ModelName,
    agent_name: Option<&str>,
    session_name: Option<&str>,
) {
    let plain = CellStyle::default();
    let dim = CellStyle {
        dim: true,
        ..Default::default()
    };
    let mut x = 0;
    if name.think {
        x += canvas.put_str(x, y, "💭 ", plain);
    }
    x += canvas.put_str(x, y, &name.name, plain);
    x += canvas.put_str(x, y, &name.effort, dim);
    x += canvas.put_str(x, y, &name.style, dim);
    if name.fast {
        x += canvas.put_str(x, y, " ⚡", plain);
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
