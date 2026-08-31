// Task 7: taffy adapter over the styled tree (src/layout.rs, src/widgets/mod.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use claude_scanline::grid::{Canvas, Rect};
use claude_scanline::layout::solve;
use claude_scanline::markup::parse_layout;
use claude_scanline::style::cascade::{ContainerWidths, StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::widgets::{Avail, PaintCtx, Size2, Widget, WidgetMap};

fn root_widths(w: usize) -> ContainerWidths {
    let mut m = HashMap::new();
    m.insert(0, w);
    m
}

fn build_tree(html: &str, css: &str) -> StyledTree {
    let root = parse_layout(html).unwrap();
    let sheet = parse_stylesheet(css).unwrap();
    compute(&root, &sheet, &[], &root_widths(9999))
        .unwrap()
        .tree
}

/// A widget whose `measure()` always returns a fixed size, regardless of
/// `avail` — isolates the solver from any real widget's content logic.
struct FixedWidget(Size2);

impl Widget for FixedWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        self.0
    }
    fn paint(&self, _canvas: &mut Canvas, _ctx: &PaintCtx) {}
}

fn widgets(sizes: &[(usize, Size2)]) -> WidgetMap {
    let mut m: WidgetMap = HashMap::new();
    for &(idx, size) in sizes {
        m.insert(idx, Box::new(FixedWidget(size)));
    }
    m
}

/// A widget that records every `Avail` it's measured with (taffy calls the
/// measure closure more than once per leaf — an intrinsic-sizing pass or two,
/// then the final layout pass — so a single last-write-wins slot isn't
/// enough to assert on what a particular pass saw). Shares its log via `Rc`
/// so the test can still read it after `widgets` has been moved into
/// `solve()`.
struct RecordingWidget(Rc<RefCell<Vec<Avail>>>);

impl Widget for RecordingWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        self.0.borrow_mut().push(avail);
        Size2 { w: 3, h: 1 }
    }
    fn paint(&self, _canvas: &mut Canvas, _ctx: &PaintCtx) {}
}

#[test]
fn row_with_fixed_widths_and_gap() {
    let tree = build_tree(
        r#"<statusline><row style="column-gap: 5">
            <widget src="a" style="width: 28"></widget>
            <widget src="b" style="width: 28"></widget>
        </row></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 200).unwrap();
    // 0=statusline, 1=row, 2=a, 3=b
    assert_eq!(solved.rects[2].x, 0);
    assert_eq!(solved.rects[2].w, 28);
    assert_eq!(solved.rects[3].x, 33);
    assert_eq!(solved.rects[3].w, 28);
}

#[test]
fn flex_grow_takes_remaining() {
    let tree = build_tree(
        r#"<statusline><row>
            <widget src="a" style="width: 10"></widget>
            <widget src="b" style="flex-grow: 1"></widget>
        </row></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[(3, Size2 { w: 0, h: 1 })]), 50).unwrap();
    // 0=statusline, 1=row, 2=a (fixed 10), 3=b (grows to fill the rest)
    assert_eq!(solved.rects[2].w, 10);
    assert_eq!(solved.rects[3].w, 40);
}

#[test]
fn min_width_holds_when_content_smaller() {
    // Inside a <row> (not directly under <statusline>) so the widget's width
    // is main-axis content size, not stretched to fill the cross axis —
    // otherwise the default `align-items: stretch` would already give it
    // the full root width regardless of `min-width`.
    let tree = build_tree(
        r#"<statusline><row><widget src="w" style="min-width: 18"></widget></row></statusline>"#,
        "",
    );
    let w = widgets(&[(2, Size2 { w: 5, h: 1 })]);
    let solved = solve(&tree, &w, 100).unwrap();
    assert_eq!(solved.rects[2].w, 18);
}

#[test]
fn max_width_caps_content() {
    let tree = build_tree(
        r#"<statusline><row><widget src="w" style="max-width: 36"></widget></row></statusline>"#,
        "",
    );
    let w = widgets(&[(2, Size2 { w: 50, h: 1 })]);
    let solved = solve(&tree, &w, 100).unwrap();
    assert_eq!(solved.rects[2].w, 36);
}

#[test]
fn height_2_row_gives_two_rows() {
    let tree = build_tree(
        r#"<statusline>
            <row style="height: 2"></row>
            <row style="height: 2"></row>
        </statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 100).unwrap();
    assert_eq!(solved.rows, 4);
}

#[test]
fn padding_and_border_inset_content_rect() {
    let tree = build_tree(
        r#"<statusline><box style="padding: 2; border: 1; width: 20; height: 10">
            <widget src="w"></widget>
        </box></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 100).unwrap();
    // 0=statusline, 1=box
    assert_eq!(
        solved.rects[1],
        Rect {
            x: 0,
            y: 0,
            w: 20,
            h: 10
        }
    );
    assert_eq!(
        solved.content[1],
        Rect {
            x: 3,
            y: 3,
            w: 14,
            h: 4
        }
    );
}

