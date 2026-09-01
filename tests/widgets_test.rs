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
use claude_scanline::grid::{Canvas, Cell, CellGrid, CellStyle, Rect};
use claude_scanline::style::cascade::PaintProps;
use claude_scanline::style::value::{BorderStyle, TextAlign};
use claude_scanline::values::*;
use claude_scanline::widgets::api_status::{
    ApiSparklineWidget, ApiStatusAggregateWidget, ApiStatusWidget,
};
use claude_scanline::widgets::bar::{BarSpec, paint_bar};
use claude_scanline::widgets::context::{ContextBarWidget, ContextWidget, ModelWidget};
use claude_scanline::widgets::git::{GitBranchWidget, GitChangesWidget, GitWidget};
use claude_scanline::widgets::messages::MessagesWidget;
use claude_scanline::widgets::rate::{Rate5hWidget, Rate7dWidget, RateWidget};
use claude_scanline::widgets::renderable::RenderableWidget;
use claude_scanline::widgets::session_bar::SessionBarWidget;
use claude_scanline::widgets::template::TemplateWidget;
use claude_scanline::widgets::vim_mode::VimModeWidget;
use claude_scanline::widgets::workspace::{ClaudeChangesWidget, CwdWidget, WorkspaceWidget};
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

/// Paints `widget` into a fresh `w`x`h` grid and returns row `y` as owned
/// cells. The decomposition contract's shared helper (Task 2): a
/// primitive's 1-row paint must equal the corresponding row of its
/// aggregate's paint, cell for cell, at the same width.
fn painted_row(
    widget: &dyn Widget,
    w: usize,
    h: usize,
    y: usize,
    palette: &ColorConfig,
) -> Vec<Cell> {
    paint_into(widget, w, h, palette).row_cells(y).to_vec()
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

fn context_widget(used_pct: f64) -> ContextWidget {
    ContextWidget {
        context: ContextValues {
            used_pct,
            ..Default::default()
        },
        model: ModelValues::default(),
        session: SessionValues::default(),
        now: 0,
    }
}

#[test]
fn context_widget_low_usage_shows_pct() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_widget(20.0), 10, 2, &palette);
    assert!(row_text(&grid, 0).contains("20%"));
}

#[test]
fn context_bar_high_usage_fills_red() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_widget(85.0), 10, 2, &palette);
    assert!(row_text(&grid, 0).contains("85%"));
    // The filled cells' bg must be palette.red (threshold(85) > 80).
    for x in 0..9 {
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
    let grid = paint_into(&context_widget(100.0), 3, 2, &palette);
    assert_eq!(row_text(&grid, 0).chars().count(), 3);
}

#[test]
fn context_widget_narrow_width_75pct_shows_percent() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_widget(75.0), 5, 2, &palette);
    assert!(row_text(&grid, 0).contains('%'));
}

#[test]
fn context_widget_wide_no_regression() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_widget(75.0), 20, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("75%"));
    assert_eq!(row0.chars().count(), 20);
}

