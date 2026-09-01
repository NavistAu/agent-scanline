// Task 14: the layout engine's acceptance gate — cell-for-cell equality
// against the frozen legacy renderer's captured output (tests/golden/legacy/,
// Task 0), plus a self-snapshot regression net going forward.
//
// Task 10 (plan 2): a second self-snapshot net, one level down the stack —
// a fixed comb state (tests/golden/comb_fixture.json) bound through a real
// `CombBinder` over the spec §4 example layout/stylesheet, instead of the
// `NativeBinder` the tests above use.

use std::collections::HashSet;
use std::path::Path;

use claude_scanline::ansi::parse_rows;
use claude_scanline::bind::{CombBinder, NativeBinder, bind};
use claude_scanline::collect;
use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::comb::{MapSource, Source};
use claude_scanline::config::{self, AppConfig, DEFAULT_LAYOUT, DEFAULT_STYLE};
use claude_scanline::grid::{Cell, CellGrid};
use claude_scanline::layout::{self, statusline_width};
use claude_scanline::markup::parse_layout;
use claude_scanline::paint;
use claude_scanline::render::{RenderInput, render};
use claude_scanline::style::cascade::{ContainerWidths, StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::template::TemplateEngine;
use claude_scanline::values::ScanlineValues;
use claude_scanline::widgets::WidgetMap;

/// `$COLUMNS` values Task 0's `capture.sh` swept — the root width the engine
/// sees is `statusline_width(N)` (`N - 4`).
const WIDTHS: [usize; 8] = [60, 80, 100, 120, 135, 160, 200, 250];

fn fixture_values() -> ScanlineValues {
    load_fixture(fixture_path())
}

/// Plan 3 Task 5's second fixture: `session.color_name`/`color`/`color_source`
/// exercise the `/color` record end to end, plus `model.fast`/`thinking`/
/// `effort` and `context.exceeds_200k` — every new input from plan 3 at once.
fn fixture_values_color() -> ScanlineValues {
    load_fixture(fixture_color_path())
}

/// Shared by both fixtures: parse, then apply the same serde round-trip guard
/// (Task 10 carry-forward) — the value structs lack `deny_unknown_fields`, so
/// a misspelled key in the fixture would silently deserialize to a default
/// instead of erroring. Re-serializing the parsed struct and diffing against
/// the raw `serde_json::Value` catches that.
fn load_fixture(path: std::path::PathBuf) -> ScanlineValues {
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));

    let parsed: ScanlineValues = serde_json::from_str(&raw).unwrap_or_else(|e| {
        panic!("parse {path:?}: {e}");
    });
    let raw_value: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {path:?} as Value: {e}"));
    let roundtrip_value: serde_json::Value =
        serde_json::to_value(&parsed).expect("serialize ScanlineValues");
    assert_eq!(
        roundtrip_value, raw_value,
        "{path:?} doesn't round-trip through ScanlineValues — check for misspelled or stale \
         keys (the value structs have no deny_unknown_fields, so a typo silently drops a field \
         to its Default instead of erroring), or a field was added to ScanlineValues without \
         updating the fixture"
    );

    parsed
}

fn fixture_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixture_values.json")
}

fn fixture_color_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixture_values_color.json")
}

fn legacy_path(width: usize) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/legacy/w{width}.ans"))
}

fn new_path(width: usize) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/new/w{width}.ans"))
}

fn new_color_path(width: usize) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/new/color-w{width}.ans"))
}

fn default_defaults(session_color: Rgb) -> Vec<(String, String)> {
    let mut defaults = AppConfig::default().custom_defaults();
    defaults.extend(config::session_color_defaults(session_color));
    defaults
}

fn render_rows(values: &ScanlineValues, width: usize) -> Vec<String> {
    let defaults = default_defaults(values.session.color);
    let mut binder = NativeBinder { values };
    let mut input = RenderInput {
        layout_src: DEFAULT_LAYOUT,
        style_src: DEFAULT_STYLE,
        defaults: &defaults,
        width,
        binder: &mut binder,
    };
    render(&mut input)
        .expect("default layout+style render")
        .rows
}

/// Reads a captured `.ans` file into its row strings (one per line, no
/// trailing newline on each).
fn read_ans_rows(path: &Path) -> Vec<String> {
    let raw = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "read {path:?}: {e} — regenerate the eight legacy captures with \
             tests/golden/legacy/capture.sh (see tests/golden/legacy/README.md)"
        )
    });
    raw.lines().map(str::to_string).collect()
}

