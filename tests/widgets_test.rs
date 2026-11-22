// Task 11: native widgets painting cells (src/widgets/*).
//
// Ports every assertion from tests/{columns_test,rate_limits_test,status_test,
// status_width_test,workspace_test,messages_test}.rs onto the corresponding
// widget's `Widget::paint` output, asserting on cells instead of ANSI
// strings. Assertions that only exercise a pure collect-phase helper
// (`format_model_name`, `find_model_meter`, `shorten_path`,
// `autocompact_adjusted_usage`, the `ModelMeter` type) stay covered by the
// untouched `columns_test.rs` — see the Task 11 report for the full list.
// (Task 4 reintroduced `render_model_line`'s is_fast/is_thinking as
// `ModelValues::fast`/`thinking`, now exercised below.)

use std::collections::HashMap;

use claude_scanline::ansi::parse_fragment;
use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::config::ColorConfig;
use claude_scanline::grid::{Canvas, CellGrid, CellStyle, Rect};
use claude_scanline::style::cascade::PaintProps;
use claude_scanline::style::value::{BorderStyle, TextAlign};
use claude_scanline::values::*;
use claude_scanline::widgets::api_status::{ApiSparklineWidget, ApiStatusWidget};
use claude_scanline::widgets::bar::{BarSpec, paint_bar};
use claude_scanline::widgets::cache_stats::{CacheChurnWidget, CacheHitWidget};
use claude_scanline::widgets::context::{ContextBarWidget, ModelWidget};
use claude_scanline::widgets::git::{GitBranchWidget, GitChangesWidget};
use claude_scanline::widgets::messages::MessagesWidget;
use claude_scanline::widgets::rate::{Rate5hWidget, Rate7dWidget};
use claude_scanline::widgets::renderable::RenderableWidget;
use claude_scanline::widgets::session_bar::SessionBarWidget;
use claude_scanline::widgets::template::TemplateWidget;
use claude_scanline::widgets::vim_mode::VimModeWidget;
use claude_scanline::widgets::workspace::{ClaudeChangesWidget, CwdWidget};
use claude_scanline::widgets::{Avail, PaintCtx, Size2, Widget, native};

// ─── test helpers ───────────────────────────────────────────────────────────

/// Row text, chars only (`'\0'` continuation cells skipped) — includes
/// trailing padding, so most assertions `.trim_end()`.
fn row_text(grid: &CellGrid, y: usize) -> String {
    grid.row_cells(y)
        .iter()
        .filter(|c| c.ch != '\0')
        .map(|c| c.ch)
        .collect()
}

fn paint_props() -> PaintProps {
    PaintProps {
        color: None,
        background: None,
        bold: false,
        italic: false,
        underline: false,
        text_align: TextAlign::Left,
        ellipsis: false,
        border_color: None,
        border_style: BorderStyle::Solid,
    }
}

/// Paints `widget` into a fresh `w`x`h` grid and returns it. None of the
/// Task 11 widgets read `ctx.paint`/`ctx.vars`, so this builds throwaway
/// defaults for them.
fn paint_into(widget: &dyn Widget, w: usize, h: usize, palette: &ColorConfig) -> CellGrid {
    let props = paint_props();
    let vars: HashMap<String, String> = HashMap::new();
    let ctx = PaintCtx {
        paint: &props,
        palette,
        vars: &vars,
    };
    let mut grid = CellGrid::new(w, h);
    {
        let mut canvas = Canvas::new(&mut grid, Rect { x: 0, y: 0, w, h });
        widget.paint(&mut canvas, &ctx);
    }
    grid
}

// ─── vim_mode ───────────────────────────────────────────────────────────────
// Ported from columns_test.rs: vim_mode_insert/normal/overage/none.

#[test]
fn vim_mode_widget_insert() {
    let palette = ColorConfig::default();
    let widget = VimModeWidget {
        mode: Some("INSERT".to_string()),
        overage: false,
    };
    let grid = paint_into(&widget, 10, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "INSERT");
    assert!(grid.get(0, 0).unwrap().style.bold);
}

#[test]
fn vim_mode_widget_normal() {
    let palette = ColorConfig::default();
    let widget = VimModeWidget {
        mode: Some("NORMAL".to_string()),
        overage: false,
    };
    let grid = paint_into(&widget, 10, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "NORMAL");
}

#[test]
fn vim_mode_widget_overage_row1_is_red() {
    let palette = ColorConfig::default();
    let widget = VimModeWidget {
        mode: Some("INSERT".to_string()),
        overage: true,
    };
    let grid = paint_into(&widget, 10, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "OVERAGE");
    let cell = grid.get(0, 1).unwrap();
    // Matches the legacy render_vim_mode's hardcoded literal, not
    // ColorConfig::red.
    assert_eq!(cell.style.fg, Some(Rgb(0xff, 0x22, 0x22)));
    assert!(cell.style.bold);
}

#[test]
fn vim_mode_widget_none_paints_nothing() {
    let palette = ColorConfig::default();
    let widget = VimModeWidget {
        mode: None,
        overage: false,
    };
    let grid = paint_into(&widget, 10, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "");
    assert_eq!(row_text(&grid, 1).trim_end(), "");
}

#[test]
fn vim_mode_measure_is_mode_visible_width() {
    let with_mode = VimModeWidget {
        mode: Some("INSERT".to_string()),
        overage: false,
    };
    assert_eq!(
        with_mode.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 6, h: 2 }
    );
    let no_mode = VimModeWidget {
        mode: None,
        overage: false,
    };
    assert_eq!(
        no_mode.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 0, h: 2 }
    );
}

#[test]
fn vim_mode_measure_widens_for_overage() {
    // mode=None + overage is the common case: row 1's "OVERAGE" (7 cells)
    // must not be measured away just because row 0 has no mode text.
    let no_mode_overage = VimModeWidget {
        mode: None,
        overage: true,
    };
    assert_eq!(
        no_mode_overage.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 7, h: 2 }
    );
    // A short mode string must not clip "OVERAGE" either.
    let short_mode_overage = VimModeWidget {
        mode: Some("INSERT".to_string()),
        overage: true,
    };
    assert_eq!(
        short_mode_overage.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 7, h: 2 }
    );
}

// ─── context: row 0 usage bar ───────────────────────────────────────────────
// Ported from columns_test.rs: context_bar_low_usage/high_usage/
// narrow_width_100pct/narrow_width_75pct/wide_no_regression/zero_pct_no_panic.

fn context_bar_widget(used_pct: f64) -> ContextBarWidget {
    ContextBarWidget {
        context: ContextValues {
            used_pct,
            ..Default::default()
        },
    }
}

#[test]
fn context_widget_low_usage_shows_pct() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(20.0), 10, 1, &palette);
    assert!(row_text(&grid, 0).contains("20%"));
}

#[test]
fn context_bar_high_usage_fills_red() {
    let palette = ColorConfig::default();
    // Width 30 (not 10) keeps the 65%-warn marker (col 19) clear of the
    // label, which right-aligns to the bar's own edge (cols 26-29) —
    // operator decision 2026-09-02 — so both stay independently checkable —
    // see context_bar_warn_marker_at_65_pct_column.
    let grid = paint_into(&context_bar_widget(85.0), 30, 1, &palette);
    assert!(row_text(&grid, 0).contains("85%"));
    // The filled cells' bg must be palette.red (threshold(85) > 80) —
    // filled = round(0.85*30) = 26 cells (0..26).
    for x in 0..26 {
        assert_eq!(
            grid.get(x, 0).unwrap().style.bg,
            Some(palette.red),
            "cell {x} should be filled red"
        );
    }
}

#[test]
fn context_widget_narrow_width_100pct_exact_width() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(100.0), 3, 1, &palette);
    assert_eq!(row_text(&grid, 0).chars().count(), 3);
}

#[test]
fn context_widget_narrow_width_75pct_shows_percent() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(75.0), 5, 1, &palette);
    assert!(row_text(&grid, 0).contains('%'));
}

#[test]
fn context_widget_wide_no_regression() {
    let palette = ColorConfig::default();
    // Width 60 (not 20) keeps the 65%-warn marker (col 39) clear of the
    // label, which right-aligns to the bar's own edge (cols 56-59) —
    // operator decision 2026-09-02 — so both stay independently checkable.
    let grid = paint_into(&context_bar_widget(75.0), 60, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("75%"));
    assert_eq!(row0.chars().count(), 60);
}

#[test]
fn context_widget_zero_pct_no_panic() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(0.0), 10, 1, &palette);
    assert_eq!(row_text(&grid, 0).chars().count(), 10);
}

// ─── context: row 1 model line / quota bar ─────────────────────────────────
// Ported from columns_test.rs: model_line_with_flags (adapted — is_fast/
// is_thinking aren't in ScanlineValues, so main.rs never sets them either;
// this instead exercises the agent-truncation + bold-session-name paths) and
// model_quota_bar_shows_name_and_pct/no_marker_without_reset/
// marker_collision_moves_pct/zero_width.

#[test]
fn context_widget_model_line_with_agent_and_session() {
    let palette = ColorConfig::default();
    let widget = ModelWidget {
        model: ModelValues {
            short: "Sonnet4.6-200K".to_string(),
            ..Default::default()
        },
        session: SessionValues {
            agent: Some("general-purpose".to_string()),
            name: Some("myrun".to_string()),
            ..Default::default()
        },
        now: 0,
    };
    let grid = paint_into(&widget, 40, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.starts_with("Sonnet4.6-200K"));
    // agent name >8 bytes truncates to 7 chars + …
    assert!(
        row1.contains("general…"),
        "expected truncated agent, got {row1:?}"
    );
    assert!(row1.contains("myrun"));
    let session_start = row1.find("myrun").unwrap();
    assert!(grid.get(session_start, 0).unwrap().style.bold);
}

