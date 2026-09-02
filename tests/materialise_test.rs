use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use claude_scanline::comb::{CachedSource, Fetch, MapSource, Source};
use claude_scanline::comb_config;
use claude_scanline::materialise::{
    build_auto_sources, dropins_fingerprint, generate, generated_path, generated_virtual_stanza,
    load_state, record_observed_ttls, resync_if_needed, shell_single_quote, split_virtual_key,
    state_path, write_if_changed,
};
use claude_scanline::plugins::{Form, SourceOrigin, WidgetSource};
use libbeachcomber::eval;
use libbeachcomber::virtual_fields::{Ref, VirtualFields};
use tempfile::TempDir;

/// The ten row primitives `materialise` generates a default virtual field
/// for — kept in test code as a plain literal rather than importing a
/// shared list, since the point of several tests below is to pin the exact
/// set the implementation produces.
const GENERATED_ROW_PRIMITIVES: &[&str] = &[
    "context_bar",
    "model",
    "rate_5h",
    "rate_7d",
    "git_changes",
    "git_branch",
    "claude_changes",
    "cwd",
    "api_sparkline",
    "api_status",
];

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

/// A fixed exe path for tests that don't care what gets spliced into the
/// generated virtual expressions, only that `generate` runs without error.
fn test_exe() -> PathBuf {
    PathBuf::from("/opt/claude-scanline")
}

#[test]
fn generate_skips_user_defined_provider_names() {
    let sources = vec![source("foo", Form::Simple, "/bin/foo")];
    let user_defined: BTreeSet<String> = ["foo".to_string()].into_iter().collect();
    let out = generate(
        &sources,
        &HashMap::new(),
        &user_defined,
        &test_exe(),
        &BTreeSet::new(),
    );
    assert!(!out.contains("[providers.foo]"));
}

#[test]
fn generate_simple_and_complex_round_trip() {
    let sources = vec![
        source("x", Form::Simple, "/bin/x"),
        source("y", Form::Complex, "/bin/y"),
    ];
    let ttls: HashMap<String, String> = [("y".to_string(), "3s".to_string())].into_iter().collect();
    let out = generate(
        &sources,
        &ttls,
        &BTreeSet::new(),
        &test_exe(),
        &BTreeSet::new(),
    );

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
    let out = generate(
        &[weird],
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &BTreeSet::new(),
    );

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
    let out = generate(
        &sources,
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &BTreeSet::new(),
    );
    assert!(!out.contains("[providers.]"));
    assert!(toml::from_str::<toml::Value>(&out).is_ok());
}