/// The four attributes the plan's legacy-equality assertion compares —
/// deliberately narrower than full `CellStyle` (dim/italic/underline aren't
/// part of this contract).
fn cell_key(c: &Cell) -> (char, Option<Rgb>, Option<Rgb>, bool) {
    (c.ch, c.style.fg, c.style.bg, c.style.bold)
}

/// The plan's documented contingency for a width where the legacy renderer
/// dropped a trailing column without padding the gap it left behind — the
/// new engine's grid is always exactly `width` cells, so its row would be
/// longer there. Currently empty: no width needed it (see the "Legacy
/// equality result" section of `tests/golden/legacy/README.md`). If a
/// future width ever does, add it here — the prefix branch below still
/// requires every legacy glyph to be present at the same column, and
/// additionally requires the new row's extra tail to be blank filler, never
/// a missing legacy glyph in disguise.
const PREFIX_ONLY_WIDTHS: &[usize] = &[];

#[test]
fn legacy_cell_equality_across_eight_widths() {
    let values = fixture_values();

    for width in WIDTHS {
        let root_width = statusline_width(width);
        let new_rows = render_rows(&values, root_width);
        let legacy_rows = read_ans_rows(&legacy_path(width));

        let new_cells = parse_rows(&new_rows);
        let legacy_cells = parse_rows(&legacy_rows);

        assert_eq!(
            new_cells.len(),
            legacy_cells.len(),
            "width {width}: row count differs — new has {}, legacy has {}",
            new_cells.len(),
            legacy_cells.len()
        );

        let prefix_only = PREFIX_ONLY_WIDTHS.contains(&width);

        for (row_idx, (new_row, legacy_row)) in new_cells.iter().zip(&legacy_cells).enumerate() {
            if prefix_only {
                assert!(
                    new_row.len() >= legacy_row.len(),
                    "width {width} row {row_idx}: new row ({}) is shorter than legacy row \
                     ({}) — expected only a documented trailing-gap shortfall on the legacy \
                     side",
                    new_row.len(),
                    legacy_row.len()
                );
                // The plan's prefix contingency only excuses a legacy row
                // that's shorter because it never padded a dropped column's
                // gap — the new engine's extra tail must be blank filler,
                // not a legacy glyph that quietly went missing.
                for (col, cell) in new_row.iter().enumerate().skip(legacy_row.len()) {
                    assert_eq!(
                        cell.ch, ' ',
                        "width {width} row {row_idx} col {col}: expected blank filler past the \
                         legacy row's length, found {cell:?}"
                    );
                }
            } else {
                assert_eq!(
                    new_row.len(),
                    legacy_row.len(),
                    "width {width} row {row_idx}: cell count differs — new has {}, legacy has \
                     {} (visible_width new={}, legacy={})",
                    new_row.len(),
                    legacy_row.len(),
                    visible_width(&new_rows[row_idx]),
                    visible_width(&legacy_rows[row_idx]),
                );
            }

            for (col, legacy_cell) in legacy_row.iter().enumerate() {
                let new_cell = &new_row[col];
                let (nk, lk) = (cell_key(new_cell), cell_key(legacy_cell));
                assert_eq!(
                    nk, lk,
                    "width {width} row {row_idx} col {col}: cell mismatch\n  new:    {new_cell:?}\n  legacy: {legacy_cell:?}"
                );
            }
        }
    }
}

/// True for any value that opts in to `UPDATE_GOLDEN=1`-style regeneration —
/// set-but-empty or explicit `"0"` (e.g. a shell habit of `UPDATE_GOLDEN=0`
/// to mean "off", or a CI env block that always sets the var) must not
/// silently start overwriting the snapshots.
fn update_golden_requested() -> bool {
    match std::env::var("UPDATE_GOLDEN") {
        Ok(v) => !v.is_empty() && v != "0",
        Err(_) => false,
    }
}

/// The 0-based index of the first line at which `a` and `b` differ, if any —
/// used to point a snapshot-mismatch failure at the actual differing row
/// instead of dumping both whole files.
fn first_differing_line(a: &str, b: &str) -> Option<usize> {
    a.lines()
        .zip(b.lines())
        .position(|(x, y)| x != y)
        .or_else(|| {
            let (la, lb) = (a.lines().count(), b.lines().count());
            (la != lb).then_some(la.min(lb))
        })
}