#[test]
fn model_line_shows_fast_and_thinking_glyphs() {
    let palette = ColorConfig::default();
    let widget = ModelWidget {
        model: ModelValues {
            short: "Sonnet4.6-200K".to_string(),
            fast: true,
            thinking: true,
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 40, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(
        row1.starts_with("💭 Sonnet4.6-200K ⚡"),
        "expected thinking, name, fast, got {row1:?}"
    );
}

/// A plain model line for `short` with the given effort and glyphs.
fn plain_model(short: &str, effort: &str, fast: bool, thinking: bool) -> ModelWidget {
    ModelWidget {
        model: ModelValues {
            short: short.to_string(),
            effort: Some(effort.to_string()),
            fast,
            thinking,
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    }
}

#[test]
fn model_line_shows_every_level_dim() {
    let palette = ColorConfig::default();
    for (level, word) in [
        ("low", "Low"),
        ("medium", "Med"),
        ("high", "High"),
        ("xhigh", "Xhi"),
        ("max", "Max"),
        ("ultra", "Ult"),
    ] {
        let grid = paint_into(
            &plain_model("Sonnet4.6", level, false, false),
            40,
            1,
            &palette,
        );
        let row = row_text(&grid, 0);
        assert_eq!(row.trim_end(), format!("Sonnet4.6/{word}"));
        assert!(grid.get(9, 0).unwrap().style.dim, "{level}: the tag is dim");
        assert!(!grid.get(0, 0).unwrap().style.dim);
    }
}

/// A plain model line with an output style.
fn styled_model(style: &str, fast: bool, thinking: bool) -> ModelWidget {
    let mut m = plain_model("Sonnet4.6", "xhigh", fast, thinking);
    m.model.output_style = Some(style.to_string());
    m
}

fn plain_row(m: &ModelWidget, width: usize) -> String {
    row_text(&paint_into(m, width, 1, &ColorConfig::default()), 0)
        .trim_end()
        .to_string()
}

/// The sacrifice order at its boundaries: the output style (truncated to no
/// fewer than 3 visible characters, then dropped), then `⚡`, then the effort
/// (`/Xhi` -> `/X` -> gone), then `💭`, and last the name truncates.
/// "Sonnet4.6" is 9 columns, "💭 " 3, "/Xhi" 4, " ⚡" 3, "/Explanatory" 12.
#[test]
fn model_line_gives_up_style_fast_effort_thinking_name_in_order() {
    let m = styled_model("Explanatory", true, true);
    for (width, want) in [
        (31, "💭 Sonnet4.6/Xhi/Explanatory ⚡"),
        (30, "💭 Sonnet4.6/Xhi/Explanato… ⚡"),
        (24, "💭 Sonnet4.6/Xhi/Exp… ⚡"),
        (23, "💭 Sonnet4.6/Xhi/Ex… ⚡"),
        (22, "💭 Sonnet4.6/Xhi ⚡"),
        (19, "💭 Sonnet4.6/Xhi ⚡"),
        (18, "💭 Sonnet4.6/Xhi"),
        (16, "💭 Sonnet4.6/Xhi"),
        (15, "💭 Sonnet4.6/X"),
        (14, "💭 Sonnet4.6/X"),
        (13, "💭 Sonnet4.6"),
        (12, "💭 Sonnet4.6"),
        (11, "Sonnet4.6"),
        (9, "Sonnet4.6"),
        (8, "Sonnet4."),
    ] {
        assert_eq!(plain_row(&m, width), want, "width {width}");
    }
}

#[test]
fn model_line_hides_the_default_output_style_and_dims_a_custom_one() {
    // `collect` drops "default"; a style that reaches the widget is shown.
    let none = plain_model("Sonnet4.6", "high", false, false);
    assert_eq!(plain_row(&none, 40), "Sonnet4.6/High");
    let m = styled_model("Learning", false, false);
    let grid = paint_into(&m, 40, 1, &ColorConfig::default());
    assert_eq!(row_text(&grid, 0).trim_end(), "Sonnet4.6/Xhi/Learning");
    assert!(grid.get(13, 0).unwrap().style.dim, "the style is dim");
    assert!(!grid.get(0, 0).unwrap().style.dim);
}

#[test]
fn model_line_puts_thinking_before_the_name_and_fast_at_the_end() {
    let m = styled_model("Learning", true, true);
    let row = plain_row(&m, 40);
    assert!(row.starts_with("💭 Sonnet4.6"), "{row:?}");
    assert!(row.ends_with(" ⚡"), "{row:?}");
}

#[test]
fn model_line_effort_forms_per_level() {
    let palette = ColorConfig::default();
    // (level, mid, letter): the full word is never shown.
    for (level, short, letter) in [
        ("low", "Low", "L"),
        ("medium", "Med", "M"),
        ("high", "High", "H"),
        ("xhigh", "Xhi", "X"),
        ("max", "Max", "S"),
        ("ultra", "Ult", "U"),
    ] {
        for form in [short, letter] {
            let width = 2 + form.len();
            let row = row_text(
                &paint_into(&plain_model("M", level, false, false), width, 1, &palette),
                0,
            );
            let longest = [short, letter]
                .into_iter()
                .find(|f| 2 + f.len() <= width)
                .unwrap();
            assert_eq!(row, format!("M/{longest}"), "{level} at {width}");
        }
        let row = row_text(
            &paint_into(
                &plain_model("M", level, false, false),
                1 + letter.len(),
                1,
                &palette,
            ),
            0,
        );
        assert!(!row.contains('/'), "{level}: no room, no effort: {row:?}");
    }
}

#[test]
fn quota_bar_keeps_fast_and_thinking_glyphs() {
    let palette = ColorConfig::default();
    let widget = ModelWidget {
        model: ModelValues {
            short: "Fable5-200K".to_string(),
            fast: true,
            thinking: true,
            quota: Some(QuotaValues {
                pct: 50.0,
                resets_at: None,
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    assert!(widget.model.quota.is_some());
    let grid = paint_into(&widget, 28, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains('⚡'), "got {row1:?}");
    assert!(row1.contains('💭'), "got {row1:?}");
    // The full percentage text (including the trailing '%') must survive —
    // the two width-2 glyphs eat 2 extra columns beyond their char count,
    // and a char-count-budgeted row used to push this past the canvas edge
    // where paint_bar silently dropped it.
    assert!(
        row1.contains("50%"),
        "pct text dropped or mangled: {row1:?}"
    );

    // used=50% of width 28 -> filled THRESHOLD is column 14. Row: leading
    // space (0), 💭 (1-2), space (3), name (4-14), space (15), ⚡ (16-17):
    // every cell starting under column 14 is filled, so 14 columns.
    let fill_color = palette.threshold(50.0);
    let filled_cols = (0..28)
        .filter(|&x| grid.get(x, 0).unwrap().style.bg == Some(fill_color))
        .count();
    assert_eq!(
        filled_cols, 14,
        "expected exactly 14 filled columns, row: {row1:?}"
    );
}

#[test]
fn quota_bar_marker_after_wide_glyph_lands_at_correct_column() {
    let palette = ColorConfig::default();
    let widget = ModelWidget {
        model: ModelValues {
            short: "Fable5-200K".to_string(),
            fast: true,
            quota: Some(QuotaValues {
                pct: 42.0,
                // engineered so elapsed/604800 == 15/28 exactly -> marker
                // column round(15/28 * 28) = 15, with no rounding
                // ambiguity, right after the (now space-separated) glyph.
                resets_at: Some(280_800),
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 28, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains('⚡'), "got {row1:?}");
    // "Fable5-200K" (11 cols) + leading space (col 0) + the name/glyph
    // separator space (col 12) = cols 0-12; ⚡ spans cols 13-14 (width-2) —
    // the marker must land at column 15, not wherever a char-index-based
    // bug would misplace it.
    assert_eq!(
        grid.get(15, 0).unwrap().ch,
        '▏',
        "marker should land at column 15: {row1:?}"
    );
}

/// The quota bar: the same order inside the name budget (`width - 6` for a
/// two-digit percentage). "Fable5" is 6 columns, " ⚡" 3.
#[test]
fn quota_bar_gives_up_icons_then_effort_form_then_effort() {
    let palette = ColorConfig::default();
    let widget = ModelWidget {
        model: ModelValues {
            short: "Fable5".to_string(),
            effort: Some("xhigh".to_string()),
            fast: true,
            quota: Some(QuotaValues {
                pct: 42.0,
                resets_at: None,
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    for (width, name) in [
        (19, " Fable5/Xhi ⚡"),
        (18, " Fable5/Xhi"),
        (16, " Fable5/Xhi"),
        (15, " Fable5/X"),
        (14, " Fable5/X"),
        (13, " Fable5"),
    ] {
        let row = row_text(&paint_into(&widget, width, 1, &palette), 0);
        assert!(row.starts_with(name), "width {width}: {row:?}");
        assert!(
            !row[name.len()..].contains(['/', '⚡']),
            "width {width}: nothing more of the name: {row:?}"
        );
        assert!(
            row.trim_end().ends_with("42%"),
            "width {width}: the percentage stays: {row:?}"
        );
    }
}

#[test]
fn context_bar_warn_marker_at_65_pct_column() {
    let palette = ColorConfig::default();
    // Width 30 keeps the marker (col 19) clear of the label, which
    // right-aligns to the bar's own edge (cols 26-29) — operator decision
    // 2026-09-02 — so both are independently checkable.
    let grid = paint_into(&context_bar_widget(85.0), 30, 1, &palette);
    // marker column = (0.65 * 30) as usize = 19 (truncated, not rounded).
    let cell = grid.get(19, 0).unwrap();
    assert_eq!(cell.ch, '!');
    assert_eq!(cell.style.fg, Some(palette.red));
    assert!(cell.style.bold);
    // bg still follows the ordinary fill state (85% of 30 -> filled well
    // past column 19), never overridden by the marker.
    assert_eq!(cell.style.bg, Some(palette.threshold(85.0)));
}

#[test]
fn context_bar_marker_persists_below_65_pct() {
    // Operator correction 2026-09-02: the `!` is a persistent threshold
    // tick, painted at the 65% column at EVERY usage level — not only once
    // crossed — so the bar always shows where the warning line sits.
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(60.0), 30, 1, &palette);
    // marker column = (0.65 * 30) as usize = 19; 60% of 30 = 18 cells
    // filled, so column 19 sits in the EMPTY region.
    let cell = grid.get(19, 0).unwrap();
    assert_eq!(cell.ch, '!');
    assert_eq!(cell.style.fg, Some(palette.red));
    assert!(cell.style.bold);
    assert_eq!(cell.style.bg, Some(palette.bar_empty));
}

/// Change C (operator decision 2026-09-02): the label right-aligns to the
/// BAR's own right edge, not the fill edge. `used_pct` (50) is well below
/// `CONTEXT_WARN_PCT` (65), so no marker is in play — isolates the
/// right-edge placement from the collision-shift behaviour covered by
/// `context_bar_label_shifts_left_on_marker_collision` below.
#[test]
fn context_bar_label_right_aligns_to_bar_edge() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(50.0), 20, 1, &palette);
    // label = "50% " (4 chars); right-aligned to width 20 -> cols 16..20.
    let row0 = row_text(&grid, 0);
    assert_eq!(&row0[16..20], "50% ");
}

/// Change C's collision rule: when the `!` marker's column would fall
/// inside the label's default (right-aligned) span — only possible on a
/// narrow bar — the label shifts left to end exactly one cell short of the
/// marker, mirroring `widgets::rate::marker_collides_with_text`'s
/// span-overlap test. At width 11 / 70%: `right_start = 11 - 4 = 7`,
/// `mcol = (0.65 * 11) as usize = 7` — right in the label's own span, so it
/// shifts to `pstart = 3, pend = 7`.
#[test]
fn context_bar_label_shifts_left_on_marker_collision() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_bar_widget(70.0), 11, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert_eq!(
        row0.find('%'),
        Some(5),
        "label should have shifted left to end one cell short of the marker: {row0:?}"
    );
    let marker = grid.get(7, 0).unwrap();
    assert_eq!(marker.ch, '!');
    assert_eq!(marker.style.fg, Some(palette.red));
    assert!(marker.style.bold);
}

#[test]
fn context_bar_exceeds_200k_no_longer_forces_warning() {
    let palette = ColorConfig::default();
    // exceeds_200k is no longer read by the widget: no ⚠ prefix and no
    // forced red fill. (The '!' threshold tick is persistent at every
    // usage level and unrelated to exceeds_200k — asserted separately in
    // context_bar_marker_persists_below_65_pct.)
    let widget = ContextBarWidget {
        context: ContextValues {
            used_pct: 10.0,
            exceeds_200k: true,
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(!row0.contains('⚠'), "⚠ prefix should be gone: {row0:?}");
    // The persistent tick sits at the 65% column ((0.65 * 20) = col 13)
    // regardless of exceeds_200k; the label right-aligns at cols 16..20.
    assert_eq!(grid.get(13, 0).unwrap().ch, '!');
    // fill colour follows the ordinary threshold, not a forced red.
    assert_eq!(
        grid.get(0, 0).unwrap().style.bg,
        Some(palette.threshold(10.0))
    );
}

fn quota_widget(model_name: &str, usage_pct: f64, resets_at: Option<i64>, now: u64) -> ModelWidget {
    ModelWidget {
        model: ModelValues {
            short: model_name.to_string(),
            quota: Some(QuotaValues {
                pct: usage_pct,
                resets_at,
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now,
    }
}

#[test]
fn context_widget_quota_bar_shows_name_pct_and_marker() {
    let palette = ColorConfig::default();
    let widget = quota_widget("Fable5-200K", 42.0, Some(302_400), 0);
    let grid = paint_into(&widget, 28, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains("Fable5-200K"));
    assert!(row1.contains("42%"));
    assert!(row1.contains('▏'));
}

#[test]
fn context_widget_quota_bar_no_marker_without_reset() {
    let palette = ColorConfig::default();
    let widget = quota_widget("Fable5-200K", 42.0, None, 0);
    let grid = paint_into(&widget, 28, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(!row1.contains('▏'));
    assert!(row1.contains("42%"));
}

#[test]
fn context_widget_quota_bar_marker_collision_moves_pct() {
    let palette = ColorConfig::default();
    // ~89% of the window elapsed: marker lands inside the right-aligned pct
    // region, so the pct must move next to the name.
    let widget = quota_widget("Fable5-200K", 42.0, Some(64_700), 0);
    let grid = paint_into(&widget, 28, 1, &palette);
    let row1 = row_text(&grid, 0);
    let name_end = row1.find("Fable5-200K").unwrap() + "Fable5-200K".len();
    let pct_pos = row1.find("42%").unwrap();
    assert!(
        pct_pos <= name_end + 2,
        "pct should sit next to the name: {row1:?}"
    );
}

#[test]
fn context_widget_quota_bar_zero_width_no_panic() {
    let palette = ColorConfig::default();
    let widget = quota_widget("Fable5-200K", 42.0, Some(1), 0);
    let grid = paint_into(&widget, 0, 1, &palette);
    assert_eq!(row_text(&grid, 0), "");
}

// ─── git ────────────────────────────────────────────────────────────────────
// Ported from columns_test.rs: git_bottom_shows_worktree_name/
// git_bottom_compacts_worktree_substring_of_branch/
// git_bottom_worktree_without_branch, plus the new
// git_measure_is_content_width and an adaptation of
// worktree_branch_keeps_colors_when_truncated (fit_to_width no longer
// exists at the widget level — cells clip structurally instead).

#[test]
fn git_widget_bottom_shows_worktree_name() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/x".to_string()),
        worktree: Some("feat-x".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 20, 1, &palette);
    assert_eq!(
        row_text(&grid, 0).trim_end(),
        "\u{e0a0}\u{2325}feat/x feat-x"
    );
}

#[test]
fn git_widget_bottom_no_worktree_reserves_icon_slot() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/x".to_string()),
        worktree: None,
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{e0a0} feat/x");
}

#[test]
fn git_widget_bottom_recolors_worktree_substring() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/worktree-display".to_string()),
        worktree: Some("worktree-display".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 30, 1, &palette);
    assert_eq!(
        row_text(&grid, 0).trim_end(),
        "\u{e0a0}\u{2325}feat/worktree-display"
    );
    let name_start = 2 + "feat/".chars().count();
    assert_eq!(
        grid.get(name_start, 0).unwrap().style.fg,
        Some(palette.cyan)
    );
}

#[test]
fn git_widget_bottom_worktree_without_branch() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: None,
        worktree: Some("demo".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{2325}demo");
}

/// The `(parent)` parenthetical (2026-09-03, operator decision): trails
/// everything else — no glyph inside it, just `(name)` in the relationship
/// colour (`palette.blue`).
#[test]
fn git_widget_bottom_shows_parent_parenthetical() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/x".to_string()),
        branch_parent: Some("develop".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 30, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{e0a0} feat/x (develop)");
    let paren_start = "\u{e0a0} feat/x ".chars().count();
    assert_eq!(
        grid.get(paren_start, 0).unwrap().style.fg,
        Some(palette.blue)
    );
}

#[test]
fn git_widget_bottom_omits_parenthetical_when_parent_equals_branch() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("main".to_string()),
        branch_parent: Some("main".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{e0a0} main");
}

#[test]
fn git_widget_bottom_omits_parenthetical_when_no_parent_resolved() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("main".to_string()),
        branch_parent: None,
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{e0a0} main");
}

/// The parenthetical trails the worktree tail, not just the ahead/behind
/// markers — proven with all three optional segments present at once.
#[test]
fn git_widget_bottom_parenthetical_trails_ahead_behind_and_worktree() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/x".to_string()),
        worktree: Some("feat-x".to_string()),
        ahead: 2,
        behind: 1,
        branch_parent: Some("develop".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitBranchWidget { git }, 50, 1, &palette);
    assert_eq!(
        row_text(&grid, 0).trim_end(),
        "\u{e0a0}\u{2325}feat/x +2\u{2191} -1\u{2193} feat-x (develop)"
    );
}

#[test]
fn git_widget_top_shows_diff_stats_and_dirty_dot() {
    let palette = ColorConfig::default();
    let git = GitValues {
        lines_added: 5,
        lines_removed: 2,
        files_changed: 1,
        dirty: true,
        ..Default::default()
    };
    let grid = paint_into(
        &GitChangesWidget {
            git,
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("+5/1"));
    assert!(row0.contains("-2/1"));
    assert!(row0.contains('●'));
}

/// The 2-cell glyph-aligned prefix (2026-09-03, operator decision): the
/// dirty dot LEADS the row (moved from its old trailing position), full
/// brightness throughout — same colours as the diff stats it precedes.
#[test]
fn git_widget_top_workdir_mode_leads_with_dirty_dot() {
    let palette = ColorConfig::default();
    let git = GitValues {
        lines_added: 5,
        lines_removed: 2,
        files_changed: 1,
        dirty: true,
        ..Default::default()
    };
    let grid = paint_into(
        &GitChangesWidget {
            git,
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    assert_eq!(row_text(&grid, 0).trim_end(), "● +5/1 -2/1");
    assert_eq!(grid.get(0, 0).unwrap().style.fg, Some(palette.yellow));
    assert!(!grid.get(0, 0).unwrap().style.dim);
}

/// A dirty tree with no counted diff lines (e.g. an untracked-only change,
/// or the `git status` subprocess fallback, which never populates
/// `lines_added`/`lines_removed`/`files_changed`) still leads with the dot —
/// the glyph is this row's MODE indicator now, not conditional on there
/// being stats to follow.
#[test]
fn git_widget_top_dirty_with_no_stats_is_dot_only() {
    let palette = ColorConfig::default();
    let git = GitValues {
        dirty: true,
        ..Default::default()
    };
    let grid = paint_into(
        &GitChangesWidget {
            git,
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    assert_eq!(row_text(&grid, 0).trim_end(), "●");
}

#[test]
fn git_widget_top_clean_no_diff_is_blank() {
    let palette = ColorConfig::default();
    let grid = paint_into(
        &GitChangesWidget {
            git: GitValues::default(),
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    assert_eq!(row_text(&grid, 0).trim_end(), "");
}

/// The clean-tree parent-branch delta fallback (comb-model-correction plan
/// Task 3; parent-based per the 2026-09-03 glyph-alignment revision): the
/// SAME powerline branch glyph `GitBranchWidget` uses (U+E0A0), in the
/// relationship colour (`palette.blue`), then `+N -N` at FULL brightness —
/// no dimming.
#[test]
fn git_widget_top_parent_delta_fallback_is_bright_not_dim() {
    let palette = ColorConfig::default();
    let git = GitValues {
        lines_added_parent: 12,
        lines_removed_parent: 3,
        ..Default::default()
    };
    let grid = paint_into(
        &GitChangesWidget {
            git,
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    assert_eq!(row_text(&grid, 0).trim_end(), "\u{e0a0} +12 -3");
    assert_eq!(grid.get(0, 0).unwrap().style.fg, Some(palette.blue));
    assert!(!grid.get(0, 0).unwrap().style.dim);
    let plus_start = 2;
    assert_eq!(
        grid.get(plus_start, 0).unwrap().style.fg,
        Some(palette.green)
    );
    assert!(!grid.get(plus_start, 0).unwrap().style.dim);
}

/// A branch with a resolved parent but nothing to report against it (fresh
/// branch, zero lines diverged) still renders nothing — the parent-delta
/// fallback is content-gated the same way the old default-branch delta was.
#[test]
fn git_widget_top_parent_resolved_but_zero_delta_is_blank() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch_parent: Some("main".to_string()),
        ..Default::default()
    };
    let grid = paint_into(
        &GitChangesWidget {
            git,
            workspace: WorkspaceValues::default(),
            now: 0,
        },
        20,
        1,
        &palette,
    );
    assert_eq!(row_text(&grid, 0).trim_end(), "");
}

#[test]
fn git_measure_is_content_width() {
    let git = GitValues {
        branch: Some("feat/some-long-worktree-branch".to_string()),
        ahead: 2,
        worktree: None,
        ..Default::default()
    };
    let widget = GitBranchWidget { git };
    // avail is ignored — measure is content-sized.
    let size = widget.measure(Avail {
        width: Some(5),
        height: None,
    });
    let expected_bottom = "\u{e0a0} feat/some-long-worktree-branch +2\u{2191}";
    assert_eq!(size.w, visible_width(expected_bottom));
    assert_eq!(size.h, 1);
}

/// comb-model-correction plan Task 5: the layout shuffle moved cross-widget
/// coupling off `GitChangesWidget`/`GitBranchWidget` (col3, `cwd`/
/// `git_branch`, is now the flex-grow identity pair — no coupling needed,
/// see `git_measure_is_content_width` above) and onto `ClaudeChangesWidget`/
/// `GitChangesWidget` instead (col4, the content-sized stats pair). Each
/// measures `max(own, sibling)`, not just its own content — this is what
/// lets `#claude_changes, #git_changes`'s CSS clamp both primitives to the
/// same width even though their content comes from unrelated sources
/// (workspace edits vs. git diff). Without this agreement the stats column
/// would misalign between the two body rows. Replaces the Task-5-era
/// `git_changes_and_branch_measure_agree` test this coupling moved away
/// from.
///
/// A claude-heavy fixture (long tool name, double-digit agent count) paired
/// with a minimal one-line git diff, and its mirror image (a large,
/// many-file git diff paired with a minimal workspace delta) — pins the
/// ABSOLUTE `max(own, sibling)` width for both widgets at each, not just
/// that the two widgets agree with each other (a one-sided regression on
/// either widget's coupling could still satisfy agreement by coincidence on
/// a single fixture).
#[test]
fn claude_changes_and_git_changes_measure_agree() {
    let avail = Avail {
        width: None,
        height: None,
    };

    let claude_heavy_workspace = WorkspaceValues {
        lines_added: 3,
        lines_removed: 1,
        active_tool: Some("SomeVeryLongToolNameHere".to_string()),
        running_agents: 12,
        ..Default::default()
    };
    let claude_heavy_git = GitValues {
        dirty: true,
        lines_added: 1,
        lines_removed: 1,
        files_changed: 1,
        ..Default::default()
    };
    let expected_claude_heavy =
        visible_width("\u{270e} +3 -1 \u{25d0} SomeVeryLongToolNameHere \u{23f3}12");
    let changes = ClaudeChangesWidget {
        workspace: claude_heavy_workspace.clone(),
        git: claude_heavy_git.clone(),
        now: 0,
    };
    let git_changes = GitChangesWidget {
        git: claude_heavy_git,
        workspace: claude_heavy_workspace,
        now: 0,
    };
    assert_eq!(changes.measure(avail).w, expected_claude_heavy);
    assert_eq!(git_changes.measure(avail).w, expected_claude_heavy);

    let git_heavy_workspace = WorkspaceValues {
        lines_added: 1,
        lines_removed: 1,
        ..Default::default()
    };
    let git_heavy_git = GitValues {
        dirty: true,
        lines_added: 999,
        lines_removed: 999,
        files_changed: 99,
        ..Default::default()
    };
    let expected_git_heavy = visible_width("\u{25cf} +999/99 -999/99");
    let changes = ClaudeChangesWidget {
        workspace: git_heavy_workspace.clone(),
        git: git_heavy_git.clone(),
        now: 0,
    };
    let git_changes = GitChangesWidget {
        git: git_heavy_git,
        workspace: git_heavy_workspace,
        now: 0,
    };
    assert_eq!(changes.measure(avail).w, expected_git_heavy);
    assert_eq!(git_changes.measure(avail).w, expected_git_heavy);
}

#[test]
fn git_widget_bottom_survives_narrow_clip() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/some-long-worktree-branch".to_string()),
        worktree: Some("some-long-worktree-branch".to_string()),
        ..Default::default()
    };
    let widget = GitBranchWidget { git };
    let full = widget.measure(Avail {
        width: None,
        height: None,
    });
    assert!(full.w > 18, "fixture must actually overflow 18 cells");
    let grid = paint_into(&widget, 18, 1, &palette);
    assert_eq!(grid.get(0, 0).unwrap().style.fg, Some(palette.purple));
    assert_eq!(grid.get(1, 0).unwrap().style.fg, Some(palette.cyan));
    let name_start = 2 + "feat/".chars().count();
    assert_eq!(
        grid.get(name_start, 0).unwrap().style.fg,
        Some(palette.cyan),
        "worktree cyan must survive the clip"
    );
}

// ─── workspace ──────────────────────────────────────────────────────────────
// Ported from workspace_test.rs: workspace_top_lines_and_tools/
// workspace_top_no_agents, workspace_bottom_shows_dir/appends_subdir/
// empty_subdir_is_plain/worktree_subdir_is_cyan/long_subdir_shortened, plus
// an adaptation of workspace_path_keeps_colors_when_truncated.

#[test]
fn workspace_widget_top_lines_and_tool() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        lines_added: 42,
        lines_removed: 7,
        active_tool: Some("bash".to_string()),
        running_agents: 3,
        ..Default::default()
    };
    let grid = paint_into(
        &ClaudeChangesWidget {
            workspace,
            git: GitValues::default(),
            now: 0,
        },
        40,
        1,
        &palette,
    );
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("+42"));
    assert!(row0.contains("-7"));
    assert!(row0.contains("bash"));
    assert!(row0.contains('3'));
    assert!(row0.contains('\u{23f3}'));
}

#[test]
fn workspace_widget_top_no_agents_no_hourglass() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        lines_added: 10,
        lines_removed: 5,
        ..Default::default()
    };
    let grid = paint_into(
        &ClaudeChangesWidget {
            workspace,
            git: GitValues::default(),
            now: 0,
        },
        40,
        1,
        &palette,
    );
    let row0 = row_text(&grid, 0);
    assert!(!row0.contains('\u{23f3}'));
    assert!(row0.contains("+10"));
    assert!(row0.contains("-5"));
}

#[test]
fn workspace_widget_top_spinner_cycles_with_now_mod_4() {
    // The spinner frame is `now % 4` into ['◐', '◓', '◑', '◒'] — pinned here
    // so the cycle can't silently drift or start reading the clock again.
    // The row itself now starts with the pencil glyph-alignment prefix
    // (2026-09-03, operator decision), so the spinner is checked with
    // `contains`, not `starts_with`.
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        active_tool: Some("bash".to_string()),
        ..Default::default()
    };
    let grid0 = paint_into(
        &ClaudeChangesWidget {
            workspace: workspace.clone(),
            git: GitValues::default(),
            now: 0,
        },
        40,
        1,
        &palette,
    );
    assert!(row_text(&grid0, 0).starts_with("\u{270e} "));
    assert!(row_text(&grid0, 0).contains('◐'));

    let grid3 = paint_into(
        &ClaudeChangesWidget {
            workspace,
            git: GitValues::default(),
            now: 3,
        },
        40,
        1,
        &palette,
    );
    assert!(row_text(&grid3, 0).contains('◒'));
}

#[test]
fn workspace_widget_bottom_shows_dir() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        path_full: "~/ws/myproject".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 30, 1, &palette);
    assert!(row_text(&grid, 0).contains("~/ws/myproject"));
}

#[test]
fn workspace_widget_bottom_appends_subdir() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        path_full: "~/ws/myproject".to_string(),
        subdir: "src/columns".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 30, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "~/ws/myproject/src/columns");
}

#[test]
fn workspace_widget_bottom_empty_subdir_is_plain() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        path_full: "~/ws/myproject".to_string(),
        subdir: String::new(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 30, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "~/ws/myproject");
}

#[test]
fn workspace_widget_bottom_worktree_subdir_is_cyan_and_faded() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        path_full: "~/ws/myproject".to_string(),
        subdir: "src".to_string(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 30, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "~/ws/myproject/src");
    let slash_pos = "~/ws/myproject".chars().count();
    let subdir_cell = grid.get(slash_pos, 0).unwrap();
    assert_eq!(
        subdir_cell.style.fg,
        Some(palette.cyan),
        "worktree subdir keeps the cyan hue"
    );
    assert!(
        subdir_cell.style.dim,
        "subdir must be faded (dim) relative to the project part — operator decision 2026-09-02"
    );
    let project_cell = grid.get(0, 0).unwrap();
    assert!(
        !project_cell.style.dim,
        "the project part stays full-strength, not dim"
    );
}

/// Change B's non-worktree case: the subdir is still faded (dim), same
/// `palette.dir` hue as the project part it's not a worktree colour switch,
/// just a fade.
#[test]
fn workspace_widget_bottom_non_worktree_subdir_is_dim_dir_colored() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        path_full: "~/ws/myproject".to_string(),
        subdir: "src".to_string(),
        in_worktree: false,
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 30, 1, &palette);
    let slash_pos = "~/ws/myproject".chars().count();
    let subdir_cell = grid.get(slash_pos, 0).unwrap();
    assert_eq!(subdir_cell.style.fg, Some(palette.dir));
    assert!(subdir_cell.style.dim);
}

#[test]
fn workspace_widget_bottom_long_subdir_shortened() {
    let palette = ColorConfig::default();
    // Width 10: the full form ("~/p/a/b/c/d", 11 chars) does NOT fit, so
    // this exercises the elided fallback (`shorten_subdir`) specifically —
    // see `workspace_widget_bottom_full_form_used_when_it_fits` for the
    // full-form branch.
    let workspace = WorkspaceValues {
        path: "~/p".to_string(),
        path_full: "~/p".to_string(),
        subdir: "a/b/c/d".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 10, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "~/p/\u{2026}/c/d");
}

/// Change A (operator decision 2026-09-02): the un-elided `path_full` +
/// full `subdir` paint instead of the elided `path`/`shorten_subdir` pair
/// once the solved canvas has room for the full form. `path`/`path_full`
/// deliberately differ here (an elided placeholder vs. a longer real form)
/// so the assertion can tell which one actually painted, not just that
/// *some* text appeared.
#[test]
fn workspace_widget_bottom_full_form_used_when_it_fits() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/\u{2026}/deeply/nested/project".to_string(),
        path_full: "~/some/deeply/nested/project".to_string(),
        subdir: "a/b/c/d".to_string(),
        ..Default::default()
    };
    // Full form = "~/some/deeply/nested/project/a/b/c/d" (36 chars) fits at
    // width 40; elided form ("~/…/deeply/nested/project/…/c/d") would too,
    // so the point is which one actually shows.
    let grid = paint_into(&CwdWidget { workspace }, 40, 1, &palette);
    assert_eq!(
        row_text(&grid, 0).trim_end(),
        "~/some/deeply/nested/project/a/b/c/d"
    );
}

