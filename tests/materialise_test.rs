use std::collections::BTreeSet;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use claude_scanline::comb_config;
use claude_scanline::materialise::{
    generate, generated_path, generated_virtual_stanza, load_state, resync_if_needed,
    split_virtual_key, state_path, write_if_changed,
};
use libbeachcomber::eval;
use libbeachcomber::virtual_fields::VirtualFields;
use tempfile::TempDir;

/// The twelve row primitives `materialise` generates a default virtual field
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
    "cache_hit",
    "cache_churn",
];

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

// ─── generate ───────────────────────────────────────────────────────────────

/// A fixed exe path for tests that don't care what gets spliced into the
/// generated virtual expressions, only that `generate` runs without error.
fn test_exe() -> PathBuf {
    PathBuf::from("/opt/claude-scanline")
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
        "{%- set w = widget.width -%}\n{%- set c = scanline.context -%}\n{%- set th = scanline.theme -%}\n{%- set p = c.used_pct | float -%}\n{%- set col = th.green if p < 50 else (th.orange if p <= 80 else th.red) -%}\n{%- set filled = [((p / 100 * w) | round | int), w] | min -%}\n{%- set label = (\"%.0f\" | format(p)) ~ \"% \" -%}\n{%- set pl = label | length -%}\n{%- set mcol = ([((65.0 / 100 * w) | int), w - 1] | min) if (w > 0) else w -%}\n{%- set right_start = [0, w - pl] | max -%}\n{%- set collides = (mcol >= right_start) and (mcol < w) -%}\n{%- set pstart = ([mcol - pl, 0] | max) if collides else right_start -%}\n{%- set pend = mcol if collides else w -%}\n{%- set lbl = label[0:(pend - pstart)] -%}\n{%- set text = (\" \" * pstart) ~ lbl ~ (\" \" * ([0, w - pend] | max)) -%}\n{%- set bfl = [filled, w] | min -%}\n{%- set bns = namespace(s=\"\", c=0, i=0) -%}\n{%- for bz in range(w) -%}\n{%- if bns.c < w -%}\n{%- set bt = text[bns.i:bns.i + 1] -%}\n{%- set bh = bt != \"\" -%}\n{%- set bm = bns.c == (mcol) -%}\n{%- set bd = (\"!\") if (bm and bh) else (bt if bh else \" \") -%}\n{%- set bns.s = bns.s ~ ((bd | fg((th.red if bm else th.bar_dark_fg)) | bg(col) | bold) if (bh and (bns.c < bfl)) else ((bd | fg((th.red if bm else col)) | bg(th.bar_empty) | bold) if (bh and (bm or (bd != \" \"))) else (bd | bg(th.bar_empty)))) -%}\n{%- set bns.c = bns.c + (2 if ((bd == \"\u{26a1}\") or (bd == \"\u{1f4ad}\")) else 1) -%}\n{%- set bns.i = bns.i + 1 -%}\n{%- endif -%}\n{%- endfor -%}\n{{- bns.s -}}"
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
fn generate_includes_virtual_block_for_all_twelve_primitives() {
    let out = generate(&test_exe(), &BTreeSet::new(), &BTreeSet::new());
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
    let out = generate(&test_exe(), &user_defined_virtual, &BTreeSet::new());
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
    let out = generate(&test_exe(), &user_defined_virtual, &BTreeSet::new());
    assert!(!out.contains("[providers.scanline.virtual]"));
}

// ─── generate: gitstats provider stanza ─────────────────────────────────────

#[test]
fn generate_includes_gitstats_provider_stanza() {
    let out = generate(&test_exe(), &BTreeSet::new(), &BTreeSet::new());
    let parsed: toml::Value = toml::from_str(&out).expect("generated TOML must parse");
    let gitstats = parsed["providers"]["gitstats"]
        .as_table()
        .expect("providers.gitstats must be a table");
    assert_eq!(gitstats["scope"].as_str(), Some("path"));
    assert_eq!(gitstats["output"].as_str(), Some("kv"));
    assert!(gitstats["command"].as_str().unwrap().contains("worktree"));
    // The prototype's delta fields were superseded by comb's own lineage
    // source (lines_added_default/lines_removed_default); worktree is the
    // one field comb still lacks.
    assert!(
        !gitstats["command"]
            .as_str()
            .unwrap()
            .contains("delta_added")
    );
    let fields = gitstats["fields"]
        .as_table()
        .expect("fields must be a table");
    assert_eq!(fields.len(), 1);
    assert_eq!(fields["worktree"].as_str(), Some("string"));
    let invalidation = gitstats["invalidation"]
        .as_table()
        .expect("invalidation must be a table");
    assert_eq!(invalidation["poll"].as_str(), Some("30s"));
    assert_eq!(
        invalidation["watch"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![".git/index", ".git/HEAD"]
    );
}

#[test]
fn generate_skips_user_defined_gitstats_provider() {
    let user_defined_providers: BTreeSet<String> = ["gitstats".to_string()].into_iter().collect();
    let out = generate(&test_exe(), &BTreeSet::new(), &user_defined_providers);
    assert!(!out.contains("[providers.gitstats]"));
}

// ─── resync: virtual-field generation and skip semantics ───────────────────

#[test]
fn resync_generates_virtual_defaults_and_a_stale_generated_file_never_self_blocks() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        assert!(resync_if_needed(&mut state, &state_p).ran);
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
        let outcome = resync_if_needed(&mut state, &state_p);
        assert!(outcome.ran);
        assert!(outcome.wrote);

        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated.contains("context_bar = "));
        assert!(generated.contains("model = "));
    });
}

