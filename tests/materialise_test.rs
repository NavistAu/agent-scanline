use std::fs;
use std::path::{Path, PathBuf};

use agent_scanline::color::Rgb;
use agent_scanline::comb_config;
use agent_scanline::config::ColorConfig;
use agent_scanline::materialise::{
    WIDGETS, generate, generated_path, load_state, resync_if_needed, state_path, write_if_changed,
};
use libbeachcomber::engine::engine_env;
use libbeachcomber::eval::{Known, Line, Probe, lint};
use tempfile::TempDir;

/// Points `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` at fresh subdirectories of a
/// temp root for the duration of `f`, so `generated_path()`/`state_path()`
/// resolve under an isolated tree instead of the real user directories.
fn with_xdg<R>(root: &Path, f: impl FnOnce() -> R) -> R {
    let config_home = root.join("config");
    let cache_home = root.join("cache");
    temp_env::with_vars(
        [
            ("XDG_CONFIG_HOME", Some(config_home.to_str().unwrap())),
            ("XDG_CACHE_HOME", Some(cache_home.to_str().unwrap())),
        ],
        f,
    )
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/one-tree")
}

fn default_drop_in() -> String {
    generate(&[], &ColorConfig::default())
}

fn parsed(text: &str) -> toml::Table {
    text.parse().expect("the drop-in parses")
}

fn path(dotted: &str) -> Vec<String> {
    dotted.split('.').map(str::to_string).collect()
}

/// The value at a dotted path in a parsed drop-in.
fn at<'a>(table: &'a toml::Table, dotted: &str) -> Option<&'a toml::Value> {
    let mut parts = dotted.split('.');
    let mut v = table.get(parts.next()?)?;
    for p in parts {
        v = v.get(p)?;
    }
    Some(v)
}

// ─── the drop-in ────────────────────────────────────────────────────────────

/// With the default `[colors]` and nothing in the user's `config.toml`, the
/// drop-in is beachcomber's own fixture byte for byte: the file its scanline
/// check renders cell for cell (phase-6 plan §5).
#[test]
fn the_default_drop_in_is_beachcombers_fixture() {
    let want = fs::read_to_string(fixtures().join("10-scanline.toml")).unwrap();
    let got = default_drop_in();
    if got != want {
        let line = got
            .lines()
            .zip(want.lines())
            .position(|(g, w)| g != w)
            .unwrap_or(got.lines().count().min(want.lines().count()));
        panic!(
            "the drop-in differs from the fixture at line {}:\n  want {:?}\n  got  {:?}",
            line + 1,
            want.lines().nth(line),
            got.lines().nth(line)
        );
    }
}

/// The vendored fixture is beachcomber's, unchanged, when the `beachcomber`
/// checkout (the path-patch symlink) is there to compare against.
#[test]
fn the_vendored_fixture_is_beachcombers() {
    let upstream = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("beachcomber/libbeachcomber/tests/fixtures/scanline");
    if !upstream.is_dir() {
        println!(
            "skipping: no beachcomber checkout at {}",
            upstream.display()
        );
        return;
    }
    for name in ["10-scanline.toml", "states.json", "cells.json"] {
        // The vendored drop-in carries `schema.version = 2` as its first
        // line, which beachcomber's fixture (stamped by comb, not written) lacks.
        let vendored = fs::read_to_string(fixtures().join(name)).unwrap();
        let vendored = vendored
            .strip_prefix("schema.version = 2\n")
            .unwrap_or(&vendored);
        assert_eq!(
            vendored.as_bytes(),
            fs::read(upstream.join(name)).unwrap(),
            "tests/fixtures/one-tree/{name} differs from beachcomber's"
        );
    }
}