#[test]
fn workspace_widget_bottom_survives_narrow_clip() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/some/longish/project".to_string(),
        path_full: "~/ws/some/longish/project".to_string(),
        subdir: "src/columns".to_string(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&CwdWidget { workspace }, 20, 1, &palette);
    assert_eq!(grid.get(0, 0).unwrap().style.fg, Some(palette.dir));
    assert_eq!(row_text(&grid, 0).trim_end(), "~/ws/some/longish/pr");
}

// ─── cache_hit / cache_churn (comb-model-correction plan Task 4, later split
// into this column pair) ─────────────────────────────────────────────────

#[test]
fn cache_hit_widget_no_usage_is_blank() {
    let palette = ColorConfig::default();
    let widget = CacheHitWidget {
        now: 0,
        cache: CacheValues::default(),
    };
    assert_eq!(
        widget.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 0, h: 1 }
    );
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "");
}

#[test]
fn cache_churn_widget_no_usage_is_blank() {
    let palette = ColorConfig::default();
    let widget = CacheChurnWidget {
        now: 0,
        cache: CacheValues::default(),
    };
    assert_eq!(
        widget.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 0, h: 1 }
    );
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "");
}

#[test]
fn cache_hit_widget_high_hit_rate_is_green() {
    let palette = ColorConfig::default();
    let widget = CacheHitWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(93.0),
            churn: Some(1834),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "▹93%");
    // The '▹' glyph at column 0 carries no fg (dim only); the percentage
    // run right after it is the hit-rate colour.
    assert_eq!(grid.get(1, 0).unwrap().style.fg, Some(palette.green));
}

