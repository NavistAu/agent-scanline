use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use claude_scanline::comb::{CachedSource, Fetch, MapSource, Source};
use claude_scanline::comb_config;
use claude_scanline::materialise::{
    build_auto_sources, dropins_fingerprint, generate, generated_path, load_state,
    record_observed_ttls, resync_if_needed, shell_single_quote, state_path, write_if_changed,
};
use claude_scanline::plugins::{Form, SourceOrigin, WidgetSource};
use libbeachcomber::eval;
use libbeachcomber::virtual_fields::{Ref, VirtualFields};
use tempfile::TempDir;

fn source(name: &str, form: Form, exec: &str) -> WidgetSource {
    WidgetSource {
        name: name.to_string(),
        form,
        exec: PathBuf::from(exec),
        origin: SourceOrigin::DropIn,
    }
}

fn write_exec_script(path: &Path, shebang: bool, executable: bool) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let body = if shebang {
        "#!/bin/sh\necho hi\n"
    } else {
        "echo hi\n"
    };
    fs::write(path, body).unwrap();
    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn write_installed_plugins(path: &Path, entries: &[(&str, &Path)]) {
    let mut plugins = serde_json::Map::new();
    for (key, install_path) in entries {
        plugins.insert(
            key.to_string(),
            serde_json::Value::Array(vec![
                serde_json::json!({"installPath": install_path.to_string_lossy()}),
            ]),
        );
    }
    let doc = serde_json::json!({"version": 2, "plugins": plugins});
    fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
}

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

// ─── shell_single_quote ─────────────────────────────────────────────────────

#[test]
fn quote_handles_spaces_and_single_quotes() {
    assert_eq!(shell_single_quote("abc"), "'abc'");
    assert_eq!(shell_single_quote("a b"), "'a b'");
    assert_eq!(shell_single_quote("it's"), r"'it'\''s'");
}

// ─── generate ───────────────────────────────────────────────────────────────

#[test]
fn generate_skips_user_defined_provider_names() {
    let sources = vec![source("foo", Form::Simple, "/bin/foo")];
    let user_defined: BTreeSet<String> = ["foo".to_string()].into_iter().collect();
    let out = generate(&sources, &HashMap::new(), &user_defined);
    assert!(!out.contains("[providers.foo]"));
}

#[test]
fn generate_simple_and_complex_round_trip() {
    let sources = vec![
        source("x", Form::Simple, "/bin/x"),
        source("y", Form::Complex, "/bin/y"),
    ];
    let ttls: HashMap<String, String> = [("y".to_string(), "3s".to_string())].into_iter().collect();
    let out = generate(&sources, &ttls, &BTreeSet::new());

    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");
    assert_eq!(parsed["providers"]["x"]["output"].as_str(), Some("text"));
    assert_eq!(
        parsed["providers"]["y"]["invalidation"]["poll"].as_str(),
        Some("3s")
    );
}

#[test]
fn generate_escapes_path_with_double_quote() {
    let weird = source("weird", Form::Complex, "/tmp/weird\"name/scanline");
    let out = generate(&[weird], &HashMap::new(), &BTreeSet::new());

    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");
    let command = parsed["providers"]["weird"]["command"]
        .as_str()
        .expect("command must be a string");
    // Transcribed from the plan, not captured from the implementation —
    // this is the assertion that pins the double-braced template literal.
    assert_eq!(
        command,
        "comb eval '{{ scanline.stdin }}' | '/tmp/weird\"name/scanline'"
    );

    // The property that actually matters: the embedded template must
    // resolve to exactly one daemon ref, `scanline.stdin` — single braces
    // would yield zero refs and `comb eval` would emit the template text
    // itself instead of the session JSON.
    let embedded = command
        .split('\'')
        .nth(1)
        .expect("a single-quoted template");
    let refs = eval::daemon_refs(embedded, &VirtualFields::defaults_only()).unwrap();
    assert_eq!(
        refs,
        vec![Ref::Resolved("scanline".to_string(), "stdin".to_string())]
    );
}

#[test]
fn generate_skips_source_with_empty_name() {
    let sources = vec![source("", Form::Simple, "/bin/x")];
    let out = generate(&sources, &HashMap::new(), &BTreeSet::new());
    assert!(!out.contains("[providers.]"));
    assert!(toml::from_str::<toml::Value>(&out).is_ok());
}