#[test]
fn self_snapshot_across_eight_widths() {
    let values = fixture_values();
    let update = update_golden_requested();

    for width in WIDTHS {
        let root_width = statusline_width(width);
        let rows = render_rows(&values, root_width);
        let joined = rows.join("\n") + "\n";
        let path = new_path(width);

        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &joined).unwrap();
            continue;
        }

        let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "read {path:?}: {e} — run `UPDATE_GOLDEN=1 cargo test --test golden_test \
                 self_snapshot_across_eight_widths` to generate it, then review with `git diff \
                 tests/golden/new/` before committing"
            )
        });
        if joined != expected {
            let row = first_differing_line(&joined, &expected);
            panic!(
                "width {width}: rendered output no longer matches tests/golden/new/w{width}.ans \
                 (first differing row: {row:?}) — run `UPDATE_GOLDEN=1 cargo test --test \
                 golden_test self_snapshot_across_eight_widths` to accept, then review the \
                 change with `git diff tests/golden/new/` before committing"
            );
        }
    }
}

/// `$COLUMNS` widths snapshotted for the color fixture — a subset of `WIDTHS`
/// (Task 5 only asks for 120 and 200, not the full sweep).
const COLOR_WIDTHS: [usize; 2] = [120, 200];

#[test]
fn self_snapshot_color_fixture() {
    let values = fixture_values_color();
    let update = update_golden_requested();

    for width in COLOR_WIDTHS {
        let root_width = statusline_width(width);
        let rows = render_rows(&values, root_width);
        let joined = rows.join("\n") + "\n";
        let path = new_color_path(width);

        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &joined).unwrap();
            continue;
        }

        let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "read {path:?}: {e} — run `UPDATE_GOLDEN=1 cargo test --test golden_test \
                 self_snapshot_color_fixture` to generate it, then review with `git diff \
                 tests/golden/new/` before committing"
            )
        });
        if joined != expected {
            let row = first_differing_line(&joined, &expected);
            panic!(
                "width {width}: rendered output no longer matches tests/golden/new/color-w{width}.ans \
                 (first differing row: {row:?}) — run `UPDATE_GOLDEN=1 cargo test --test \
                 golden_test self_snapshot_color_fixture` to accept, then review the change with \
                 `git diff tests/golden/new/` before committing"
            );
        }
    }
}

/// Cell-level assertions the plan calls out by name (Task 5): the border's
/// session color reflects the resolved `named_session_color("orange")`, and
/// row 1 carries both the fast (⚡) and thinking (💭) glyphs — independent of
/// whether `UPDATE_GOLDEN` is set, since these hold for freshly rendered rows
/// too, not just the frozen snapshot. "orange" (not "purple") is deliberate:
/// the fixture's session id happens to hash to the same RGB as the "purple"
/// `/color` name, so a "purple" assertion here couldn't distinguish the
/// resolved-by-name path from a broken one that silently fell back to the
/// hash — "orange" doesn't collide, so this is load-bearing.
#[test]
fn color_fixture_cell_assertions() {
    let values = fixture_values_color();
    let root_width = statusline_width(200);
    let rows = render_rows(&values, root_width);
    let cells = parse_rows(&rows);

    let expected_border_fg =
        claude_scanline::color::named_session_color("orange").expect("\"orange\" is a named color");
    let border_cell = &cells[0][0];
    assert_eq!(
        border_cell.ch, '▐',
        "row 0 col 0 should be the left border glyph"
    );
    assert_eq!(
        border_cell.style.fg,
        Some(expected_border_fg),
        "border fg should be the resolved session color for \"orange\""
    );

    let row1_text: String = cells[1].iter().map(|c| c.ch).collect();
    assert!(
        row1_text.contains('⚡'),
        "row 1 should contain the fast-mode glyph: {row1_text:?}"
    );
    assert!(
        row1_text.contains('💭'),
        "row 1 should contain the thinking glyph: {row1_text:?}"
    );
}

