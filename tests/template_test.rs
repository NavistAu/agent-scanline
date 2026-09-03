use claude_scanline::comb::{CachedSource, Fetch, MapSource, Source};
use claude_scanline::comb_config::{
    user_provider_names_in, user_virtual_fields_in, user_virtual_fields_in_excluding,
};
use claude_scanline::template::TemplateEngine;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use tempfile::TempDir;

// ─── Test: user_virtual_fields_reads_main_and_confd_in_order ───────────────

#[test]
fn user_virtual_fields_reads_main_and_confd_in_order() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("config.toml"),
        r#"
[providers.x.virtual]
a = "from main"
"#,
    )
    .unwrap();
    let conf_d = dir.path().join("conf.d");
    fs::create_dir_all(&conf_d).unwrap();
    fs::write(
        conf_d.join("10.toml"),
        r#"
[providers.x.virtual]
a = "from 10"
b = "from 10 b"
"#,
    )
    .unwrap();
    fs::write(
        conf_d.join("05.toml"),
        r#"
[providers.x.virtual]
c = "from 05 c"
"#,
    )
    .unwrap();

    let fields = user_virtual_fields_in(dir.path());
    assert_eq!(
        fields,
        vec![
            (("x".to_string(), "a".to_string()), "from 10".to_string()),
            (("x".to_string(), "b".to_string()), "from 10 b".to_string()),
            (("x".to_string(), "c".to_string()), "from 05 c".to_string()),
        ]
    );
}

// ─── Test: unparsable_confd_file_is_skipped ─────────────────────────────────

#[test]
fn unparsable_confd_file_is_skipped() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("config.toml"),
        r#"
[providers.x.virtual]
a = "from main"
"#,
    )
    .unwrap();
    let conf_d = dir.path().join("conf.d");
    fs::create_dir_all(&conf_d).unwrap();
    fs::write(conf_d.join("01.toml"), "this is not valid toml [[[").unwrap();
    fs::write(
        conf_d.join("02.toml"),
        r#"
[providers.x.virtual]
b = "from 02"
"#,
    )
    .unwrap();

    let fields = user_virtual_fields_in(dir.path());
    assert_eq!(
        fields,
        vec![
            (("x".to_string(), "a".to_string()), "from main".to_string()),
            (("x".to_string(), "b".to_string()), "from 02".to_string()),
        ]
    );
}

// ─── Test: user_virtual_fields_in_excluding ─────────────────────────────────

#[test]
fn user_virtual_fields_excluding_skips_named_confd_file() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("config.toml"),
        r#"
[providers.scanline.virtual]
context_bar = "from main"
"#,
    )
    .unwrap();
    let conf_d = dir.path().join("conf.d");
    fs::create_dir_all(&conf_d).unwrap();
    // Stands in for materialise's own generated file — must be excluded
    // from the skip-decision read (Task 8), or its own prior output would
    // look user-defined and block regeneration forever.
    fs::write(
        conf_d.join("10-scanline.toml"),
        r#"
[providers.scanline.virtual]
model = "from generated"
"#,
    )
    .unwrap();
    fs::write(
        conf_d.join("20-mine.toml"),
        r#"
[providers.scanline.virtual]
git_branch = "from mine"
"#,
    )
    .unwrap();

    let fields = user_virtual_fields_in_excluding(dir.path(), "10-scanline.toml");
    assert_eq!(
        fields,
        vec![
            (
                ("scanline".to_string(), "context_bar".to_string()),
                "from main".to_string()
            ),
            (
                ("scanline".to_string(), "git_branch".to_string()),
                "from mine".to_string()
            ),
        ]
    );

    // The plain (non-excluding) reader sees all three, "10-scanline.toml"
    // included — the property the excluding variant exists to avoid.
    let all_fields = user_virtual_fields_in(dir.path());
    assert_eq!(all_fields.len(), 3);
}

// ─── Test: user_provider_names_from_main_config_only ────────────────────────

#[test]
fn user_provider_names_from_main_config_only() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("config.toml"),
        r#"
[providers.mine]
script = "echo hi"
"#,
    )
    .unwrap();
    let conf_d = dir.path().join("conf.d");
    fs::create_dir_all(&conf_d).unwrap();
    fs::write(
        conf_d.join("20.toml"),
        r#"
[providers.other]
script = "echo bye"
"#,
    )
    .unwrap();

    let names = user_provider_names_in(dir.path());
    assert_eq!(names, ["mine".to_string()].into_iter().collect());
}