#[test]
fn cache_hit_widget_low_hit_rate_is_red() {
    let palette = ColorConfig::default();
    let widget = CacheHitWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(42.0),
            churn: Some(950),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "▹42%");
    assert_eq!(grid.get(1, 0).unwrap().style.fg, Some(palette.red));
}

#[test]
fn cache_hit_widget_mid_hit_rate_is_orange() {
    let palette = ColorConfig::default();
    let widget = CacheHitWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(65.0),
            churn: Some(10),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(grid.get(1, 0).unwrap().style.fg, Some(palette.orange));
}

#[test]
fn cache_churn_widget_abbreviates_k() {
    let palette = ColorConfig::default();
    let widget = CacheChurnWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(93.0),
            churn: Some(1834),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "+1.8k");
}

#[test]
fn cache_churn_widget_plain_below_1000() {
    let palette = ColorConfig::default();
    let widget = CacheChurnWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(42.0),
            churn: Some(950),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "+950");
}

#[test]
fn cache_churn_widget_abbreviates_millions() {
    let palette = ColorConfig::default();
    let widget = CacheChurnWidget {
        now: 0,
        cache: CacheValues {
            hit_pct: Some(80.0),
            churn: Some(2_500_000),
            ..Default::default()
        },
    };
    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "+2.5M");
}

