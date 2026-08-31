use claude_scanline::comb_config::{user_provider_names_in, user_virtual_fields_in};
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
