// Task 6: bind.rs — resolve every source before the cascade.

use std::collections::{HashMap, HashSet};

use serde_json::json;

use claude_scanline::bind::{
    Binder, CombBinder, DeferredOutcome, NativeBinder, Origin, Resolution, WidgetKind, bind,
};
use claude_scanline::collect;
use claude_scanline::color::Rgb;
use claude_scanline::comb::{Fetch, MapSource, Source};
use claude_scanline::config::AppConfig;
use claude_scanline::markup::{MarkupError, NodeKind, parse_layout};
use claude_scanline::materialise;
use claude_scanline::render::{RenderInput, render};
use claude_scanline::style::cascade::{StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::style::value::Display;
use claude_scanline::template::TemplateEngine;
use claude_scanline::values::ScanlineValues;
use claude_scanline::widgets::{Avail, Size2};

/// A `Binder` for the widgets-auto/text-template tests: `resolve` always
/// misses (those tests only care about tree shape, not resolution), `auto`
/// is configurable, and `render_text` returns a fixed `Result`.
struct StubBinder {
    auto: Vec<(String, String)>,
    render_result: Result<String, String>,
}

impl Binder for StubBinder {
    fn resolve(&mut self, _src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        Ok(Resolution::Miss {
            origin: Origin::Comb,
            fetch: Fetch::Unavailable,
        })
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

    match binder.resolve("chronoclaude.value", 1, 1).unwrap() {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Renderable);
            assert_eq!(w.origin, Origin::Plugin);
        }
        _ => panic!("expected a hit"),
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

    match binder.resolve("virtualp.label", 1, 1).unwrap() {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Template);
            assert_eq!(w.origin, Origin::Comb);
        }
        _ => panic!("expected a hit"),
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

    match binder.resolve("p.widgets.clock", 1, 1).unwrap() {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Template);
            assert_eq!(w.min_width, Some(5));
        }
        _ => panic!("expected a hit"),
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
        match binder.resolve(&src, 1, 1).unwrap() {
            Resolution::Found(w) => {
                assert_eq!(
                    Some(w.kind),
                    case.expect,
                    "case {:?}: unexpected kind",
                    case.name
                );
            }
            _ => {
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

// ─── Task 9: virtual-field-first resolution ──────────────────────────────

/// A `TemplateEngine` reading `dir` as beachcomber's config directory —
/// `config.toml` + `conf.d/*.toml`, with provenance, exactly as `main.rs`
/// builds it from the real config dir.
/// Values with a branch set, for the two carve-out tests below. They need the
/// generated `scanline.git_branch` default to actually reach its `exec()` so
/// that a bogus exe path makes it FAIL — and since Task 10 that default
/// reproduces `git::bottom_runs`'s early return, so with no branch and no
/// worktree it renders nothing at all and never spawns anything.
fn values_with_branch() -> ScanlineValues {
    ScanlineValues {
        git: claude_scanline::values::GitValues {
            branch: Some("main".to_string()),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn engine_for(dir: &std::path::Path) -> TemplateEngine {
    TemplateEngine::from_config(
        claude_scanline::comb_config::user_virtual_fields_in_sourced(dir),
        HashMap::new(),
        Some(materialise::generated_path_in(dir)),
    )
}

fn comb_binder<'a>(
    values: &'a ScanlineValues,
    source: &'a mut dyn Source,
    templates: &'a TemplateEngine,
) -> CombBinder<'a> {
    CombBinder {
        values,
        local: json!({}),
        source,
        templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    }
}

/// Renders `layout` at `width` through a `CombBinder` over `source`.
fn render_with(
    values: &ScanlineValues,
    source: &mut dyn Source,
    templates: &TemplateEngine,
    local: serde_json::Value,
    layout: &str,
    width: usize,
) -> claude_scanline::render::RenderOutput {
    let mut binder = CombBinder {
        values,
        local,
        source,
        templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };
    let mut input = RenderInput {
        layout_src: layout,
        style_src: "",
        defaults: &[],
        width,
        binder: &mut binder,
    };
    render(&mut input).expect("render")
}

#[test]
fn virtual_field_overrides_a_native_as_a_coloured_renderable() {
    let dir = tempfile::TempDir::new().unwrap();
    // `\\x1b` in this raw string reaches TOML as `\\x1b`, which unescapes to
    // the jinja escape `\x1b` — no literal control byte in the config file.
    std::fs::write(
        dir.path().join("config.toml"),
        r#"[providers.scanline.virtual]
git_branch = "{{ '\\x1b[38;2;255;0;0mRED' }}"
"#,
    )
    .unwrap();

    let values = ScanlineValues::default();
    let mut source = MapSource::default();
    let templates = engine_for(dir.path());

    let mut binder = comb_binder(&values, &mut source, &templates);
    match binder.resolve("scanline.git_branch", 1, 1).unwrap() {
        Resolution::Found(w) => assert_eq!(w.kind, WidgetKind::Renderable),
        _ => panic!("a virtual field must win over the native"),
    }

    let out = render_with(
        &values,
        &mut source,
        &templates,
        json!({}),
        r#"<statusline><widget id="b" src="scanline.git_branch"/></statusline>"#,
        40,
    );
    let red = (0..out.grid.width())
        .filter_map(|x| out.grid.get(x, 0))
        .any(|c| c.ch == 'R' && c.style.fg == Some(Rgb(255, 0, 0)));
    assert!(red, "the fragment's SGR colour must land in the cells");
}

#[test]
fn broken_user_override_aborts_with_a_positioned_error() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "[providers.scanline.virtual]\ngit_branch = \"{{ x + }}\"\n",
    )
    .unwrap();

    let layout = "<statusline>\n  <widget id=\"b\" src=\"scanline.git_branch\"/>\n</statusline>";
    let mut root = parse_layout(layout).unwrap();
    let expected_line = root.children[0].line;
    let expected_col = root.children[0].col;

    let values = ScanlineValues::default();
    let mut source = MapSource::default();
    let templates = engine_for(dir.path());
    let mut binder = comb_binder(&values, &mut source, &templates);

    let err = match bind(&mut root, &mut binder) {
        Ok(_) => panic!("a broken override must be loud"),
        Err(e) => e,
    };
    assert_eq!(err.line, expected_line);
    assert_eq!(err.col, expected_col);
    assert!(
        err.message.contains("scanline.git_branch"),
        "the error should name the src, got {:?}",
        err.message
    );
}

#[test]
fn generated_default_that_fails_to_evaluate_falls_through_to_the_native() {
    // The real generated file, written for an exe path that doesn't exist:
    // every expression's `exec()` fails to spawn. Provenance (the generated
    // filename) plus byte equality against `generated_virtual_stanza` is the
    // carve-out — the statusline must fall back to the native silently.
    let dir = tempfile::TempDir::new().unwrap();
    let conf_d = dir.path().join("conf.d");
    std::fs::create_dir_all(&conf_d).unwrap();
    let bogus = std::path::PathBuf::from("/nonexistent/claude-scanline-bogus");
    let content = materialise::generate(
        &[],
        &HashMap::new(),
        &std::collections::BTreeSet::new(),
        &bogus,
        &std::collections::BTreeSet::new(),
    );
    std::fs::write(conf_d.join("10-scanline.toml"), content).unwrap();

    let values = values_with_branch();
    let local = collect::put_payload(&values, "", &AppConfig::default());
    let mut source = MapSource::default();
    let templates = engine_for(dir.path()).with_exe(bogus);

    // EVERY generated default references `widget.width` (the generated-default
    // contract — see `materialise`'s module doc), so `resolve` answers
    // `Deferred` for all of them and the carve-out is exercised at
    // `resolve_deferred`, not at bind time. `resolve`'s own bind-time
    // carve-out branch is still live for a user-authored virtual field that
    // does not reference the width; `broken_user_override_aborts_with_a_
    // positioned_error` covers that path.
    let mut binder = CombBinder {
        values: &values,
        local: local.clone(),
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };
    match binder.resolve("scanline.git_branch", 1, 1).unwrap() {
        Resolution::Deferred {
            provider, field, ..
        } => {
            assert_eq!(
                (provider.as_str(), field.as_str()),
                ("scanline", "git_branch")
            );
        }
        _ => panic!("every generated default must defer on widget.width"),
    }
    match binder
        .resolve_deferred("scanline", "git_branch", 40, 1, 1)
        .unwrap()
    {
        DeferredOutcome::Fallback(Some(_)) => {}
        DeferredOutcome::Fallback(None) => {
            panic!("the carve-out fired but handed back no native to fall back to")
        }
        DeferredOutcome::Evaluated(_) => {
            panic!("a bogus exe cannot have evaluated — the carve-out did not fire")
        }
    }

    // And the whole statusline still renders, natives included.
    let out = render_with(
        &values,
        &mut source,
        &templates,
        local.clone(),
        r#"<statusline><widget id="b" src="scanline.git_branch"/></statusline>"#,
        40,
    );
    assert_eq!(out.rows.len(), 1);

    // The other half of the carve-out, and the proof the definition above is
    // really being found and evaluated rather than silently absent: pin a
    // *different* exe, so the same generated file no longer byte-equals what
    // this binary would generate, and the identical failure becomes loud.
    let mismatched =
        engine_for(dir.path()).with_exe(std::path::PathBuf::from("/nonexistent/other"));
    let mut binder = CombBinder {
        values: &values,
        local,
        source: &mut source,
        templates: &mismatched,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };
    assert!(
        binder
            .resolve_deferred("scanline", "git_branch", 40, 1, 1)
            .is_err(),
        "an expression that doesn't byte-equal the generated stanza is an edit, and loud"
    );
}

#[test]
fn user_authored_copy_of_a_generated_default_is_loud() {
    // Byte-identical to the generated stanza, but layered from the user's
    // own config.toml: provenance makes it user-authored, so it fails loud.
    // Asserted at `resolve_deferred` because every generated default now
    // references `widget.width` — see the sibling test above.
    let dir = tempfile::TempDir::new().unwrap();
    let bogus = std::path::PathBuf::from("/nonexistent/claude-scanline-bogus");
    let expr = materialise::generated_virtual_stanza("scanline", "git_branch", &bogus).unwrap();
    let mut table = toml::value::Table::new();
    let mut virt = toml::value::Table::new();
    virt.insert("git_branch".to_string(), toml::Value::String(expr));
    let mut scanline = toml::value::Table::new();
    scanline.insert("virtual".to_string(), toml::Value::Table(virt));
    let mut providers = toml::value::Table::new();
    providers.insert("scanline".to_string(), toml::Value::Table(scanline));
    table.insert("providers".to_string(), toml::Value::Table(providers));
    std::fs::write(
        dir.path().join("config.toml"),
        toml::to_string(&toml::Value::Table(table)).unwrap(),
    )
    .unwrap();

    let values = values_with_branch();
    let local = collect::put_payload(&values, "", &AppConfig::default());
    let mut source = MapSource::default();
    let templates = engine_for(dir.path()).with_exe(bogus);
    let mut binder = CombBinder {
        values: &values,
        local,
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };
    assert!(
        binder
            .resolve_deferred("scanline", "git_branch", 40, 3, 5)
            .is_err(),
        "a user-file copy of the generated default is an override like any other"
    );
}

#[test]
fn width_referencing_virtual_field_defers_and_receives_the_solved_width() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "[providers.scanline.virtual]\ngit_branch = \"{{ '<' ~ widget.width ~ '>' }}\"\n",
    )
    .unwrap();

    let values = ScanlineValues::default();
    let mut source = MapSource::default();
    let templates = engine_for(dir.path());

    // Bind alone reports the node as deferred, with no widget resolved yet.
    let layout =
        r#"<statusline><widget id="b" src="scanline.git_branch" style="width: 12"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    {
        let mut binder = comb_binder(&values, &mut source, &templates);
        let bound = bind(&mut root, &mut binder).unwrap();
        assert_eq!(bound.deferred.len(), 1);
        assert_eq!(
            bound.deferred[0],
            (1, "scanline".to_string(), "git_branch".to_string())
        );
    }

    // The full pipeline evaluates it after the solve, at the solved width.
    let out = render_with(&values, &mut source, &templates, json!({}), layout, 40);
    assert!(
        out.rows[0].contains("<12>"),
        "expected the solved content width, got {:?}",
        out.rows
    );
}