/// Every line the drop-in holds passes the daemon's own check, warnings
/// included: a template that does not compile would refuse the whole
/// config, and an unknown name is a load-time warning (scanline-one-tree
/// §6.2).
#[test]
fn every_generated_line_passes_the_daemons_lint() {
    let doc = parsed(&default_drop_in());
    let probe = Probe::new(engine_env());
    let providers: Vec<String> = ["scanline", "git", "gitstats", "claude_status"]
        .map(String::from)
        .to_vec();
    let libraries: Vec<String> = [
        "scanline:macro.usage",
        "scanline:macro.rate",
        "scanline:macro.model",
    ]
    .map(String::from)
    .to_vec();
    let known = Known {
        providers: &providers,
        libraries: &libraries,
        // the generated file has no daemon Source reading a template-only value
        templates: &[],
    };

    let mut lines: Vec<(String, Line, String)> = Vec::new();
    fn leaves(at: &str, v: &toml::Value, line: Line, out: &mut Vec<(String, Line, String)>) {
        match v {
            toml::Value::String(s) => out.push((at.to_string(), line, s.clone())),
            toml::Value::Table(t) => {
                for (k, v) in t {
                    leaves(&format!("{at}.{k}"), v, line, out);
                }
            }
            other => panic!("{at}: a leaf is a string, not {other}"),
        }
    }
    let scanline = at(&doc, "client.providers.scanline").unwrap();
    leaves(
        "template",
        &scanline["template"],
        Line::Template,
        &mut lines,
    );
    leaves("macro", &scanline["macro"], Line::Macro, &mut lines);
    for (provider, p) in at(&doc, "daemon.providers").unwrap().as_table().unwrap() {
        for (source, s) in p["sources"].as_table().unwrap() {
            for (name, line) in [
                ("root", Line::Root),
                ("data", Line::Data),
                ("result", Line::Result),
                ("return", Line::Return),
            ] {
                if let Some(v) = s.get(name) {
                    leaves(&format!("{provider}.{source}.{name}"), v, line, &mut lines);
                }
            }
        }
    }

    let findings: Vec<String> = lines
        .iter()
        .flat_map(|(at, line, src)| {
            lint(&probe, src, *line, &known)
                .into_iter()
                .map(move |f| format!("{at}: {f}"))
        })
        .collect();
    assert!(findings.is_empty(), "{}", findings.join("\n"));
    assert!(lines.len() > 40, "every line was checked: {}", lines.len());
}

/// One-tree's shape only: the old `[providers]` root makes one-tree refuse
/// the whole configuration.
#[test]
fn the_drop_in_has_only_one_tree_roots() {
    let doc = parsed(&default_drop_in());
    let roots: Vec<&String> = doc.keys().collect();
    assert_eq!(roots, ["client", "daemon", "schema"]); // schema.version, the stamp
    let template = at(&doc, "client.providers.scanline.template").unwrap();
    for widget in WIDGETS {
        assert!(template[widget].is_str(), "a template for {widget}");
    }
    assert!(template.get("session_bar").is_none());
}

/// The palette is `[colors]`, as `Rgb::to_hex` writes it.
#[test]
fn the_theme_is_the_configured_palette() {
    let colors = ColorConfig {
        green: Rgb(0x01, 0x02, 0x03),
        ..ColorConfig::default()
    };
    let doc = parsed(&generate(&[], &colors));
    let theme = at(&doc, "client.providers.scanline.template.theme").unwrap();
    assert_eq!(theme["green"].as_str(), Some("#010203"));
    assert_eq!(theme["red"].as_str(), Some("#f92672"));
}

// ─── leaves config.toml sets ────────────────────────────────────────────────

/// A leaf the user's `config.toml` sets is left out — it composes before
/// conf.d and would lose — and nothing else is.
#[test]
fn a_leaf_config_toml_sets_is_left_out() {
    let doc = parsed(&generate(
        &[
            path("client.providers.scanline.template.model"),
            path("client.providers.scanline.template.theme.green"),
            path("daemon.providers.claude_status.sources.summary.return"),
        ],
        &ColorConfig::default(),
    ));
    let template = at(&doc, "client.providers.scanline.template").unwrap();
    assert!(template.get("model").is_none());
    assert!(template["context_bar"].is_str());
    assert!(template["theme"].get("green").is_none());
    assert!(template["theme"]["red"].is_str());
    let summary = at(&doc, "daemon.providers.claude_status.sources.summary").unwrap();
    assert!(summary.get("return").is_none());
    assert!(summary["data"].is_str());
}

/// A leaf above a generated one (the user's `theme` is one template) leaves
/// out everything below it, and a table left with nothing is left out whole.
#[test]
fn a_leaf_above_generated_ones_leaves_them_all_out() {
    let text = generate(
        &[path("client.providers.scanline.template.theme")],
        &ColorConfig::default(),
    );
    assert!(!text.contains("[client.providers.scanline.template.theme]"));
    let doc = parsed(&text);
    assert!(at(&doc, "client.providers.scanline.template.theme").is_none());
    assert!(at(&doc, "client.providers.scanline.template.status_page").is_some());
}

/// The leaves `config.toml` sets, and only `config.toml`'s: a conf.d drop-in
/// composes after scanline's (or is scanline's), and overrides by itself.
#[test]
fn user_leaves_are_config_tomls_alone() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join("conf.d")).unwrap();
    fs::write(
        dir.path().join("config.toml"),
        "[daemon]\nlog_level = \"info\"\n\n[client.providers.scanline]\ntemplate.model = \"{{ 1 }}\"\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("conf.d/20-mine.toml"),
        "[client.providers.scanline]\ntemplate.cwd = \"{{ 2 }}\"\n",
    )
    .unwrap();
    let mut leaves = comb_config::user_leaves_in(dir.path());
    leaves.sort();
    assert_eq!(
        leaves,
        [
            path("client.providers.scanline.template.model"),
            path("daemon.log_level")
        ]
    );
}