/// Coordinator close-out follow-up 1: pins the `#[serde(default)]` guarantee
/// plan 3 relies on. Deserializes a pre-plan-3-shaped `ScanlineValues` JSON
/// body — one that predates `model.fast`/`.thinking`/`.effort`,
/// `context.exceeds_200k`, `session.color_name`/`.color_source`, and the
/// top-level `pr`/`remote_session_id` — and asserts every one of those eight
/// fields falls back to its default. Without this, deleting any of the
/// `#[serde(default)]` attributes Task 4 added would leave the rest of the
/// suite green (every other fixture sets them explicitly) until a real,
/// older Claude Code payload broke in the field.
#[test]
fn missing_plan3_fields_deserialize_to_defaults() {
    let pre_plan3 = r##"{
        "now": 1700000000,
        "context": { "used_pct": 42.0, "remaining_pct": 58.0, "size": 200000 },
        "model": { "id": "claude-fable-5", "display_name": "Fable", "short": "Fable5-200K", "quota": null },
        "session": { "id": "golden-session-0001", "name": null, "agent": null, "color": "#cc66ff" },
        "rate": { "five_hour": null, "seven_day": null, "overage": false, "overage_amount": null },
        "git": {
            "branch": "main", "ahead": 0, "behind": 0, "dirty": false,
            "modified": 0, "added": 0, "deleted": 0, "untracked": 0,
            "lines_added": 0, "lines_removed": 0, "files_changed": 0, "worktree": null
        },
        "workspace": {
            "project_root": "/tmp/x", "path": "/tmp/x", "subdir": "", "in_worktree": false,
            "lines_added": 0, "lines_removed": 0, "active_tool": null, "running_agents": 0
        },
        "api_status": { "components": [], "incidents": [] },
        "vim_mode": null,
        "messages": []
    }"##;

    let values: ScanlineValues =
        serde_json::from_str(pre_plan3).expect("pre-plan-3 body should still deserialize");

    assert!(!values.model.fast, "model.fast should default to false");
    assert!(
        !values.model.thinking,
        "model.thinking should default to false"
    );
    assert_eq!(
        values.model.effort, None,
        "model.effort should default to None"
    );
    assert!(
        !values.context.exceeds_200k,
        "context.exceeds_200k should default to false"
    );
    assert_eq!(
        values.session.color_name, None,
        "session.color_name should default to None"
    );
    assert_eq!(
        values.session.color_source,
        claude_scanline::values::SessionColorSource::Hash,
        "session.color_source should default to Hash"
    );
    assert!(values.pr.is_none(), "pr should default to None");
    assert_eq!(
        values.remote_session_id, None,
        "remote_session_id should default to None"
    );
}

#[test]
fn every_row_is_exactly_root_width() {
    let values = fixture_values();
    for width in 40..=300usize {
        let rows = render_rows(&values, width);
        for row in &rows {
            assert_eq!(visible_width(row), width, "width {width}: row {row:?}");
        }
    }
}

// ─── Task 10 (plan 2): a fixed comb state ─────────────────────────────────
//
// Everything below binds the spec §4 example layout/stylesheet
// (tests/golden/plugin-layout.html, tests/golden/plugin-style.css) through a
// real `CombBinder` over a frozen `MapSource` (tests/golden/comb_fixture.json)
// instead of the `NativeBinder` the tests above use — the pipeline plan 2
// actually wired into `main.rs` (Task 9), exercised end to end.

fn comb_fixture_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/comb_fixture.json")
}

fn plugin_layout_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/plugin-layout.html")
}

fn plugin_style_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/plugin-style.css")
}

fn plugin_style_nomin_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/plugin-style-nomin.css")
}

fn comb_path(width: usize) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/comb/w{width}.ans"))
}

/// A `MapSource` seeded from `tests/golden/comb_fixture.json`'s top-level
/// providers.
fn comb_fixture_source() -> MapSource {
    let path = comb_fixture_path();
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));
    let value: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {path:?}: {e}"));
    let data = value
        .as_object()
        .unwrap_or_else(|| panic!("{path:?} must be a JSON object"))
        .clone();
    MapSource {
        data,
        puts: Vec::new(),
    }
}

/// The `<widgets-auto/>` candidates a real plugin resync (Task 9) would have
/// produced for this fixture's two plugins: `chronoclaude` is a `Simple`
/// source (one `.value` field); `clockplug` is `Complex` (a `.widgets` map),
/// contributing one auto entry per key. Fixed here per the plan — this test
/// simulates the main-loop expansion, it doesn't drive it.
fn comb_fixture_auto() -> Vec<(String, String)> {
    vec![
        ("chronoclaude".to_string(), "chronoclaude.value".to_string()),
        (
            "clockplug-clock".to_string(),
            "clockplug.widgets.clock".to_string(),
        ),
        (
            "clockplug-idle".to_string(),
            "clockplug.widgets.idle".to_string(),
        ),
    ]
}