/// Cross-row measure coupling (same pattern as `claude_changes_and_git_
/// changes_measure_agree`): `cache_hit`/`cache_churn` each measure
/// `max(own, sibling)` off the SAME `CacheValues`, so a fixture where one
/// half's own content is wider than the other's pins the coupling both
/// ways — a 100% hit rate ("▹100%", 5 cells) against a single-digit churn
/// ("+5", 2 cells) makes `cache_hit` the wider half; a low, single-digit
/// hit rate ("▹9%", 3 cells) against a millions-abbreviated churn
/// ("+2.5M", 5 cells) makes `cache_churn` the wider half.
#[test]
fn cache_hit_and_cache_churn_measure_agree() {
    let avail = Avail {
        width: None,
        height: None,
    };

    let hit_heavy = CacheValues {
        hit_pct: Some(100.0),
        churn: Some(5),
        ..Default::default()
    };
    let expected_hit_heavy = visible_width("▹100%");
    let hit = CacheHitWidget {
        now: 0,
        cache: hit_heavy.clone(),
    };
    let churn = CacheChurnWidget {
        now: 0,
        cache: hit_heavy,
    };
    assert_eq!(hit.measure(avail).w, expected_hit_heavy);
    assert_eq!(churn.measure(avail).w, expected_hit_heavy);

    let churn_heavy = CacheValues {
        hit_pct: Some(9.0),
        churn: Some(2_500_000),
        ..Default::default()
    };
    let expected_churn_heavy = visible_width("+2.5M");
    let hit = CacheHitWidget {
        now: 0,
        cache: churn_heavy.clone(),
    };
    let churn = CacheChurnWidget {
        now: 0,
        cache: churn_heavy,
    };
    assert_eq!(hit.measure(avail).w, expected_churn_heavy);
    assert_eq!(churn.measure(avail).w, expected_churn_heavy);
}

// ─── prompt-cache health (cache_hit ⏲/❄, cache_churn ✗) ────────────────────

const CNOW: u64 = 1_795_000_000;

fn prompt(f: impl FnOnce(&mut PromptCacheValues)) -> CacheValues {
    let mut p = PromptCacheValues {
        warm: true,
        caching_observed: true,
        ttl_secs: 3600,
        ..Default::default()
    };
    f(&mut p);
    CacheValues {
        hit_pct: Some(99.0),
        churn: Some(1113),
        prompt: Some(p),
    }
}

fn hit_row(cache: CacheValues) -> (String, CellGrid) {
    let palette = ColorConfig::default();
    let w = CacheHitWidget { cache, now: CNOW };
    let grid = paint_into(&w, 30, 1, &palette);
    (row_text(&grid, 0).trim_end().to_string(), grid)
}

fn churn_row(cache: CacheValues, now: u64) -> (String, CellGrid) {
    let palette = ColorConfig::default();
    let w = CacheChurnWidget { cache, now };
    let grid = paint_into(&w, 30, 1, &palette);
    (row_text(&grid, 0).trim_end().to_string(), grid)
}

#[test]
fn cache_hit_warm_shows_minutes_left_in_green() {
    let (text, grid) = hit_row(prompt(|p| p.expires_at = Some(CNOW + 47 * 60 + 30)));
    assert_eq!(text, "▹99% ⏲ 47m");
    assert_eq!(
        grid.get(5, 0).unwrap().style.fg,
        Some(ColorConfig::default().green)
    );
}

#[test]
fn cache_hit_warm_goes_yellow_below_a_fifth_of_the_ttl() {
    let yellow = Some(ColorConfig::default().yellow);
    // 1h TTL: 12m is not below the threshold, 11m59s is.
    let (_, g) = hit_row(prompt(|p| p.expires_at = Some(CNOW + 12 * 60)));
    assert_ne!(g.get(5, 0).unwrap().style.fg, yellow);
    let (text, g) = hit_row(prompt(|p| p.expires_at = Some(CNOW + 12 * 60 - 1)));
    assert_eq!(text, "▹99% ⏲ 11m");
    assert_eq!(g.get(5, 0).unwrap().style.fg, yellow);
    // 5m TTL: threshold is 1m; under a minute reads `<1m`.
    let (text, g) = hit_row(prompt(|p| {
        p.ttl_secs = 300;
        p.expires_at = Some(CNOW + 59);
    }));
    assert_eq!(text, "▹99% ⏲ <1m");
    assert_eq!(g.get(5, 0).unwrap().style.fg, yellow);
}

#[test]
fn cache_hit_cold_shows_recache_cost_in_blue() {
    for (tokens, want) in [
        (219_976, "▹99% ❄ 220.0k"),
        (2_500_000, "▹99% ❄ 2.5M"),
        (950, "▹99% ❄ 950"),
    ] {
        // Expired, and not warm at all, both read as cold.
        for (warm, exp) in [
            (true, Some(CNOW - 1)),
            (false, Some(CNOW + 600)),
            (false, None),
        ] {
            let (text, g) = hit_row(prompt(|p| {
                p.warm = warm;
                p.expires_at = exp;
                p.cold_tokens = Some(tokens);
            }));
            assert_eq!(text, want);
            assert_eq!(
                g.get(5, 0).unwrap().style.fg,
                Some(ColorConfig::default().blue)
            );
        }
    }
}