#[test]
fn generate_declares_fields_per_form() {
    let sources = vec![
        source("simp", Form::Simple, "/bin/simp"),
        source("comp", Form::Complex, "/bin/comp"),
    ];
    let out = generate(
        &sources,
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &BTreeSet::new(),
    );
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

// ─── split_virtual_key ──────────────────────────────────────────────────────

#[test]
fn split_virtual_key_two_segment() {
    assert_eq!(
        split_virtual_key("scanline.context_bar"),
        Some(("scanline", "context_bar"))
    );
}

#[test]
fn split_virtual_key_three_segment_returns_none() {
    assert_eq!(split_virtual_key("p.widgets.clock"), None);
}

#[test]
fn split_virtual_key_no_dot_returns_none() {
    assert_eq!(split_virtual_key("nodot"), None);
}

// ─── generated_virtual_stanza ───────────────────────────────────────────────

#[test]
fn generated_virtual_stanza_context_bar_pinned_bytes() {
    let exe = PathBuf::from("/opt/claude-scanline");
    let expr = generated_virtual_stanza("scanline", "context_bar", &exe).unwrap();
    assert_eq!(
        expr,
        "{%- set w = widget.width -%}{%- set c = scanline.context -%}{%- set th = scanline.theme -%}{%- set p = c.used_pct | float -%}{%- set col = th.green if p < 50 else (th.orange if p <= 80 else th.red) -%}{%- set filled = [((p / 100 * w) | round | int), w] | min -%}{%- set label = (\"%.0f\" | format(p)) ~ \"% \" -%}{%- set pl = label | length -%}{%- set mcol = ([((65.0 / 100 * w) | int), w - 1] | min) if (p >= 65 and w > 0) else w -%}{%- set right_start = [0, w - pl] | max -%}{%- set collides = (mcol >= right_start) and (mcol < w) -%}{%- set pstart = ([mcol - pl, 0] | max) if collides else right_start -%}{%- set pend = mcol if collides else w -%}{%- set lbl = label[0:(pend - pstart)] -%}{%- set text = (\" \" * pstart) ~ lbl ~ (\" \" * ([0, w - pend] | max)) -%}{{- exec(\"/opt/claude-scanline\", \"render\", \"bar\", \"--width\", w, \"--filled\", filled, \"--fill\", col, \"--bar-empty\", th.bar_empty, \"--bar-dark-fg\", th.bar_dark_fg, \"--bar-label-fg\", col, \"--text\", text, \"--marker\", mcol, \"--marker-char\", \"!\", \"--marker-fg\", th.red, timeout_ms=1000) -}}"
    );
}

#[test]
fn generated_virtual_stanza_none_for_session_bar() {
    let exe = test_exe();
    assert_eq!(
        generated_virtual_stanza("scanline", "session_bar", &exe),
        None
    );
}

#[test]
fn generated_virtual_stanza_none_for_unknown_field() {
    let exe = test_exe();
    assert_eq!(
        generated_virtual_stanza("scanline", "nonexistent", &exe),
        None
    );
}

#[test]
fn generated_virtual_stanza_none_for_non_scanline_provider() {
    let exe = test_exe();
    assert_eq!(generated_virtual_stanza("other", "context_bar", &exe), None);
}

#[test]
fn every_primitive_has_a_generated_stanza_except_session_bar() {
    let exe = test_exe();
    for field in GENERATED_ROW_PRIMITIVES {
        assert!(
            generated_virtual_stanza("scanline", field, &exe).is_some(),
            "expected a generated stanza for {field}"
        );
    }
}

/// Compiles under the public `libbeachcomber::eval` surface without ever
/// executing: `exec` is left disabled (the default `EvalContext`), so any
/// reachable `exec(...)` call fails immediately at its own call site with
/// "exec() is disabled..." — an eval error, never one of the two ABI-pinned
/// "… compile error: " prefixes libbeachcomber uses for genuine syntax
/// failures — and no subprocess is ever spawned. `discover_refs` is a second,
/// independent compile-success signal: it returns `vec![]` when the source
/// fails to compile; every primitive here references at least one
/// `scanline.*`/`widget.*` ref, so a non-empty result also proves
/// compilation succeeded.
///
/// Every primitive is in the TEMPLATE form since Task 10 — `{%- set -%}`
/// locals, `{%- for -%}` loops and slicing are all needed for cell-parity
/// with the natives, and none of the three is available to a bare
/// expression. Pinned here so a primitive silently reverting to the bare
/// form (where a slice would drop every ref) is caught.
#[test]
fn every_generated_expression_compiles() {
    let exe = test_exe();
    for field in GENERATED_ROW_PRIMITIVES {
        let expr = generated_virtual_stanza("scanline", field, &exe)
            .unwrap_or_else(|| panic!("expected a generated stanza for {field}"));
        assert_eq!(
            eval::classify(&expr),
            eval::Form::Template,
            "{field}: expected the template form: {expr}"
        );

        let refs = eval::discover_refs(&expr);
        assert!(
            !refs.is_empty(),
            "{field}: discover_refs returned no refs — the template either failed to compile or \
             has a top-level slice, which MiniJinja's meta-analysis cannot see through: {expr}"
        );

        let vf = VirtualFields::defaults_only();
        let (env_vars, daemon_data) = (HashMap::new(), HashMap::new());
        let ctx = libbeachcomber::virtual_fields::EvalContext::new(&env_vars, &daemon_data);
        if let Err(msg) = eval::evaluate(&expr, &vf, &ctx) {
            assert!(
                !msg.contains("compile error"),
                "{field}: expression failed to compile: {msg}\n{expr}"
            );
        }
    }
}

// ─── generate: virtual block ────────────────────────────────────────────────

#[test]
fn generate_includes_virtual_block_for_all_ten_primitives() {
    let out = generate(
        &[],
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &BTreeSet::new(),
    );
    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");
    let virtual_table = parsed["providers"]["scanline"]["virtual"]
        .as_table()
        .expect("providers.scanline.virtual must be a table");
    assert_eq!(virtual_table.len(), GENERATED_ROW_PRIMITIVES.len());
    for field in GENERATED_ROW_PRIMITIVES {
        assert!(
            virtual_table.contains_key(*field),
            "missing generated virtual field {field}"
        );
    }
    assert!(!virtual_table.contains_key("session_bar"));
}

#[test]
fn generate_skips_user_defined_virtual_field() {
    let user_defined_virtual: BTreeSet<(String, String)> =
        [("scanline".to_string(), "context_bar".to_string())]
            .into_iter()
            .collect();
    let out = generate(
        &[],
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &user_defined_virtual,
    );
    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");
    let virtual_table = parsed["providers"]["scanline"]["virtual"]
        .as_table()
        .expect("providers.scanline.virtual must be a table");
    assert!(!virtual_table.contains_key("context_bar"));
    assert_eq!(virtual_table.len(), GENERATED_ROW_PRIMITIVES.len() - 1);
}

#[test]
fn generate_omits_virtual_table_entirely_when_every_primitive_is_shadowed() {
    let user_defined_virtual: BTreeSet<(String, String)> = GENERATED_ROW_PRIMITIVES
        .iter()
        .map(|f| ("scanline".to_string(), f.to_string()))
        .collect();
    let out = generate(
        &[],
        &HashMap::new(),
        &BTreeSet::new(),
        &test_exe(),
        &user_defined_virtual,
    );
    assert!(!out.contains("[providers.scanline.virtual]"));
}

// ─── resync: virtual-field generation and skip semantics ───────────────────

#[test]
fn resync_generates_virtual_defaults_and_a_stale_generated_file_never_self_blocks() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(generated.contains("[providers.scanline.virtual]"));
        assert!(generated.contains("context_bar = "));
        assert!(generated.contains("model = "));

        // The user hand-writes an override for exactly one field, directly
        // in beachcomber's own config.toml.
        let beachcomber_dir = comb_config::beachcomber_config_dir().unwrap();
        fs::create_dir_all(&beachcomber_dir).unwrap();
        fs::write(
            beachcomber_dir.join("config.toml"),
            "[providers.scanline.virtual]\ncontext_bar = \"'mine'\"\n",
        )
        .unwrap();

        // Force a second resync (simulating a binary upgrade) WITHOUT
        // touching the generated file — conf.d/10-scanline.toml still
        // holds last run's own `context_bar = "..."` entry. A naive "skip
        // names already defined" reader would see that entry and treat
        // context_bar as permanently user-defined from then on; the skip
        // decision must see only the real user override in config.toml.
        state.generator_version = 0;
        let outcome = resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty);
        assert!(outcome.ran);
        assert!(outcome.wrote);

        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated.contains("context_bar = "));
        assert!(generated.contains("model = "));
    });
}