#[test]
fn resync_skips_user_defined_gitstats_provider() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let beachcomber_dir = comb_config::beachcomber_config_dir().unwrap();
        fs::create_dir_all(&beachcomber_dir).unwrap();
        fs::write(
            beachcomber_dir.join("config.toml"),
            "[providers.gitstats]\ncommand = \"echo worktree=mine\"\noutput = \"kv\"\n",
        )
        .unwrap();

        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);
        assert!(resync_if_needed(&mut state, &state_p).ran);

        let generated = fs::read_to_string(generated_path().unwrap()).unwrap();
        assert!(!generated.contains("[providers.gitstats]"));
        assert!(generated.contains("[providers.scanline.virtual]"));
    });
}

#[test]
fn a_failed_write_persists_nothing_and_the_next_render_retries() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        // One good resync, so the generated file and the state both exist.
        assert!(resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);
        let generated = generated_path().unwrap();
        let conf_d = generated.parent().unwrap().to_path_buf();
        let fingerprint_after_success = state.generated_fingerprint;

        // The file on disk goes stale (stands in for anything that leaves it
        // needing a rewrite) and the binary "moves" — both real triggers —
        // but conf.d is now read-only, so the rewrite cannot land.
        fs::write(&generated, "# stale\n").unwrap();
        let moved = PathBuf::from("/somewhere/else/claude-scanline");
        state.exe_path = Some(moved.clone());
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        let writable = perms.mode();
        perms.set_mode(0o500);
        fs::set_permissions(&conf_d, perms).unwrap();

        let outcome = resync_if_needed(&mut state, &state_p);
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
        // (whose expressions would fail the generated-default carve-out's
        // byte-equality check and take the statusline down over a file the
        // user never touched).
        let mut perms = fs::metadata(&conf_d).unwrap().permissions();
        perms.set_mode(writable);
        fs::set_permissions(&conf_d, perms).unwrap();
        let retry = resync_if_needed(&mut state, &state_p);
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

        assert!(resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);

        // The trigger is a content comparison, not an existence check: a
        // file that is present but no longer what we wrote must regenerate.
        let generated = generated_path().unwrap();
        fs::write(&generated, "# hand-edited\n").unwrap();
        let outcome = resync_if_needed(&mut state, &state_p);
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
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        assert!(resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);

        state.exe_path = Some(PathBuf::from("/somewhere/else/claude-scanline"));
        assert!(resync_if_needed(&mut state, &state_p).ran);
    });
}

#[test]
fn resync_triggers_on_generator_version_change() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        assert!(resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);

        state.generator_version = 0;
        assert!(resync_if_needed(&mut state, &state_p).ran);
    });
}

#[test]
fn resync_does_not_trigger_when_nothing_changed() {
    let root = TempDir::new().unwrap();
    with_xdg(root.path(), || {
        let state_p = state_path().unwrap();
        let mut state = load_state(&state_p);

        assert!(resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);
        assert!(!resync_if_needed(&mut state, &state_p).ran);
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
