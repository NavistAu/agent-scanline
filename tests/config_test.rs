use claude_scanline::color::Rgb;
use claude_scanline::config::{
    self, AppConfig, DEFAULT_LAYOUT, DEFAULT_STYLE, EjectStatus, SessionColorMode,
    load_config_from_str,
};
use tempfile::TempDir;

#[test]
fn parse_full_config() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-abc123"
anthropic_org_id = "org-xyz"

[currency]
code = "USD"
fixed_rate = 1.5

[credits]
limit = 100.0
"#;
    let config = load_config_from_str(toml).expect("should parse full config");
    assert_eq!(config.auth.anthropic_admin_key, "sk-ant-admin-abc123");
    assert_eq!(config.auth.anthropic_org_id, "org-xyz");
    assert_eq!(config.currency.code, "USD");
    assert_eq!(config.currency.fixed_rate, Some(1.5));
    assert_eq!(config.credits.limit, 100.0);
}

#[test]
fn parse_config_with_cmd_prefix() {
    let toml = r#"
[auth]
anthropic_admin_key = "cmd:op read op://vault/item/field"
anthropic_org_id = "org-abc"
"#;
    let config = load_config_from_str(toml).expect("should parse config with cmd prefix");
    assert_eq!(
        config.auth.anthropic_admin_key,
        "cmd:op read op://vault/item/field"
    );
}

#[test]
fn parse_config_with_fixed_rate() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-test"
anthropic_org_id = "org-test"

[currency]
code = "EUR"
fixed_rate = 0.62
"#;
    let config = load_config_from_str(toml).expect("should parse config with fixed rate");
    assert_eq!(config.currency.code, "EUR");
    assert_eq!(config.currency.fixed_rate, Some(0.62));
}

#[test]
fn config_defaults_when_missing_optional() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-only"
anthropic_org_id = "org-only"
"#;
    let config = load_config_from_str(toml).expect("should parse config with only auth");
    assert_eq!(config.auth.anthropic_admin_key, "sk-ant-admin-only");
    // currency defaults
    assert_eq!(config.currency.code, "AUD");
    assert_eq!(config.currency.fixed_rate, None);
    // credits defaults
    assert_eq!(config.credits.limit, 0.0);
}

#[test]
fn unknown_display_table_is_ignored() {
    // `display.column_borders` moved to CSS (Task 12); an old config file
    // that still has a [display] table must not fail to parse.
    let toml = r#"
[display]
column_borders = true
"#;
    load_config_from_str(toml).expect("an unknown [display] table should be ignored, not an error");
}

#[test]
fn custom_defaults_emit_twelve_palette_names() {
    let defaults = AppConfig::default().custom_defaults();
    assert_eq!(defaults.len(), 12);
    for (name, value) in &defaults {
        assert!(
            name.starts_with("--"),
            "expected a custom property name, got {name:?}"
        );
        assert!(
            value.starts_with('#'),
            "expected a hex color, got {value:?}"
        );
    }
}

#[test]
fn session_color_defaults_halves_each_channel() {
    let defaults = config::session_color_defaults(Rgb(0x80, 0x40, 0x20));
    assert_eq!(
        defaults,
        vec![
            ("--session-color".to_string(), "#804020".to_string()),
            ("--session-color-dim".to_string(), "#402010".to_string()),
        ]
    );
}

// ─── [color] session mode (Plan 3, Task 3) ──────────────────────────────────

#[test]
fn config_color_section_defaults_to_follow() {
    // No [color] table at all.
    let config = load_config_from_str("").unwrap();
    assert_eq!(config.color.session, SessionColorMode::Follow);

    // An empty [color] table.
    let config = load_config_from_str("[color]\n").unwrap();
    assert_eq!(config.color.session, SessionColorMode::Follow);

    // Explicit session = "follow".
    let config = load_config_from_str("[color]\nsession = \"follow\"\n").unwrap();
    assert_eq!(config.color.session, SessionColorMode::Follow);
}

#[test]
fn config_color_session_hash_parses() {
    let config = load_config_from_str("[color]\nsession = \"hash\"\n").unwrap();
    assert_eq!(config.color.session, SessionColorMode::Hash);
}

/// Points `XDG_CONFIG_HOME` at a fresh temp dir for the duration of `f`, so
/// `layout_path`/`style_path`/`load_layout_sources`/`eject` all operate
/// against an isolated `claude-scanline/` directory instead of the real
/// user config.
fn with_config_home<R>(f: impl FnOnce(&std::path::Path) -> R) -> R {
    let dir = TempDir::new().unwrap();
    let config_home = dir.path().join("config");
    let scanline_dir = config_home.join("claude-scanline");
    temp_env::with_var(
        "XDG_CONFIG_HOME",
        Some(config_home.to_str().unwrap()),
        || f(&scanline_dir),
    )
}