#[test]
fn generate_declares_fields_per_form() {
    let sources = vec![
        source("simp", Form::Simple, "/bin/simp"),
        source("comp", Form::Complex, "/bin/comp"),
    ];
    let out = generate(&sources, &HashMap::new(), &BTreeSet::new());
    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");

    let simple_fields = parsed["providers"]["simp"]["fields"]
        .as_table()
        .expect("fields must be a table");
    assert_eq!(simple_fields.len(), 1);
    assert_eq!(simple_fields["value"].as_str(), Some("string"));

    let complex_fields = parsed["providers"]["comp"]["fields"]
        .as_table()
        .expect("fields must be a table");
    assert_eq!(complex_fields.len(), 2);
    assert_eq!(complex_fields["widgets"].as_str(), Some("string"));
    assert_eq!(complex_fields["ttl"].as_str(), Some("string"));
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

// ─── resync_if_needed ───────────────────────────────────────────────────────

#[test]
fn resync_triggers_on_installed_mtime_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let user_defined = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);

        // Rewrite installed_plugins.json — content differs, so mtime moves.
        write_installed_plugins(&installed, &[("someone", Path::new("/nonexistent"))]);
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
    });
}

#[test]
fn resync_does_not_trigger_when_nothing_changed() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let user_defined = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
    });
}

#[test]
fn resync_triggers_on_dropin_chmod() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        // Not executable yet — probe() will skip it.
        write_exec_script(&dropins.join("mydrop").join("statusline"), true, false);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let user_defined = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!state.sources.iter().any(|s| s.name == "mydrop"));

        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);

        fs::set_permissions(
            dropins.join("mydrop").join("statusline"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(state.sources.iter().any(|s| s.name == "mydrop"));
    });
}

#[test]
fn resync_triggers_on_dropin_shebang_edit() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        // Executable but no shebang — probe() will skip it.
        write_exec_script(&dropins.join("mydrop").join("statusline"), false, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let user_defined = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!state.sources.iter().any(|s| s.name == "mydrop"));

        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);

        write_exec_script(&dropins.join("mydrop").join("statusline"), true, true);

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(state.sources.iter().any(|s| s.name == "mydrop"));
    });
}

#[test]
fn resync_triggers_when_observed_ttl_differs_from_generated() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        write_exec_script(&dropins.join("mydrop").join("scanline"), true, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let user_defined = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert_eq!(
            state.generated_ttls.get("mydrop").map(String::as_str),
            Some("1s")
        );

        let seen: HashMap<String, String> = [("mydrop".to_string(), "5s".to_string())]
            .into_iter()
            .collect();
        record_observed_ttls(&mut state, &state_p, &seen);

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert_eq!(
            state.generated_ttls.get("mydrop").map(String::as_str),
            Some("5s")
        );
    });
}

#[test]
fn resync_settles_ttl_drift_once_source_leaves_generated_set() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        write_exec_script(&dropins.join("mydrop").join("scanline"), true, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        // 1: discovers "mydrop", generated_ttls["mydrop"] = "1s".
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        // The daemon reports a different ttl than what was generated.
        let seen: HashMap<String, String> = [("mydrop".to_string(), "5s".to_string())]
            .into_iter()
            .collect();
        record_observed_ttls(&mut state, &state_p, &seen);

        // 2: ttl drift while "mydrop" is still generated — settles
        // generated_ttls to "5s" and retain is a no-op (still generated).
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert_eq!(
            state.observed_ttls.get("mydrop").map(String::as_str),
            Some("5s")
        );

        // Now a user-defined [providers.mydrop] shadows it — "mydrop"
        // drops out of generated_ttls entirely.
        let shadowed: BTreeSet<String> = ["mydrop".to_string()].into_iter().collect();

        // 3: user_defined changed — triggers, and this is the resync whose
        // retain must drop "mydrop" from observed_ttls now that it's no
        // longer in generated_ttls.
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &shadowed).ran);
        assert!(!state.observed_ttls.contains_key("mydrop"));

        // Without the retain fix, observed_ttls would still hold
        // "mydrop" -> "5s" forever while generated_ttls has no entry for
        // it, so `ttl_drifted` would stay permanently true and these next
        // two calls would (wrongly) keep returning true.
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &shadowed).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &shadowed).ran);
    });
}

#[test]
fn resync_falls_back_to_default_ttl_when_observed_is_malformed() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        write_exec_script(&dropins.join("mydrop").join("scanline"), true, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        // Seed `observed_ttls` directly (bypassing `record_observed_ttls`,
        // which now refuses to store exactly this) — this test is about
        // `resync_if_needed`'s own defensive fallback to "1s" when
        // generating, independent of that filter, in case a malformed
        // value ever reaches `observed_ttls` by some other path (e.g.
        // state persisted by an older binary).
        state
            .observed_ttls
            .insert("mydrop".to_string(), "not-a-ttl".to_string());

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert_eq!(
            state.generated_ttls.get("mydrop").map(String::as_str),
            Some("1s")
        );
        let generated_content = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated_content.contains("not-a-ttl"));
    });
}

