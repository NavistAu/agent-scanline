// Task 9: the load -> cascade -> solve -> paint pipeline (src/render.rs).

use std::collections::HashMap;

use claude_scanline::bind::{
    Binder, DeferredOutcome, NativeBinder, Origin, Resolution, ResolvedWidget, WidgetKind,
};
use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::comb::Fetch;
use claude_scanline::config::{self, AppConfig, DEFAULT_LAYOUT, DEFAULT_STYLE};
use claude_scanline::grid::{Canvas, CellGrid, CellStyle};
use claude_scanline::layout::solve;
use claude_scanline::markup::{MarkupError, NodeKind, parse_layout};
use claude_scanline::paint::paint;
use claude_scanline::render::{LoadError, RenderInput, render};
use claude_scanline::style::cascade::{ContainerWidths, StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::style::value::Display;
use claude_scanline::values::{GitValues, ScanlineValues, WorkspaceValues};
use claude_scanline::widgets::deferred::DeferredWidget;
use claude_scanline::widgets::{Avail, PaintCtx, Size2, Widget, WidgetMap, native};

/// Wraps a plain `src -> Option<Box<dyn Widget>>` lookup (plan 1's test
/// registries) as a [`Binder`]: every hit is a native/fallback resolution,
/// every miss is a comb miss against an unavailable source — the same
/// shape [`NativeBinder`] answers with, just backed by an arbitrary
/// closure instead of `widgets::native` + `ScanlineValues`.
struct FnBinder<F: FnMut(&str) -> Option<Box<dyn Widget>>>(F);

impl<F: FnMut(&str) -> Option<Box<dyn Widget>>> Binder for FnBinder<F> {
    fn resolve(&mut self, src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        Ok(match (self.0)(src) {
            Some(widget) => Resolution::Found(ResolvedWidget {
                kind: WidgetKind::Native,
                origin: Origin::Fallback,
                fetch: Fetch::Unavailable,
                probe: None,
                min_width: None,
                widget,
            }),
            None => Resolution::Miss {
                origin: Origin::Comb,
                fetch: Fetch::Unavailable,
            },
        })
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        Ok(template.to_string())
    }
}

/// True if any cell of `grid` holds `ch` — an assertion against the paint
/// output itself, not the assembled ANSI row strings.
fn grid_contains_char(grid: &CellGrid, ch: char) -> bool {
    (0..grid.height()).any(|y| (0..grid.width()).any(|x| grid.get(x, y).unwrap().ch == ch))
}

/// True if every cell of `grid` is a plain space — used to prove a paint
/// that had nothing to draw left the grid untouched, not merely that the
/// emitted rows happen to look blank.
fn grid_all_spaces(grid: &CellGrid) -> bool {
    (0..grid.height()).all(|y| (0..grid.width()).all(|x| grid.get(x, y).unwrap().ch == ' '))
}

/// A widget with a fixed measured size that paints `ch` across its whole
/// canvas — gives each test widget a unique, greppable marker in the
/// rendered rows without depending on real widget content.
struct TestWidget {
    size: Size2,
    ch: char,
}

impl Widget for TestWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        self.size
    }
    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let style = CellStyle {
            fg: ctx.paint.color,
            ..Default::default()
        };
        for y in 0..canvas.height() {
            for x in 0..canvas.width() {
                canvas.put(x, y, self.ch, style);
            }
        }
    }
}

// §4's example layout and stylesheet, verbatim (same source cascade_test's
// spec_example_computes and style_test's spec_example_stylesheet_parses
// parse).
const SPEC_LAYOUT: &str = r#"
<statusline>
  <row style="height: 2">
    <widget id="context" src="scanline.context"/>
    <widget id="rate-limits" src="scanline.rate"/>
    <box id="workspace">
      <text>{{ scanline.workspace.path }}</text>
      <text class="branch">{{ scanline.git.branch }}</text>
    </box>
    <widget id="status" src="scanline.api_status"/>
  </row>
</statusline>
"#;

const SPEC_STYLE: &str = "\
:root      { --session-color: #7aa2f7; --green: #9ece6a; }
#workspace { flex-grow: 1; min-width: 20 }
.branch    { color: cyan }