#[test]
fn load_layout_sources_falls_back_per_file() {
    with_config_home(|scanline_dir| {
        // Neither file present -> both defaults.
        let sources = config::load_layout_sources();
        assert_eq!(sources.layout, DEFAULT_LAYOUT);
        assert_eq!(sources.style, DEFAULT_STYLE);
        assert!(!sources.layout_from_file);
        assert!(!sources.style_from_file);

        // Only layout.html present -> layout from disk, style still default.
        std::fs::create_dir_all(scanline_dir).unwrap();
        std::fs::write(
            scanline_dir.join("layout.html"),
            "<statusline></statusline>",
        )
        .unwrap();
        let sources = config::load_layout_sources();
        assert_eq!(sources.layout, "<statusline></statusline>");
        assert_eq!(sources.style, DEFAULT_STYLE);
        assert!(sources.layout_from_file);
        assert!(!sources.style_from_file);

        // Both present -> both from disk.
        std::fs::write(scanline_dir.join("style.css"), "#custom { width: 1 }").unwrap();
        let sources = config::load_layout_sources();
        assert_eq!(sources.layout, "<statusline></statusline>");
        assert_eq!(sources.style, "#custom { width: 1 }");
        assert!(sources.layout_from_file);
        assert!(sources.style_from_file);
    });
}

#[test]
#[cfg(unix)]
fn load_layout_sources_unreadable_file_falls_back_and_warns_on_stderr() {
    // Regression: an existing-but-unreadable style.css used to fall back to
    // the built-in default silently (only a debug-gated log line) — spec §7
    // requires this be visible unconditionally, via an `eprintln!` in
    // `load_layout_sources` itself (see its source). This test only pins
    // the fallback value; it can't capture `eprintln!`'s stderr output
    // in-process.
    use std::os::unix::fs::PermissionsExt;

    with_config_home(|scanline_dir| {
        std::fs::create_dir_all(scanline_dir).unwrap();
        let style_path = scanline_dir.join("style.css");
        std::fs::write(&style_path, "").unwrap();
        std::fs::set_permissions(&style_path, std::fs::Permissions::from_mode(0o000)).unwrap();

        let sources = config::load_layout_sources();
        assert_eq!(sources.style, DEFAULT_STYLE);
        assert!(!sources.style_from_file);

        std::fs::set_permissions(&style_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    });
}

#[test]
fn eject_writes_and_refuses_overwrite() {
    with_config_home(|_scanline_dir| {
        let outcome = config::eject(false).unwrap();
        assert_eq!(outcome.layout.1.unwrap(), EjectStatus::Wrote);
        assert_eq!(outcome.style.1.unwrap(), EjectStatus::Wrote);
        assert_eq!(
            std::fs::read_to_string(&outcome.layout.0).unwrap(),
            DEFAULT_LAYOUT
        );
        assert_eq!(
            std::fs::read_to_string(&outcome.style.0).unwrap(),
            DEFAULT_STYLE
        );

        // A user edit survives a second eject without --force.
        std::fs::write(&outcome.layout.0, "custom-layout").unwrap();
        let outcome2 = config::eject(false).unwrap();
        assert_eq!(outcome2.layout.1.unwrap(), EjectStatus::Skipped);
        assert_eq!(outcome2.style.1.unwrap(), EjectStatus::Skipped);
        assert_eq!(
            std::fs::read_to_string(&outcome2.layout.0).unwrap(),
            "custom-layout"
        );

        // --force overwrites it.
        let outcome3 = config::eject(true).unwrap();
        assert_eq!(outcome3.layout.1.unwrap(), EjectStatus::Wrote);
        assert_eq!(
            std::fs::read_to_string(&outcome3.layout.0).unwrap(),
            DEFAULT_LAYOUT
        );
    });
}

#[test]
fn eject_reports_per_file_io_errors_with_the_path() {
    with_config_home(|scanline_dir| {
        // Create the layout path as a directory so writing a file there
        // fails, while style.css (a plain file) still succeeds — proving
        // the two outcomes are independent and the error names its path.
        // `force: true` so `eject_one` actually attempts the write instead
        // of short-circuiting on "already exists".
        std::fs::create_dir_all(scanline_dir.join("layout.html")).unwrap();

        let outcome = config::eject(true).unwrap();
        let err = outcome.layout.1.unwrap_err();
        assert!(
            err.to_string().contains("layout.html"),
            "error should name the failing path, got {err}"
        );
        assert_eq!(outcome.style.1.unwrap(), EjectStatus::Wrote);
        assert_eq!(
            std::fs::read_to_string(&outcome.style.0).unwrap(),
            DEFAULT_STYLE
        );
    });
}