#[test]
fn record_observed_ttls_rejects_malformed_ttl_and_resync_does_not_loop() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        write_exec_script(&dropins.join("mydrop").join("scanline"), true, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        // 1: discovers "mydrop", generated_ttls["mydrop"] = "1s".
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        // The daemon reports a malformed ttl. `record_observed_ttls` must
        // reject it rather than store it — storing it would leave
        // `observed_ttls["mydrop"]` permanently mismatched against
        // `generated_ttls["mydrop"]`'s "1s" fallback, so `ttl_drifted`
        // would stay true forever and every render would pay a full
        // discover + state write.
        let seen: HashMap<String, String> = [("mydrop".to_string(), "not-a-ttl".to_string())]
            .into_iter()
            .collect();
        record_observed_ttls(&mut state, &state_p, &seen);
        assert!(!state.observed_ttls.contains_key("mydrop"));

        // 2, 3: nothing actually changed, so no resync — the regression
        // this test pins.
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
    });
}

#[test]
fn resync_triggers_when_user_defined_set_changes() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);
        write_exec_script(&dropins.join("mydrop").join("statusline"), true, true);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(state.sources.iter().any(|s| s.name == "mydrop"));
        let generated_content = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(generated_content.contains("[providers.mydrop]"));

        // Now the user hand-writes [providers.mydrop] in beachcomber's own
        // config.toml.
        let beachcomber_dir = comb_config::beachcomber_config_dir().unwrap();
        fs::create_dir_all(&beachcomber_dir).unwrap();
        fs::write(
            beachcomber_dir.join("config.toml"),
            "[providers.mydrop]\ncommand = \"echo hi\"\n",
        )
        .unwrap();
        let user_defined = comb_config::user_provider_names_in(&beachcomber_dir);
        assert!(user_defined.contains("mydrop"));

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &user_defined).ran);
        assert!(!state.sources.iter().any(|s| s.name == "mydrop"));
        let generated_content = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated_content.contains("[providers.mydrop]"));
    });
}

// ─── dropins_fingerprint ────────────────────────────────────────────────────

#[test]
fn dropins_fingerprint_none_when_dir_missing() {
    let dir = TempDir::new().unwrap();
    assert_eq!(dropins_fingerprint(&dir.path().join("nope")), None);
}

// ─── build_auto_sources ─────────────────────────────────────────────────────

/// Wraps a `Source`, counting every `get` call it forwards — used to prove a
/// seeded key never reaches `inner`. `calls` is a `&Cell` rather than an
/// owned field so the test can still read it while this spy (and whatever
/// wraps it) holds the only `&mut` path to itself.
struct CountingSource<'a> {
    inner: &'a mut dyn Source,
    calls: &'a Cell<u32>,
}

impl Source for CountingSource<'_> {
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
        self.calls.set(self.calls.get() + 1);
        self.inner.get(key)
    }

    fn available(&self) -> bool {
        self.inner.available()
    }
}

#[test]
fn build_auto_sources_simple_complex_and_miss() {
    let mut map = MapSource::default();
    map.insert(
        "clockplug",
        serde_json::json!({
            "widgets": {"clock": {"kind": "template", "text": "14:22"}},
            "ttl": "2s"
        }),
    );
    // "gone" is Complex but has no data in the map at all — a miss on
    // `.widgets` must yield no entries and no `seen` entry, not a panic.
    let sources = vec![
        source("chronoclaude", Form::Simple, "/bin/chronoclaude"),
        source("clockplug", Form::Complex, "/bin/clockplug"),
        source("gone", Form::Complex, "/bin/gone"),
    ];

    let (auto, seen) = build_auto_sources(&sources, &mut map);

    assert_eq!(
        auto,
        vec![
            ("chronoclaude".to_string(), "chronoclaude.value".to_string()),
            (
                "clockplug-clock".to_string(),
                "clockplug.widgets.clock".to_string()
            ),
        ]
    );
    assert_eq!(seen.len(), 1);
    assert_eq!(seen.get("clockplug").map(String::as_str), Some("2s"));
    assert!(!seen.contains_key("gone"));
}

#[test]
fn build_auto_sources_seeds_widget_keys_so_binder_get_is_a_cache_hit() {
    let mut map = MapSource::default();
    map.insert(
        "clockplug",
        serde_json::json!({
            "widgets": {"clock": {"kind": "template", "text": "14:22"}},
            "ttl": "1s"
        }),
    );
    let calls = Cell::new(0u32);
    let mut counting = CountingSource {
        inner: &mut map,
        calls: &calls,
    };
    let mut cached = CachedSource::new(&mut counting);

    let sources = vec![source("clockplug", Form::Complex, "/bin/clockplug")];
    let (auto, _seen) = build_auto_sources(&sources, &mut cached);
    assert_eq!(auto.len(), 1);

    let calls_after_build = calls.get();
    assert!(calls_after_build > 0);

    // The binder-shaped get for the exact widget key `build_auto_sources`
    // already fetched and seeded — zero additional inner calls.
    let (value, fetch) = cached.get("clockplug.widgets.clock");
    assert!(value.is_some());
    assert_eq!(
        fetch,
        Fetch::Hit {
            stale: false,
            age_ms: 0
        }
    );
    assert_eq!(
        calls.get(),
        calls_after_build,
        "a seeded key must be answered from the cache, not a second inner call"
    );
}
