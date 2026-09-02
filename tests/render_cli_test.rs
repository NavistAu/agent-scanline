//! Integration tests for `claude-scanline render bar|spark|span` (Task 6).
//!
//! These spawn the real binary (`env!("CARGO_BIN_EXE_claude-scanline")`) —
//! never call `render_cli::run` in-process — so what's asserted is exactly
//! what a third party invoking `exec()` would see: real stdout/stderr bytes
//! and a real process exit code.
//!
//! For anything beyond the simplest fixed string, "expected" is computed by
//! calling the same library primitives (`paint_bar`, `CellGrid`/`Canvas`)
//! the CLI itself calls, rather than a hand-typed escape sequence — this is
//! itself part of the contract under test: the CLI must route through the
//! exact same painter, not a parallel string formatter.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::config::ColorConfig;
use claude_scanline::grid::{Canvas, CellGrid, CellStyle, Rect};
use claude_scanline::widgets::bar::{BarSpec, paint_bar};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_claude-scanline")
}

fn run(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("failed to exec claude-scanline")
}

/// [`run`], with `input` written to the child's stdin and the pipe then
/// closed — what `exec(…, stdin=…)` does from a jinja call site.
fn run_with_stdin(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn claude-scanline");
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(input.as_bytes())
        .expect("write stdin");
    child.wait_with_output().expect("failed to wait")
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).expect("stdout not utf8")
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).expect("stderr not utf8")
}

/// Builds the one-row ANSI string `paint_bar` produces for `spec`/`palette`
/// at `width` cells — the same construction `render_cli::run_bar` does —
/// plus the trailing `\n` `println!` adds.
fn expected_bar(width: usize, spec: &BarSpec, palette: &ColorConfig) -> String {
    let mut grid = CellGrid::new(width, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: width,
                h: 1,
            },
        );
        paint_bar(&mut canvas, 0, spec, palette);
    }
    format!("{}\n", grid.to_ansi_rows()[0])
}

// ─── render bar ──────────────────────────────────────────────────────────

#[test]
fn render_bar_plain_pct_width_colours() {
    // 5-wide bar, 2 cells filled, red fill, text padded to the full width
    // so the fill color is actually visible (paint_bar only recolors
    // cells `text` reaches — see its doc comment).
    let out = run(&[
        "render", "bar", "--width", "5", "--filled", "2", "--fill", "#ff0000", "--text", "     ",
    ]);
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");

    let expected = expected_bar(
        5,
        &BarSpec {
            text: "     ",
            filled: 2,
            fill: Rgb(0xff, 0x00, 0x00),
            fill_from_right: false,
            marker: None,
            marker_char: '▏',
            marker_fg: None,
        },
        &ColorConfig::default(),
    );
    assert_eq!(stdout(&out), expected);
    // exactly one trailing newline, no double-println
    assert_eq!(stdout(&out).matches('\n').count(), 1);
    assert!(stdout(&out).ends_with('\n'));
}

