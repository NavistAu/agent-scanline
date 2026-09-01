// Task 6: bind.rs — resolve every source before the cascade.

use std::collections::{HashMap, HashSet};

use serde_json::json;

use claude_scanline::bind::{
    Binder, CombBinder, NativeBinder, Origin, Resolution, WidgetKind, bind,
};
use claude_scanline::comb::{Fetch, MapSource, Source};
use claude_scanline::markup::{NodeKind, parse_layout};
use claude_scanline::render::{RenderInput, render};
use claude_scanline::style::cascade::{StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::style::value::Display;
use claude_scanline::template::TemplateEngine;
use claude_scanline::values::ScanlineValues;

/// A `Binder` for the widgets-auto/text-template tests: `resolve` always
/// misses (those tests only care about tree shape, not resolution), `auto`
/// is configurable, and `render_text` returns a fixed `Result`.
struct StubBinder {
    auto: Vec<(String, String)>,
    render_result: Result<String, String>,
}

impl Binder for StubBinder {
    fn resolve(&mut self, _src: &str) -> Resolution {
        Resolution::Miss {
            origin: Origin::Comb,
            fetch: Fetch::Unavailable,
        }
    }

    fn auto_sources(&mut self) -> Vec<(String, String)> {
        self.auto.clone()
    }

    fn render_text(&mut self, _template: &str) -> Result<String, String> {
        self.render_result.clone()
    }
}

// ─── widgets-auto expansion ─────────────────────────────────────────────────

#[test]
fn auto_expands_unplaced_sources_with_classes_and_ids() {
    let layout = r#"<statusline><row><widgets-auto class="plugin"/></row></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let mut binder = StubBinder {
        auto: vec![
            ("clock".to_string(), "chrono.widgets.clock".to_string()),
            ("idle".to_string(), "chrono.widgets.idle".to_string()),
        ],
        render_result: Ok(String::new()),
    };
    bind(&mut root, &mut binder).unwrap();

    let row = &root.children[0];
    assert_eq!(row.children.len(), 2);
    for child in &row.children {
        assert_eq!(child.kind, NodeKind::Widget);
        assert_eq!(child.classes, vec!["plugin".to_string()]);
    }
    assert_eq!(row.children[0].id.as_deref(), Some("clock"));
    assert_eq!(row.children[0].src.as_deref(), Some("chrono.widgets.clock"));
    assert_eq!(row.children[1].id.as_deref(), Some("idle"));
    assert_eq!(row.children[1].src.as_deref(), Some("chrono.widgets.idle"));
}

#[test]
fn auto_skips_sources_placed_elsewhere() {
    let layout = r#"<statusline>
        <widget id="c" src="chrono.widgets.clock"/>
        <row><widgets-auto/></row>
    </statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let mut binder = StubBinder {
        auto: vec![
            ("clock".to_string(), "chrono.widgets.clock".to_string()),
            ("idle".to_string(), "chrono.widgets.idle".to_string()),
        ],
        render_result: Ok(String::new()),
    };
    bind(&mut root, &mut binder).unwrap();

    let row = &root.children[1];
    assert_eq!(
        row.children.len(),
        1,
        "clock is already placed explicitly, only idle should be auto-expanded"
    );
    assert_eq!(row.children[0].src.as_deref(), Some("chrono.widgets.idle"));
}

#[test]
fn auto_renames_colliding_ids() {
    let layout = r#"<statusline>
        <widget id="clock" src="something.else"/>
        <row><widgets-auto/></row>
    </statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let mut binder = StubBinder {
        auto: vec![("clock".to_string(), "chrono.widgets.clock".to_string())],
        render_result: Ok(String::new()),
    };
    bind(&mut root, &mut binder).unwrap();

    let row = &root.children[1];
    assert_eq!(row.children.len(), 1);
    assert_eq!(
        row.children[0].id.as_deref(),
        Some("clock-2"),
        "the id \"clock\" was already taken by the explicit widget"
    );
    assert_eq!(row.children[0].src.as_deref(), Some("chrono.widgets.clock"));
}

// ─── <text> templates ────────────────────────────────────────────────────

#[test]
fn text_template_rendered_in_place() {
    let layout = "<statusline><text>{{ foo }}</text></statusline>";
    let mut root = parse_layout(layout).unwrap();
    let mut binder = StubBinder {
        auto: Vec::new(),
        render_result: Ok("42".to_string()),
    };
    bind(&mut root, &mut binder).unwrap();
    assert_eq!(root.children[0].text.as_deref(), Some("42"));
}

#[test]
fn text_template_error_is_positioned() {
    let layout = "<statusline>\n  <text>{{ foo }}</text>\n</statusline>";
    let mut root = parse_layout(layout).unwrap();
    let expected_line = root.children[0].line;
    let expected_col = root.children[0].col;
    let mut binder = StubBinder {
        auto: Vec::new(),
        render_result: Err("boom".to_string()),
    };
    let err = match bind(&mut root, &mut binder) {
        Ok(_) => panic!("expected a template error"),
        Err(e) => e,
    };
    assert_eq!(err.line, expected_line);
    assert_eq!(err.col, expected_col);
    assert!(
        err.message.contains("template error: boom"),
        "got {:?}",
        err.message
    );
}