/// `state.sources` names for the fixture's two plugins — without this,
/// `chronoclaude.value`'s string would resolve as a `template` (Task 6's
/// non-plugin string rule), not the `renderable` fragment it actually is.
fn comb_fixture_plugin_names() -> HashSet<String> {
    ["chronoclaude", "clockplug"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn empty_templates() -> TemplateEngine {
    TemplateEngine::new(Vec::new(), std::collections::HashMap::new())
}

/// Renders `layout_src`/`style_src` at `width` through a `CombBinder` over
/// `source`, with the fixture's fixed auto/plugin-names — the same shape
/// `main.rs` builds each render, minus the resync/connect machinery.
fn render_comb_rows(
    layout_src: &str,
    style_src: &str,
    source: &mut dyn Source,
    width: usize,
) -> Vec<String> {
    let values = fixture_values();
    let local = collect::put_payload(&values, "raw-stdin-placeholder", &AppConfig::default());
    let templates = empty_templates();
    let defaults = default_defaults(values.session.color);
    let mut binder = CombBinder {
        values: &values,
        local,
        source,
        templates: &templates,
        auto: comb_fixture_auto(),
        plugin_names: comb_fixture_plugin_names(),
    };
    let mut input = RenderInput {
        layout_src,
        style_src,
        defaults: &defaults,
        width,
        binder: &mut binder,
    };
    render(&mut input).expect("comb pipeline render").rows
}

#[test]
fn comb_pipeline_self_snapshot_across_eight_widths() {
    let layout_src =
        std::fs::read_to_string(plugin_layout_path()).expect("read plugin-layout.html");
    let style_src = std::fs::read_to_string(plugin_style_path()).expect("read plugin-style.css");
    let update = update_golden_requested();

    for width in WIDTHS {
        let root_width = statusline_width(width);
        let mut source = comb_fixture_source();
        let rows = render_comb_rows(&layout_src, &style_src, &mut source, root_width);
        let joined = rows.join("\n") + "\n";
        let path = comb_path(width);

        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &joined).unwrap();
            continue;
        }

        let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "read {path:?}: {e} — run `UPDATE_GOLDEN=1 cargo test --test golden_test \
                 comb_pipeline_self_snapshot_across_eight_widths` to generate it, then review \
                 with `git diff tests/golden/comb/` before committing"
            )
        });
        if joined != expected {
            let row = first_differing_line(&joined, &expected);
            panic!(
                "width {width}: rendered output no longer matches tests/golden/comb/w{width}.ans \
                 (first differing row: {row:?}) — run `UPDATE_GOLDEN=1 cargo test --test \
                 golden_test comb_pipeline_self_snapshot_across_eight_widths` to accept, then \
                 review the change with `git diff tests/golden/comb/` before committing"
            );
        }
    }
}

/// Binds `layout_src`/`style_src` at `root_width` through a `CombBinder`
/// over `source` without going through `render()`'s convenience wrapper —
/// gives access to the styled tree and solved rects, needed to check exact
/// widget widths (`Rect::w`), not just the flattened ANSI rows.
///
/// KEEP IN SYNC with `render::render` (src/render.rs): this mirrors its
/// parse → bind → cascade → widget-map → solve → paint sequence step for
/// step (minus tier 2, guarded by the `!needs_tier2` assert below). A
/// pipeline change there must be reflected here or these tests silently
/// diverge from the real path.
struct CombPipeline {
    tree: StyledTree,
    solved: layout::Solved,
    rows: Vec<String>,
}