#[test]
fn render_bar_text_overlay_alignment_and_marker() {
    // 10-wide bar, right-aligned "42%" label (caller pre-pads — alignment
    // is the caller's text formatting, not a BarSpec field), plus a marker.
    let text = format!("{:>10}", "42%");
    let out = run(&[
        "render", "bar", "--width", "10", "--filled", "6", "--fill", "#00aa00", "--text", &text,
        "--marker", "3",
    ]);
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");

    let expected = expected_bar(
        10,
        &BarSpec {
            text: &text,
            filled: 6,
            fill: Rgb(0x00, 0xaa, 0x00),
            fill_from_right: false,
            marker: Some(3),
            marker_char: '▏',
            marker_fg: None,
        },
        &ColorConfig::default(),
    );
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_bar_fill_from_right() {
    let out = run(&[
        "render",
        "bar",
        "--width",
        "8",
        "--filled",
        "3",
        "--fill",
        "#3333ff",
        "--text",
        "        ",
        "--fill-from-right",
    ]);
    assert!(out.status.success());

    let expected = expected_bar(
        8,
        &BarSpec {
            text: "        ",
            filled: 3,
            fill: Rgb(0x33, 0x33, 0xff),
            fill_from_right: true,
            marker: None,
            marker_char: '▏',
            marker_fg: None,
        },
        &ColorConfig::default(),
    );
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_bar_custom_palette_overrides() {
    // --bar-empty/--bar-dark-fg/--bar-label-fg reach paint_bar's palette
    // argument, which isn't part of BarSpec itself.
    let out = run(&[
        "render",
        "bar",
        "--width",
        "4",
        "--filled",
        "2",
        "--fill",
        "#123456",
        "--text",
        "1234",
        "--bar-empty",
        "#010203",
        "--bar-dark-fg",
        "#040506",
        "--bar-label-fg",
        "#070809",
    ]);
    assert!(out.status.success());

    let palette = ColorConfig {
        bar_empty: Rgb(0x01, 0x02, 0x03),
        bar_dark_fg: Rgb(0x04, 0x05, 0x06),
        bar_label_fg: Rgb(0x07, 0x08, 0x09),
        ..ColorConfig::default()
    };

    let expected = expected_bar(
        4,
        &BarSpec {
            text: "1234",
            filled: 2,
            fill: Rgb(0x12, 0x34, 0x56),
            fill_from_right: false,
            marker: None,
            marker_char: '▏',
            marker_fg: None,
        },
        &palette,
    );
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_bar_marker_char_and_fg_override() {
    // Same 10-wide/6-filled/marker-at-3 setup as
    // render_bar_text_overlay_alignment_and_marker, but with a custom
    // marker glyph and a forced fg — the context-bar warning marker's
    // exact shape (spec 2026-09-02).
    let text = format!("{:>10}", "42%");
    let out = run(&[
        "render",
        "bar",
        "--width",
        "10",
        "--filled",
        "6",
        "--fill",
        "#00aa00",
        "--text",
        &text,
        "--marker",
        "3",
        "--marker-char",
        "!",
        "--marker-fg",
        "#ff0000",
    ]);
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");

    let expected = expected_bar(
        10,
        &BarSpec {
            text: &text,
            filled: 6,
            fill: Rgb(0x00, 0xaa, 0x00),
            fill_from_right: false,
            marker: Some(3),
            marker_char: '!',
            marker_fg: Some(Rgb(0xff, 0x00, 0x00)),
        },
        &ColorConfig::default(),
    );
    assert_eq!(stdout(&out), expected);
    // The marker cell itself: '!' glyph, forced red fg, bold — bg still
    // follows fill state (cell 3 is within the 6-cell fill).
    assert!(
        stdout(&out).contains('!'),
        "expected the custom marker glyph in output: {:?}",
        stdout(&out)
    );
}

#[test]
fn render_bar_missing_required_flags_exits_2() {
    let out = run(&["render", "bar", "--width", "5"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
    assert!(stderr(&out).contains("render bar"));
}

#[test]
fn render_bar_unknown_flag_exits_2() {
    let out = run(&[
        "render", "bar", "--width", "5", "--filled", "2", "--fill", "#ff0000", "--bogus",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
    assert!(!stderr(&out).is_empty());
}

#[test]
fn render_bar_help_documents_every_flag() {
    let out = run(&["render", "bar", "--help"]);
    assert!(out.status.success());
    let text = stdout(&out);
    for flag in [
        "--width",
        "--filled",
        "--fill",
        "--text",
        "--marker",
        "--marker-char",
        "--marker-fg",
        "--fill-from-right",
        "--bar-empty",
        "--bar-dark-fg",
        "--bar-label-fg",
    ] {
        assert!(text.contains(flag), "bar --help missing {flag}");
    }
}

// ─── render spark ────────────────────────────────────────────────────────

#[test]
fn render_spark_values_and_color_boundaries() {
    // Levels 0,1 uncolored; --color red starts exactly at the 3rd value
    // (level 2) and covers the 4th (level 3); --color green starts exactly
    // at the 5th value (level 1) and covers the 6th (level 0).
    let out = run(&[
        "render", "spark", "--width", "6", "0", "1", "--color", "#ff0000", "2", "3", "--color",
        "#00ff00", "1", "0",
    ]);
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");

    const RAMP: [char; 4] = ['▁', '▃', '▅', '█'];
    let red = Rgb(0xff, 0x00, 0x00);
    let green = Rgb(0x00, 0xff, 0x00);
    let cells: [(u8, Option<Rgb>); 6] = [
        (0, None),
        (1, None),
        (2, Some(red)),
        (3, Some(red)),
        (1, Some(green)),
        (0, Some(green)),
    ];

    let mut grid = CellGrid::new(6, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: 6,
                h: 1,
            },
        );
        for (i, (level, color)) in cells.iter().enumerate() {
            let style = CellStyle {
                fg: *color,
                ..Default::default()
            };
            canvas.put(i, 0, RAMP[*level as usize], style);
        }
    }
    let expected = format!("{}\n", grid.to_ansi_rows()[0]);
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_spark_width_mismatch_exits_2() {
    let out = run(&["render", "spark", "--width", "3", "0", "1"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
}

#[test]
fn render_spark_value_out_of_range_exits_2() {
    let out = run(&["render", "spark", "--width", "1", "4"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
}

#[test]
fn render_spark_missing_width_exits_2() {
    let out = run(&["render", "spark", "0", "1"]);
    assert_eq!(out.status.code(), Some(2));
}

/// The `-` positional (Task 10): stdin's whitespace-separated tokens are
/// spliced in at that position and parsed exactly as argv would be, `--color`
/// included — so the two invocations below must be byte-identical.
#[test]
fn render_spark_dash_splices_stdin_tokens_like_argv() {
    let argv = run(&[
        "render", "spark", "--width", "6", "0", "1", "--color", "#ff0000", "2", "3", "--color",
        "#00ff00", "1", "0",
    ]);
    assert!(argv.status.success());

    let piped = run_with_stdin(
        &["render", "spark", "--width", "6", "-"],
        "0 1 --color #ff0000 2 3\n--color #00ff00 1 0\n",
    );
    assert!(piped.status.success(), "stderr: {}", stderr(&piped));
    assert_eq!(stdout(&piped), stdout(&argv));
}

/// `-` splices at its own position, so argv tokens on either side of it are
/// kept in order — the property a caller relies on when only the value run
/// itself is dynamic.
#[test]
fn render_spark_dash_keeps_surrounding_argv_order() {
    let piped = run_with_stdin(&["render", "spark", "--width", "4", "3", "-", "0"], "2 1");
    assert!(piped.status.success(), "stderr: {}", stderr(&piped));
    let argv = run(&["render", "spark", "--width", "4", "3", "2", "1", "0"]);
    assert_eq!(stdout(&piped), stdout(&argv));
}

/// A spliced stream whose token count doesn't match `--width` is the same
/// usage error an argv mismatch is — the tokens go through one parser, not
/// two.
#[test]
fn render_spark_dash_width_mismatch_exits_2() {
    let out = run_with_stdin(&["render", "spark", "--width", "5", "-"], "0 1 2");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
}

/// An empty stdin splices nothing — valid only at `--width 0`, which is the
/// degenerate zero-cell row.
#[test]
fn render_spark_dash_empty_stdin_is_a_zero_width_row() {
    let out = run_with_stdin(&["render", "spark", "--width", "0", "-"], "");
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "\n");
}

/// `--help` must not block on a terminal: stdin is read only when a bare `-`
/// is actually present. Run with stdin left open and never written to, so a
/// read would hang the test rather than fail it.
#[test]
fn render_spark_help_never_reads_stdin() {
    let child = Command::new(bin())
        .args(["render", "spark", "--help"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("render spark"));
}

// ─── render span ─────────────────────────────────────────────────────────

#[test]
fn render_span_fg_hand_verified_bytes() {
    // Hand-derived exact bytes, independent of the library-call comparison
    // the other tests use: one green segment "hello" is the whole row, so
    // to_ansi_rows emits reset, the fg SGR, the text, and a final reset.
    let out = run(&["render", "span", "--fg", "#00ff00", "hello"]);
    assert!(out.status.success());
    assert_eq!(stderr(&out), "");
    assert_eq!(
        stdout(&out),
        "\u{1b}[0m\u{1b}[38;2;0;255;0mhello\u{1b}[0m\n"
    );
}

#[test]
fn render_span_fg_bg_bold_dim_groups() {
    let out = run(&[
        "render",
        "span",
        "--fg",
        "#ff0000",
        "--bold",
        "ERROR",
        "--dim",
        " (details)",
    ]);
    assert!(out.status.success());

    let seg1_style = CellStyle {
        fg: Some(Rgb(0xff, 0x00, 0x00)),
        bold: true,
        ..Default::default()
    };
    let seg2_style = CellStyle {
        dim: true,
        ..Default::default()
    };
    let total = visible_width("ERROR") + visible_width(" (details)");
    let mut grid = CellGrid::new(total, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: total,
                h: 1,
            },
        );
        let mut x = 0;
        x += canvas.put_str(x, 0, "ERROR", seg1_style);
        canvas.put_str(x, 0, " (details)", seg2_style);
    }
    let expected = format!("{}\n", grid.to_ansi_rows()[0]);
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_span_bg_only() {
    let out = run(&["render", "span", "--bg", "#0000ff", "block"]);
    assert!(out.status.success());

    let style = CellStyle {
        bg: Some(Rgb(0x00, 0x00, 0xff)),
        ..Default::default()
    };
    let mut grid = CellGrid::new(visible_width("block"), 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: visible_width("block"),
                h: 1,
            },
        );
        canvas.put_str(0, 0, "block", style);
    }
    let expected = format!("{}\n", grid.to_ansi_rows()[0]);
    assert_eq!(stdout(&out), expected);
}

#[test]
fn render_span_dangling_flag_exits_2() {
    let out = run(&["render", "span", "--bold"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
}

#[test]
fn render_span_unknown_flag_exits_2() {
    let out = run(&["render", "span", "--wat", "hi"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn render_span_no_segments_prints_empty_line() {
    let out = run(&["render", "span"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "\n");
}

// ─── dispatch / usage ────────────────────────────────────────────────────

#[test]
fn top_level_help_mentions_all_three_render_commands() {
    let out = run(&["--help"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("render bar"), "{text}");
    assert!(text.contains("render spark"), "{text}");
    assert!(text.contains("render span"), "{text}");
}

#[test]
fn render_bare_and_unknown_subcommand_exit_2() {
    let bare = run(&["render"]);
    assert_eq!(bare.status.code(), Some(2));

    let unknown = run(&["render", "nope"]);
    assert_eq!(unknown.status.code(), Some(2));
}

#[test]
fn render_help_lists_all_three_commands() {
    let out = run(&["render", "--help"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("render bar"));
    assert!(text.contains("render spark"));
    assert!(text.contains("render span"));
}