/// Luminance contrast of `c` on #1a1a1a.
fn contrast_on_dark(c: Rgb) -> f64 {
    let lin = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = |c: Rgb| 0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2);
    (l(c) + 0.05) / (l(Rgb(0x1a, 0x1a, 0x1a)) + 0.05)
}

#[test]
fn cache_gauge_and_churn_use_the_muted_colour_not_dim() {
    let muted = ColorConfig::default().muted;
    assert!(contrast_on_dark(muted) >= 7.0);
    let (_, g) = hit_row(prompt(|_| {}));
    let glyph = g.get(0, 0).unwrap().style;
    assert_eq!((glyph.fg, glyph.dim), (Some(muted), false));
    let (_, g) = churn_row(prompt(|_| {}), CNOW);
    let plus = g.get(0, 0).unwrap().style;
    assert_eq!((plus.fg, plus.dim), (Some(muted), false));
}

#[test]
fn cache_hit_cold_needs_observed_caching_and_a_number() {
    let (text, _) = hit_row(prompt(|p| {
        p.warm = false;
        p.caching_observed = false;
        p.cold_tokens = Some(5000);
    }));
    assert_eq!(text, "▹99%");
    let (text, _) = hit_row(prompt(|p| p.warm = false));
    assert_eq!(text, "▹99%");
}

#[test]
fn cache_without_prompt_cache_is_unchanged() {
    let cache = CacheValues {
        hit_pct: Some(93.0),
        churn: Some(1834),
        prompt: None,
    };
    assert_eq!(hit_row(cache.clone()).0, "▹93%");
    assert_eq!(churn_row(cache, CNOW).0, "+1.8k");
}

#[test]
fn cache_churn_shows_a_recent_miss_in_orange() {
    let miss = |at| {
        prompt(|p| {
            p.misses = 1;
            p.last_miss_at = Some(at);
            p.miss_label = Some("tools".into());
        })
    };
    let (text, g) = churn_row(miss(CNOW - 600), CNOW);
    assert_eq!(text, "+1.1k ✗ tools");
    assert_eq!(
        g.get(6, 0).unwrap().style.fg,
        Some(ColorConfig::default().orange)
    );
    assert_eq!(churn_row(miss(CNOW - 601), CNOW).0, "+1.1k");
    // No miss counted, or none timed: nothing.
    assert_eq!(
        churn_row(prompt(|p| p.last_miss_at = Some(CNOW)), CNOW).0,
        "+1.1k"
    );
    assert_eq!(churn_row(prompt(|p| p.misses = 2), CNOW).0, "+1.1k");
    // A null cause reads `miss`.
    let c = prompt(|p| {
        p.misses = 1;
        p.last_miss_at = Some(CNOW);
    });
    assert_eq!(churn_row(c, CNOW).0, "+1.1k ✗ miss");
}

#[test]
fn cache_miss_cause_labels() {
    for (cause, want) in [
        (Some("tools_changed"), "tools"),
        (Some("system_prompt_changed"), "sys"),
        (Some("ttl_expired_5m"), "ttl"),
        (Some("ttl_expired_1h"), "ttl"),
        (Some("likely_server_side"), "server"),
        (Some("model_switched"), "model"),
        (Some("weird"), "weird"),
        (None, "miss"),
    ] {
        assert_eq!(
            claude_scanline::values::miss_label(cause),
            want,
            "{cause:?}"
        );
    }
}

#[test]
fn cache_pair_measures_agree_with_extras() {
    let cache = prompt(|p| {
        p.expires_at = Some(CNOW + 3000);
        p.misses = 1;
        p.last_miss_at = Some(CNOW);
        p.miss_label = Some("server".into());
    });
    let avail = Avail {
        width: None,
        height: None,
    };
    let hit = CacheHitWidget {
        cache: cache.clone(),
        now: CNOW,
    };
    let churn = CacheChurnWidget { cache, now: CNOW };
    // "+1.1k ✗ server" is the wider half.
    assert_eq!(hit.measure(avail).w, visible_width("+1.1k ✗ server"));
    assert_eq!(churn.measure(avail).w, hit.measure(avail).w);
}

// ─── messages ───────────────────────────────────────────────────────────────
// Ported from messages_test.rs: no_messages_empty/single_message/two_messages.

#[test]
fn messages_widget_no_messages_empty() {
    let palette = ColorConfig::default();
    let grid = paint_into(&MessagesWidget { messages: vec![] }, 20, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "");
    assert_eq!(row_text(&grid, 1).trim_end(), "");
}

#[test]
fn messages_widget_single_message() {
    let palette = ColorConfig::default();
    let widget = MessagesWidget {
        messages: vec!["Update available".to_string()],
    };
    let grid = paint_into(&widget, 30, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "Update available");
    assert_eq!(row_text(&grid, 1).trim_end(), "");
    assert_eq!(grid.get(0, 0).unwrap().style.fg, Some(palette.yellow));
}

#[test]
fn messages_widget_two_messages() {
    let palette = ColorConfig::default();
    let widget = MessagesWidget {
        messages: vec!["First message".to_string(), "Second message".to_string()],
    };
    let grid = paint_into(&widget, 30, 2, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "First message");
    assert_eq!(row_text(&grid, 1).trim_end(), "Second message");
    assert_eq!(grid.get(0, 1).unwrap().style.fg, Some(palette.yellow));
}

// ─── bar ────────────────────────────────────────────────────────────────────

#[test]
fn paint_bar_fills_canvas_width_even_with_short_text() {
    // paint_bar's contract is width = canvas.width(), not
    // spec.text.chars().count() — a caller that hands it shorter text must
    // still get a fully painted bar, with the tail as plain bar_empty cells.
    let palette = ColorConfig::default();
    let mut grid = CellGrid::new(10, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: 10,
                h: 1,
            },
        );
        paint_bar(
            &mut canvas,
            0,
            &BarSpec {
                text: "ab",
                filled: 1,
                fill: Rgb(1, 2, 3),
                fill_from_right: false,
                marker: None,
                marker_char: '▏',
                marker_fg: None,
            },
            &palette,
        );
    }
    for x in 2..10 {
        assert_eq!(
            grid.get(x, 0).unwrap().style.bg,
            Some(palette.bar_empty),
            "tail cell {x} beyond the text must still be painted bar_empty"
        );
    }
}

/// A marker on either column of a wide character keeps the row its width,
/// as comb's `bar()` draws it: the marker takes its column, a space the
/// other, and everything after stays where it was.
#[test]
fn paint_bar_marker_on_a_wide_glyph_keeps_the_row_its_width() {
    let palette = ColorConfig::default();
    let row = |marker: usize| {
        let mut grid = CellGrid::new(6, 1);
        {
            let mut canvas = Canvas::new(
                &mut grid,
                Rect {
                    x: 0,
                    y: 0,
                    w: 6,
                    h: 1,
                },
            );
            paint_bar(
                &mut canvas,
                0,
                &BarSpec {
                    text: "a💭bcd",
                    filled: 0,
                    fill: Rgb(1, 2, 3),
                    fill_from_right: false,
                    marker: Some(marker),
                    marker_char: '▏',
                    marker_fg: None,
                },
                &palette,
            );
        }
        row_text(&grid, 0)
    };
    assert_eq!(row(1), "a▏ bcd", "marker on the glyph's first column");
    assert_eq!(row(2), "a ▏bcd", "marker on its second column");
    assert_eq!(row(4), "a💭b▏d", "marker clear of it");
}

/// The fill colours by comb's `ramp([50, 80], …)`: red from exactly 80%.
#[test]
fn threshold_is_red_from_80() {
    let palette = ColorConfig::default();
    assert_eq!(palette.threshold(49.9), palette.green);
    assert_eq!(palette.threshold(50.0), palette.orange);
    assert_eq!(palette.threshold(79.9), palette.orange);
    assert_eq!(palette.threshold(80.0), palette.red);
}

/// The time left reads as comb's `duration(floor="m")` writes it: a zero
/// second unit is dropped.
#[test]
fn rate_time_left_drops_a_zero_part() {
    let palette = ColorConfig::default();
    let time_left = |resets_at: u64| {
        let rate = RateValues {
            seven_day: Some(WindowValues {
                used_pct: 10.0,
                resets_at,
            }),
            ..Default::default()
        };
        row_text(
            &paint_into(&Rate7dWidget { rate, now: 0 }, 40, 1, &palette),
            0,
        )
    };
    assert!(
        time_left(6 * 86_400).contains(" 6d "),
        "{:?}",
        time_left(6 * 86_400)
    );
    assert!(
        time_left(3 * 3600).contains(" 3h "),
        "{:?}",
        time_left(3 * 3600)
    );
    assert!(time_left(3 * 3600 + 300).contains(" 3h5m "));
    assert!(time_left(86_400 + 3600).contains(" 1d1h "));
    assert!(time_left(59).contains(" 0m "));
}

// ─── rate ───────────────────────────────────────────────────────────────────
// Ported from rate_limits_test.rs: dual_bar_normal/high_usage/zero_usage,
// overage_bar_balance/spent/no_amount. format_time_remaining's own cases are
// covered indirectly (dual_bar_normal's "2h14m" == format_time_hours_minutes's
// fixture).

#[test]
fn rate_widget_dual_bar_five_hour_normal() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 38.0,
            resets_at: 8040,
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("5H"));
    assert!(row0.contains("38%"));
    assert!(row0.contains("2h14m"));
}

#[test]
fn rate_widget_dual_bar_left_half_fills_from_right() {
    // The usage (left) half of a dual bar fills right-to-left: the cell
    // nearest the center label fills first, the far-left cell fills last.
    let palette = ColorConfig::default();
    let rate = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 38.0,
            resets_at: 8040,
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);

    // Mirrors paint_dual_bar's own math for the "5H" row's left (usage) half.
    let center_len = "  5H  ".chars().count();
    let available = 40 - center_len;
    let left_width = available / 2;
    let window_secs = 5 * 3600u64;
    let elapsed_secs = window_secs - 8040;
    let time_pct = (elapsed_secs as f64 / window_secs as f64) * 100.0;
    let usage_color = palette.usage_color(38.0, time_pct);

    assert_eq!(
        grid.get(0, 0).unwrap().style.bg,
        Some(palette.bar_empty),
        "leftmost cell of the left half must be unfilled"
    );
    assert_eq!(
        grid.get(left_width - 1, 0).unwrap().style.bg,
        Some(usage_color),
        "rightmost cell of the left half must be filled"
    );
}