fn run_comb_pipeline(
    layout_src: &str,
    style_src: &str,
    source: &mut dyn Source,
    root_width: usize,
) -> CombPipeline {
    let values = fixture_values();
    let local = collect::put_payload(&values, "raw-stdin-placeholder", &AppConfig::default());
    let templates = empty_templates();
    let defaults = default_defaults(values.session.color);
    let mut binder = CombBinder {
        values: &values,
        local,
        source,
        templates: &templates,
        auto: comb_fixture_auto(),
        plugin_names: comb_fixture_plugin_names(),
    };

    let mut root = parse_layout(layout_src).expect("parse plugin-layout.html");
    let sheet = parse_stylesheet(style_src).expect("parse plugin stylesheet");
    let bound = bind(&mut root, &mut binder).expect("bind plugin widgets");
    let (mut widget_boxes, _metas, _misses, deferred) = bound.into_parts();
    assert!(
        deferred.is_empty(),
        "the plugin fixture defines no virtual fields, so nothing can defer on widget.width"
    );

    let mut widths: ContainerWidths = std::collections::HashMap::new();
    widths.insert(0, root_width);
    let cascade = compute(&root, &sheet, &defaults, &widths).expect("cascade plugin layout");
    assert!(
        !cascade.needs_tier2,
        "the plugin fixture layout/stylesheet has no dynamic containers — it shouldn't need a \
         tier-2 pass"
    );

    let mut widget_map: WidgetMap = std::collections::HashMap::new();
    for (idx, node) in cascade.tree.nodes.iter().enumerate() {
        if let Some(slot) = node.slot
            && let Some(w) = widget_boxes[slot].take()
        {
            widget_map.insert(idx, w);
        }
    }

    let solved =
        layout::solve(&cascade.tree, &widget_map, root_width).expect("solve plugin layout");
    let mut grid = CellGrid::new(root_width, solved.rows.max(1));
    paint::paint(&cascade.tree, &solved, &widget_map, &mut grid);
    let rows = grid.to_ansi_rows();

    CombPipeline {
        tree: cascade.tree,
        solved,
        rows,
    }
}

fn find_all_by_class(tree: &StyledTree, class: &str) -> Vec<usize> {
    tree.nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.node.classes.iter().any(|c| c == class))
        .map(|(idx, _)| idx)
        .collect()
}

/// A width safely clear of both `plugin-style.css` breakpoints
/// (`@container (max-width: 100) { #status }` and
/// `@container (max-width: 80) { .plugin }`), so what's exercised here is
/// the miss/collapse rule (spec §3), not a container-query hide.
const COMB_PIPELINE_WIDTH: usize = 160;

#[test]
fn plugin_widgets_collapse_when_source_missing() {
    let layout_src =
        std::fs::read_to_string(plugin_layout_path()).expect("read plugin-layout.html");
    let style_src =
        std::fs::read_to_string(plugin_style_nomin_path()).expect("read plugin-style-nomin.css");
    let mut source = MapSource::default();

    let out = run_comb_pipeline(&layout_src, &style_src, &mut source, COMB_PIPELINE_WIDTH);

    let plugin_indices = find_all_by_class(&out.tree, "plugin");
    assert_eq!(
        plugin_indices.len(),
        3,
        "all three auto entries should still produce a <widget class=\"plugin\"> node, even on a \
         miss"
    );
    for idx in plugin_indices {
        assert_eq!(
            out.solved.rects[idx],
            claude_scanline::grid::Rect::default(),
            "node {idx}: a missed plugin widget with no width/min-width reserved by CSS should \
             collapse to display:none (zero rect), not just render empty"
        );
    }

    for row in &out.rows {
        assert_eq!(
            visible_width(row),
            COMB_PIPELINE_WIDTH,
            "the row should still fill the full width once the collapsed plugin boxes stop \
             taking any space"
        );
    }
}

#[test]
fn explicit_min_width_holds_gap_on_miss() {
    let layout_src =
        std::fs::read_to_string(plugin_layout_path()).expect("read plugin-layout.html");
    let style_src = std::fs::read_to_string(plugin_style_path()).expect("read plugin-style.css");
    let mut source = MapSource::default();

    let out = run_comb_pipeline(&layout_src, &style_src, &mut source, COMB_PIPELINE_WIDTH);

    let plugin_indices = find_all_by_class(&out.tree, "plugin");
    assert_eq!(plugin_indices.len(), 3);
    for idx in plugin_indices {
        assert_eq!(
            out.solved.rects[idx].w, 6,
            "node {idx}: `.plugin {{ min-width: 6 }}` should hold the gap for a missed widget \
             (spec §4's example) even though the value never resolved"
        );
    }

    for row in &out.rows {
        assert_eq!(visible_width(row), COMB_PIPELINE_WIDTH);
    }
}

#[test]
fn comb_pipeline_every_row_is_exactly_root_width() {
    let layout_src =
        std::fs::read_to_string(plugin_layout_path()).expect("read plugin-layout.html");
    let style_src = std::fs::read_to_string(plugin_style_path()).expect("read plugin-style.css");

    for width in 40..=300usize {
        let mut source = comb_fixture_source();
        let rows = render_comb_rows(&layout_src, &style_src, &mut source, width);
        for row in &rows {
            assert_eq!(visible_width(row), width, "width {width}: row {row:?}");
        }
    }
}