#[test]
fn scanline_namespace_is_never_read_back_from_the_comb_ladder() {
    // scanline puts its own values into comb, so a `get` for a `scanline.*`
    // src reads that payload straight back. `vim_mode` is a top-level
    // `Option<String>`, so the ladder's `Value::String` arm would resolve it
    // as a plain `template` widget — silently replacing the native's bold,
    // 2-row, OVERAGE-bearing paint with the bare mode word.
    let values = ScanlineValues {
        vim_mode: Some("INSERT".to_string()),
        ..Default::default()
    };
    let local = collect::put_payload(&values, "", &AppConfig::default());
    let mut source = MapSource::with("scanline", local.clone());
    let templates = empty_templates();
    let mut binder = CombBinder {
        values: &values,
        local,
        source: &mut source,
        templates: &templates,
        auto: Vec::new(),
        plugin_names: HashSet::new(),
    };

    // Sanity: the payload really does answer that key, so this test would
    // pass vacuously if the exclusion were removed and the ladder missed.
    assert_eq!(
        binder.source.get("scanline.vim_mode").0,
        Some(json!("INSERT"))
    );

    match binder.resolve("scanline.vim_mode", 1, 1).unwrap() {
        Resolution::Found(w) => {
            assert_eq!(w.kind, WidgetKind::Native, "the native must win");
            assert_eq!(
                w.widget.measure(Avail {
                    width: None,
                    height: None
                }),
                Size2 { w: 6, h: 2 },
                "and it must be the real VimModeWidget — 2 rows, not a 1-row template"
            );
        }
        _ => panic!("expected the native"),
    }

    // A `scanline.*` src with payload data but no native collapses rather
    // than becoming a template of its own JSON text.
    match binder.resolve("scanline.now", 1, 1).unwrap() {
        Resolution::Miss { .. } => {}
        _ => panic!("scanline.* has no comb-data ladder at all"),
    }
}