#[test]
fn display_none_has_zero_rect_and_frees_space() {
    let tree = build_tree(
        r#"<statusline><row>
            <widget src="a" style="width: 10"></widget>
            <widget src="b" style="width: 10; display: none"></widget>
            <widget src="c" style="width: 10"></widget>
        </row></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 100).unwrap();
    // 0=statusline, 1=row, 2=a, 3=b (display:none), 4=c
    assert_eq!(solved.rects[3], Rect::default());
    assert_eq!(solved.rects[2].x, 0);
    assert_eq!(solved.rects[4].x, 10);
}

#[test]
fn percent_width_of_parent() {
    let tree = build_tree(
        r#"<statusline><row style="width: 40">
            <box style="width: 50%"></box>
        </row></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 100).unwrap();
    // 0=statusline, 1=row, 2=box
    assert_eq!(solved.rects[2].w, 20);
}

#[test]
fn column_direction_stacks_rows() {
    let tree = build_tree(
        r#"<statusline><box style="flex-direction: column">
            <box style="height: 2"></box>
            <box style="height: 2"></box>
        </box></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 100).unwrap();
    assert_eq!(solved.rows, 4);
}

#[test]
fn adjacent_siblings_never_gap_or_overlap() {
    let tree = build_tree(
        r#"<statusline><row>
            <widget src="a" style="flex-grow: 1"></widget>
            <widget src="b" style="flex-grow: 1"></widget>
            <widget src="c" style="flex-grow: 1"></widget>
        </row></statusline>"#,
        "",
    );
    for width in 40..=250usize {
        let solved = solve(&tree, &widgets(&[]), width).unwrap();
        // 0=statusline, 1=row, 2=a, 3=b, 4=c
        assert_eq!(
            solved.rects[2].x + solved.rects[2].w,
            solved.rects[3].x,
            "gap/overlap between a and b at width {width}"
        );
        assert_eq!(
            solved.rects[3].x + solved.rects[3].w,
            solved.rects[4].x,
            "gap/overlap between b and c at width {width}"
        );
        assert_eq!(
            solved.rects[4].x + solved.rects[4].w,
            width,
            "c does not end at root width {width}"
        );
    }
}

#[test]
fn avail_reflects_definite_parent_width() {
    // A column-direction box with an explicit width makes width the cross
    // axis; the default `align-items: stretch` resolves the widget's width
    // to that definite parent width for at least one measure pass.
    let tree = build_tree(
        r#"<statusline><box style="flex-direction: column; width: 40">
            <widget src="w"></widget>
        </box></statusline>"#,
        "",
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut m: WidgetMap = HashMap::new();
    m.insert(2, Box::new(RecordingWidget(log.clone())) as Box<dyn Widget>);
    solve(&tree, &m, 100).unwrap();
    assert!(
        log.borrow().iter().any(|a| a.width == Some(40)),
        "expected a measure call with width available = Some(40), saw {:?}",
        log.borrow()
    );
}

#[test]
fn avail_is_none_for_unconstrained_axis() {
    // `align-items: flex-start` opts the widget out of the default cross-
    // axis stretch, so its height is genuinely unconstrained (max-content)
    // rather than resolved to some definite number by the parent.
    let tree = build_tree(
        r#"<statusline><row style="align-items: flex-start">
            <widget src="w"></widget>
        </row></statusline>"#,
        "",
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut m: WidgetMap = HashMap::new();
    m.insert(2, Box::new(RecordingWidget(log.clone())) as Box<dyn Widget>);
    solve(&tree, &m, 100).unwrap();
    assert!(
        log.borrow().iter().any(|a| a.height.is_none()),
        "expected a measure call with unconstrained height, saw {:?}",
        log.borrow()
    );
}

#[test]
fn avail_reflects_explicit_width_via_known_dimensions() {
    // `width: 30` gives the widget a definite main-axis size directly from
    // its own style, so an intrinsic-sizing pass sees it as a known
    // dimension rather than something it has to measure.
    let tree = build_tree(
        r#"<statusline><row>
            <widget src="w" style="width: 30"></widget>
        </row></statusline>"#,
        "",
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut m: WidgetMap = HashMap::new();
    m.insert(2, Box::new(RecordingWidget(log.clone())) as Box<dyn Widget>);
    solve(&tree, &m, 100).unwrap();
    assert!(
        log.borrow().iter().any(|a| a.width == Some(30)),
        "expected a measure call with width = Some(30), saw {:?}",
        log.borrow()
    );
}

#[test]
fn measured_is_populated_after_a_solve() {
    let tree = build_tree(
        r#"<statusline><row><widget src="a" style="width: 5"></widget></row></statusline>"#,
        "",
    );
    let solved = solve(&tree, &widgets(&[]), 50).unwrap();
    assert!(!solved.measured.is_empty());
}