// ─── NativeBinder ────────────────────────────────────────────────────────

#[test]
fn native_src_resolves_without_source() {
    let layout = r#"<statusline><widget src="scanline.context_bar"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let values = ScanlineValues::default();
    let mut binder = NativeBinder { values: &values };
    let bound = bind(&mut root, &mut binder).unwrap();

    assert_eq!(bound.widgets.len(), 1);
    assert_eq!(bound.widgets[0].kind, WidgetKind::Native);
    assert_eq!(bound.widgets[0].origin, Origin::Fallback);
    assert!(bound.misses.is_empty());
    assert_eq!(root.children[0].slot, Some(0));
    assert!(!root.children[0].collapsed);
}

// ─── CombBinder shape resolution ─────────────────────────────────────────

fn empty_templates() -> TemplateEngine {
    TemplateEngine::new(Vec::new(), HashMap::new())
}

#[test]
fn plugin_string_value_is_renderable() {
    let values = ScanlineValues::default();
    let mut source = MapSource::with("chronoclaude", json!({"value": "\u{1b}[35mhi\u{1b}[0m"}));
    let templates = empty_templates();
    let mut plugin_names = HashSet::new();
    plugin_names.insert("chronoclaude".to_string());
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names,
    };

    match binder.resolve("chronoclaude.value") {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Renderable);
            assert_eq!(w.origin, Origin::Plugin);
        }
        Resolution::Miss { .. } => panic!("expected a hit"),
    }
}

#[test]
fn non_plugin_string_value_is_template() {
    let values = ScanlineValues::default();
    let mut source = MapSource::with("virtualp", json!({"label": "hello world"}));
    let templates = empty_templates();
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };

    match binder.resolve("virtualp.label") {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Template);
            assert_eq!(w.origin, Origin::Comb);
        }
        Resolution::Miss { .. } => panic!("expected a hit"),
    }
}

#[test]
fn object_kind_template_and_min_width_default() {
    let values = ScanlineValues::default();
    let mut source = MapSource::with(
        "p",
        json!({"widgets": {"clock": {"kind": "template", "text": "14:22", "min_width": 5}}}),
    );
    let templates = empty_templates();
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };

    match binder.resolve("p.widgets.clock") {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Template);
            assert_eq!(w.min_width, Some(5));
        }
        Resolution::Miss { .. } => panic!("expected a hit"),
    }
}

#[test]
fn object_without_kind_is_miss_and_collapses() {
    let values = ScanlineValues::default();
    let mut source = MapSource::with("p", json!({"widgets": {"clock": {"text": "14:22"}}}));
    let templates = empty_templates();
    let layout = r#"<statusline><widget src="p.widgets.clock"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };

    let bound = bind(&mut root, &mut binder).unwrap();
    assert!(bound.widgets.is_empty());
    assert_eq!(bound.misses.len(), 1);
    assert!(root.children[0].collapsed);
}

/// `resolve_value`'s decision table (spec §6 "Binding" — see `bind.rs`),
/// exercised through `CombBinder::resolve` end to end: which JSON shapes
/// hit vs. miss, and which kind a hit resolves to.
#[test]
fn resolve_value_decision_table() {
    struct Case {
        name: &'static str,
        provider: &'static str,
        plugin: bool,
        value: serde_json::Value,
        expect: Option<WidgetKind>,
    }

    let cases = vec![
        Case {
            name: "plugin object kind:renderable with fragment is a hit (exercises parse_fragment)",
            provider: "chronoclaude",
            plugin: true,
            value: json!({"kind": "renderable", "fragment": "\u{1b}[35mhi\u{1b}[0m"}),
            expect: Some(WidgetKind::Renderable),
        },
        Case {
            name: "renderable missing fragment is a miss",
            provider: "chronoclaude",
            plugin: true,
            value: json!({"kind": "renderable"}),
            expect: None,
        },
        Case {
            name: "template missing text is a miss",
            provider: "chronoclaude",
            plugin: true,
            value: json!({"kind": "template"}),
            expect: None,
        },
        Case {
            name: "unrecognised kind is a miss",
            provider: "chronoclaude",
            plugin: true,
            value: json!({"kind": "bogus", "text": "hi"}),
            expect: None,
        },
        Case {
            name: "number is a template of its JSON text",
            provider: "p",
            plugin: false,
            value: json!(42),
            expect: Some(WidgetKind::Template),
        },
        Case {
            name: "bool is a template of its JSON text",
            provider: "p",
            plugin: false,
            value: json!(true),
            expect: Some(WidgetKind::Template),
        },
        Case {
            name: "null is a miss",
            provider: "p",
            plugin: false,
            value: json!(null),
            expect: None,
        },
        Case {
            name: "array is a miss",
            provider: "p",
            plugin: false,
            value: json!([1, 2]),
            expect: None,
        },
    ];

    for case in cases {
        let values = ScanlineValues::default();
        let mut source = MapSource::with(case.provider, json!({"field": case.value}));
        let templates = empty_templates();
        let mut plugin_names = HashSet::new();
        if case.plugin {
            plugin_names.insert(case.provider.to_string());
        }
        let mut binder = CombBinder {
            values: &values,
            local: json!({}),
            source: &mut source,
            templates: &templates,
            auto: Vec::new(),
            plugin_names,
        };

        let src = format!("{}.field", case.provider);
        match binder.resolve(&src) {
            Resolution::Found(w) => {
                assert_eq!(
                    Some(w.kind),
                    case.expect,
                    "case {:?}: unexpected kind",
                    case.name
                );
            }
            Resolution::Miss { .. } => {
                assert_eq!(None, case.expect, "case {:?}: expected a hit", case.name);
            }
        }
    }
}