#[test]
fn deferred_generated_default_falls_back_to_the_native_in_its_reserved_rect() {
    // The width-deferred half of the carve-out: bind reserves the rect with
    // a placeholder, the post-solve evaluation fails (bogus exe), and the
    // native must be inserted into that rect and paint there.
    let dir = tempfile::TempDir::new().unwrap();
    let conf_d = dir.path().join("conf.d");
    std::fs::create_dir_all(&conf_d).unwrap();
    let bogus = std::path::PathBuf::from("/nonexistent/claude-scanline-bogus");
    let content = materialise::generate(
        &[],
        &HashMap::new(),
        &std::collections::BTreeSet::new(),
        &bogus,
        &std::collections::BTreeSet::new(),
    );
    std::fs::write(conf_d.join("10-scanline.toml"), content).unwrap();

    let values = ScanlineValues::default();
    let local = collect::put_payload(&values, "", &AppConfig::default());
    let mut source = MapSource::default();
    let templates = engine_for(dir.path()).with_exe(bogus);

    // `scanline.context_bar` is width-deferred, so this exercises
    // `resolve_deferred`'s carve-out, not `resolve`'s.
    {
        let mut binder = comb_binder(&values, &mut source, &templates);
        let mut root =
            parse_layout(r#"<statusline><widget id="c" src="scanline.context_bar"/></statusline>"#)
                .unwrap();
        let bound = bind(&mut root, &mut binder).unwrap();
        assert_eq!(bound.deferred.len(), 1, "context_bar refs widget.width");
    }

    let out = render_with(
        &values,
        &mut source,
        &templates,
        local,
        r#"<statusline><widget id="c" src="scanline.context_bar" style="width: 20"/></statusline>"#,
        40,
    );
    // `paint_context_bar` writes its "0% " label right-aligned to the bar's
    // own right edge (operator decision 2026-09-02). The placeholder paints
    // nothing at all, so seeing it proves the native landed in the
    // already-reserved rect.
    let painted: String = (0..20)
        .filter_map(|x| out.grid.get(x, 0))
        .map(|c| c.ch)
        .collect();
    assert!(
        painted.ends_with("0% "),
        "expected the native context bar's label in its reserved rect, got {painted:?}"
    );
}

#[test]
fn multi_segment_src_skips_the_virtual_field_step() {
    // Beachcomber virtual fields are strictly `(provider, field)` pairs, so
    // a Complex plugin's per-key src has no expressible virtual name.
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "[providers.p.virtual]\nwidgets = \"{{ 'never' }}\"\n",
    )
    .unwrap();

    let values = ScanlineValues::default();
    let mut source = MapSource::with("p", json!({"widgets": {"clock": "12:00"}}));
    let templates = engine_for(dir.path());
    let mut binder = comb_binder(&values, &mut source, &templates);
    match binder.resolve("p.widgets.clock", 1, 1).unwrap() {
        Resolution::Found(w) => assert_eq!(w.kind, WidgetKind::Template),
        _ => panic!("expected the comb-data ladder to answer"),
    }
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