@container (max-width: 100) { #status { display: none } }
";

/// Registry for the spec example: native widgets get a unique uppercase
/// marker char so a rendered row can be grepped for presence/absence.
fn spec_registry(src: &str) -> Option<Box<dyn Widget>> {
    match src {
        "scanline.context" => Some(Box::new(TestWidget {
            size: Size2 { w: 10, h: 1 },
            ch: 'C',
        })),
        "scanline.rate" => Some(Box::new(TestWidget {
            size: Size2 { w: 8, h: 1 },
            ch: 'R',
        })),
        "scanline.api_status" => Some(Box::new(TestWidget {
            size: Size2 { w: 6, h: 1 },
            ch: 'S',
        })),
        _ => None,
    }
}

fn no_widgets(_src: &str) -> Option<Box<dyn Widget>> {
    None
}

#[test]
fn spec_example_renders_two_rows_at_160() {
    let mut binder = FnBinder(spec_registry);
    let mut input = RenderInput {
        layout_src: SPEC_LAYOUT,
        style_src: SPEC_STYLE,
        defaults: &[],
        width: 160,
        binder: &mut binder,
    };
    let out = render(&mut input).unwrap();
    // <row style="height: 2"> is the statusline's only child; the
    // statusline's own height is auto, so it sizes to the row's 2 rows.
    assert_eq!(out.rows.len(), 2);
    assert!(!out.tier2_used);
    for row in &out.rows {
        assert_eq!(visible_width(row), 160);
    }
}

#[test]
fn root_width_breakpoint_hides_status_at_100() {
    let mut binder = FnBinder(spec_registry);
    let mut input = RenderInput {
        layout_src: SPEC_LAYOUT,
        style_src: SPEC_STYLE,
        defaults: &[],
        width: 100,
        binder: &mut binder,
    };
    let out = render(&mut input).unwrap();
    // Tier 1 only: the condition is against the root width, known before
    // the first solve ever runs.
    assert!(!out.tier2_used);
    // @container (max-width: 100) matches a root width of exactly 100, so
    // #status (marker 'S') never gets painted into the grid.
    assert!(!grid_contains_char(&out.grid, 'S'));
    // The other two widgets are unaffected.
    assert!(grid_contains_char(&out.grid, 'C'));
    assert!(grid_contains_char(&out.grid, 'R'));
}

#[test]
fn tier2_container_query_on_flex_derived_box() {
    let layout = r#"
<statusline>
  <box id="cq" style="container-type: inline-size; width: 50%">
    <text id="inner">hello</text>
  </box>
</statusline>
"#;
    let style = "@container (max-width: 40) { #inner { display: none } }";

    // Root width 70 -> box width 35 -> (max-width: 40) matches -> hidden.
    let mut binder = FnBinder(no_widgets);
    let hidden = render(&mut RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 70,
        binder: &mut binder,
    })
    .unwrap();
    assert!(hidden.tier2_used);
    assert!(!hidden.rows.iter().any(|r| r.contains("hello")));

    // Root width 90 -> box width 45 -> (max-width: 40) doesn't match -> visible.
    let mut binder = FnBinder(no_widgets);
    let visible = render(&mut RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 90,
        binder: &mut binder,
    })
    .unwrap();
    assert!(visible.tier2_used);
    assert!(visible.rows.iter().any(|r| r.contains("hello")));
}

#[test]
fn markup_error_is_reported_with_file_prefix() {
    let mut binder = FnBinder(no_widgets);
    let mut input = RenderInput {
        layout_src: "<statusline><bogus/></statusline>",
        style_src: "",
        defaults: &[],
        width: 80,
        binder: &mut binder,
    };
    let err = render(&mut input).unwrap_err();
    assert!(matches!(err, LoadError::Markup(_)));
    let msg = err.to_string();
    assert!(
        msg.starts_with("layout.html:"),
        "expected layout.html: prefix, got {msg:?}"
    );
    assert!(msg.contains("unknown tag"), "got {msg:?}");
}

#[test]
fn style_error_is_reported_with_file_prefix() {
    let mut binder = FnBinder(no_widgets);
    let mut input = RenderInput {
        layout_src: "<statusline></statusline>",
        style_src: "@media (min-width: 10) { .a { color: red; } }",
        defaults: &[],
        width: 80,
        binder: &mut binder,
    };
    let err = render(&mut input).unwrap_err();
    assert!(matches!(err, LoadError::Style(_)));
    let msg = err.to_string();
    assert!(
        msg.starts_with("style.css:"),
        "expected style.css: prefix, got {msg:?}"
    );
    assert!(msg.contains("@media"), "got {msg:?}");
}