#[test]
fn no_config_toml_sets_nothing() {
    let dir = TempDir::new().unwrap();
    assert!(comb_config::user_leaves_in(dir.path()).is_empty());
    fs::write(dir.path().join("config.toml"), "not [ toml").unwrap();
    assert!(comb_config::user_leaves_in(dir.path()).is_empty());
}

// ─── resync ─────────────────────────────────────────────────────────────────

#[test]
fn resync_writes_the_drop_in_and_leaves_out_what_config_toml_sets() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let colors = ColorConfig::default();

        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert_eq!(generated, default_drop_in());

        // The user sets one widget's template in beachcomber's own
        // config.toml; the next regeneration leaves it out, and last run's
        // own output never counts as the user's.
        let beachcomber_dir = comb_config::beachcomber_config_dir().unwrap();
        fs::write(
            beachcomber_dir.join("config.toml"),
            "[client.providers.scanline]\ntemplate.context_bar = \"mine\"\n",
        )
        .unwrap();
        state.generator_version = 0;
        let outcome = resync_if_needed(&mut state, &state_p, &colors);
        assert!(outcome.ran && outcome.wrote);
        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated.contains("\ncontext_bar = "));
        assert!(generated.contains("\nmodel = "));
    });
}

#[test]
fn a_failed_write_persists_nothing_and_the_next_render_retries() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let colors = ColorConfig::default();

        // One good resync, so the generated file and the state both exist.
        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &colors).ran);
        let generated = generated_path().unwrap();
        let conf_d = generated.parent().unwrap().to_path_buf();
        let fingerprint_after_success = state.generated_fingerprint;
        let palette_after_success = state.palette;

        // The file on disk goes stale and the palette changes — both real
        // triggers — but conf.d is now read-only, so the rewrite cannot land.
        fs::write(&generated, "# stale\n").unwrap();
        let recoloured = ColorConfig {
            green: Rgb(1, 2, 3),
            ..ColorConfig::default()
        };
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        let writable = perms.mode();
        perms.set_mode(0o500);
        fs::set_permissions(&conf_d, perms).unwrap();

        let outcome = resync_if_needed(&mut state, &state_p, &recoloured);
        assert!(outcome.ran, "the trigger fired");
        assert!(!outcome.wrote, "but the write failed");
        assert_eq!(fs::read_to_string(&generated).unwrap(), "# stale\n");
        assert_eq!(
            state.palette, palette_after_success,
            "state must NOT record the new palette over a file that was never written"
        );
        assert_eq!(state.generated_fingerprint, fingerprint_after_success);

        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        perms.set_mode(writable);
        fs::set_permissions(&conf_d, perms).unwrap();
        let retry = resync_if_needed(&mut state, &state_p, &recoloured);
        assert!(retry.ran, "the next render must retry");
        assert!(retry.wrote);
    });
}

#[test]
fn resync_triggers_when_the_generated_file_content_drifts() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let colors = ColorConfig::default();

        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &colors).ran);

        // A content comparison, not an existence check: a file that is
        // present but no longer what we wrote must regenerate.
        let generated = generated_path().unwrap();
        fs::write(&generated, "# hand-edited\n").unwrap();
        let outcome = resync_if_needed(&mut state, &state_p, &colors);
        assert!(outcome.ran && outcome.wrote);
        assert_eq!(fs::read_to_string(&generated).unwrap(), default_drop_in());
    });
}

#[test]
fn resync_triggers_on_a_palette_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        assert!(resync_if_needed(&mut state, &state_p, &ColorConfig::default()).ran);
        let recoloured = ColorConfig {
            dir: Rgb(9, 9, 9),
            ..ColorConfig::default()
        };
        let outcome = resync_if_needed(&mut state, &state_p, &recoloured);
        assert!(outcome.ran && outcome.wrote);
        assert!(
            fs::read_to_string(generated_path().unwrap())
                .unwrap()
                .contains("dir = \"#090909\"")
        );
    });
}

#[test]
fn resync_triggers_on_generator_version_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let colors = ColorConfig::default();

        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &colors).ran);

        state.generator_version = 0;
        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
    });
}

#[test]
fn resync_does_not_trigger_when_nothing_changed() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let colors = ColorConfig::default();

        assert!(resync_if_needed(&mut state, &state_p, &colors).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &colors).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &colors).ran);
    });
}

// ─── write_if_changed ───────────────────────────────────────────────────────

#[test]
fn write_if_changed_false_on_identical_and_mtime_unchanged() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nested").join("10-scanline.toml");

    assert!(write_if_changed(&path, "one").unwrap());
    let mtime_after_first = fs::metadata(&path).unwrap().modified().unwrap();

    assert!(!write_if_changed(&path, "one").unwrap());
    let mtime_after_second = fs::metadata(&path).unwrap().modified().unwrap();

    assert_eq!(mtime_after_first, mtime_after_second);
    assert_eq!(fs::read_to_string(&path).unwrap(), "one");

    assert!(write_if_changed(&path, "two").unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
}