#[test]
fn collapsed_plugin_miss_carries_plugin_origin() {
    let values = ScanlineValues::default();
    let mut source = MapSource::default();
    let templates = empty_templates();
    let mut plugin_names = HashSet::new();
    plugin_names.insert("chronoclaude".to_string());
    let layout = r#"<statusline><widget src="chronoclaude.widgets.missing"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names,
    };

    let bound = bind(&mut root, &mut binder).unwrap();
    assert_eq!(bound.misses.len(), 1);
    let (idx, src, origin, fetch) = &bound.misses[0];
    assert_eq!(*idx, 1, "statusline is 0, its widget child is 1");
    assert_eq!(src, "chronoclaude.widgets.missing");
    assert_eq!(*origin, Origin::Plugin);
    assert_eq!(*fetch, Fetch::Miss);
}

// ─── end to end ──────────────────────────────────────────────────────────

const SPEC_LAYOUT: &str = r#"
<statusline>
  <row style="height: 2">
    <widget id="context" src="scanline.context_bar"/>
    <widget id="rate-limits" src="scanline.rate_5h"/>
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

fn find_by_id(tree: &StyledTree, id: &str) -> usize {
    tree.nodes
        .iter()
        .position(|n| n.node.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no node with id {id:?}"))
}

/// The styled tree for `SPEC_LAYOUT`/`SPEC_STYLE` at `width`, bound through
/// a fresh `CombBinder` against `source` — used to inspect `display`
/// directly, since a widget's own painted content (a real
/// `scanline.api_status` with empty values) isn't reliably greppable from
/// the final ANSI text the way a plugin's literal text is.
fn styled_tree_for(
    values: &ScanlineValues,
    source: &mut dyn Source,
    templates: &TemplateEngine,
    auto: Vec<(String, String)>,
    plugin_names: HashSet<String>,
    width: usize,
) -> StyledTree {
    let mut root = parse_layout(SPEC_LAYOUT).unwrap();
    let sheet = parse_stylesheet(SPEC_STYLE).unwrap();
    let mut binder = CombBinder {
        values,
        local: json!({}),
        source,
        templates,
        auto,
        plugin_names,
    };
    bind(&mut root, &mut binder).unwrap();
    let mut widths = HashMap::new();
    widths.insert(0, width);
    compute(&root, &sheet, &[], &widths).unwrap().tree
}

#[test]
fn render_end_to_end_with_map_source() {
    let values = ScanlineValues::default();
    let mut source = MapSource::with(
        "chronoclaude",
        json!({"widgets": {"clock": {"kind": "template", "min_width": 5, "text": "14:22"}}}),
    );
    let templates = empty_templates();
    let mut plugin_names = HashSet::new();
    plugin_names.insert("chronoclaude".to_string());
    let auto = vec![(
        "clock".to_string(),
        "chronoclaude.widgets.clock".to_string(),
    )];

    // Width 160: above both breakpoints, so #status and the auto-placed
    // clock widget are both visible.
    let tree160 = styled_tree_for(
        &values,
        &mut source,
        &templates,
        auto.clone(),
        plugin_names.clone(),
        160,
    );
    let status_idx = find_by_id(&tree160, "status");
    assert_ne!(tree160.nodes[status_idx].layout.display, Display::None);

    // Width 90: below #status's breakpoint (max-width: 100), above the
    // plugin group's (max-width: 80) — #status collapses, the clock stays.
    let tree90 = styled_tree_for(
        &values,
        &mut source,
        &templates,
        auto.clone(),
        plugin_names.clone(),
        90,
    );
    let status_idx90 = find_by_id(&tree90, "status");
    assert_eq!(tree90.nodes[status_idx90].layout.display, Display::None);

    // The clock's actual rendered text appears in the final rows.
    let mut binder = CombBinder {
        values: &values,
        local: json!({}),
        source: &mut source,
        templates: &templates,
        auto,
        plugin_names,
    };
    let mut input = RenderInput {
        layout_src: SPEC_LAYOUT,
        style_src: SPEC_STYLE,
        defaults: &[],
        width: 160,
        binder: &mut binder,
    };
    let out = render(&mut input).unwrap();
    assert!(
        out.rows.iter().any(|r| r.contains("14:22")),
        "expected the clock widget's text in the rendered rows: {:?}",
        out.rows
    );
}
