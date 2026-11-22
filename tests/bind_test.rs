// Task 6: bind.rs — resolve every source before the cascade.

mod support;

use std::collections::HashMap;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};

use claude_scanline::bind::{
    Binder, CombBinder, DeferredOutcome, NativeBinder, Origin, Resolution, WidgetKind, bind,
};
use claude_scanline::collect;
use claude_scanline::color::Rgb;
use claude_scanline::comb::{self, Lookup, MapDaemon, Memo, NoDaemon};
use claude_scanline::config::ColorConfig;
use claude_scanline::markup::{MarkupError, parse_layout};
use claude_scanline::render::{RenderInput, RenderOutput, render};
use claude_scanline::style::cascade::{StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::style::value::Display;
use claude_scanline::template::Templates;
use claude_scanline::values::ScanlineValues;
use claude_scanline::widgets::{Avail, Size2};
use libbeachcomber::CombError;
use libbeachcomber::resolve::{Fetch, FetchError, Got};

/// A `Binder` for the `<text>`-template tests: `resolve` always misses
/// (those tests only care about tree shape, not resolution), and
/// `render_text` returns a fixed `Result`.
struct StubBinder {
    render_result: Result<String, String>,
}

impl Binder for StubBinder {
    fn resolve(&mut self, _src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        Ok(Resolution::Miss {
            origin: Origin::Comb,
            lookup: Lookup::Unavailable,
        })
    }

    fn render_text(&mut self, _template: &str) -> Result<String, String> {
        self.render_result.clone()
    }
}

// ─── <text> templates ────────────────────────────────────────────────────

#[test]
fn text_template_rendered_in_place() {
    let layout = "<statusline><text>{{ foo }}</text></statusline>";
    let mut root = parse_layout(layout).unwrap();
    let mut binder = StubBinder {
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

// ─── CombBinder: a provider's data ───────────────────────────────────────

/// The directory every read addresses in these tests: a real one, since a
/// template's `exec()` runs there.
const PATH: &str = "/tmp";

/// `f` with a `CombBinder` over `daemon`, `values` and the put `payload`.
fn with_payload<R>(
    daemon: impl Fetch,
    values: &ScanlineValues,
    payload: &Value,
    f: impl FnOnce(&mut CombBinder<'_, '_>) -> R,
) -> R {
    let mut comb = Memo::new(daemon);
    let mut templates = Templates::new(
        &mut comb,
        payload,
        PATH,
        HashMap::new(),
        UNIX_EPOCH + Duration::from_secs(values.now),
        comb::EXEC,
    );
    let mut binder = CombBinder {
        values,
        templates: &mut templates,
    };
    f(&mut binder)
}

/// [`with_payload`] with `values`' own put.
fn with_binder<R>(
    daemon: impl Fetch,
    values: &ScanlineValues,
    f: impl FnOnce(&mut CombBinder<'_, '_>) -> R,
) -> R {
    with_payload(daemon, values, &collect::put_payload(values, ""), f)
}

/// `layout` rendered at `width` through a `CombBinder` over `daemon`.
fn render_with(
    daemon: impl Fetch,
    values: &ScanlineValues,
    layout: &str,
    style: &str,
    width: usize,
) -> RenderOutput {
    with_binder(daemon, values, |binder| {
        render(&mut RenderInput {
            layout_src: layout,
            style_src: style,
            defaults: &[],
            width,
            binder,
        })
        .expect("render")
    })
}

/// A daemon holding one template for `provider`.
fn templated(provider: &str, tree: Value) -> MapDaemon {
    let mut daemon = MapDaemon::default();
    daemon.templates.insert(provider.into(), tree);
    daemon
}

#[test]
fn string_value_is_template() {
    // A bare string from any provider is a `template` (sanitized, uncoloured
    // text); a provider that wants a coloured widget gives it a template.
    let values = ScanlineValues::default();
    let daemon = MapDaemon::with("virtualp", json!({"label": "hello world"}));
    with_binder(daemon, &values, |binder| {
        match binder.resolve("virtualp.label", 1, 1).unwrap() {
            Resolution::Found(w) => {
                assert_eq!(w.kind, WidgetKind::Template);
                assert_eq!(w.origin, Origin::Comb);
            }
            _ => panic!("expected a hit"),
        }
    });
}

#[test]
fn object_kind_template_and_min_width_default() {
    let values = ScanlineValues::default();
    let daemon = MapDaemon::with(
        "p",
        json!({"widgets": {"clock": {"kind": "template", "text": "14:22", "min_width": 5}}}),
    );
    with_binder(daemon, &values, |binder| {
        match binder.resolve("p.widgets.clock", 1, 1).unwrap() {
            Resolution::Found(w) => {
                assert_eq!(w.kind, WidgetKind::Template);
                assert_eq!(w.min_width, Some(5));
            }
            _ => panic!("expected a hit"),
        }
    });
}

#[test]
fn object_without_kind_is_miss_and_collapses() {
    let values = ScanlineValues::default();
    let daemon = MapDaemon::with("p", json!({"widgets": {"clock": {"text": "14:22"}}}));
    let layout = r#"<statusline><widget src="p.widgets.clock"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let bound = with_binder(daemon, &values, |binder| bind(&mut root, binder).unwrap());
    assert!(bound.widgets.is_empty());
    assert_eq!(bound.misses.len(), 1);
    assert!(root.children[0].collapsed);
    let (_, _, origin, _) = &bound.misses[0];
    assert_eq!(*origin, Origin::Comb);
}

/// `resolve_value`'s decision table (spec §6 "Binding" — see `bind.rs`),
/// exercised through `CombBinder::resolve` end to end: which JSON shapes
/// hit vs. miss, and which kind a hit resolves to.
#[test]
fn resolve_value_decision_table() {
    struct Case {
        name: &'static str,
        provider: &'static str,
        value: serde_json::Value,
        expect: Option<WidgetKind>,
    }

    let cases = vec![
        Case {
            name: "object kind:renderable with fragment is a hit (exercises parse_fragment)",
            provider: "chronoclaude",
            value: json!({"kind": "renderable", "fragment": "\u{1b}[35mhi\u{1b}[0m"}),
            expect: Some(WidgetKind::Renderable),
        },
        Case {
            name: "renderable missing fragment is a miss",
            provider: "chronoclaude",
            value: json!({"kind": "renderable"}),
            expect: None,
        },
        Case {
            name: "template missing text is a miss",
            provider: "chronoclaude",
            value: json!({"kind": "template"}),
            expect: None,
        },
        Case {
            name: "unrecognised kind is a miss",
            provider: "chronoclaude",
            value: json!({"kind": "bogus", "text": "hi"}),
            expect: None,
        },
        Case {
            name: "number is a template of its JSON text",
            provider: "p",
            value: json!(42),
            expect: Some(WidgetKind::Template),
        },
        Case {
            name: "bool is a template of its JSON text",
            provider: "p",
            value: json!(true),
            expect: Some(WidgetKind::Template),
        },
        Case {
            name: "null is a miss",
            provider: "p",
            value: json!(null),
            expect: None,
        },
        Case {
            name: "array is a miss",
            provider: "p",
            value: json!([1, 2]),
            expect: None,
        },
    ];

    for case in cases {
        let values = ScanlineValues::default();
        let daemon = MapDaemon::with(case.provider, json!({"field": case.value}));
        let src = format!("{}.field", case.provider);
        with_binder(daemon, &values, |binder| {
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
        });
    }
}

// ─── CombBinder: a template ──────────────────────────────────────────────

/// Values with a branch set, so a git widget's native and template both
/// have something to draw.
fn values_with_branch() -> ScanlineValues {
    ScanlineValues {
        git: claude_scanline::values::GitValues {
            branch: Some("main".to_string()),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The generated drop-in's templates, with comb's `git` holding `main`.
fn drop_in_with_branch() -> MapDaemon {
    let mut daemon = support::drop_in_daemon();
    daemon.data.insert(
        "git".into(),
        json!({"branch": "main", "ahead": 0, "behind": 0, "dirty": false}),
    );
    daemon
}

/// A daemon whose session answers the template facets and then fails: what
/// a render sees when the daemon goes away after reading the drop-in.
struct FacetsThenDown(MapDaemon);

impl Fetch for FacetsThenDown {
    fn get(
        &mut self,
        key: &str,
        path: Option<&str>,
        force: bool,
        wait: libbeachcomber::Wait,
    ) -> Result<Option<Got>, FetchError> {
        if key.contains(':') {
            self.0.get(key, path, force, wait)
        } else {
            Err(FetchError::Transport(CombError::Timeout))
        }
    }
    fn memo(&mut self, _: &libbeachcomber::resolve::MemoWrite) -> Result<(), FetchError> {
        Ok(())
    }
}

fn expect_fallback(outcome: DeferredOutcome) -> Box<dyn claude_scanline::widgets::Widget> {
    match outcome {
        DeferredOutcome::Fallback(Some(native)) => native,
        DeferredOutcome::Fallback(None) => {
            panic!("the fallback fired but handed back no native to fall back to")
        }
        DeferredOutcome::Evaluated(_) => panic!("the template drew; the fallback did not fire"),
    }
}

#[test]
fn a_template_overrides_the_native_as_a_coloured_renderable() {
    // A later drop-in's `[client.providers.scanline] template.git_branch`.
    let daemon = templated(
        "scanline",
        json!({"git_branch": r"{{ '\x1b[38;2;255;0;0mRED' }}"}),
    );
    let values = ScanlineValues::default();
    let out = render_with(
        daemon,
        &values,
        r#"<statusline><widget id="b" src="scanline.git_branch"/></statusline>"#,
        "",
        40,
    );
    let red = (0..out.grid.width())
        .filter_map(|x| out.grid.get(x, 0))
        .any(|c| c.ch == 'R' && c.style.fg == Some(Rgb(255, 0, 0)));
    assert!(red, "the template's SGR colour must land in the cells");
}

#[test]
fn every_widget_with_a_template_defers() {
    let values = ScanlineValues::default();
    with_binder(support::drop_in_daemon(), &values, |binder| {
        for widget in claude_scanline::materialise::WIDGETS {
            let src = format!("scanline.{widget}");
            match binder.resolve(&src, 1, 1).unwrap() {
                Resolution::Deferred { src: deferred, .. } => assert_eq!(deferred, src),
                _ => panic!("{src} has a template and must defer"),
            }
        }
        // No template: the native.
        match binder.resolve("scanline.session_bar", 1, 1).unwrap() {
            Resolution::Found(w) => assert_eq!(w.kind, WidgetKind::Native),
            _ => panic!("session_bar is native only"),
        }
    });
}

#[test]
fn a_broken_template_falls_back_to_the_native() {
    // A template that does not compile warns and falls back; it never aborts
    // the render.
    let daemon = templated("scanline", json!({"git_branch": "{{ x + }}"}));
    let values = values_with_branch();
    with_binder(daemon, &values, |binder| {
        let native = expect_fallback(
            binder
                .resolve_deferred("scanline.git_branch", 40, 1, 1)
                .unwrap(),
        );
        let size = native.measure(Avail {
            width: None,
            height: None,
        });
        assert!(size.w > 0, "the native draws the branch it has in memory");
    });
    let daemon = templated("scanline", json!({"git_branch": "{{ x + }}"}));
    let out = render_with(
        daemon,
        &values,
        r#"<statusline><widget id="b" src="scanline.git_branch"/></statusline>"#,
        "",
        40,
    );
    assert!(out.rows[0].contains("main"), "got {:?}", out.rows);
}

#[test]
fn a_generated_template_that_fails_falls_back_to_the_native() {
    // A later drop-in sets a colour the colour filters refuse: `git_branch`'s
    // `| fg(th.purple)` raises, and the native draws instead.
    let mut daemon = drop_in_with_branch();
    daemon.templates["scanline"]["theme"]["purple"] = json!("not-a-colour");
    let values = values_with_branch();
    with_binder(daemon, &values, |binder| {
        expect_fallback(
            binder
                .resolve_deferred("scanline.git_branch", 40, 1, 1)
                .unwrap(),
        );
        // The other widgets are not caught up in it.
        assert!(matches!(
            binder.resolve_deferred("scanline.cwd", 40, 1, 1).unwrap(),
            DeferredOutcome::Evaluated(_)
        ));
    });
}

#[test]
fn a_daemon_gone_after_the_drop_in_falls_back_to_the_native_not_blank() {
    // The templates were read, then the session failed: `git_branch` cannot
    // read comb's `git`, and an outage must not draw as "no branch".
    let values = values_with_branch();
    with_binder(FacetsThenDown(drop_in_with_branch()), &values, |binder| {
        expect_fallback(
            binder
                .resolve_deferred("scanline.git_branch", 40, 1, 1)
                .unwrap(),
        );
    });
}

#[test]
fn no_daemon_at_all_draws_every_native() {
    let values = values_with_branch();
    with_binder(NoDaemon, &values, |binder| {
        for widget in claude_scanline::materialise::WIDGETS {
            match binder.resolve(&format!("scanline.{widget}"), 1, 1).unwrap() {
                Resolution::Found(w) => assert_eq!(w.kind, WidgetKind::Native, "{widget}"),
                _ => panic!("{widget}: with no templates read, the native draws"),
            }
        }
    });
}

#[test]
fn a_template_that_draws_nothing_shows_nothing() {
    // An override that renders blank means "show nothing here": never the
    // native it suppressed.
    let daemon = templated("scanline", json!({"git_branch": "{{ '' }}"}));
    let values = values_with_branch();
    let out = render_with(
        daemon,
        &values,
        r#"<statusline><widget id="b" src="scanline.git_branch" style="width: 12"/></statusline>"#,
        "",
        40,
    );
    assert!(!out.rows[0].contains("main"), "got {:?}", out.rows);
}

#[test]
fn a_template_reads_its_solved_width_as_scanline_width() {
    let daemon = templated(
        "scanline",
        json!({"git_branch": "{{ '<' ~ env.SCANLINE_WIDTH ~ '>' }}"}),
    );
    let values = ScanlineValues::default();
    let layout =
        r#"<statusline><widget id="b" src="scanline.git_branch" style="width: 12"/></statusline>"#;
    let mut root = parse_layout(layout).unwrap();
    let bound = with_binder(
        templated(
            "scanline",
            json!({"git_branch": "{{ '<' ~ env.SCANLINE_WIDTH ~ '>' }}"}),
        ),
        &values,
        |binder| bind(&mut root, binder).unwrap(),
    );
    assert_eq!(bound.deferred, [(1, "scanline.git_branch".to_string())]);

    let out = render_with(daemon, &values, layout, "", 40);
    assert!(
        out.rows[0].contains("<12>"),
        "expected the solved content width, got {:?}",
        out.rows
    );
}

/// A template with no native that never reads its width draws now, its own
/// content's size, as a provider's data would; one that names its width
/// defers, and draws at the width the solve gave it.
#[test]
fn a_template_with_no_native_is_content_sized_unless_it_reads_its_width() {
    let daemon = templated(
        "p",
        json!({"clock": "{{ '13:23' }}", "bar": "{{ '<' ~ env.SCANLINE_WIDTH ~ '>' }}"}),
    );
    let values = ScanlineValues::default();
    with_binder(daemon, &values, |binder| {
        match binder.resolve("p.clock", 1, 1).unwrap() {
            Resolution::Found(w) => {
                assert_eq!(w.kind, WidgetKind::Renderable);
                assert_eq!(
                    w.widget.measure(Avail {
                        width: Some(80),
                        height: None
                    }),
                    Size2 { w: 5, h: 1 },
                    "its own content's size"
                );
            }
            _ => panic!("drawn at bind time"),
        }
        assert!(matches!(
            binder.resolve("p.bar", 1, 1).unwrap(),
            Resolution::Deferred { .. }
        ));
    });
    let out = render_with(
        templated(
            "p",
            json!({"clock": "{{ '13:23' }}", "bar": "{{ '<' ~ env.SCANLINE_WIDTH ~ '>' }}"}),
        ),
        &values,
        r#"<statusline><row><widget id="c" src="p.clock"/><widget id="b" src="p.bar" style="width: 9"/></row></statusline>"#,
        "",
        40,
    );
    assert!(out.rows[0].starts_with("13:23<9>"), "got {:?}", out.rows);
}

#[test]
fn any_providers_template_draws_and_reads_its_node_once() {
    // chronoclaude's drop-in: `[client.providers.chronoclaude]
    // template.last_activity`. Bind's look for a template and the draw read
    // the node once between them.
    let daemon = templated("chronoclaude", json!({"last_activity": "{{ '3m ago' }}"}));
    let values = ScanlineValues::default();
    let mut comb = Memo::new(daemon);
    {
        let payload = collect::put_payload(&values, "");
        let mut templates = Templates::new(
            &mut comb,
            &payload,
            PATH,
            HashMap::new(),
            UNIX_EPOCH,
            comb::EXEC,
        );
        let mut binder = CombBinder {
            values: &values,
            templates: &mut templates,
        };
        let out = render(&mut RenderInput {
            layout_src: r#"<statusline><widget id="c" src="chronoclaude.last_activity"/></statusline>"#,
            style_src: "",
            defaults: &[],
            width: 40,
            binder: &mut binder,
        })
        .unwrap();
        assert!(out.rows[0].contains("3m ago"), "got {:?}", out.rows);
    }
    let reads: Vec<&String> = comb
        .inner()
        .gets
        .iter()
        .filter(|k| k.starts_with("chronoclaude"))
        .collect();
    assert_eq!(reads, ["chronoclaude.last_activity"]);
}

#[test]
fn a_widget_template_may_exec() {
    let daemon = templated("p", json!({"w": "{{ _.exec(['printf', 'ran']) }}"}));
    let out = render_with(
        daemon,
        &ScanlineValues::default(),
        r#"<statusline><widget id="w" src="p.w"/></statusline>"#,
        "",
        40,
    );
    assert!(out.rows[0].contains("ran"), "got {:?}", out.rows);
}

#[test]
fn scanline_namespace_is_never_read_back_as_data() {
    // scanline puts its own values into comb, so a `scanline.*` src's data is
    // scanline's own payload. `vim_mode` is a top-level string there; read
    // back as data it would replace the native's bold, 2-row,
    // OVERAGE-bearing paint with the bare mode word.
    let values = ScanlineValues {
        vim_mode: Some("INSERT".to_string()),
        ..Default::default()
    };
    with_binder(MapDaemon::default(), &values, |binder| {
        // The payload really does hold the key, so this would pass
        // vacuously if the exclusion went and the read missed.
        let node = binder.templates.node("scanline.vim_mode").unwrap().unwrap();
        assert_eq!(node.data, Some(json!("INSERT")));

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
        // than becoming a template of its own text.
        match binder.resolve("scanline.stdin", 1, 1).unwrap() {
            Resolution::Miss { .. } => {}
            _ => panic!("scanline.* is never drawn from its data"),
        }
    });
}

#[test]
fn a_deferred_generated_template_paints_in_its_reserved_rect() {
    // Bind reserves the rect with a placeholder (which paints nothing), and
    // the post-solve pass replaces it with what the template draws there.
    let out = render_with(
        support::drop_in_daemon(),
        &ScanlineValues::default(),
        r#"<statusline><widget id="c" src="scanline.context_bar" style="width: 20"/></statusline>"#,
        "",
        40,
    );
    let painted: String = (0..20)
        .filter_map(|x| out.grid.get(x, 0))
        .map(|c| c.ch)
        .collect();
    assert!(
        painted.ends_with("0% "),
        "expected the context bar's label in its reserved rect, got {painted:?}"
    );
}

// ─── end to end ──────────────────────────────────────────────────────────

const SPEC_LAYOUT: &str = r#"
<statusline>
  <row style="height: 2">
    <widget id="context" src="scanline.context_bar"/>
    <widget id="rate-limits" src="scanline.rate_5h"/>
    <box id="workspace">
      <text>{{ scanline.workspace.path }}</text>
      <text class="branch">{{ git.branch }}</text>
    </box>
    <widget id="status" src="scanline.api_status"/>
    <widget id="clock" src="chronoclaude.widgets.clock" class="plugin"/>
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

fn clock_daemon() -> MapDaemon {
    let mut daemon = MapDaemon::with(
        "chronoclaude",
        json!({"widgets": {"clock": {"kind": "template", "min_width": 5, "text": "14:22"}}}),
    );
    daemon
        .data
        .insert("git".into(), json!({"branch": "feat/x"}));
    daemon
}

/// The styled tree for `SPEC_LAYOUT`/`SPEC_STYLE` at `width`, bound through
/// a fresh `CombBinder` — used to inspect `display` directly.
fn styled_tree_for(values: &ScanlineValues, width: usize) -> StyledTree {
    let mut root = parse_layout(SPEC_LAYOUT).unwrap();
    let sheet = parse_stylesheet(SPEC_STYLE).unwrap();
    with_binder(clock_daemon(), values, |binder| {
        bind(&mut root, binder).unwrap()
    });
    let mut widths = HashMap::new();
    widths.insert(0, width);
    compute(&root, &sheet, &[], &widths).unwrap().tree
}

#[test]
fn render_end_to_end_with_a_map_daemon() {
    let values = ScanlineValues::default();

    // Width 160: above both breakpoints, so #status and the clock widget are
    // both visible.
    let tree160 = styled_tree_for(&values, 160);
    let status_idx = find_by_id(&tree160, "status");
    assert_ne!(tree160.nodes[status_idx].layout.display, Display::None);

    // Width 90: below #status's breakpoint (max-width: 100), above the
    // clock's (max-width: 80) — #status collapses, the clock stays.
    let tree90 = styled_tree_for(&values, 90);
    let status_idx90 = find_by_id(&tree90, "status");
    assert_eq!(tree90.nodes[status_idx90].layout.display, Display::None);

    // The clock's text and the `<text>` templates' reads appear in the rows.
    let out = render_with(clock_daemon(), &values, SPEC_LAYOUT, SPEC_STYLE, 160);
    for want in ["14:22", "feat/x"] {
        assert!(
            out.rows.iter().any(|r| r.contains(want)),
            "expected {want:?} in the rendered rows: {:?}",
            out.rows
        );
    }
}

#[test]
fn a_text_templates_ref_renders_empty_when_the_daemon_is_down() {
    // A `<text>` template is filled in: a ref the daemon could not be asked
    // about is missing, and the statusline still renders.
    let layout = r#"<statusline><text>[{{ git.branch }}]</text></statusline>"#;
    let out = render_with(NoDaemon, &ScanlineValues::default(), layout, "", 20);
    assert!(out.rows[0].starts_with("[]"), "got {:?}", out.rows);
}

#[test]
fn a_text_template_may_not_exec() {
    let layout = r#"<statusline><text>{{ _.exec(['printf', 'ran']) }}</text></statusline>"#;
    let err = with_binder(MapDaemon::default(), &ScanlineValues::default(), |binder| {
        render(&mut RenderInput {
            layout_src: layout,
            style_src: "",
            defaults: &[],
            width: 20,
            binder,
        })
        .unwrap_err()
    });
    assert!(err.to_string().contains("template error"), "got {err}");
}

/// The colour depth is the environment's (`TERM`/`COLORTERM`, phase-6 plan
/// §5.3): with `COLORTERM=truecolor` a template draws the palette exactly,
/// and with neither it draws the nearest of 16 colours.
#[test]
fn the_colour_depth_is_the_environments() {
    let values = ScanlineValues {
        context: claude_scanline::values::ContextValues {
            used_pct: 10.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let first_cell_bg = |env: &[(&str, &str)]| {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let payload = collect::put_payload(&values, "");
        let mut comb = Memo::new(support::drop_in_daemon());
        let mut templates = Templates::new(&mut comb, &payload, PATH, env, UNIX_EPOCH, false);
        let mut binder = CombBinder {
            values: &values,
            templates: &mut templates,
        };
        let out = render(&mut RenderInput {
            layout_src: r#"<statusline><widget id="c" src="scanline.context_bar" style="width: 20"/></statusline>"#,
            style_src: "",
            defaults: &[],
            width: 40,
            binder: &mut binder,
        })
        .unwrap();
        out.grid.get(0, 0).unwrap().style.bg
    };
    let green = ColorConfig::default().green;
    assert_eq!(
        first_cell_bg(&[("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]),
        Some(green)
    );
    let basic = first_cell_bg(&[]);
    assert!(basic.is_some() && basic != Some(green), "got {basic:?}");
}
