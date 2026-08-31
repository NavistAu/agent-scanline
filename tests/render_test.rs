// Task 9: the load -> cascade -> solve -> paint pipeline (src/render.rs).

use claude_scanline::color::visible_width;
use claude_scanline::grid::{Canvas, CellGrid, CellStyle};
use claude_scanline::render::{LoadError, RenderInput, render};
use claude_scanline::widgets::{Avail, PaintCtx, Size2, Widget};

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
    <widgets-auto class="plugin"/>
  </row>
</statusline>
"#;

const SPEC_STYLE: &str = "\
:root      { --session-color: #7aa2f7; --green: #9ece6a; }
#workspace { flex-grow: 1; min-width: 20 }
.branch    { color: cyan }
.plugin    { flex-shrink: 1; min-width: 6 }

@container (max-width: 100) { #status { display: none } }
@container (max-width: 80)  { .plugin { display: none } }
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &spec_registry;
    let input = RenderInput {
        layout_src: SPEC_LAYOUT,
        style_src: SPEC_STYLE,
        defaults: &[],
        width: 160,
        registry,
    };
    let out = render(&input).unwrap();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &spec_registry;
    let input = RenderInput {
        layout_src: SPEC_LAYOUT,
        style_src: SPEC_STYLE,
        defaults: &[],
        width: 100,
        registry,
    };
    let out = render(&input).unwrap();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;

    // Root width 70 -> box width 35 -> (max-width: 40) matches -> hidden.
    let hidden = render(&RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 70,
        registry,
    })
    .unwrap();
    assert!(hidden.tier2_used);
    assert!(!hidden.rows.iter().any(|r| r.contains("hello")));

    // Root width 90 -> box width 45 -> (max-width: 40) doesn't match -> visible.
    let visible = render(&RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 90,
        registry,
    })
    .unwrap();
    assert!(visible.tier2_used);
    assert!(visible.rows.iter().any(|r| r.contains("hello")));
}

#[test]
fn markup_error_is_reported_with_file_prefix() {
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;
    let input = RenderInput {
        layout_src: "<statusline><bogus/></statusline>",
        style_src: "",
        defaults: &[],
        width: 80,
        registry,
    };
    let err = render(&input).unwrap_err();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;
    let input = RenderInput {
        layout_src: "<statusline></statusline>",
        style_src: "@media (min-width: 10) { .a { color: red; } }",
        defaults: &[],
        width: 80,
        registry,
    };
    let err = render(&input).unwrap_err();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;
    let input = RenderInput {
        layout_src: r#"<statusline><box style="not-a-real-property: 1"></box></statusline>"#,
        style_src: "",
        defaults: &[],
        width: 80,
        registry,
    };
    let err = render(&input).unwrap_err();
    assert!(matches!(err, LoadError::Style(_)));
    let msg = err.to_string();
    assert!(
        msg.starts_with("layout.html:"),
        "expected layout.html: prefix for an inline style error, got {msg:?}"
    );
}

#[test]
fn unknown_widget_src_renders_empty_box() {
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;
    let input = RenderInput {
        layout_src: r#"<statusline><widget src="nope.unknown"/></statusline>"#,
        style_src: "",
        defaults: &[],
        width: 80,
        registry,
    };
    let out = render(&input).unwrap();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &wide_widgets;

    for &width in &[40usize, 80, 200] {
        let input = RenderInput {
            layout_src: layout,
            style_src: "",
            defaults: &[],
            width,
            registry,
        };
        let out = render(&input).unwrap();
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
    let registry: &dyn Fn(&str) -> Option<Box<dyn Widget>> = &no_widgets;
    let input = RenderInput {
        layout_src: layout,
        style_src: style,
        defaults: &[],
        width: 100,
        registry,
    };
    let err = render(&input).unwrap_err();
    assert!(matches!(err, LoadError::Layout(_)), "got {err}");
    let msg = err.to_string();
    assert!(msg.starts_with("layout: "), "got {msg:?}");
    assert!(
        msg.contains("container-type") && msg.contains("@container"),
        "expected the message to name the cause, got {msg:?}"
    );
}