// ─── TemplateEngine ──────────────────────────────────────────────────────────

/// A `Source` that wraps a `MapSource` and records every key `get` was
/// called with, so a test can assert exactly which daemon keys a template
/// fetched.
#[derive(Default)]
struct SpySource {
    inner: MapSource,
    calls: Vec<String>,
}

impl Source for SpySource {
    fn put(
        &mut self,
        key: &str,
        data: serde_json::Value,
        ttl: Option<&str>,
        path: Option<&str>,
    ) -> bool {
        self.inner.put(key, data, ttl, path)
    }

    fn get(&mut self, key: &str) -> (Option<serde_json::Value>, Fetch) {
        self.calls.push(key.to_string());
        self.inner.get(key)
    }

    fn available(&self) -> bool {
        self.inner.available()
    }
}

fn engine() -> TemplateEngine {
    TemplateEngine::new(Vec::new(), HashMap::new())
}

#[test]
fn literal_text_is_not_a_template() {
    assert!(!TemplateEngine::is_template("hello world"));
}

#[test]
fn single_tag_is_a_template() {
    assert!(TemplateEngine::is_template("{{ x }}"));
}

#[test]
fn scanline_ref_comes_from_local_without_source_call() {
    let local = json!({"git": {"dirty": true}});
    let mut source = SpySource {
        inner: MapSource::default(),
        calls: Vec::new(),
    };
    let result = engine()
        .render("{{ scanline.git.dirty }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "true");
    assert!(source.calls.is_empty());
}

#[test]
fn plain_provider_ref_fetched_from_source() {
    let local = json!({});
    let mut source = MapSource::with("git", json!({"branch": "main"}));
    let result = engine()
        .render("{{ git.branch }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "main");
}

#[test]
fn nested_attribute_access() {
    let local = json!({});
    let mut source = SpySource {
        inner: MapSource::with("chrono", json!({"widgets": {"clock": {"text": "12:00"}}})),
        calls: Vec::new(),
    };
    let result = engine()
        .render("{{ chrono.widgets.clock.text }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "12:00");
    assert_eq!(source.calls, vec!["chrono.widgets".to_string()]);
}

#[test]
fn env_ref() {
    let local = json!({});
    let mut source = MapSource::default();
    let mut env_vars = HashMap::new();
    env_vars.insert("FOO".to_string(), "bar".to_string());
    let eng = TemplateEngine::new(Vec::new(), env_vars);
    let result = eng.render("{{ env.FOO }}", &local, &mut source).unwrap();
    assert_eq!(result, "bar");
}

#[test]
fn env_values_are_sanitised_before_filters() {
    // Same contract as `context_values_are_sanitised_before_filters`, but
    // for `env.*`: env values are attacker-adjacent (anything the calling
    // shell exported) and are sanitised once in `TemplateEngine::new`.
    let local = json!({});
    let mut source = MapSource::default();
    let mut env_vars = HashMap::new();
    env_vars.insert("X".to_string(), "ab\x1b[31mcdef".to_string());
    let eng = TemplateEngine::new(Vec::new(), env_vars);
    let result = eng
        .render("{{ env.X | truncate(4) }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "ab[3...");
}

#[test]
fn builtin_virtual_field_evaluates() {
    let local = json!({});
    let mut source = MapSource::default();
    let mut env_vars = HashMap::new();
    env_vars.insert("CONDA_DEFAULT_ENV".to_string(), "myenv".to_string());
    let eng = TemplateEngine::new(Vec::new(), env_vars);
    let result = eng.render("{{ conda.env }}", &local, &mut source).unwrap();
    assert_eq!(result, "myenv");
}

#[test]
fn user_virtual_field_overrides_builtin() {
    let local = json!({});
    let mut source = MapSource::default();
    let mut env_vars = HashMap::new();
    env_vars.insert("CONDA_DEFAULT_ENV".to_string(), "myenv".to_string());
    let user_virtual = vec![(
        ("conda".to_string(), "env".to_string()),
        "\"overridden\"".to_string(),
    )];
    let eng = TemplateEngine::new(user_virtual, env_vars);
    let result = eng.render("{{ conda.env }}", &local, &mut source).unwrap();
    assert_eq!(result, "overridden");
}

#[test]
fn nested_virtual_dependency_is_fetched() {
    let local = json!({});
    let mut source = MapSource::with("d", json!({"w": "found"}));
    let user_virtual = vec![
        (
            ("a".to_string(), "x".to_string()),
            "{{ b.y or cache.c.z }}".to_string(),
        ),
        (
            ("b".to_string(), "y".to_string()),
            "{{ cache.d.w }}".to_string(),
        ),
    ];
    let eng = TemplateEngine::new(user_virtual, HashMap::new());
    let result = eng.render("{{ a.x }}", &local, &mut source).unwrap();
    assert_eq!(result, "found");
}

#[test]
fn missing_provider_renders_empty() {
    let local = json!({});
    let mut source = MapSource::default();
    let result = engine()
        .render("{{ foo.bar }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "");
}

#[test]
fn default_filter_fires_on_miss() {
    let local = json!({});
    let mut source = MapSource::default();
    let result = engine()
        .render("{{ foo.bar | default(\"fb\") }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "fb");
}

#[test]
fn single_tag_bool_renders_as_text() {
    let local = json!({"git": {"dirty": true}});
    let mut source = MapSource::default();
    let result = engine()
        .render("{{ scanline.git.dirty }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "true");
}

#[test]
fn compile_error_is_err() {
    let local = json!({});
    let mut source = MapSource::default();
    let result = engine().render("{{ x +", &local, &mut source);
    assert!(result.is_err());
}

#[test]
fn context_values_are_sanitised_before_filters() {
    let local = json!({});
    let mut source = MapSource::with("x", json!({"v": "ab\x1b[31mcdef"}));
    let result = engine()
        .render("{{ x.v | truncate(4) }}", &local, &mut source)
        .unwrap();
    // The `\x1b` control byte is stripped by `ansi::sanitize_text` before
    // the value ever enters the template context, so `truncate` counts
    // characters of "ab[31mcdef" (10 chars, ESC removed) rather than the
    // raw 11-char source — proving the sanitisation happened pre-filter.
    // `ansi::sanitize_text` strips control characters only (not the visible
    // "[31m" that follows ESC in a real SGR sequence — that's
    // `color::strip_ansi`'s job, not this one's), so the visible remnant
    // survives into the truncated output.
    assert_eq!(result, "ab[3...");
}

#[test]
fn template_literal_text_is_sanitised() {
    let local = json!({});
    let mut source = MapSource::with("x", json!({"v": "!"}));
    let result = engine()
        .render("a\tb{{ x.v }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "ab!");
}

#[test]
fn multi_field_object_renders_space_joined_lines() {
    // `render_data` joins a multi-key object's `key=value` lines with '\n'.
    // The one-row constraint turns that into a single space rather than
    // letting the final `sanitize_text` delete the newline outright and
    // butt the lines together ("a=1b=2").
    let local = json!({});
    let mut source = MapSource::with("x", json!({"a": 1, "b": 2}));
    let result = engine()
        .render("{{ cache.x }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "a=1 b=2");
}

#[test]
fn cache_scanline_ref_fetches_whole_payload_from_local() {
    let local = json!({"a": 1, "b": 2});
    let mut source = SpySource {
        inner: MapSource::default(),
        calls: Vec::new(),
    };
    let result = engine()
        .render("{{ cache.scanline }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "a=1 b=2");
    assert!(source.calls.is_empty());
}

#[test]
fn bare_scanline_is_not_a_ref_and_renders_empty() {
    // `scanline` with no dot doesn't classify as any `Ref` variant at all
    // (see `classify_dotted`), so it's an ordinary undefined top-level
    // variable — falsy, and empty once evaluated — not a fetch of the
    // whole payload. `{{ cache.scanline }}` (above) is how a template gets
    // the whole payload.
    let local = json!({"a": 1});
    let mut source = MapSource::default();
    let result = engine()
        .render("{{ scanline }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "");
}

/// A `Source` that is always unavailable — the daemon-outage case.
struct UnavailableSource;

impl Source for UnavailableSource {
    fn put(
        &mut self,
        _key: &str,
        _data: serde_json::Value,
        _ttl: Option<&str>,
        _path: Option<&str>,
    ) -> bool {
        false
    }

    fn get(&mut self, _key: &str) -> (Option<serde_json::Value>, Fetch) {
        (None, Fetch::Unavailable)
    }

    fn available(&self) -> bool {
        false
    }
}

#[test]
fn daemon_outage_renders_empty_not_error() {
    let local = json!({});
    let mut source = UnavailableSource;
    let result = engine()
        .render("{{ git.branch }}", &local, &mut source)
        .unwrap();
    assert_eq!(result, "");
}

#[test]
fn bool_rendering_differs_between_single_tag_and_multi_tag_paths() {
    // Upstream quirk, pinned so a `minijinja`/`render_data` version bump
    // that changes either side is caught: the typed single-tag path renders
    // a bool through `libbeachcomber::render::render_data`, i.e. Rust's
    // `bool::to_string()` (lowercase); a template with surrounding literal
    // text renders the same bool through minijinja's own `Display` impl
    // (Python-style, capitalised). User-facing documentation of this split
    // lands in Task 9.
    let local = json!({"git": {"dirty": true}});
    let mut source = MapSource::default();

    let single_tag = engine()
        .render("{{ scanline.git.dirty }}", &local, &mut source)
        .unwrap();
    assert_eq!(single_tag, "true");

    let multi_tag = engine()
        .render("[{{ scanline.git.dirty }}]", &local, &mut source)
        .unwrap();
    assert_eq!(multi_tag, "[True]");
}

// ─── Task 9: widget-grade eval (`render_widget`) ────────────────────────────

fn widget_engine(provider: &str, field: &str, expr: &str) -> TemplateEngine {
    TemplateEngine::new(
        vec![((provider.to_string(), field.to_string()), expr.to_string())],
        HashMap::new(),
    )
}

fn cells_text(cells: &[claude_scanline::grid::Cell]) -> String {
    cells.iter().map(|c| c.ch).collect()
}

#[test]
fn render_widget_is_none_when_no_virtual_field_exists() {
    let eng = engine();
    let mut source = MapSource::default();
    assert!(
        eng.render_widget("p", "nope", &json!({}), &mut source, &HashMap::new())
            .is_none()
    );
}

#[test]
fn render_widget_keeps_sgr_where_render_strips_it() {
    // Fragment grade vs. text grade (spec §3.1): the same expression through
    // the widget path keeps its colour, through the `<text>` path loses it.
    let expr = r"{{ '\x1b[38;2;255;0;0mRED' }}";
    let eng = widget_engine("scanline", "git_branch", expr);
    let mut source = MapSource::default();

    let widget = eng
        .render_widget(
            "scanline",
            "git_branch",
            &json!({}),
            &mut source,
            &HashMap::new(),
        )
        .expect("the virtual field exists and evaluates");
    assert_eq!(cells_text(&widget.cells), "RED");
    assert_eq!(
        widget.cells[0].style.fg,
        Some(claude_scanline::color::Rgb(255, 0, 0)),
        "the SGR colour must survive fragment-grade parsing"
    );

    // Same expression rendered as `<text>`: text grade strips the ESC, so
    // the escape's visible remnant is all that is left and no colour lands.
    let text = eng.render(expr, &json!({}), &mut source).unwrap();
    assert_eq!(text, "[38;2;255;0;0mRED");
}

#[test]
fn render_widget_coerces_a_typed_result_through_render_data() {
    // A non-string evaluation result goes through `render_data` and has its
    // newlines joined to spaces before fragment parsing (spec §3.1 "Typed
    // results").
    let eng = widget_engine("p", "obj", r#"{{ cache.x }}"#);
    let mut source = MapSource::with("x", json!({"a": 1, "b": 2}));
    let widget = eng
        .render_widget("p", "obj", &json!({}), &mut source, &HashMap::new())
        .unwrap();
    assert_eq!(cells_text(&widget.cells), "a=1 b=2");
}

#[test]
fn render_widget_resolves_scanline_refs_from_local_without_a_fetch() {
    let eng = widget_engine("scanline", "branch", "{{ scanline.git.branch }}");
    let mut spy = SpySource::default();
    let local = json!({"git": {"branch": "main"}});
    let widget = eng
        .render_widget("scanline", "branch", &local, &mut spy, &HashMap::new())
        .unwrap();
    assert_eq!(cells_text(&widget.cells), "main");
    assert!(spy.calls.is_empty(), "scanline.* must never round-trip");
}

#[test]
fn render_widget_never_fetches_widget_keys_from_the_daemon() {
    let eng = widget_engine("p", "w", "{{ '<' ~ widget.width ~ '>' }}");
    let mut spy = SpySource::default();
    let mut extra = HashMap::new();
    extra.insert("widget.width".to_string(), json!(12));
    let widget = eng
        .render_widget("p", "w", &json!({}), &mut spy, &extra)
        .unwrap();
    assert_eq!(cells_text(&widget.cells), "<12>");
    assert!(
        !spy.calls.iter().any(|k| k.starts_with("widget")),
        "widget.* is an eval-context binding, never a daemon key: {:?}",
        spy.calls
    );
}

#[test]
fn widget_defers_reports_the_width_reference() {
    let eng = TemplateEngine::new(
        vec![
            (
                ("p".to_string(), "bar".to_string()),
                "{{ widget.width }}".to_string(),
            ),
            (
                ("p".to_string(), "text".to_string()),
                "{{ 'hi' }}".to_string(),
            ),
        ],
        HashMap::new(),
    );
    assert_eq!(eng.widget_defers("p", "bar"), Some(true));
    assert_eq!(eng.widget_defers("p", "text"), Some(false));
    assert_eq!(eng.widget_defers("p", "absent"), None);
}

#[test]
fn render_widget_eval_error_falls_through_to_none() {
    // Uniform warn-and-fallback policy (operator decision 2026-09-03,
    // replacing the old loud-failure rule): a broken expression is no
    // longer surfaced as `Some(Err(_))` from the production entry point —
    // it warns (`debug_log!`, not asserted here) and returns `None`, exactly
    // like "no virtual field at all". `eval_widget_result_surfaces_the_real_
    // error` below is where the real error message is still inspectable.
    let eng = widget_engine("p", "broken", "{{ x + }}");
    let mut source = MapSource::default();
    assert!(
        eng.render_widget("p", "broken", &json!({}), &mut source, &HashMap::new())
            .is_none()
    );
}

#[test]
fn render_widget_empty_success_is_the_override_rendering_blank() {
    // Operator decision 2026-09-03: a successful evaluation IS the override
    // doing its job, even to empty — it renders blank, no fallback. Only an
    // evaluation *error* falls through to the native. (An override that
    // deliberately suppresses content must not be second-guessed into
    // painting the native's content instead.)
    let eng = widget_engine("p", "blank", "{{ '' }}");
    let mut source = MapSource::default();
    let w = eng
        .render_widget("p", "blank", &json!({}), &mut source, &HashMap::new())
        .expect("an empty-but-successful override renders as a blank widget, not None");
    assert!(w.cells.is_empty());
}

#[test]
fn eval_widget_result_surfaces_the_real_error() {
    // The raw, non-swallowing sibling `render_widget` is built on — this is
    // what a caller that must fail loudly on a broken expression (the
    // generated-equivalence test harness) uses instead.
    let eng = widget_engine("p", "broken", "{{ x + }}");
    let mut source = MapSource::default();
    let err = match eng.eval_widget_result("p", "broken", &json!({}), &mut source, &HashMap::new())
    {
        Some(Err(e)) => e,
        Some(Ok(_)) => panic!("a broken expression must not evaluate successfully"),
        None => panic!("expected the virtual field to exist"),
    };
    assert!(err.contains("compile error"), "got {err:?}");
}

#[test]
fn eval_widget_result_surfaces_an_empty_ok_distinctly_from_render_widget() {
    // Confirms `render_widget`'s empty-result fold happens above
    // `eval_widget_result`, not inside it: the raw method still reports a
    // successful (if empty) evaluation as `Ok`.
    let eng = widget_engine("p", "blank", "{{ '' }}");
    let mut source = MapSource::default();
    match eng.eval_widget_result("p", "blank", &json!({}), &mut source, &HashMap::new()) {
        Some(Ok(widget)) => assert!(widget.cells.is_empty()),
        Some(Err(e)) => panic!("expected a successful, empty evaluation, got an error: {e}"),
        None => panic!("expected the virtual field to exist"),
    }
}

#[test]
fn cached_source_memoises_repeated_gets() {
    let mut spy = SpySource {
        inner: MapSource::with("git", json!({"branch": "main"})),
        calls: Vec::new(),
    };
    let mut cached = CachedSource::new(&mut spy);
    assert_eq!(
        cached.get("git.branch"),
        (
            Some(json!("main")),
            Fetch::Hit {
                stale: false,
                age_ms: 0
            }
        )
    );
    assert_eq!(
        cached.get("git.branch"),
        (
            Some(json!("main")),
            Fetch::Hit {
                stale: false,
                age_ms: 0
            }
        )
    );
    drop(cached);
    assert_eq!(spy.calls, vec!["git.branch".to_string()]);
}
