use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use agent_scanline::ansi::parse_rows;
use agent_scanline::bind::{CombBinder, NativeBinder};
use agent_scanline::collect;
use agent_scanline::color::strip_ansi;
use agent_scanline::comb::{MapDaemon, Memo};
use agent_scanline::config::{
    AppConfig, ColorConfig, DEFAULT_AGY_LAYOUT, DEFAULT_LAYOUT, DEFAULT_STYLE,
};
use agent_scanline::dirty_subdirs::{ScanOptions, scan_dirty_subdirs};
use agent_scanline::render::{RenderInput, render};
use agent_scanline::template::Templates;
use agent_scanline::values::{DirtySubdirsValues, ScanlineValues};
use agent_scanline::widgets::{Avail, native};
use tempfile::TempDir;

mod support;

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .args(args)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed in {}: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q"]);
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    run(&["add", "README.md"]);
    run(&["commit", "-q", "-m", "init"]);
}

#[test]
fn clean_subdirs_returns_empty() {
    let root = TempDir::new().unwrap();
    init_git_repo(&root.path().join("alpha"));
    init_git_repo(&root.path().join("group").join("beta"));

    let res = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(res.count, 0);
    assert!(res.names.is_empty());
    assert!(res.is_empty());
}

#[test]
fn detects_dirty_subdir_at_depth_1_and_depth_3() {
    let root = TempDir::new().unwrap();

    // Depth 1: unstaged modification
    let d1 = root.path().join("repo-d1");
    init_git_repo(&d1);
    fs::write(d1.join("README.md"), "modified\n").unwrap();

    // Depth 2: clean
    init_git_repo(&root.path().join("team").join("clean-d2"));

    // Depth 3: untracked file (e.g. ~/ws/agent/plugins/29c)
    let d3 = root.path().join("agent").join("plugins").join("29c");
    init_git_repo(&d3);
    fs::write(d3.join("untracked.txt"), "new file\n").unwrap();

    // Depth 4: dirty, but beyond default max_depth=3 -> must NOT be included
    let d4 = root.path().join("a").join("b").join("c").join("too-deep");
    init_git_repo(&d4);
    fs::write(d4.join("dirty.txt"), "ignored\n").unwrap();

    let res = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(res.count, 2);
    assert_eq!(res.names, vec!["29c", "repo-d1"]);
}

#[test]
fn root_repo_itself_is_not_counted_as_dirty_subdir() {
    let root = TempDir::new().unwrap();
    init_git_repo(root.path());
    fs::write(root.path().join("README.md"), "root dirty\n").unwrap();

    // Clean child repo (should not be reported)
    init_git_repo(&root.path().join("child-clean"));

    let res = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(res.count, 0);
    assert!(res.names.is_empty());
}