#[test]
fn a_failed_write_persists_nothing_and_the_next_render_retries() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        // One good resync, so the generated file and the state both exist.
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        let generated = generated_path().unwrap();
        let conf_d = generated.parent().unwrap().to_path_buf();
        let fingerprint_after_success = state.generated_fingerprint;

        // The file on disk goes stale (stands in for anything that leaves it
        // needing a rewrite) and the binary "moves" — both real triggers —
        // but conf.d is now read-only, so the rewrite cannot land.
        fs::write(&generated, "# stale\n").unwrap();
        let moved = PathBuf::from("/somewhere/else/claude-scanline");
        state.exe_path = Some(moved.clone());
        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        let writable = perms.mode();
        perms.set_mode(0o500);
        fs::set_permissions(&conf_d, perms).unwrap();

        let outcome = resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty);
        assert!(outcome.ran, "the trigger fired");
        assert!(!outcome.wrote, "but the write failed");
        assert_eq!(
            fs::read_to_string(&generated).unwrap(),
            "# stale\n",
            "the stale file is still on disk"
        );
        assert_eq!(
            state.exe_path.as_deref(),
            Some(moved.as_path()),
            "state must NOT have recorded this binary's exe — that would be a success claim over \
             a file that was never written"
        );
        assert_eq!(
            state.generated_fingerprint, fingerprint_after_success,
            "nor may it fingerprint content that never reached disk"
        );

        // Because nothing success-implying was persisted, the next render
        // retries rather than skipping the resync and reading the stale file
        // (whose expressions would fail Task 9's byte-equality carve-out and
        // take the statusline down over a file the user never touched).
        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        perms.set_mode(writable);
        fs::set_permissions(&conf_d, perms).unwrap();
        let retry = resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty);
        assert!(retry.ran, "the next render must retry");
        assert!(retry.wrote);
    });
}

#[test]
fn resync_triggers_when_the_generated_file_content_drifts() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        // The trigger is a content comparison, not an existence check: a
        // file that is present but no longer what we wrote must regenerate.
        let generated = generated_path().unwrap();
        fs::write(&generated, "# hand-edited\n").unwrap();
        let outcome = resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty);
        assert!(outcome.ran);
        assert!(outcome.wrote);
        assert!(
            fs::read_to_string(&generated)
                .unwrap()
                .contains("[providers.scanline.virtual]")
        );
    });
}

#[test]
fn resync_triggers_on_exe_path_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        state.exe_path = Some(PathBuf::from("/somewhere/else/claude-scanline"));
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
    });
}

#[test]
fn resync_triggers_on_generator_version_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let installed = root.path().join("installed_plugins.json");
        let dropins = root.path().join("widgets");
        write_installed_plugins(&installed, &[]);

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        let empty = BTreeSet::new();

        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
        assert!(!resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);

        state.generator_version = 0;
        assert!(resync_if_needed(&mut state, &state_p, &installed, &dropins, &empty).ran);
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