#[test]
fn rate_widget_dual_bar_seven_day_high_usage() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        seven_day: Some(WindowValues {
            used_pct: 82.0,
            resets_at: 3600,
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate7dWidget { rate, now: 0 }, 40, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains("7D"));
    assert!(row1.contains("82%"));
}

#[test]
fn rate_widget_dual_bar_zero_usage() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 0.0,
            resets_at: 1800,
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);
    assert!(row_text(&grid, 0).contains("0%"));
}

/// Change D (operator decision 2026-09-02): in LEFT-aligned mode, a
/// single-digit percentage ("4%") gets one leading pad space so its digit
/// and "%" land in the same column as a two-digit sibling ("19%"). Width 20
/// / `resets_at: 10_800` (40% of the 5H window elapsed) forces LEFT
/// alignment for both usage values via the same marker-collision math
/// `consistent_text_align` uses — `seven_day` is absent in both fixtures,
/// so only the 5H side drives the decision.
#[test]
fn rate_widget_left_aligned_single_digit_pct_padded() {
    let palette = ColorConfig::default();
    let rate4 = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 4.0,
            resets_at: 10_800,
        }),
        ..Default::default()
    };
    let rate19 = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 19.0,
            resets_at: 10_800,
        }),
        ..Default::default()
    };
    let grid4 = paint_into(
        &Rate5hWidget {
            rate: rate4,
            now: 0,
        },
        20,
        1,
        &palette,
    );
    let grid19 = paint_into(
        &Rate5hWidget {
            rate: rate19,
            now: 0,
        },
        20,
        1,
        &palette,
    );
    let row4 = row_text(&grid4, 0);
    let row19 = row_text(&grid19, 0);

    let pct_col4 = row4.find('%').expect("row4 should contain a % sign");
    let pct_col19 = row19.find('%').expect("row19 should contain a % sign");
    assert_eq!(
        pct_col4, pct_col19,
        "single- and double-digit pct '%' should land in the same column in \
         left-aligned mode: {row4:?} vs {row19:?}"
    );
    assert_eq!(row4.chars().nth(pct_col4 - 1), Some('4'));
    assert_eq!(row19.chars().nth(pct_col19 - 1), Some('9'));
    // The single-digit row's pad space sits right before the digit; the
    // double-digit row has its own second digit there instead.
    assert_eq!(row4.chars().nth(pct_col4 - 2), Some(' '));
    assert_eq!(row19.chars().nth(pct_col19 - 2), Some('1'));
}

#[test]
fn rate_widget_overage_balance() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        overage: true,
        overage_amount: Some(OverageValues {
            kind: "balance".to_string(),
            value: 49.37,
            currency: "AUD".to_string(),
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("OVER"));
    assert!(row0.contains("$49.37"));
    assert!(row0.contains("AUD"));
}

#[test]
fn rate_widget_overage_spent() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        overage: true,
        overage_amount: Some(OverageValues {
            kind: "spent".to_string(),
            value: 12.50,
            currency: "AUD".to_string(),
        }),
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("OVER"));
    assert!(row0.contains("$12.50"));
    assert!(row0.contains("spent"));
}

#[test]
fn rate_widget_overage_no_amount() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        overage: true,
        ..Default::default()
    };
    let grid = paint_into(&Rate5hWidget { rate, now: 0 }, 40, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("OVER"));
    assert!(!row0.contains('$'));
}

/// `Rate7dWidget` in overage mode: row 0 (`Rate5hWidget`) becomes the
/// overage countdown bar, but row 1 stays the ordinary 7D dual bar — with
/// its `consistent_text_align` derived from the 7D window ALONE
/// (`five_hour` is absent from that decision in overage mode; see
/// `paint_rate_bottom_row`'s overage branch). Since the aggregate that used
/// to pin this cross-row-coupling path is gone, this asserts the painted
/// row absolutely (text + fill colors), derived from the current
/// implementation, at two widths chosen so the alignment decision actually
/// flips: width 40 -> right-aligned pct, width 20 -> left-aligned (the
/// marker collides with a right-aligned "38%" once the bar narrows).
#[test]
fn rate_7d_widget_overage_mode_alignment_pinned() {
    let palette = ColorConfig::default();
    let rate = RateValues {
        seven_day: Some(WindowValues {
            used_pct: 38.0,
            resets_at: 270_164,
        }),
        overage: true,
        ..Default::default()
    };

    let grid40 = paint_into(
        &Rate7dWidget {
            rate: rate.clone(),
            now: 0,
        },
        40,
        1,
        &palette,
    );
    assert_eq!(
        row_text(&grid40, 0),
        "        \u{258f}    38%   7D   3d3h            "
    );

    let grid20 = paint_into(&Rate7dWidget { rate, now: 0 }, 20, 1, &palette);
    assert_eq!(row_text(&grid20, 0), " 38\u{258f}     7D   3d3h  ");
}

// ─── api_status ─────────────────────────────────────────────────────────────
// Ported from status_test.rs: severity_to_block_mapping (folded into
// sparkline_with_incidents below), sparkline_all_clear/with_incident/
// truncation, status_sections_all_operational/degraded,
// build_hourly_buckets_empty_incidents/zero_hours, compact_status_*. Plus
// status_width_test.rs's same-width assertions and the new
// api_status_is_compact_below_24.

#[test]
fn api_status_widget_sparkline_all_clear() {
    let palette = ColorConfig::default();
    let widget = ApiSparklineWidget {
        incidents: vec![],
        now: 1_000_000,
    };
    let grid = paint_into(&widget, 24, 1, &palette);
    let row0 = row_text(&grid, 0);
    assert_eq!(row0.chars().count(), 24);
    assert!(row0.chars().all(|c| c == '▁'));
}

#[test]
fn api_status_widget_sparkline_with_incidents() {
    let palette = ColorConfig::default();
    let incidents = vec![
        incident("minor", Some(5_400), Some(5_400)),
        incident("major", Some(9_000), Some(9_000)),
        incident("critical", Some(12_600), Some(12_600)),
    ];
    let widget = ApiSparklineWidget {
        incidents,
        now: 18_000,
    };
    let grid = paint_into(&widget, 5, 1, &palette);
    assert_eq!(row_text(&grid, 0), "▁▃▅█▁");
}

#[test]
fn api_status_widget_sparkline_is_exact_bucket_count() {
    let palette = ColorConfig::default();
    let widget = ApiSparklineWidget {
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 12, 1, &palette);
    assert_eq!(row_text(&grid, 0).chars().count(), 12);
}

#[test]
fn api_status_widget_empty_incidents_all_none() {
    let palette = ColorConfig::default();
    let widget = ApiSparklineWidget {
        incidents: vec![],
        now: 100_000,
    };
    let grid = paint_into(&widget, 24, 1, &palette);
    assert_eq!(row_text(&grid, 0), "▁".repeat(24));
}

#[test]
fn api_status_widget_zero_width_no_panic() {
    let palette = ColorConfig::default();
    let incidents = vec![incident("major", Some(1_767_225_600), None)];
    let widget = ApiSparklineWidget {
        incidents,
        now: 1_800_000_000,
    };
    let grid = paint_into(&widget, 0, 1, &palette);
    assert_eq!(row_text(&grid, 0), "");
}

fn incident(impact: &str, start: Option<i64>, end: Option<i64>) -> Incident {
    Incident {
        impact: impact.to_string(),
        start,
        end,
    }
}

/// The status page as `claude_status.status` gives it: status by
/// component id (WEB, API, CLI).
fn statuses(web: &str, api: &str, cli: &str) -> ApiStatusValues {
    ApiStatusValues {
        status: [
            ("rwppv331jlwc", web),
            ("k8w3r06qmzrp", api),
            ("yyzkbfz2thpt", cli),
        ]
        .into_iter()
        .map(|(id, s)| (id.to_string(), s.to_string()))
        .collect(),
        incidents: Vec::new(),
    }
}

fn operational_components() -> ApiStatusValues {
    statuses("operational", "operational", "operational")
}

#[test]
fn api_status_widget_sections_all_operational() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: operational_components(),
    };
    let grid = paint_into(&widget, 24, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains("WEB"));
    assert!(row1.contains("API"));
    assert!(row1.contains("CLI"));
}

#[test]
fn api_status_widget_sections_degraded_colors_by_status() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: statuses("operational", "degraded_performance", "operational"),
    };
    let grid = paint_into(&widget, 24, 1, &palette);
    let row1 = row_text(&grid, 0);
    assert!(row1.contains("WEB"));
    assert!(row1.contains("API"));
    assert!(row1.contains("CLI"));
    // Second section (API, degraded) starts at cell 8.
    assert_eq!(grid.get(8, 0).unwrap().style.bg, Some(palette.yellow));
}

fn compact_components() -> ApiStatusValues {
    statuses("operational", "major_outage", "operational")
}

#[test]
fn api_status_widget_compact_is_seven_cols() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: compact_components(),
    };
    let grid = paint_into(&widget, 7, 1, &palette);
    assert_eq!(row_text(&grid, 0), " W A C ");
}

#[test]
fn api_status_widget_compact_colors_by_component_state() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: compact_components(),
    };
    let grid = paint_into(&widget, 7, 1, &palette);
    assert_eq!(grid.get(1, 0).unwrap().style.bg, Some(palette.green));
    assert_eq!(grid.get(3, 0).unwrap().style.bg, Some(palette.red));
}

#[test]
fn api_status_widget_compact_background_covers_leading_space() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: compact_components(),
    };
    let grid = paint_into(&widget, 7, 1, &palette);
    assert_eq!(grid.get(0, 0).unwrap().style.bg, Some(palette.green));
}