#[test]
fn inline_style_error_is_reported_against_layout_html() {
    let mut binder = FnBinder(no_widgets);
    let mut input = RenderInput {
        layout_src: r#"<statusline><box style="not-a-real-property: 1"></box></statusline>"#,
        style_src: "",
        defaults: &[],
        width: 80,
        binder: &mut binder,
    };
    let err = render(&mut input).unwrap_err();
    assert!(matches!(err, LoadError::Style(_)));
    let msg = err.to_string();
    assert!(
        msg.starts_with("layout.html:"),
        "expected layout.html: prefix for an inline style error, got {msg:?}"
    );
}

#[test]
fn unknown_widget_src_renders_empty_box() {
    let mut binder = FnBinder(no_widgets);
    let mut input = RenderInput {
        layout_src: r#"<statusline><widget src="nope.unknown"/></statusline>"#,
        style_src: "",
        defaults: &[],
        width: 80,
        binder: &mut binder,
    };
    let out = render(&mut input).unwrap();
    assert!(!out.rows.is_empty());
    for row in &out.rows {
        assert_eq!(visible_width(row), 80);
    }
    // Nothing was ever painted for the unresolved widget: the whole grid
    // stays blank, not merely blank-looking in the assembled rows.
    assert!(grid_all_spaces(&out.grid));
}

#[test]
fn overflowing_layout_rows_still_exactly_root_width() {
    let layout = r#"
<statusline>
  <row>
    <widget src="w1" style="width: 500; flex-shrink: 0; color: red"/>
    <widget src="w2" style="width: 500; flex-shrink: 0; color: red"/>
    <widget src="w3" style="width: 500; flex-shrink: 0; color: red"/>
  </row>
</statusline>
"#;
    fn wide_widgets(src: &str) -> Option<Box<dyn Widget>> {
        match src {
            "w1" | "w2" | "w3" => Some(Box::new(TestWidget {
                size: Size2 { w: 5, h: 1 },
                ch: 'x',
            })),
            _ => None,
        }
    }
    for &width in &[40usize, 80, 200] {
        let mut binder = FnBinder(wide_widgets);
        let mut input = RenderInput {
            layout_src: layout,
            style_src: "",
            defaults: &[],
            width,
            binder: &mut binder,
        };
        let out = render(&mut input).unwrap();
        for row in &out.rows {
            assert_eq!(visible_width(row), width, "width {width}: row {row:?}");
            assert!(
                row.ends_with("\x1b[0m"),
                "width {width}: row should end with a reset, got {row:?}"
            );
        }
    }
}

#[test]
fn tier2_guard_rejects_container_type_set_inside_container_block() {
    // `#outer` is a container from an unconditional `style=`, so it's known
    // after the first solve and lands in tier 2's harvested `widths`. But
    // `#inner` only *becomes* a container via a rule wrapped in its own
    // `@container` block (targeting `#outer`) — so `#inner` doesn't exist as
    // a container until the second cascade runs, and `#t`'s own query (whose
    // nearest container is `#inner`) needs a width tier 2 never collected.
    // A third solve would fix it, but the pipeline caps at two: this must be
    // a load error, not a panic or a silent third pass.
    let layout = r#"
<statusline>
  <box id="outer" style="container-type: inline-size; width: 50%">
    <box id="inner" style="width: 50%">
      <text id="t">hi</text>
    </box>
  </box>
</statusline>
"#;
    let style = "\
@container (min-width: 0) { #inner { container-type: inline-size; } }
@container (max-width: 1000) { #t { display: none } }
";
    let mut binder = FnBinder(no_widgets);
    let mut input = RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 100,
        binder: &mut binder,
    };
    let err = render(&mut input).unwrap_err();
    assert!(matches!(err, LoadError::Layout(_)), "got {err}");
    let msg = err.to_string();
    assert!(msg.starts_with("layout: "), "got {msg:?}");
    assert!(
        msg.contains("container-type") && msg.contains("@container"),
        "expected the message to name the cause, got {msg:?}"
    );
}

// ─── Task 9 (revision): the post-solve deferred pass ───────────────────────

/// A `Binder` that defers every `<widget>` and records the width each
/// deferred node was evaluated at — pins `render.rs`'s post-solve pass
/// without needing a beachcomber config.
struct DeferBinder {
    widths: Vec<usize>,
    fail: bool,
    no_native_fallback: bool,
}

impl Binder for DeferBinder {
    fn resolve(&mut self, _src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        Ok(Resolution::Deferred {
            provider: "scanline".to_string(),
            field: "bar".to_string(),
            placeholder: Box::new(DeferredWidget::new(None)),
        })
    }