#[test]
fn context_widget_zero_pct_no_panic() {
    let palette = ColorConfig::default();
    let grid = paint_into(&context_widget(0.0), 10, 2, &palette);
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
    let widget = ContextWidget {
        context: ContextValues::default(),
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
    let grid = paint_into(&widget, 40, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(row1.starts_with("Sonnet4.6-200K"));
    // agent name >8 bytes truncates to 7 chars + …
    assert!(
        row1.contains("general…"),
        "expected truncated agent, got {row1:?}"
    );
    assert!(row1.contains("myrun"));
    let session_start = row1.find("myrun").unwrap();
    assert!(grid.get(session_start, 1).unwrap().style.bold);
}

#[test]
fn model_line_shows_fast_and_thinking_glyphs() {
    let palette = ColorConfig::default();
    let widget = ContextWidget {
        context: ContextValues::default(),
        model: ModelValues {
            short: "Sonnet4.6-200K".to_string(),
            fast: true,
            thinking: true,
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 40, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(
        row1.starts_with("Sonnet4.6-200K⚡💭"),
        "expected name+glyphs, got {row1:?}"
    );
}

#[test]
fn model_line_shows_effort_except_medium() {
    let palette = ColorConfig::default();
    let make = |effort: Option<&str>| ContextWidget {
        context: ContextValues::default(),
        model: ModelValues {
            short: "Sonnet4.6-200K".to_string(),
            effort: effort.map(str::to_string),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };

    let grid_high = paint_into(&make(Some("high")), 40, 2, &palette);
    let row1_high = row_text(&grid_high, 1);
    assert!(row1_high.contains("·high"), "got {row1_high:?}");
    let tag_start = row1_high.find("·high").unwrap();
    assert!(grid_high.get(tag_start, 1).unwrap().style.dim);

    let grid_medium = paint_into(&make(Some("medium")), 40, 2, &palette);
    let row1_medium = row_text(&grid_medium, 1);
    assert!(
        !row1_medium.contains('·'),
        "medium is the default level and should carry no tag: {row1_medium:?}"
    );
}

#[test]
fn quota_bar_keeps_fast_and_thinking_glyphs() {
    let palette = ColorConfig::default();
    let widget = ContextWidget {
        context: ContextValues::default(),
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
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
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

    // used=50% of width 28 -> exactly 14 columns carry the fill background,
    // straddling the glyphs (name+space fills columns 0-11, ⚡ spans
    // 12-13 — all still "filled" — and the boundary falls before 💭).
    let fill_color = palette.threshold(50.0);
    let filled_cols = (0..28)
        .filter(|&x| grid.get(x, 1).unwrap().style.bg == Some(fill_color))
        .count();
    assert_eq!(
        filled_cols, 14,
        "expected exactly 14 filled columns, row: {row1:?}"
    );
}

#[test]
fn quota_bar_marker_after_wide_glyph_lands_at_correct_column() {
    let palette = ColorConfig::default();
    let widget = ContextWidget {
        context: ContextValues::default(),
        model: ModelValues {
            short: "Fable5-200K".to_string(),
            fast: true,
            quota: Some(QuotaValues {
                pct: 42.0,
                // 50% of the 7-day window elapsed -> marker column
                // round(0.5 * 28) = 14, right after the glyph.
                resets_at: Some(302_400),
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(row1.contains('⚡'), "got {row1:?}");
    // "Fable5-200K" (11 cols) + leading space (col 0) = cols 0-11; ⚡ spans
    // cols 12-13 (width-2) — the marker must land at column 14, not
    // wherever a char-index-based bug would misplace it.
    assert_eq!(
        grid.get(14, 1).unwrap().ch,
        '▏',
        "marker should land at column 14: {row1:?}"
    );
}

#[test]
fn quota_bar_omits_effort() {
    let palette = ColorConfig::default();
    let widget = ContextWidget {
        context: ContextValues::default(),
        model: ModelValues {
            short: "Fable5-200K".to_string(),
            effort: Some("high".to_string()),
            quota: Some(QuotaValues {
                pct: 42.0,
                resets_at: None,
            }),
            ..Default::default()
        },
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(
        !row1.contains('·'),
        "quota bar should omit the effort tag: {row1:?}"
    );
}

#[test]
fn context_bar_marks_exceeds_200k_red() {
    let palette = ColorConfig::default();
    let widget = ContextWidget {
        context: ContextValues {
            used_pct: 10.0,
            exceeds_200k: true,
            ..Default::default()
        },
        model: ModelValues::default(),
        session: SessionValues::default(),
        now: 0,
    };
    let grid = paint_into(&widget, 20, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains('⚠'), "got {row0:?}");
    // used_pct=10% of width 20 -> filled = round(0.10*20) = 2 cells.
    assert_eq!(grid.get(0, 0).unwrap().style.bg, Some(palette.red));
    assert_eq!(grid.get(1, 0).unwrap().style.bg, Some(palette.red));
}

fn quota_widget(
    model_name: &str,
    usage_pct: f64,
    resets_at: Option<i64>,
    now: u64,
) -> ContextWidget {
    ContextWidget {
        context: ContextValues::default(),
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
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(row1.contains("Fable5-200K"));
    assert!(row1.contains("42%"));
    assert!(row1.contains('▏'));
}

#[test]
fn context_widget_quota_bar_no_marker_without_reset() {
    let palette = ColorConfig::default();
    let widget = quota_widget("Fable5-200K", 42.0, None, 0);
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(!row1.contains('▏'));
    assert!(row1.contains("42%"));
}

#[test]
fn context_widget_quota_bar_marker_collision_moves_pct() {
    let palette = ColorConfig::default();
    // ~89% of the window elapsed: marker lands inside the right-aligned pct
    // region, so the pct must move next to the name.
    let widget = quota_widget("Fable5-200K", 42.0, Some(64_700), 0);
    let grid = paint_into(&widget, 28, 2, &palette);
    let row1 = row_text(&grid, 1);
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
    let grid = paint_into(&widget, 0, 2, &palette);
    assert_eq!(row_text(&grid, 1), "");
}

// ─── context_bar / model primitives ────────────────────────────────────────
// Task 2: scanline.context_bar / scanline.model decompose the scanline.context
// aggregate's row 0 / row 1 into standalone 1-row widgets. Both share the
// aggregate's own row-paint helpers (paint_context_bar / paint_model_row in
// context.rs) rather than reimplementing them — these tests assert the
// decomposition contract directly: primitive's 1-row paint equals the
// aggregate's corresponding row, cell for cell, at more than one width.

#[test]
fn context_bar_widget_matches_aggregate_row0() {
    let palette = ColorConfig::default();
    let context = ContextValues {
        used_pct: 63.0,
        exceeds_200k: false,
        ..Default::default()
    };
    for width in [28, 14] {
        let aggregate = ContextWidget {
            context: context.clone(),
            model: ModelValues::default(),
            session: SessionValues::default(),
            now: 0,
        };
        let primitive = ContextBarWidget {
            context: context.clone(),
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn context_bar_widget_matches_aggregate_row0_exceeds_200k() {
    let palette = ColorConfig::default();
    let context = ContextValues {
        used_pct: 12.0,
        exceeds_200k: true,
        ..Default::default()
    };
    for width in [28, 14] {
        let aggregate = ContextWidget {
            context: context.clone(),
            model: ModelValues::default(),
            session: SessionValues::default(),
            now: 0,
        };
        let primitive = ContextBarWidget {
            context: context.clone(),
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn model_widget_matches_aggregate_row1_quota_bar() {
    let palette = ColorConfig::default();
    let model = ModelValues {
        short: "Fable5-200K".to_string(),
        fast: true,
        thinking: true,
        quota: Some(QuotaValues {
            pct: 42.0,
            resets_at: Some(302_400),
        }),
        ..Default::default()
    };
    let session = SessionValues::default();
    for width in [28, 14] {
        let aggregate = ContextWidget {
            context: ContextValues::default(),
            model: model.clone(),
            session: session.clone(),
            now: 0,
        };
        let primitive = ModelWidget {
            model: model.clone(),
            session: session.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn model_widget_matches_aggregate_row1_plain_line() {
    let palette = ColorConfig::default();
    let model = ModelValues {
        short: "Sonnet4.6-200K".to_string(),
        effort: Some("high".to_string()),
        ..Default::default()
    };
    let session = SessionValues {
        agent: Some("general-purpose".to_string()),
        name: Some("myrun".to_string()),
        ..Default::default()
    };
    for width in [40, 20] {
        let aggregate = ContextWidget {
            context: ContextValues::default(),
            model: model.clone(),
            session: session.clone(),
            now: 0,
        };
        let primitive = ModelWidget {
            model: model.clone(),
            session: session.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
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
    let grid = paint_into(&GitWidget { git }, 20, 2, &palette);
    assert_eq!(
        row_text(&grid, 1).trim_end(),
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
    let grid = paint_into(&GitWidget { git }, 20, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "\u{e0a0} feat/x");
}

#[test]
fn git_widget_bottom_recolors_worktree_substring() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/worktree-display".to_string()),
        worktree: Some("worktree-display".to_string()),
        ..Default::default()
    };
    let grid = paint_into(&GitWidget { git }, 30, 2, &palette);
    assert_eq!(
        row_text(&grid, 1).trim_end(),
        "\u{e0a0}\u{2325}feat/worktree-display"
    );
    let name_start = 2 + "feat/".chars().count();
    assert_eq!(
        grid.get(name_start, 1).unwrap().style.fg,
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
    let grid = paint_into(&GitWidget { git }, 20, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "\u{2325}demo");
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
    let grid = paint_into(&GitWidget { git }, 20, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("+5/1"));
    assert!(row0.contains("-2/1"));
    assert!(row0.contains('●'));
}

#[test]
fn git_widget_top_clean_no_diff_is_blank() {
    let palette = ColorConfig::default();
    let grid = paint_into(
        &GitWidget {
            git: GitValues::default(),
        },
        20,
        2,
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
    let widget = GitWidget { git };
    // avail is ignored — measure is content-sized.
    let size = widget.measure(Avail {
        width: Some(5),
        height: None,
    });
    let expected_bottom = "\u{e0a0} feat/some-long-worktree-branch +2\u{2191}";
    assert_eq!(size.w, visible_width(expected_bottom));
    assert_eq!(size.h, 2);
}

#[test]
fn git_widget_bottom_survives_narrow_clip() {
    let palette = ColorConfig::default();
    let git = GitValues {
        branch: Some("feat/some-long-worktree-branch".to_string()),
        worktree: Some("some-long-worktree-branch".to_string()),
        ..Default::default()
    };
    let widget = GitWidget { git };
    let full = widget.measure(Avail {
        width: None,
        height: None,
    });
    assert!(full.w > 18, "fixture must actually overflow 18 cells");
    let grid = paint_into(&widget, 18, 2, &palette);
    assert_eq!(grid.get(0, 1).unwrap().style.fg, Some(palette.purple));
    assert_eq!(grid.get(1, 1).unwrap().style.fg, Some(palette.cyan));
    let name_start = 2 + "feat/".chars().count();
    assert_eq!(
        grid.get(name_start, 1).unwrap().style.fg,
        Some(palette.cyan),
        "worktree cyan must survive the clip"
    );
}

// ─── git_changes / git_branch primitives ───────────────────────────────────
// Task 3: scanline.git_changes / scanline.git_branch decompose the
// scanline.git aggregate's row 0 / row 1 into standalone 1-row widgets.
// Both share the aggregate's own row-run helpers (top_runs / bottom_runs in
// git.rs) rather than reimplementing them — these tests assert the
// decomposition contract directly: primitive's 1-row paint equals the
// aggregate's corresponding row, cell for cell, at more than one width.

fn git_dirty_ahead_behind_worktree_fixture() -> GitValues {
    GitValues {
        branch: Some("feat/x".to_string()),
        worktree: Some("feat-x".to_string()),
        ahead: 3,
        behind: 1,
        dirty: true,
        lines_added: 12,
        lines_removed: 4,
        files_changed: 2,
        ..Default::default()
    }
}

#[test]
fn git_changes_widget_matches_aggregate_row0() {
    let palette = ColorConfig::default();
    let git = git_dirty_ahead_behind_worktree_fixture();
    for width in [24, 10] {
        let aggregate = GitWidget { git: git.clone() };
        let primitive = GitChangesWidget { git: git.clone() };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn git_branch_widget_matches_aggregate_row1_ahead_behind_worktree() {
    let palette = ColorConfig::default();
    let git = git_dirty_ahead_behind_worktree_fixture();
    for width in [24, 10] {
        let aggregate = GitWidget { git: git.clone() };
        let primitive = GitBranchWidget { git: git.clone() };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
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
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 40, 2, &palette);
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
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 40, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert!(!row0.contains('\u{23f3}'));
    assert!(row0.contains("+10"));
    assert!(row0.contains("-5"));
}

#[test]
fn workspace_widget_top_spinner_cycles_with_now_mod_4() {
    // The spinner frame is `now % 4` into ['◐', '◓', '◑', '◒'] — pinned here
    // so the cycle can't silently drift or start reading the clock again.
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        active_tool: Some("bash".to_string()),
        ..Default::default()
    };
    let grid0 = paint_into(
        &WorkspaceWidget {
            workspace: workspace.clone(),
            now: 0,
        },
        40,
        2,
        &palette,
    );
    assert!(row_text(&grid0, 0).starts_with('◐'));

    let grid3 = paint_into(&WorkspaceWidget { workspace, now: 3 }, 40, 2, &palette);
    assert!(row_text(&grid3, 0).starts_with('◒'));
}

#[test]
fn workspace_widget_bottom_shows_dir() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 30, 2, &palette);
    assert!(row_text(&grid, 1).contains("~/ws/myproject"));
}

#[test]
fn workspace_widget_bottom_appends_subdir() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        subdir: "src/columns".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 30, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "~/ws/myproject/src/columns");
}

#[test]
fn workspace_widget_bottom_empty_subdir_is_plain() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        subdir: String::new(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 30, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "~/ws/myproject");
}

#[test]
fn workspace_widget_bottom_worktree_subdir_is_cyan() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        subdir: "src".to_string(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 30, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "~/ws/myproject/src");
    let slash_pos = "~/ws/myproject".chars().count();
    assert_eq!(grid.get(slash_pos, 1).unwrap().style.fg, Some(palette.cyan));
}

#[test]
fn workspace_widget_bottom_long_subdir_shortened() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/p".to_string(),
        subdir: "a/b/c/d".to_string(),
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 30, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "~/p/\u{2026}/c/d");
}

#[test]
fn workspace_widget_bottom_survives_narrow_clip() {
    let palette = ColorConfig::default();
    let workspace = WorkspaceValues {
        path: "~/ws/some/longish/project".to_string(),
        subdir: "src/columns".to_string(),
        in_worktree: true,
        ..Default::default()
    };
    let grid = paint_into(&WorkspaceWidget { workspace, now: 0 }, 20, 2, &palette);
    assert_eq!(grid.get(0, 1).unwrap().style.fg, Some(palette.dir));
    assert_eq!(row_text(&grid, 1).trim_end(), "~/ws/some/longish/pr");
}

// ─── claude_changes / cwd primitives ───────────────────────────────────────
// Task 3: scanline.claude_changes / scanline.cwd decompose the
// scanline.workspace aggregate's row 0 / row 1 into standalone 1-row
// widgets. Both share the aggregate's own row-run helpers (top_runs /
// bottom_runs in workspace.rs) rather than reimplementing them — these
// tests assert the decomposition contract directly: primitive's 1-row
// paint equals the aggregate's corresponding row, cell for cell, at more
// than one width.

fn workspace_spinner_active_fixture() -> WorkspaceValues {
    WorkspaceValues {
        lines_added: 42,
        lines_removed: 7,
        active_tool: Some("bash".to_string()),
        running_agents: 3,
        ..Default::default()
    }
}

#[test]
fn claude_changes_widget_matches_aggregate_row0_spinner_active() {
    let palette = ColorConfig::default();
    let workspace = workspace_spinner_active_fixture();
    // now=3 (nonzero) exercises the spinner frame (`now % 4`), not just the
    // now=0 default.
    for width in [40, 20] {
        let aggregate = WorkspaceWidget {
            workspace: workspace.clone(),
            now: 3,
        };
        let primitive = ClaudeChangesWidget {
            workspace: workspace.clone(),
            now: 3,
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

fn workspace_worktree_subdir_fixture() -> WorkspaceValues {
    WorkspaceValues {
        path: "~/ws/myproject".to_string(),
        subdir: "src/columns".to_string(),
        in_worktree: true,
        ..Default::default()
    }
}

#[test]
fn cwd_widget_matches_aggregate_row1_worktree_subdir() {
    let palette = ColorConfig::default();
    let workspace = workspace_worktree_subdir_fixture();
    for width in [40, 20] {
        let aggregate = WorkspaceWidget {
            workspace: workspace.clone(),
            now: 0,
        };
        let primitive = CwdWidget {
            workspace: workspace.clone(),
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);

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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
    let row1 = row_text(&grid, 1);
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
    assert!(row_text(&grid, 0).contains("0%"));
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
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
    let grid = paint_into(&RateWidget { rate, now: 0 }, 40, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert!(row0.contains("OVER"));
    assert!(!row0.contains('$'));
}

// ─── rate_5h / rate_7d primitives ───────────────────────────────────────────
// Task 2: scanline.rate_5h / scanline.rate_7d decompose the scanline.rate
// aggregate's row 0 / row 1 into standalone 1-row widgets, sharing the
// aggregate's own row-paint helpers (paint_rate_top_row / paint_rate_bottom_row
// in rate.rs). Cross-row coupling: in normal mode both rows share ONE
// consistent_text_align decision computed from BOTH windows; in overage mode
// row 0 becomes the overage bar (no alignment) and row 1's alignment drops
// the five-hour side. Each fixture below is checked at two widths chosen so
// the alignment decision actually flips between them (verified independently
// against consistent_text_align's own math), proving each primitive
// re-derives alignment rather than assuming a fixed direction.

fn rate_normal_fixture() -> RateValues {
    RateValues {
        five_hour: Some(WindowValues {
            used_pct: 38.0,
            resets_at: 8040,
        }),
        seven_day: Some(WindowValues {
            used_pct: 82.0,
            resets_at: 3600,
        }),
        ..Default::default()
    }
}

#[test]
fn rate_5h_widget_matches_aggregate_row0_normal() {
    let palette = ColorConfig::default();
    let rate = rate_normal_fixture();
    // width 40 -> Right align, width 20 -> Left align (marker collides with
    // the 5H pct text once the bar narrows).
    for width in [40, 20] {
        let aggregate = RateWidget {
            rate: rate.clone(),
            now: 0,
        };
        let primitive = Rate5hWidget {
            rate: rate.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn rate_7d_widget_matches_aggregate_row1_normal() {
    let palette = ColorConfig::default();
    let rate = rate_normal_fixture();
    for width in [40, 20] {
        let aggregate = RateWidget {
            rate: rate.clone(),
            now: 0,
        };
        let primitive = Rate7dWidget {
            rate: rate.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

fn rate_overage_fixture() -> RateValues {
    RateValues {
        five_hour: Some(WindowValues {
            used_pct: 100.0,
            resets_at: 8040,
        }),
        // resets_at chosen so ~55.33% of the 7-day window has elapsed,
        // matching the 5H fixture's marker-collision geometry at width 20.
        seven_day: Some(WindowValues {
            used_pct: 38.0,
            resets_at: 270_164,
        }),
        overage: true,
        overage_amount: Some(OverageValues {
            kind: "balance".to_string(),
            value: 49.37,
            currency: "AUD".to_string(),
        }),
    }
}

#[test]
fn rate_5h_widget_matches_aggregate_row0_overage_bar() {
    let palette = ColorConfig::default();
    let rate = rate_overage_fixture();
    for width in [40, 20] {
        let aggregate = RateWidget {
            rate: rate.clone(),
            now: 0,
        };
        let primitive = Rate5hWidget {
            rate: rate.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

#[test]
fn rate_7d_widget_matches_aggregate_row1_overage_coupling() {
    let palette = ColorConfig::default();
    let rate = rate_overage_fixture();
    // width 40 -> Right align, width 20 -> Left align, derived from the
    // 7D window alone (five_hour is absent from this decision in overage
    // mode) — must match the aggregate exactly, not just the 5H primitive's
    // (differently-derived) alignment.
    for width in [40, 20] {
        let aggregate = RateWidget {
            rate: rate.clone(),
            now: 0,
        };
        let primitive = Rate7dWidget {
            rate: rate.clone(),
            now: 0,
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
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
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents: vec![],
        now: 1_000_000,
    };
    let grid = paint_into(&widget, 24, 2, &palette);
    let row0 = row_text(&grid, 0);
    assert_eq!(row0.chars().count(), 24);
    assert!(row0.chars().all(|c| c == '▁'));
}

#[test]
fn api_status_widget_sparkline_with_incidents() {
    let palette = ColorConfig::default();
    let incidents = vec![
        serde_json::json!({"impact": "minor", "created_at": "1970-01-01T01:30:00Z", "resolved_at": "1970-01-01T01:30:00Z"}),
        serde_json::json!({"impact": "major", "created_at": "1970-01-01T02:30:00Z", "resolved_at": "1970-01-01T02:30:00Z"}),
        serde_json::json!({"impact": "critical", "created_at": "1970-01-01T03:30:00Z", "resolved_at": "1970-01-01T03:30:00Z"}),
    ];
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents,
        now: 18_000,
    };
    let grid = paint_into(&widget, 5, 2, &palette);
    assert_eq!(row_text(&grid, 0), "▁▃▅█▁");
}

#[test]
fn api_status_widget_sparkline_is_exact_bucket_count() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 12, 2, &palette);
    assert_eq!(row_text(&grid, 0).chars().count(), 12);
}

#[test]
fn api_status_widget_empty_incidents_all_none() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents: vec![],
        now: 100_000,
    };
    let grid = paint_into(&widget, 24, 2, &palette);
    assert_eq!(row_text(&grid, 0), "▁".repeat(24));
}

#[test]
fn api_status_widget_zero_width_no_panic() {
    let palette = ColorConfig::default();
    let incidents = vec![serde_json::json!({
        "impact": "major",
        "created_at": "2026-01-01T00:00:00Z",
        "resolved_at": null
    })];
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents,
        now: 1_800_000_000,
    };
    let grid = paint_into(&widget, 0, 2, &palette);
    assert_eq!(row_text(&grid, 0), "");
}

fn operational_components() -> Vec<(String, String)> {
    vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "operational".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ]
}

#[test]
fn api_status_widget_sections_all_operational() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: operational_components(),
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 24, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(row1.contains("WEB"));
    assert!(row1.contains("API"));
    assert!(row1.contains("CLI"));
}

#[test]
fn api_status_widget_sections_degraded_colors_by_status() {
    let palette = ColorConfig::default();
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "degraded_performance".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let widget = ApiStatusAggregateWidget {
        components,
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 24, 2, &palette);
    let row1 = row_text(&grid, 1);
    assert!(row1.contains("WEB"));
    assert!(row1.contains("API"));
    assert!(row1.contains("CLI"));
    // Second section (API, degraded) starts at cell 8.
    assert_eq!(grid.get(8, 1).unwrap().style.bg, Some(palette.yellow));
}

fn compact_components() -> Vec<(String, String)> {
    vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "major_outage".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ]
}

#[test]
fn api_status_widget_compact_is_seven_cols() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: compact_components(),
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 7, 2, &palette);
    assert_eq!(row_text(&grid, 1), " W A C ");
}

#[test]
fn api_status_widget_compact_colors_by_component_state() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: compact_components(),
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 7, 2, &palette);
    assert_eq!(grid.get(1, 1).unwrap().style.bg, Some(palette.green));
    assert_eq!(grid.get(3, 1).unwrap().style.bg, Some(palette.red));
}

#[test]
fn api_status_widget_compact_background_covers_leading_space() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: compact_components(),
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 7, 2, &palette);
    assert_eq!(grid.get(0, 1).unwrap().style.bg, Some(palette.green));
}

#[test]
fn api_status_widget_compact_empty_components_blank() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents: vec![],
        now: 1_000,
    };
    let grid = paint_into(&widget, 7, 2, &palette);
    assert_eq!(row_text(&grid, 1).trim_end(), "");
}

#[test]
fn api_status_widget_sparkline_and_sections_both_span_24() {
    let palette = ColorConfig::default();
    let widget = ApiStatusAggregateWidget {
        components: operational_components(),
        incidents: vec![],
        now: 100_000,
    };
    let grid = paint_into(&widget, 24, 2, &palette);
    for x in 0..24 {
        assert_ne!(
            grid.get(x, 0).unwrap().style,
            CellStyle::default(),
            "sparkline cell {x} unstyled"
        );
        assert_ne!(
            grid.get(x, 1).unwrap().style,
            CellStyle::default(),
            "sections cell {x} unstyled"
        );
    }
}

#[test]
fn api_status_is_compact_below_24() {
    let widget = ApiStatusAggregateWidget {
        components: vec![],
        incidents: vec![],
        now: 1_000,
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

// ─── api_sparkline / api_status_row primitives ─────────────────────────────
// Task 3: scanline.api_sparkline / scanline.api_status_row (TEMPORARY src —
// see the TODO on its `native()` arm in mod.rs) decompose the
// scanline.api_status aggregate's row 0 / row 1 into standalone 1-row
// widgets. Both share the aggregate's own row-paint helpers
// (paint_sparkline_row / paint_status_row in api_status.rs) rather than
// reimplementing them — these tests assert the decomposition contract
// directly: primitive's 1-row paint equals the aggregate's corresponding
// row, cell for cell, at more than one width.

fn incidents_bucket_fixture() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({"impact": "minor", "created_at": "1970-01-01T01:30:00Z", "resolved_at": "1970-01-01T01:30:00Z"}),
        serde_json::json!({"impact": "major", "created_at": "1970-01-01T02:30:00Z", "resolved_at": "1970-01-01T02:30:00Z"}),
        serde_json::json!({"impact": "critical", "created_at": "1970-01-01T03:30:00Z", "resolved_at": "1970-01-01T03:30:00Z"}),
    ]
}

#[test]
fn api_sparkline_widget_matches_aggregate_row0_bucket_placement() {
    let palette = ColorConfig::default();
    let incidents = incidents_bucket_fixture();
    // now=18_000 (5h) places each incident in a distinct hourly bucket —
    // the primitive must land them identically to the aggregate.
    for width in [24, 5] {
        let aggregate = ApiStatusAggregateWidget {
            components: vec![],
            incidents: incidents.clone(),
            now: 18_000,
        };
        let primitive = ApiSparklineWidget {
            incidents: incidents.clone(),
            now: 18_000,
        };
        let agg_row = painted_row(&aggregate, width, 2, 0, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
}

fn degraded_components() -> Vec<(String, String)> {
    vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "degraded_performance".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ]
}

#[test]
fn api_status_row_widget_matches_aggregate_row1_degraded() {
    let palette = ColorConfig::default();
    let components = degraded_components();
    for width in [24, 7] {
        let aggregate = ApiStatusAggregateWidget {
            components: components.clone(),
            incidents: vec![],
            now: 1_000,
        };
        let primitive = ApiStatusWidget {
            components: components.clone(),
        };
        let agg_row = painted_row(&aggregate, width, 2, 1, &palette);
        let prim_row = painted_row(&primitive, width, 1, 0, &palette);
        assert_eq!(prim_row, agg_row, "mismatch at width {width}");
    }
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
    let widget = SessionBarWidget { color };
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

// ─── native registry ────────────────────────────────────────────────────────

#[test]
fn native_maps_known_sources() {
    let values = ScanlineValues::default();
    for src in [
        "scanline.context",
        "scanline.context_bar",
        "scanline.model",
        "scanline.rate",
        "scanline.rate_5h",
        "scanline.rate_7d",
        "scanline.git",
        "scanline.git_changes",
        "scanline.git_branch",
        "scanline.workspace",
        "scanline.claude_changes",
        "scanline.cwd",
        "scanline.api_status",
        "scanline.api_sparkline",
        "scanline.api_status_row",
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