/// Regression pin (not a behaviour change): the legacy `render_status_compact`
/// had a bug where the last char wasn't coloured. The ported
/// `paint_status_compact` looks correct — every " L" segment (both cells)
/// fully bg-coloured by its component's status colour, with exactly one
/// trailing space in the last segment's colour. This pins that,
/// cell for cell, for all three components (green, red, green).
#[test]
fn api_status_widget_compact_all_cells_colored_and_trailing_in_the_last_colour() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: compact_components(),
    };
    let grid = paint_into(&widget, 7, 1, &palette);

    let expected = [
        palette.green, // claude.ai: operational
        palette.green,
        palette.red, // API: major_outage
        palette.red,
        palette.green, // CC: operational
        palette.green,
    ];
    for (x, &color) in expected.iter().enumerate() {
        let cell = grid.get(x, 0).unwrap();
        assert_eq!(
            cell.style.bg,
            Some(color),
            "cell {x} should carry its status bg"
        );
        assert_eq!(cell.style.fg, Some(palette.bar_dark_fg), "cell {x} fg");
        assert!(cell.style.bold, "cell {x} should be bold");
    }

    // The trailing cell (col 6) fills the block in the last component's colour.
    let trailing = grid.get(6, 0).unwrap();
    assert_eq!(trailing.ch, ' ');
    assert_eq!(trailing.style.bg, Some(palette.green));
}

#[test]
fn api_status_widget_before_the_status_page_answers_draws_every_component() {
    let palette = ColorConfig::default();
    let widget = ApiStatusWidget {
        status: ApiStatusValues::default(),
    };
    let grid = paint_into(&widget, 7, 1, &palette);
    assert_eq!(row_text(&grid, 0), " W A C ");
    let first = grid.get(1, 0).unwrap();
    assert_eq!(first.style.bg, Some(palette.bar_empty));
    assert_eq!(first.style.fg, Some(palette.bar_label_fg));
}

#[test]
fn api_status_widget_sparkline_and_sections_both_span_24() {
    let palette = ColorConfig::default();
    let sparkline = ApiSparklineWidget {
        incidents: vec![],
        now: 100_000,
    };
    let sections = ApiStatusWidget {
        status: operational_components(),
    };
    let sparkline_grid = paint_into(&sparkline, 24, 1, &palette);
    let sections_grid = paint_into(&sections, 24, 1, &palette);
    for x in 0..24 {
        assert_ne!(
            sparkline_grid.get(x, 0).unwrap().style,
            CellStyle::default(),
            "sparkline cell {x} unstyled"
        );
        assert_ne!(
            sections_grid.get(x, 0).unwrap().style,
            CellStyle::default(),
            "sections cell {x} unstyled"
        );
    }
}

#[test]
fn api_status_is_compact_below_24() {
    let widget = ApiStatusWidget {
        status: ApiStatusValues::default(),
    };
    assert_eq!(
        widget
            .measure(Avail {
                width: Some(23),
                height: None
            })
            .w,
        7
    );
    assert_eq!(
        widget
            .measure(Avail {
                width: Some(24),
                height: None
            })
            .w,
        24
    );
    assert_eq!(
        widget
            .measure(Avail {
                width: None,
                height: None
            })
            .w,
        24
    );
}

// ─── session_bar ────────────────────────────────────────────────────────────
// Task 4: `scanline.session_bar` — a full-height accent bar in the session
// colour, reproducing `paint::paint_border`'s left-border accent glyph
// (`▐`, pinned by `accent_left_border_glyph` in tests/paint_test.rs) as a
// standalone widget. Task 5 swaps the root's `border-left: accent` for this
// widget, so these pins must match that glyph exactly.

#[test]
fn session_bar_measure_is_always_1x1() {
    let widget = SessionBarWidget {
        color: Rgb(0x12, 0x34, 0x56),
        vim_mode: None,
    };
    for avail in [
        Avail {
            width: None,
            height: None,
        },
        Avail {
            width: Some(40),
            height: Some(5),
        },
    ] {
        assert_eq!(widget.measure(avail), Size2 { w: 1, h: 1 });
    }
}

#[test]
fn session_bar_fills_every_row_in_session_color() {
    let palette = ColorConfig::default();
    let color = Rgb(0x12, 0x34, 0x56);
    let widget = SessionBarWidget {
        color,
        vim_mode: None,
    };
    for height in [1usize, 2, 5] {
        let grid = paint_into(&widget, 1, height, &palette);
        for y in 0..height {
            let cell = grid.get(0, y).unwrap();
            assert_eq!(cell.ch, '▐', "row {y} glyph at height {height}");
            assert_eq!(
                cell.style.fg,
                Some(color),
                "row {y} color at height {height}"
            );
        }
    }
}

#[test]
fn session_bar_shape_carries_the_vim_mode() {
    let palette = ColorConfig::default();
    let color = Rgb(0x12, 0x34, 0x56);
    // Rows joined by '/'; each row is the bar's two cells.
    for (mode, two_rows, one_row) in [
        (Some("INSERT"), "◥◣/◢◤", "▐▍"),
        (Some("NORMAL"), "▐▍/▐▍", "▐▍"),
        (Some("VISUAL"), "◢◤/◥◣", "▐▍"),
        (Some("VISUAL LINE"), "◢◤/◥◣", "▐▍"),
    ] {
        let widget = SessionBarWidget {
            color,
            vim_mode: mode.map(String::from),
        };
        assert_eq!(
            widget.measure(Avail {
                width: None,
                height: None
            }),
            Size2 { w: 2, h: 1 }
        );
        for (height, want) in [(2usize, two_rows), (1, one_row)] {
            let grid = paint_into(&widget, 2, height, &palette);
            let got: Vec<String> = (0..height)
                .map(|y| (0..2).map(|x| grid.get(x, y).unwrap().ch).collect())
                .collect();
            assert_eq!(got.join("/"), want, "{mode:?} at height {height}");
            for y in 0..height {
                for x in 0..2 {
                    assert_eq!(grid.get(x, y).unwrap().style.fg, Some(color));
                }
            }
        }
    }
}

// ─── native registry ────────────────────────────────────────────────────────

#[test]
fn native_maps_known_sources() {
    let values = ScanlineValues::default();
    for src in [
        "scanline.context_bar",
        "scanline.model",
        "scanline.rate_5h",
        "scanline.rate_7d",
        "scanline.git_changes",
        "scanline.git_branch",
        "scanline.claude_changes",
        "scanline.cwd",
        "scanline.api_status",
        "scanline.api_sparkline",
        "scanline.vim_mode",
        "scanline.messages",
        "scanline.session_bar",
    ] {
        assert!(
            native(src, &values).is_some(),
            "expected {src} to resolve to a widget"
        );
    }
}

#[test]
fn native_returns_none_for_unknown_source() {
    let values = ScanlineValues::default();
    assert!(native("scanline.nonexistent", &values).is_none());
}

// ─── template ───────────────────────────────────────────────────────────────
// Task 5: the `template` widget kind paints through the same `paint_text`
// path as a `<text>` node, so it picks up full text styling from `ctx.paint`.

#[test]
fn template_widget_paints_with_paint_props() {
    let palette = ColorConfig::default();
    let widget = TemplateWidget::new("hello");
    assert_eq!(widget.text(), "hello");
    assert_eq!(
        widget.measure(Avail {
            width: None,
            height: None
        }),
        Size2 { w: 5, h: 1 }
    );

    let props = PaintProps {
        color: Some(Rgb(1, 2, 3)),
        bold: true,
        ..paint_props()
    };
    let vars: HashMap<String, String> = HashMap::new();
    let ctx = PaintCtx {
        paint: &props,
        palette: &palette,
        vars: &vars,
    };
    let mut grid = CellGrid::new(10, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: 10,
                h: 1,
            },
        );
        widget.paint(&mut canvas, &ctx);
    }
    assert_eq!(row_text(&grid, 0).trim_end(), "hello");
    let cell = grid.get(0, 0).unwrap();
    assert_eq!(cell.style.fg, Some(Rgb(1, 2, 3)));
    assert!(cell.style.bold);
}

// ─── renderable ─────────────────────────────────────────────────────────────
// Task 5: the `renderable` widget kind keeps a plugin fragment's own SGR
// colours by default, and `color:` strips + repaints every cell's fg
// (spec §5) — `background` fills only the cells the fragment left bare.

#[test]
fn renderable_keeps_fragment_colours_by_default() {
    let palette = ColorConfig::default();
    let cells = parse_fragment("\x1b[31mred\x1b[0mplain");
    let widget = RenderableWidget {
        cells: cells.clone(),
    };
    assert_eq!(
        widget.measure(Avail {
            width: None,
            height: None
        }),
        Size2 {
            w: cells.len(),
            h: 1
        }
    );

    let grid = paint_into(&widget, 20, 1, &palette);
    assert_eq!(row_text(&grid, 0).trim_end(), "redplain");
    // "red" carries the fragment's own colour...
    assert_eq!(
        grid.get(0, 0).unwrap().style.fg,
        Some(Rgb(0xcd, 0x00, 0x00))
    );
    // ...and "plain" (after the reset) keeps no colour at all.
    assert_eq!(grid.get(3, 0).unwrap().style.fg, None);
}

#[test]
fn renderable_color_repaints_every_cell() {
    let palette = ColorConfig::default();
    let cells = parse_fragment("\x1b[31mred\x1b[32mgreen");
    let widget = RenderableWidget { cells };
    let props = PaintProps {
        color: Some(Rgb(9, 9, 9)),
        ..paint_props()
    };
    let vars: HashMap<String, String> = HashMap::new();
    let ctx = PaintCtx {
        paint: &props,
        palette: &palette,
        vars: &vars,
    };
    let mut grid = CellGrid::new(20, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: 20,
                h: 1,
            },
        );
        widget.paint(&mut canvas, &ctx);
    }
    let row0 = row_text(&grid, 0);
    assert_eq!(row0.trim_end(), "redgreen");
    for x in 0..row0.trim_end().chars().count() {
        assert_eq!(
            grid.get(x, 0).unwrap().style.fg,
            Some(Rgb(9, 9, 9)),
            "cell {x} should be repainted, got {row0:?}"
        );
    }
}