    fn resolve_deferred(
        &mut self,
        _provider: &str,
        _field: &str,
        width: usize,
        line: u32,
        col: u32,
    ) -> Result<DeferredOutcome, MarkupError> {
        self.widths.push(width);
        if self.fail {
            return Err(MarkupError {
                line,
                col,
                message: "deferred boom".to_string(),
            });
        }
        if self.no_native_fallback {
            return Ok(DeferredOutcome::Fallback(None));
        }
        Ok(DeferredOutcome::Evaluated(Box::new(TestWidget {
            size: Size2 { w: width, h: 1 },
            ch: char::from_digit((width % 10) as u32, 10).unwrap_or('?'),
        })))
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        Ok(template.to_string())
    }
}

const DEFER_LAYOUT: &str =
    r#"<statusline><widget id="d" src="scanline.bar" style="width: 12"/></statusline>"#;

#[test]
fn deferred_widget_is_evaluated_at_its_solved_content_width() {
    let mut binder = DeferBinder {
        widths: Vec::new(),
        fail: false,
        no_native_fallback: false,
    };
    let out = render(&mut RenderInput {
        layout_src: DEFER_LAYOUT,
        style_src: "",
        defaults: &[],
        width: 40,
        binder: &mut binder,
    })
    .unwrap();
    assert_eq!(binder.widths, vec![12]);
    // The widget the deferred pass returned was actually painted.
    assert!(grid_contains_char(&out.grid, '2'));
}

#[test]
fn deferred_pass_runs_after_the_tier2_solve() {
    // `#box` only becomes 12 cells wide once the `@container` query against
    // its own flex-derived parent width has been re-cascaded — so a deferred
    // evaluation running after the *first* solve would see 30, not 12.
    let layout = r#"
<statusline>
  <box id="outer" style="container-type: inline-size; width: 50%">
    <widget id="d" src="scanline.bar"/>
  </box>
</statusline>
"#;
    let style = "#d { width: 30 }\n@container (max-width: 40) { #d { width: 12 } }";
    let mut binder = DeferBinder {
        widths: Vec::new(),
        fail: false,
        no_native_fallback: false,
    };
    let out = render(&mut RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 60,
        binder: &mut binder,
    })
    .unwrap();
    assert!(out.tier2_used);
    assert_eq!(binder.widths, vec![12]);
}

#[test]
fn deferred_evaluation_failure_is_a_positioned_load_error() {
    let mut binder = DeferBinder {
        widths: Vec::new(),
        fail: true,
        no_native_fallback: false,
    };
    let err = render(&mut RenderInput {
        layout_src: DEFER_LAYOUT,
        style_src: "",
        defaults: &[],
        width: 40,
        binder: &mut binder,
    })
    .unwrap_err();
    assert!(matches!(err, LoadError::Markup(_)), "got {err}");
    assert!(err.to_string().contains("deferred boom"), "got {err}");
}

#[test]
fn deferred_fallback_with_no_native_leaves_the_node_unpainted_but_renders() {
    let mut binder = DeferBinder {
        widths: Vec::new(),
        fail: false,
        no_native_fallback: true,
    };
    let out = render(&mut RenderInput {
        layout_src: DEFER_LAYOUT,
        style_src: "",
        defaults: &[],
        width: 40,
        binder: &mut binder,
    })
    .unwrap();
    assert_eq!(binder.widths, vec![12]);
    assert!(grid_all_spaces(&out.grid));
}

#[test]
fn a_hidden_deferred_node_is_never_evaluated() {
    let mut binder = DeferBinder {
        widths: Vec::new(),
        fail: true,
        no_native_fallback: false,
    };
    let out = render(&mut RenderInput {
        layout_src: DEFER_LAYOUT,
        style_src: "#d { display: none }",
        defaults: &[],
        width: 40,
        binder: &mut binder,
    })
    .unwrap();
    assert!(binder.widths.is_empty());
    assert!(grid_all_spaces(&out.grid));
}

// ─── Task 12: the built-in default layout and stylesheet ───────────────────

fn root_widths(w: usize) -> ContainerWidths {
    let mut m = HashMap::new();
    m.insert(0, w);
    m
}

/// The cascade `defaults` argument the real pipeline would pass: the eleven
/// palette custom properties plus the session-color pair (`render.rs`'s
/// `RenderInput::defaults`, assembled by `main.rs` in Task 13).
fn default_defaults(session_color: Rgb) -> Vec<(String, String)> {
    let mut defaults = AppConfig::default().custom_defaults();
    defaults.extend(config::session_color_defaults(session_color));
    defaults
}