#[test]
fn skips_ignored_directories_and_symlinks() {
    let root = TempDir::new().unwrap();

    for ignored in [
        ".worktrees",
        "_archive",
        "node_modules",
        "target",
        ".venv",
        "dist",
        "build",
    ] {
        let dirty = root.path().join(ignored).join("dirty-inside");
        init_git_repo(&dirty);
        fs::write(dirty.join("untracked.txt"), "dirty\n").unwrap();
    }

    // External dirty repo pointed to by a symlink under root -> must be skipped
    let external = TempDir::new().unwrap();
    let ext_repo = external.path().join("linked-dirty");
    init_git_repo(&ext_repo);
    fs::write(ext_repo.join("untracked.txt"), "dirty\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&ext_repo, root.path().join("symlink-repo")).unwrap();

    // Real dirty repo to verify scanner still finds legitimate repos
    let real_dirty = root.path().join("real-repo");
    init_git_repo(&real_dirty);
    fs::write(real_dirty.join("README.md"), "edited\n").unwrap();

    let res = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(res.count, 1);
    assert_eq!(res.names, vec!["real-repo"]);
}

#[test]
fn stops_descending_into_git_repo_subdirectories() {
    let root = TempDir::new().unwrap();

    // Clean outer repo at depth 1 containing a nested dirty repo at depth 2
    let outer = root.path().join("outer");
    init_git_repo(&outer);
    // Gitignore the nested directory so outer stays clean
    fs::write(outer.join(".gitignore"), "nested/\n").unwrap();
    Command::new("git")
        .current_dir(&outer)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .args(["add", ".gitignore"])
        .output()
        .unwrap();
    Command::new("git")
        .current_dir(&outer)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .args(["commit", "-q", "-m", "ignore nested"])
        .output()
        .unwrap();

    let nested = outer.join("nested");
    init_git_repo(&nested);
    fs::write(nested.join("dirty.txt"), "nested dirty\n").unwrap();

    let res = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(
        res.count, 0,
        "scanner must stop descending once .git is found"
    );
}

#[test]
fn respects_max_repos_cap() {
    let root = TempDir::new().unwrap();
    for name in ["a-repo", "b-repo", "c-repo"] {
        let p = root.path().join(name);
        init_git_repo(&p);
        fs::write(p.join("dirty.txt"), "x\n").unwrap();
    }

    let res = scan_dirty_subdirs(
        root.path(),
        ScanOptions {
            max_depth: 3,
            max_repos: 2,
            time_budget: Duration::from_secs(5),
        },
    );
    assert_eq!(res.count, 2);
    assert_eq!(res.names, vec!["a-repo", "b-repo"]);
}

#[test]
fn daemon_source_shell_command_matches_rust_scanner() {
    let root = TempDir::new().unwrap();
    let d1 = root.path().join("alpha");
    init_git_repo(&d1);
    fs::write(d1.join("dirty.txt"), "x\n").unwrap();

    let d3 = root.path().join("agent").join("plugins").join("29c");
    init_git_repo(&d3);
    fs::write(d3.join("dirty.txt"), "y\n").unwrap();

    let ignored = root.path().join("_archive").join("old-dirty");
    init_git_repo(&ignored);
    fs::write(ignored.join("dirty.txt"), "z\n").unwrap();

    // Evaluate the actual generated daemon Source `data` expression using libbeachcomber!
    let doc: toml::Table = agent_scanline::materialise::generate(&[], &ColorConfig::default())
        .parse()
        .unwrap();
    let data_expr = doc["daemon"]["providers"]["gitstats"]["sources"]["dirty_subdirs"]["data"]
        .as_str()
        .expect("gitstats.sources.dirty_subdirs.data");

    let env = libbeachcomber::engine::engine_env();
    let ctx = std::sync::Arc::new(libbeachcomber::engine::EngineCtx {
        cwd: Some(root.path().to_path_buf()),
        allow_exec: true,
        ..libbeachcomber::engine::EngineCtx::default()
    });
    let val = libbeachcomber::engine::with_ctx(ctx, || {
        libbeachcomber::eval::eval_line(&env, data_expr, &serde_json::json!({}))
    })
    .expect("daemon source data line runs cleanly")
    .expect("daemon source returns a value");

    let parsed: DirtySubdirsValues = serde_json::from_value(val).expect("valid DirtySubdirsValues");
    let rust = scan_dirty_subdirs(root.path(), ScanOptions::default());
    assert_eq!(parsed, rust);
    assert_eq!(parsed.count, 2);
    assert_eq!(parsed.names, vec!["29c", "alpha"]);
}

#[test]
fn widget_hidden_when_clean_and_lights_up_when_dirty() {
    let clean = ScanlineValues::default();
    let w_clean = native("scanline.dirty_subdirs", &clean).expect("native registered");
    assert_eq!(
        w_clean
            .measure(Avail {
                width: None,
                height: None
            })
            .w,
        0
    );
    let clean_cells = support::paint_row(w_clean.as_ref(), 20, &ColorConfig::default());
    assert!(clean_cells.iter().all(|c| c.ch == ' '));

    let dirty = ScanlineValues {
        dirty_subdirs: DirtySubdirsValues {
            count: 2,
            names: vec!["29c".to_string(), "pulse".to_string()],
        },
        ..Default::default()
    };
    let w_dirty = native("scanline.dirty_subdirs", &dirty).expect("native registered");
    let measured = w_dirty.measure(Avail {
        width: None,
        height: None,
    });
    assert_eq!(measured.w, "● 29c +1".chars().count());
    let palette = ColorConfig::default();
    let cells = support::paint_row(w_dirty.as_ref(), 20, &palette);
    let text: String = cells.iter().map(|c| c.ch).collect();
    assert!(text.starts_with("● 29c +1"), "got {text:?}");
    assert_eq!(cells[0].style.fg, Some(palette.orange));
    assert!(cells[0].style.bold);
    assert_eq!(cells[2].style.fg, Some(palette.yellow));
}

#[test]
fn renders_in_default_claude_and_agy_layouts_and_respects_breakpoints() {
    let mut values = ScanlineValues::default();
    values.workspace.path = "~/ws".to_string();
    values.workspace.path_full = "~/ws".to_string();
    values.dirty_subdirs = DirtySubdirsValues {
        count: 2,
        names: vec!["29c".to_string(), "pulse".to_string()],
    };

    let defaults = AppConfig::default().custom_defaults();

    for (name, layout) in [("claude", DEFAULT_LAYOUT), ("agy", DEFAULT_AGY_LAYOUT)] {
        // Wide: visible in row 1 (second row)
        let mut binder = NativeBinder { values: &values };
        let mut input = RenderInput {
            layout_src: layout,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width: 170,
            binder: &mut binder,
        };
        let out = render(&mut input).expect("layout renders");
        let row1 = strip_ansi(&out.rows[1]);
        assert!(
            row1.contains("● 29c +1"),
            "{name} wide layout should show dirty_subdirs: {row1:?}"
        );

        // Narrow (<= 130): dirty_subdirs lives inside #git_identity (col3) and stays visible
        let mut binder = NativeBinder { values: &values };
        let mut input = RenderInput {
            layout_src: layout,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width: 120,
            binder: &mut binder,
        };
        let out_narrow = render(&mut input).expect("narrow layout renders");
        let row1_narrow = strip_ansi(&out_narrow.rows[1]);
        assert!(
            row1_narrow.contains("● 29c +1"),
            "{name} narrow layout (120) should keep dirty_subdirs visible: {row1_narrow:?}"
        );

        // Clean: completely absent at wide width
        let mut clean = values.clone();
        clean.dirty_subdirs = DirtySubdirsValues::default();
        let mut binder = NativeBinder { values: &clean };
        let mut input = RenderInput {
            layout_src: layout,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width: 170,
            binder: &mut binder,
        };
        let out_clean = render(&mut input).expect("clean layout renders");
        let row1_clean = strip_ansi(&out_clean.rows[1]);
        assert!(
            !row1_clean.contains("29c") && !row1_clean.contains("● "),
            "{name} clean layout should not show dirty_subdirs: {row1_clean:?}"
        );
    }

    // Also verify CombBinder renders identically via the generated template.
    let mut daemon: MapDaemon = support::drop_in_daemon();
    daemon.data.insert("git".into(), serde_json::json!({}));
    daemon.data.insert(
        "gitstats".into(),
        serde_json::json!({
            "dirty_subdirs": values.dirty_subdirs,
        }),
    );
    let payload = collect::put_payload(&values, "{}");
    let mut comb = Memo::new(daemon);
    let env = [
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]
    .into_iter()
    .collect();
    let mut templates = Templates::new(
        &mut comb,
        &payload,
        "/ws",
        env,
        std::time::UNIX_EPOCH + Duration::from_secs(values.now),
        false,
    );
    let mut binder = CombBinder {
        values: &values,
        templates: &mut templates,
    };
    let mut input = RenderInput {
        layout_src: DEFAULT_LAYOUT,
        style_src: DEFAULT_STYLE,
        defaults: &defaults,
        width: 170,
        binder: &mut binder,
    };
    let comb_out = render(&mut input).expect("comb layout renders");
    let cells = parse_rows(&comb_out.rows);
    let row1_text: String = cells[1].iter().map(|c| c.ch).collect();
    assert!(
        row1_text.contains("● 29c +1"),
        "comb pipeline should render dirty_subdirs template: {row1_text:?}"
    );
}
