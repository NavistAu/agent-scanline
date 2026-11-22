//! `template::Templates`: every template a render draws, resolved by
//! `libbeachcomber::resolve` over scanline's fetch.

mod support;

use std::time::UNIX_EPOCH;

use claude_scanline::comb::{MapDaemon, Memo, NoDaemon};
use claude_scanline::template::{SHARED, Templates, is_template};
use libbeachcomber::resolve::{Fetch, FetchError, ResolveError};
use serde_json::{Value, json};

const PATH: &str = "/repo";

/// `f` over `Templates` built on `daemon`, with `payload` as the put and
/// `env` as the environment; and the keys the daemon was asked for.
fn with_templates<F: Fetch, R>(
    daemon: F,
    payload: Value,
    env: &[(&str, &str)],
    f: impl FnOnce(&mut Templates<'_>) -> R,
) -> (R, Memo<F>) {
    let env = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mut comb = Memo::new(daemon);
    let r = {
        let mut templates = Templates::new(&mut comb, &payload, PATH, env, UNIX_EPOCH, true);
        f(&mut templates)
    };
    (r, comb)
}

fn text(daemon: impl Fetch, payload: Value, template: &str) -> Result<String, String> {
    with_templates(daemon, payload, &[], |t| t.text(template)).0
}

fn gets(comb: &Memo<MapDaemon>) -> Vec<String> {
    comb.inner().gets.clone()
}

// ─── is_template ────────────────────────────────────────────────────────────

#[test]
fn literal_text_is_not_a_template() {
    assert!(!is_template("hello world"));
    assert!(is_template("{{ x }}"));
    assert!(is_template("a {% if x %}b{% endif %}"));
    assert!(is_template("a {# note #}"));
}

// ─── <text> ─────────────────────────────────────────────────────────────────

#[test]
fn a_scanline_ref_is_the_put_and_never_reaches_the_daemon() {
    let (result, comb) = with_templates(
        MapDaemon::default(),
        json!({"workspace": {"path": "~/ws/proj"}}),
        &[],
        |t| t.text("{{ scanline.workspace.path }}"),
    );
    assert_eq!(result.unwrap(), "~/ws/proj");
    assert_eq!(
        gets(&comb),
        ["scanline:template", "scanline:macro"],
        "the two facets, read once, and no scanline.* read"
    );
}

#[test]
fn a_provider_ref_is_read_through_the_daemon() {
    let daemon = MapDaemon::with("chrono", json!({"widgets": {"clock": {"text": "12:00"}}}));
    assert_eq!(
        text(daemon, json!({}), "{{ chrono.widgets.clock.text }}").unwrap(),
        "12:00"
    );
}

#[test]
fn an_env_ref_reads_the_environment_sanitised() {
    let ((plain, sanitised), _) = with_templates(
        MapDaemon::default(),
        json!({}),
        &[("FOO", "bar"), ("X", "ab\x1b[31mcdef")],
        |t| {
            (
                t.text("{{ env.FOO }}").unwrap(),
                t.text("{{ env.X | length }}").unwrap(),
            )
        },
    );
    assert_eq!(plain, "bar");
    assert_eq!(
        sanitised, "10",
        "the ESC is stripped before any filter runs"
    );
}

#[test]
fn daemon_data_is_sanitised_before_filters() {
    let daemon = MapDaemon::with("x", json!({"v": "ab\x1b[31mcdef"}));
    assert_eq!(text(daemon, json!({}), "{{ x.v | length }}").unwrap(), "10");
}

#[test]
fn a_missing_ref_renders_empty_and_default_fires() {
    assert_eq!(
        text(MapDaemon::default(), json!({}), "{{ foo.bar }}").unwrap(),
        ""
    );
    assert_eq!(
        text(
            MapDaemon::default(),
            json!({}),
            r#"{{ foo.bar | default("fb") }}"#
        )
        .unwrap(),
        "fb"
    );
}

#[test]
fn a_ref_renders_empty_when_the_daemon_is_down() {
    assert_eq!(
        text(NoDaemon, json!({}), "[{{ git.branch }}]").unwrap(),
        "[]"
    );
}

#[test]
fn a_compile_error_is_an_error() {
    assert!(text(MapDaemon::default(), json!({}), "{{ x +").is_err());
}

#[test]
fn text_is_one_row_with_no_control_characters() {
    let daemon = MapDaemon::with("x", json!({"v": "!", "a": 1, "b": 2}));
    assert_eq!(text(daemon, json!({}), "a\tb{{ x.v }}").unwrap(), "ab!");
    let daemon = MapDaemon::with("x", json!({"a": 1, "b": 2}));
    assert_eq!(
        text(daemon, json!({}), "{{ x }}").unwrap(),
        "a  1 b  2",
        "a container prints as comb get prints it, one line per leaf, joined"
    );
}

#[test]
fn text_strips_the_sgr_a_widget_keeps() {
    let daemon = support::drop_in_daemon();
    let expr = r"{{ '\x1b[38;2;255;0;0mRED' }}";
    let (text, _) = with_templates(daemon, json!({}), &[], |t| t.text(expr));
    assert_eq!(text.unwrap(), "[38;2;255;0;0mRED");
}

// ─── widgets ────────────────────────────────────────────────────────────────

#[test]
fn a_widget_reads_its_width_and_keeps_its_sgr() {
    let mut daemon = MapDaemon::default();
    daemon.templates.insert(
        "scanline".into(),
        json!({"w": r"{{ '\x1b[1m' ~ env.SCANLINE_WIDTH ~ '\x1b[0m' }}"}),
    );
    let (drawn, _) = with_templates(daemon, json!({}), &[], |t| t.widget("scanline.w", Some(12)));
    assert_eq!(drawn.unwrap(), Some(json!("\x1b[1m12\x1b[0m")));
}

#[test]
fn a_widget_fails_when_the_daemon_cannot_be_asked() {
    // So the binder falls back to the native, rather than drawing an outage
    // as nothing.
    struct FacetsThenDown(MapDaemon);
    impl Fetch for FacetsThenDown {
        fn get(
            &mut self,
            key: &str,
            path: Option<&str>,
            force: bool,
            wait: libbeachcomber::Wait,
        ) -> Result<Option<libbeachcomber::resolve::Got>, FetchError> {
            if key.contains(':') {
                self.0.get(key, path, force, wait)
            } else {
                Err(FetchError::Transport(libbeachcomber::CombError::Timeout))
            }
        }
        fn memo(&mut self, _: &libbeachcomber::resolve::MemoWrite) -> Result<(), FetchError> {
            Ok(())
        }
    }
    let mut daemon = MapDaemon::default();
    daemon
        .templates
        .insert("scanline".into(), json!({"w": "{{ git.branch }}"}));
    let (drawn, _) = with_templates(FacetsThenDown(daemon), json!({}), &[], |t| {
        t.widget("scanline.w", Some(10))
    });
    assert!(matches!(
        drawn,
        Err(ResolveError::Fetch(FetchError::Transport(_)))
    ));
}

#[test]
fn a_widget_names_a_put_field_like_itself_through_comb() {
    // `comb.scanline.model` is the put's `model`, not the `model` template
    // reading itself.
    let mut daemon = MapDaemon::default();
    daemon.templates.insert(
        "scanline".into(),
        json!({"model": "{{ comb.scanline.model.short }}"}),
    );
    let (drawn, _) = with_templates(daemon, json!({"model": {"short": "Fable5"}}), &[], |t| {
        t.widget("scanline.model", Some(10))
    });
    assert_eq!(drawn.unwrap(), Some(json!("Fable5")));
}

#[test]
fn a_template_is_the_drop_ins_or_any_providers() {
    let mut daemon = support::drop_in_daemon();
    daemon
        .templates
        .insert("chronoclaude".into(), json!({"last_activity": "{{ 1 }}"}));
    daemon.data.insert("p".into(), json!({"plain": "data"}));
    let (found, _) = with_templates(daemon, json!({"vim_mode": "INSERT"}), &[], |t| {
        [
            "scanline.model",
            "scanline.vim_mode",
            "chronoclaude.last_activity",
            "p.plain",
        ]
        .map(|src| t.reads_width(src).is_some())
    });
    assert_eq!(found, [true, false, true, false]);
}

// ─── the drop-in's shared groups ────────────────────────────────────────────

/// `scanline.theme` is the drop-in's palette merged with the put's session
/// colour pair, and every shared group is ready as data before any widget
/// draws.
#[test]
fn the_shared_groups_are_resolved_once_up_front() {
    let payload = json!({
        "theme": {"session_color": "#cc66ff", "session_color_dim": "#663380"},
        "rate": {"five_hour": {"used_pct": 30.0, "resets_at": 9000}, "overage": false},
        "model": {"short": "Fable5"},
    });
    let (theme, comb) = with_templates(support::drop_in_daemon(), payload, &[], |t| {
        t.text("{{ scanline.theme.green }} {{ scanline.theme.session_color }} {{ scanline.calc.windows.five_hour.left_str }}")
    });
    assert_eq!(theme.unwrap(), "#a6e22e #cc66ff 2h30m");
    assert_eq!(gets(&comb), ["scanline:template", "scanline:macro"]);
    assert_eq!(SHARED, ["theme", "status_page", "calc.windows"]);
}

/// A macro library is read from the drop-in's `scanline:macro`, read once.
#[test]
fn a_widget_imports_the_drop_ins_macros() {
    let payload = json!({
        "rate": {"five_hour": {"used_pct": 30.0, "resets_at": 9000}, "seven_day": {"used_pct": 55.0, "resets_at": 600000}, "overage": false},
        "model": {"short": "Fable5"},
    });
    let (drawn, comb) = with_templates(
        support::drop_in_daemon(),
        payload,
        &[("COLORTERM", "truecolor")],
        |t| {
            (
                t.widget("scanline.rate_5h", Some(26)).unwrap(),
                t.widget("scanline.rate_7d", Some(26)).unwrap(),
            )
        },
    );
    for row in [drawn.0, drawn.1] {
        let text = claude_scanline::color::strip_ansi(row.unwrap().as_str().unwrap());
        assert_eq!(text.chars().count(), 26, "{text:?}");
    }
    assert_eq!(gets(&comb), ["scanline:template", "scanline:macro"]);
}

#[test]
fn no_daemon_means_no_templates() {
    let (found, _) = with_templates(NoDaemon, json!({}), &[], |t| {
        t.reads_width("scanline.model")
    });
    assert_eq!(found, None);
}

/// Whether a template may read its width: it names `SCANLINE_WIDTH`, or
/// imports a macro library (which may).
#[test]
fn a_template_reads_its_width_when_it_names_it_or_imports() {
    let mut daemon = support::drop_in_daemon();
    daemon.templates.insert(
        "p".into(),
        json!({
            "plain": "{{ 'x' }}",
            "named": "{{ env.SCANLINE_WIDTH }}",
            "indexed": "{{ env['SCANLINE_WIDTH'] }}",
            "imports": "{% from 'scanline:macro.usage' import usage %}{{ 1 }}",
            "group": {"a": "{{ 1 }}", "b": "{{ env.SCANLINE_WIDTH }}"},
        }),
    );
    let (reads, _) = with_templates(daemon, json!({}), &[], |t| {
        [
            "p.plain",
            "p.named",
            "p.indexed",
            "p.imports",
            "p.group",
            "scanline.cwd",
            "scanline.git_branch",
        ]
        .map(|src| t.reads_width(src))
    });
    assert_eq!(
        reads,
        [
            Some(false),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(false)
        ]
    );
}

#[test]
fn an_absent_widget_draws_nothing() {
    let (drawn, _) = with_templates(support::drop_in_daemon(), json!({}), &[], |t| {
        t.widget("scanline.cache_churn", Some(7))
    });
    assert_eq!(
        drawn.unwrap(),
        Some(json!("")),
        "no cache stats: nothing to draw"
    );
}

#[test]
fn a_widget_calls_comb_functions_through_underscore() {
    // Schema-2 templates spell `_.now()`; a libbeachcomber without `_` bound
    // (the published 0.10.x) fails every one and the binder falls back.
    let mut daemon = MapDaemon::default();
    daemon
        .templates
        .insert("scanline".into(), json!({"w": "{{ _.now() }}"}));
    let (drawn, _) = with_templates(daemon, json!({}), &[], |t| t.widget("scanline.w", None));
    assert_eq!(drawn.unwrap(), Some(json!(0)));
}