fn widget_map_for(tree: &StyledTree, values: &ScanlineValues) -> WidgetMap {
    let mut map: WidgetMap = HashMap::new();
    for (idx, node) in tree.nodes.iter().enumerate() {
        if node.node.kind != NodeKind::Widget {
            continue;
        }
        let src = node.node.src.as_deref().unwrap_or("");
        if let Some(widget) = native(src, values) {
            map.insert(idx, widget);
        }
    }
    map
}

fn find_by_id(tree: &StyledTree, id: &str) -> usize {
    tree.nodes
        .iter()
        .position(|n| n.node.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no node with id {id:?} in the default layout"))
}

#[test]
fn default_layout_and_style_parse_and_cascade_without_error() {
    let values = ScanlineValues::default();
    let defaults = default_defaults(values.session.color);

    for &width in &[60usize, 250] {
        let mut binder = NativeBinder { values: &values };
        let mut input = RenderInput {
            layout_src: DEFAULT_LAYOUT,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width,
            binder: &mut binder,
        };
        let out = render(&mut input).unwrap();
        assert!(
            !out.tier2_used,
            "the default stylesheet never queries a non-root container"
        );
        for row in &out.rows {
            assert_eq!(visible_width(row), width);
        }
    }
}

#[test]
fn every_row_is_exactly_root_width() {
    // Re-expresses layout_test.rs's deleted `rendered_row_never_exceeds_
    // claude_code_budget` (which walked main.rs's now-gone column-layout
    // arithmetic) at the render-pipeline level: the grid is always exactly
    // `width` cells wide (`render.rs`'s `CellGrid::new(input.width, ...)`),
    // so every emitted row is exactly `width` visible columns regardless of
    // whether the *layout* actually fits — below the default stylesheet's
    // ~90-cell viability floor (see `default_style_never_overflows_for_any_
    // git_width`) the content itself can overflow its box, but the grid it's
    // painted into never does. The 40..90 band is deliberately included to
    // prove that clip, not skipped as "known broken".
    let values = ScanlineValues::default();
    let defaults = default_defaults(values.session.color);

    for width in 40..=300usize {
        let mut binder = NativeBinder { values: &values };
        let mut input = RenderInput {
            layout_src: DEFAULT_LAYOUT,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width,
            binder: &mut binder,
        };
        let out = render(&mut input).unwrap();
        for row in &out.rows {
            assert_eq!(visible_width(row), width, "width {width}: row {row:?}");
        }
    }
}

#[test]
fn default_style_long_workspace_path_never_displaces_status() {
    let long_path = "x".repeat(120);
    let values = ScanlineValues {
        workspace: WorkspaceValues {
            path: long_path.clone(),
            ..Default::default()
        },
        ..Default::default()
    };
    let width = 200;

    let root = parse_layout(DEFAULT_LAYOUT).unwrap();
    let sheet = parse_stylesheet(DEFAULT_STYLE).unwrap();
    let defaults = default_defaults(values.session.color);
    let cascade = compute(&root, &sheet, &defaults, &root_widths(width)).unwrap();
    assert!(!cascade.needs_tier2);
    let tree = cascade.tree;
    let widget_map = widget_map_for(&tree, &values);
    let solved = solve(&tree, &widget_map, width).unwrap();

    // "status" is now two row primitives (api_sparkline / api_status); both
    // get the same width rule, so either stands in for "the status column".
    let status_idx = find_by_id(&tree, "api_status");
    let status_rect = solved.rects[status_idx];
    assert!(
        status_rect.w > 0,
        "status should still be visible at width 200"
    );
    assert_eq!(
        status_rect.x + status_rect.w,
        width,
        "status should end exactly at the root edge, got {status_rect:?}"
    );

    // "workspace" is now cwd (row 0) / git_branch (row 1) — cwd is the
    // one that actually paints the long path, so it's the relevant column.
    let workspace_idx = find_by_id(&tree, "cwd");
    let workspace_rect = solved.rects[workspace_idx];
    assert!(
        workspace_rect.w < long_path.len(),
        "the 120-cell path should not fit whole in the workspace column, got {workspace_rect:?}"
    );

    // The path was actually cut when painted, not merely narrower on paper.
    let mut grid = CellGrid::new(width, solved.rows.max(1));
    paint(&tree, &solved, &widget_map, &mut grid);
    let rows = grid.to_ansi_rows();
    assert!(
        !rows.iter().any(|r| r.contains(&long_path)),
        "the full path should not appear anywhere in the rendered rows"
    );
}

/// comb-model-correction plan Task 5: this used to sweep `git_branch`'s
/// content (branch name length) inside the OLD content-sized, 18..=36-
/// clamped git column. The shuffle moved `git_branch` into col3 (paired
/// with `cwd`, flex-grow, no cap) — its solved width now tracks available
/// leftover space, not its own content, so sweeping branch length no longer
/// pins anything meaningful there. The analogous unclamped, content-driven
/// risk moved to col4 (`claude_changes`/`git_changes`, `flex-shrink: 0`, no
/// cap either) instead, so this sweeps `git_changes`'s diff-stat content —
/// the new pair's coupled measure — over increasing digit counts.
#[test]
fn default_style_never_overflows_for_any_diffstat_width() {
    let root = parse_layout(DEFAULT_LAYOUT).unwrap();
    let sheet = parse_stylesheet(DEFAULT_STYLE).unwrap();
    let defaults = default_defaults(Rgb(0x7a, 0xa2, 0xf7));

    // The floor below which no stylesheet choice can help: context_bar/
    // model and rate_5h/rate_7d are `flex-shrink: 0` at 28 cells each
    // (matching legacy's never-shrinks fixed columns), and cwd/git_branch
    // (col3) can't go below their 20-cell `min-width` even with both the
    // stats and status columns dropped. That's 28 + 28 + 20 = 76 content
    // cells plus two 5-cell gaps (status and stats already display:none
    // below this floor, so only 2 gaps remain among 3 visible items) = 86,
    // plus the 4-cell session_bar+padding inset = 90. A terminal narrower
    // than that can't show this layout without overflow no matter what the
    // breakpoints say — same as legacy, which never renders anything
    // sensible that narrow either.
    const MIN_VIABLE_WIDTH: usize = 90;

    for width in MIN_VIABLE_WIDTH..=300usize {
        let cascade = compute(&root, &sheet, &defaults, &root_widths(width)).unwrap();
        assert!(!cascade.needs_tier2);
        let tree = &cascade.tree;
        // Both status row primitives share the same width/display rule as
        // their column partner, so either id stands in for its column.
        let status_idx = find_by_id(tree, "api_status");
        let stats_idx = find_by_id(tree, "git_changes");

        // `files` sweeps the diff-stat pair's digit count from idle (blank,
        // clean-tree fallback) up to a many-file, many-line diff — the
        // content-length dimension col4 no longer caps.
        for files in [0usize, 1, 9, 99, 999] {
            let dirty = files > 0;
            let lines_added = (files as u64) * 11;
            let lines_removed = (files as u64) * 7;
            let values = ScanlineValues {
                git: GitValues {
                    dirty,
                    lines_added,
                    lines_removed,
                    files_changed: files as u32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let widget_map = widget_map_for(tree, &values);
            let solved = solve(tree, &widget_map, width).unwrap();

            for (idx, node) in tree.nodes.iter().enumerate() {
                if node.layout.display == Display::None {
                    continue;
                }
                let rect = solved.rects[idx];
                assert!(
                    rect.x + rect.w <= width,
                    "width={width} files={files} node={idx} rect={rect:?} overflowed the root"
                );
            }

            // Pins that the stats width actually tracks the diff-stat
            // content: without this, the rect-stays-in-bounds check above
            // would pass even if #git_changes's width were stuck at some
            // constant, silently sweeping nothing. Workspace stays at
            // defaults (blank), so `max(own, sibling)` resolves to
            // git_changes's own content every time.
            if tree.nodes[stats_idx].layout.display != Display::None {
                let expected_w = if dirty {
                    visible_width(&format!(
                        "+{lines_added}/{files} -{lines_removed}/{files} \u{25cf}"
                    ))
                } else {
                    0
                };
                let stats_w = solved.rects[stats_idx].w;
                assert_eq!(
                    stats_w, expected_w,
                    "width={width} files={files}: stats width {stats_w} should track the diff-stat content"
                );
            }

            if tree.nodes[status_idx].layout.display != Display::None {
                let status_w = solved.rects[status_idx].w;
                assert!(
                    status_w == 24 || status_w == 7,
                    "width={width} files={files}: status width {status_w} is neither 24 nor 7"
                );
            }
        }
    }
}
