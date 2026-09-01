use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use claude_scanline::plugins::{Form, SourceOrigin, discover, normalise_name, probe};
use tempfile::TempDir;

fn write_exec_script(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, "#!/bin/sh\necho hi\n").unwrap();
    let mut perm = fs::metadata(path).unwrap().permissions();
    perm.set_mode(0o755);
    fs::set_permissions(path, perm).unwrap();
}

fn write_installed_plugins(path: &Path, entries: &[(&str, &[&Path])]) {
    let mut plugins = serde_json::Map::new();
    for (key, install_paths) in entries {
        let records: Vec<serde_json::Value> = install_paths
            .iter()
            .map(|p| serde_json::json!({"installPath": p.to_string_lossy()}))
            .collect();
        plugins.insert(key.to_string(), serde_json::Value::Array(records));
    }
    let doc = serde_json::json!({"version": 2, "plugins": plugins});
    fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
}

// ─── normalise_name ─────────────────────────────────────────────────────────

#[test]
fn normalise_examples() {
    assert_eq!(normalise_name("chronoclaude"), "chronoclaude");
    assert_eq!(normalise_name("My-Plugin"), "my_plugin");
}

// ─── probe ──────────────────────────────────────────────────────────────────

#[test]
fn probe_prefers_complex_and_respects_order() {
    let dir = TempDir::new().unwrap();
    // bin/scanline and scripts/scanline both exist; bin/ wins (earlier in
    // the complex order). statusline also exists but complex must win over
    // simple regardless of order.
    write_exec_script(&dir.path().join("bin/scanline"));
    write_exec_script(&dir.path().join("scripts/scanline"));
    write_exec_script(&dir.path().join("statusline"));

    let (form, exec) = probe(dir.path()).expect("should find a widget");
    assert_eq!(form, Form::Complex);
    assert_eq!(exec, dir.path().join("bin/scanline"));
}

#[test]
fn probe_skips_non_executable_and_no_shebang() {
    let dir = TempDir::new().unwrap();

    // `scanline` exists with a shebang but is not executable.
    fs::write(dir.path().join("scanline"), "#!/bin/sh\n").unwrap();

    // `statusline` is executable but has no shebang.
    let sl = dir.path().join("statusline");
    fs::write(&sl, "echo hi\n").unwrap();
    let mut perm = fs::metadata(&sl).unwrap().permissions();
    perm.set_mode(0o755);
    fs::set_permissions(&sl, perm).unwrap();

    assert_eq!(probe(dir.path()), None);
}

// ─── discover ───────────────────────────────────────────────────────────────

#[test]
fn discover_iterates_every_install_record() {
    let root = TempDir::new().unwrap();

    let empty_install = root.path().join("empty");
    fs::create_dir_all(&empty_install).unwrap();

    let good_install = root.path().join("good");
    write_exec_script(&good_install.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(
        &installed,
        &[("widgetplug@mp", &[&empty_install, &good_install])],
    );

    let dropins = root.path().join("widgets");
    let result = discover(&installed, &dropins);

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "widgetplug");
    assert_eq!(result[0].form, Form::Simple);
    assert_eq!(result[0].exec, good_install.join("statusline"));
}

#[test]
fn discover_skips_plugin_key_with_empty_name_part() {
    let root = TempDir::new().unwrap();

    let install = root.path().join("install");
    write_exec_script(&install.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(&installed, &[("@marketplace", &[&install])]);

    let dropins = root.path().join("widgets");
    let result = discover(&installed, &dropins);

    assert!(result.is_empty());
}

#[test]
fn discover_collision_suffixes_marketplace() {
    let root = TempDir::new().unwrap();

    let install_a = root.path().join("a");
    write_exec_script(&install_a.join("statusline"));
    let install_b = root.path().join("b");
    write_exec_script(&install_b.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(
        &installed,
        &[
            ("widgetplug@alpha", &[&install_a]),
            ("widgetplug@beta", &[&install_b]),
        ],
    );

    let dropins = root.path().join("widgets");
    let result = discover(&installed, &dropins);

    let names: Vec<&str> = result.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, vec!["widgetplug", "widgetplug_beta"]);
}

#[test]
fn reserved_name_is_renamed() {
    let root = TempDir::new().unwrap();

    let install = root.path().join("install");
    write_exec_script(&install.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(&installed, &[("scanline@mp", &[&install])]);

    let dropins = root.path().join("widgets");
    write_exec_script(&dropins.join("git/statusline"));

    let result = discover(&installed, &dropins);
    let names: Vec<&str> = result.iter().map(|w| w.name.as_str()).collect();

    assert!(names.contains(&"scanline_mp"), "names: {names:?}");
    assert!(names.contains(&"git_dropin"), "names: {names:?}");
}

#[test]
fn widget_reserved_name_is_renamed() {
    let root = TempDir::new().unwrap();

    let install = root.path().join("install");
    write_exec_script(&install.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(&installed, &[("widget@mp", &[&install])]);

    let dropins = root.path().join("widgets");
    let result = discover(&installed, &dropins);
    let names: Vec<&str> = result.iter().map(|w| w.name.as_str()).collect();

    assert!(names.contains(&"widget_mp"), "names: {names:?}");
}

#[test]
fn dropin_shadows_plugin() {
    let root = TempDir::new().unwrap();

    let install = root.path().join("install");
    write_exec_script(&install.join("statusline"));

    let installed = root.path().join("installed_plugins.json");
    write_installed_plugins(&installed, &[("foo@mp", &[&install])]);

    let dropins = root.path().join("widgets");
    // Complex form, so we can tell it apart from the plugin's simple form.
    write_exec_script(&dropins.join("foo/scanline"));

    let result = discover(&installed, &dropins);

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "foo");
    assert_eq!(result[0].form, Form::Complex);
    assert_eq!(result[0].origin, SourceOrigin::DropIn);
}

#[test]
fn missing_installed_file_yields_dropins_only() {
    let root = TempDir::new().unwrap();

    let installed = root.path().join("does_not_exist.json");

    let dropins = root.path().join("widgets");
    write_exec_script(&dropins.join("mydrop/statusline"));

    let result = discover(&installed, &dropins);

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "mydrop");
    assert_eq!(result[0].origin, SourceOrigin::DropIn);
}
