// The generated drop-in's templates against the natives they stand in for.
//
// Each test draws one widget through the real resolution path — the
// drop-in `materialise::generate` writes, held by a map daemon, resolved by
// `template::Templates` at the widget's width — paints it as `bind` draws a
// deferred widget, and asserts CELL-FOR-CELL equality against the native's
// paint at the same width and the same `ScanlineValues`. The native is the
// fallback when a template fails, so the two must look the same.
//
// A template that fails here fails the test with its own message: this
// suite resolves directly (`Templates::widget`) rather than through
// `CombBinder::resolve_deferred`, whose fallback to the native would make a
// broken template pass against the very native it is checked against.

mod support;

use std::collections::HashMap;
use std::time::{Duration, UNIX_EPOCH};

use agent_scanline::ansi::parse_fragment;
use agent_scanline::bind::{CombBinder, NativeBinder};
use agent_scanline::collect;
use agent_scanline::color::Rgb;
use agent_scanline::comb::{MapDaemon, Memo};
use agent_scanline::config::{AppConfig, ColorConfig, DEFAULT_LAYOUT, DEFAULT_STYLE};
use agent_scanline::grid::{Cell, CellGrid};
use agent_scanline::render::{RenderInput, render};
use agent_scanline::template::{Templates, as_text};
use agent_scanline::values::*;
use agent_scanline::widgets::native;
use agent_scanline::widgets::renderable::RenderableWidget;

// ─── the daemon ─────────────────────────────────────────────────────────────

/// The terminal every template is resolved for: truecolor, as scanline
/// paints.
fn terminal() -> HashMap<String, String> {
    [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The generated drop-in, with comb's `git`, `gitstats` and `claude_status`
/// holding what `values` holds — as the daemon would for the state the
/// natives draw.
///
/// `staged`/`unstaged` are `(0, files_changed)`: the natives read
/// `files_changed`, the template `staged + unstaged`. `branch_parent` and its
/// line counts are left out together when there is no parent, as comb's
/// `lineage` Source leaves them out.
fn daemon_for(values: &ScanlineValues) -> MapDaemon {
    let g = &values.git;
    let mut git = serde_json::json!({
        "branch": g.branch,
        "ahead": g.ahead,
        "behind": g.behind,
        "dirty": g.dirty,
        "lines_added": g.lines_added,
        "lines_removed": g.lines_removed,
        "staged": 0,
        "unstaged": g.files_changed,
    });
    if let Some(parent) = g.branch_parent.as_deref().filter(|p| !p.is_empty()) {
        git["branch_parent"] = serde_json::json!(parent);
        git["lines_added_parent"] = serde_json::json!(g.lines_added_parent);
        git["lines_removed_parent"] = serde_json::json!(g.lines_removed_parent);
    }
    let mut daemon = support::drop_in_daemon();
    daemon.data.insert("git".into(), git);
    daemon.data.insert(
        "gitstats".into(),
        serde_json::json!({
            "worktree": g.worktree,
            "dirty_subdirs": values.dirty_subdirs,
        }),
    );
    daemon.data.insert(
        "claude_status".into(),
        serde_json::to_value(&values.api_status).unwrap(),
    );
    daemon
}

/// `f` over `Templates` for `values`, as a render builds them.
fn with_templates<R>(values: &ScanlineValues, f: impl FnOnce(&mut Templates<'_>) -> R) -> R {
    let payload = collect::put_payload(values, "raw-stdin-placeholder");
    let mut comb = Memo::new(daemon_for(values));
    let mut templates = Templates::new(
        &mut comb,
        &payload,
        "/repo",
        terminal(),
        UNIX_EPOCH + Duration::from_secs(values.now),
        false,
    );
    f(&mut templates)
}

// ─── painting ───────────────────────────────────────────────────────────────

fn native_row(field: &str, values: &ScanlineValues, width: usize) -> Vec<Cell> {
    let src = format!("scanline.{field}");
    let widget = native(&src, values).unwrap_or_else(|| panic!("no native for {src}"));
    support::paint_row(widget.as_ref(), width, &ColorConfig::default())
}

/// The template's text for `field` at `width`, failing loudly.
fn generated_text(field: &str, values: &ScanlineValues, width: usize) -> String {
    let src = format!("scanline.{field}");
    let value = with_templates(values, |t| t.widget(&src, Some(width)))
        .unwrap_or_else(|e| panic!("{src} failed to resolve at width {width}: {e}"));
    as_text(value.as_ref()).replace('\n', " ")
}

/// The template for `field` drawn at `width` and painted into a
/// `width`-wide row, as `bind` draws a deferred widget.
fn generated_row(field: &str, values: &ScanlineValues, width: usize) -> Vec<Cell> {
    let drawn = RenderableWidget {
        cells: parse_fragment(&generated_text(field, values, width)),
    };
    support::paint_row(&drawn, width, &ColorConfig::default())
}

fn render_cells(cells: &[Cell]) -> String {
    cells
        .iter()
        .map(|c| if c.ch == '\0' { ' ' } else { c.ch })
        .collect()
}

/// The cells' characters, the continuation of a wide one left out.
fn text_of(cells: &[Cell]) -> String {
    cells
        .iter()
        .filter(|c| c.ch != '\0')
        .map(|c| c.ch)
        .collect()
}

fn describe(cell: &Cell) -> String {
    let hex = |c: Option<Rgb>| match c {
        Some(rgb) => rgb.to_hex(),
        None => "-".to_string(),
    };
    format!(
        "{:?} fg={} bg={} b={} d={}",
        cell.ch,
        hex(cell.style.fg),
        hex(cell.style.bg),
        cell.style.bold as u8,
        cell.style.dim as u8
    )
}

/// The whole assertion: generated == native, cell for cell, at `width`.
fn assert_equivalent(field: &str, fixture: &str, values: &ScanlineValues, width: usize) {
    let got = generated_row(field, values, width);
    let want = native_row(field, values, width);
    assert_eq!(
        got.len(),
        want.len(),
        "{field}/{fixture}@{width}: cell count"
    );
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        if g != w {
            panic!(
                "{field}/{fixture}@{width}: cell {i} differs\n  generated: {}\n  native:    {}\n\
                 \n  generated row: {:?}\n  native row:    {:?}\n  raw fragment:  {:?}",
                describe(g),
                describe(w),
                render_cells(&got),
                render_cells(&want),
                generated_text(field, values, width),
            );
        }
    }
}

/// Every fixture × both widths for one primitive.
fn check(field: &str, widths: [usize; 2]) {
    for (name, values) in fixtures() {
        for width in widths {
            assert_equivalent(field, name, &values, width);
        }
    }
}

// ─── fixtures ───────────────────────────────────────────────────────────────

const NOW: u64 = 1758000001; // % 4 == 1, so the spinner frame is '◓'.

fn fixtures() -> Vec<(&'static str, ScanlineValues)> {
    vec![
        ("busy", busy_values()),
        ("overage", overage_values()),
        ("quiet", quiet_values()),
        ("no_5h", no_five_hour_values()),
    ]
}

/// A plan with no 5H window (Ultra): Claude Code sends only `seven_day`.
fn no_five_hour_values() -> ScanlineValues {
    let mut v = busy_values();
    v.rate.five_hour = None;
    v.rate.overage = false;
    v
}

/// A loaded session: dirty repo inside a worktree whose name is a substring of
/// the branch, an active tool and running agents, mixed component statuses,
/// two open incidents, a named session with a long agent name, both model
/// glyphs and a non-default effort.
fn busy_values() -> ScanlineValues {
    ScanlineValues {
        now: NOW,
        context: ContextValues {
            used_pct: 73.4,
            remaining_pct: 26.6,
            size: 200_000,
            exceeds_200k: false,
        },
        model: ModelValues {
            id: "claude-fable-5".to_string(),
            display_name: "Fable".to_string(),
            short: "Fable5-200K".to_string(),
            quota: None,
            fast: true,
            thinking: true,
            effort: Some("high".to_string()),
            output_style: Some("Explanatory".to_string()),
        },
        session: SessionValues {
            id: "equiv-session-0001".to_string(),
            name: Some("statusline".to_string()),
            agent: Some("codereviewer".to_string()),
            color: Rgb(0xcc, 0x66, 0xff),
            color_name: Some("magenta".to_string()),
            color_source: SessionColorSource::Color,
        },
        rate: RateValues {
            five_hour: Some(WindowValues {
                used_pct: 62.0,
                resets_at: NOW + 4200,
            }),
            seven_day: Some(WindowValues {
                used_pct: 88.0,
                resets_at: NOW + 3 * 86_400 + 7200,
            }),
            overage: false,
            overage_amount: None,
        },
        git: GitValues {
            branch: Some("feat/widget-platform-spec".to_string()),
            ahead: 2,
            behind: 1,
            dirty: true,
            modified: 4,
            added: 1,
            deleted: 0,
            untracked: 2,
            lines_added: 137,
            lines_removed: 42,
            files_changed: 9,
            worktree: Some("widget-platform".to_string()),
            branch_parent: None,
            lines_added_parent: 0,
            lines_removed_parent: 0,
        },
        workspace: WorkspaceValues {
            root: "/Users/x/ws/claude".to_string(),
            project_root: "/Users/x/ws/claude".to_string(),
            path: "~/ws/claude".to_string(),
            path_full: "~/ws/claude".to_string(),
            subdir: "plugins/publishable/scanline".to_string(),
            in_worktree: true,
            lines_added: 512,
            lines_removed: 78,
            active_tool: Some("Edit".to_string()),
            running_agents: 2,
        },
        api_status: ApiStatusValues {
            status: statuses(&[
                (WEB, "operational"),
                (API, "degraded_performance"),
                (CLI, "major_outage"),
            ]),
            incidents: vec![
                incident("major", NOW - 9 * 3600, Some(NOW - 6 * 3600)),
                incident("minor", NOW - 4 * 3600, Some(NOW - 3600)),
                // Entirely before the 24h window — must not colour anything.
                incident("critical", NOW - 90 * 3600, Some(NOW - 80 * 3600)),
                // Ongoing: open to now.
                incident("minor", NOW - 2 * 3600, None),
            ],
        },
        vim_mode: Some("INSERT".to_string()),
        messages: Vec::new(),
        // High hit rate (green band, >= 80) with a k-abbreviated churn.
        cache: CacheValues {
            hit_pct: Some(93.0),
            churn: Some(1834),
            ..Default::default()
        },
        pr: None,
        remote_session_id: None,
        host: Default::default(),
        agy: None,
        dirty_subdirs: DirtySubdirsValues {
            count: 2,
            names: vec!["29c".to_string(), "pulse".to_string()],
        },
    }
}

/// Rate-limit overage, past the 200k context ceiling, a per-model quota, a
/// detached worktree with no branch, and a component list missing its middle
/// entry (the positional-mislabel trap).
fn overage_values() -> ScanlineValues {
    ScanlineValues {
        now: NOW,
        context: ContextValues {
            used_pct: 104.2,
            remaining_pct: 0.0,
            size: 200_000,
            exceeds_200k: true,
        },
        model: ModelValues {
            id: "claude-opus-5".to_string(),
            display_name: "Opus".to_string(),
            short: "Opus5-1M".to_string(),
            quota: Some(QuotaValues {
                pct: 55.0,
                resets_at: Some((NOW + 2 * 86_400) as i64),
            }),
            fast: false,
            thinking: true,
            effort: Some("medium".to_string()),
            output_style: Some("Learning".to_string()),
        },
        session: SessionValues {
            id: "equiv-session-0002".to_string(),
            name: None,
            agent: Some("scout".to_string()),
            color: Rgb(0x66, 0xd9, 0xef),
            color_name: None,
            color_source: SessionColorSource::Hash,
        },
        rate: RateValues {
            five_hour: Some(WindowValues {
                used_pct: 100.0,
                resets_at: NOW + 1500,
            }),
            seven_day: Some(WindowValues {
                used_pct: 31.0,
                resets_at: NOW + 6 * 86_400,
            }),
            overage: true,
            overage_amount: Some(OverageValues {
                kind: "balance".to_string(),
                value: 12.5,
                currency: "USD".to_string(),
            }),
        },
        git: GitValues {
            branch: None,
            ahead: 0,
            behind: 0,
            dirty: true,
            modified: 0,
            added: 0,
            deleted: 0,
            untracked: 1,
            lines_added: 0,
            lines_removed: 0,
            files_changed: 0,
            worktree: Some("hotfix".to_string()),
            branch_parent: None,
            lines_added_parent: 0,
            lines_removed_parent: 0,
        },
        workspace: WorkspaceValues {
            root: "/Users/x/ws/other".to_string(),
            project_root: "/Users/x/ws/other".to_string(),
            path: "~/ws/other".to_string(),
            path_full: "~/ws/other".to_string(),
            subdir: "src".to_string(),
            in_worktree: false,
            lines_added: 0,
            lines_removed: 9,
            active_tool: None,
            running_agents: 3,
        },
        api_status: ApiStatusValues {
            status: statuses(&[(WEB, "partial_outage"), (CLI, "operational")]),
            incidents: vec![incident("critical", NOW - 2 * 3600, Some(NOW))],
        },
        vim_mode: None,
        messages: Vec::new(),
        // Low hit rate (red band, < 50) with a plain (sub-1000) churn.
        cache: CacheValues {
            hit_pct: Some(42.0),
            churn: Some(950),
            ..Default::default()
        },
        pr: None,
        remote_session_id: None,
        host: Default::default(),
        agy: None,
        dirty_subdirs: DirtySubdirsValues {
            count: 1,
            names: vec!["scanline".to_string()],
        },
    }
}

/// Everything empty: the rows the natives collapse to nothing.
fn quiet_values() -> ScanlineValues {
    ScanlineValues {
        now: NOW,
        context: ContextValues {
            used_pct: 4.0,
            remaining_pct: 96.0,
            size: 200_000,
            exceeds_200k: false,
        },
        model: ModelValues {
            short: "Sonnet5".to_string(),
            effort: Some("medium".to_string()),
            ..Default::default()
        },
        session: SessionValues {
            id: "equiv-session-0003".to_string(),
            ..Default::default()
        },
        rate: RateValues::default(),
        git: GitValues {
            branch: Some("main".to_string()),
            ..Default::default()
        },
        workspace: WorkspaceValues {
            project_root: "/Users/x/ws/quiet".to_string(),
            path: "~/ws/quiet".to_string(),
            path_full: "~/ws/quiet".to_string(),
            subdir: String::new(),
            ..Default::default()
        },
        api_status: ApiStatusValues::default(),
        vim_mode: None,
        messages: Vec::new(),
        // No usage seen yet — the "both render nothing" case.
        cache: CacheValues::default(),
        pr: None,
        remote_session_id: None,
        host: Default::default(),
        agy: None,
        dirty_subdirs: DirtySubdirsValues::default(),
    }
}

/// The status page's components by id, as `claude_status.status` gives them.
const WEB: &str = "rwppv331jlwc";
const API: &str = "k8w3r06qmzrp";
const CLI: &str = "yyzkbfz2thpt";

fn statuses(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(id, status)| (id.to_string(), status.to_string()))
        .collect()
}

fn incident(impact: &str, start: u64, end: Option<u64>) -> Incident {
    Incident {
        impact: impact.to_string(),
        start: Some(start as i64),
        end: end.map(|e| e as i64),
    }
}

// ─── per-primitive equivalence ──────────────────────────────────────────────

#[test]
fn context_bar_matches_native() {
    check("context_bar", [30, 12]);
}

#[test]
fn model_matches_native() {
    check("model", [32, 14]);
}

/// The effort priority order at every width from 1 to 40, for every level
/// (and one the table does not know), both forms: plain (busy: both icons)
/// and quota bar (overage: thinking), with medium among them.
#[test]
fn model_effort_matches_native_at_every_width() {
    for level in ["", "low", "medium", "high", "xhigh", "max", "ultra"] {
        for (name, base) in [("busy", busy_values()), ("overage", overage_values())] {
            let mut values = base;
            values.model.effort = Some(level.to_string()).filter(|l| !l.is_empty());
            for width in 1..=40 {
                assert_equivalent("model", &format!("{name}/{level}"), &values, width);
            }
        }
    }
}

/// The template's own drawing at the boundaries, in the sacrifice order:
/// the output style, `⚡`, the effort (`/Xhi` -> `/X` -> gone), `💭`, the
/// name (`Fable5-200K` is 11 columns, `💭 ` 3, `/Xhi` 4, ` ⚡` 3).
#[test]
fn model_template_gives_up_style_fast_effort_thinking_in_order() {
    let mut values = busy_values();
    values.model.effort = Some("xhigh".to_string());
    values.model.output_style = Some("Learning".to_string());
    values.session.name = None;
    values.session.agent = None;
    for (width, want) in [
        (30, "💭 Fable5-200K/Xhi/Learning ⚡"),
        (29, "💭 Fable5-200K/Xhi/Learni… ⚡"),
        (27, "💭 Fable5-200K/Xhi/Lear… ⚡"),
        (25, "💭 Fable5-200K/Xhi/Le… ⚡"),
        (24, "💭 Fable5-200K/Xhi ⚡"),
        (21, "💭 Fable5-200K/Xhi ⚡"),
        (20, "💭 Fable5-200K/Xhi"),
        (18, "💭 Fable5-200K/Xhi"),
        (17, "💭 Fable5-200K/X"),
        (16, "💭 Fable5-200K/X"),
        (15, "💭 Fable5-200K"),
        (14, "💭 Fable5-200K"),
        (13, "Fable5-200K"),
        (11, "Fable5-200K"),
        (10, "Fable5-200"),
    ] {
        let row = text_of(&generated_row("model", &values, width));
        assert_eq!(row.trim_end(), want, "plain @{width}");
    }
    values.model.quota = Some(QuotaValues {
        pct: 42.0,
        resets_at: None,
    });
    values.model.short = "Fable5".to_string();
    values.model.fast = true;
    values.model.thinking = false;
    for (width, want) in [
        (28, " Fable5/Xhi/Learning ⚡"),
        (19, " Fable5/Xhi ⚡"),
        (18, " Fable5/Xhi"),
        (16, " Fable5/Xhi"),
        (15, " Fable5/X"),
        (14, " Fable5/X"),
        (13, " Fable5"),
    ] {
        let row = text_of(&generated_row("model", &values, width));
        assert!(row.starts_with(want), "bar @{width}: {row:?}");
        assert!(row.trim_end().ends_with("42%"), "bar @{width}: {row:?}");
    }
    // medium shows its mid form; max's letter is S.
    values.model.effort = Some("medium".to_string());
    assert!(text_of(&generated_row("model", &values, 40)).contains("/Med"));
    values.model.effort = Some("max".to_string());
    assert!(text_of(&generated_row("model", &values, 14)).contains("/S"));
}

#[test]
fn rate_5h_matches_native() {
    check("rate_5h", [34, 20]);
}

#[test]
fn rate_7d_matches_native() {
    check("rate_7d", [34, 20]);
}

/// Change D (operator decision 2026-09-02): none of the three shared
/// fixtures' rate percentages are single-digit AND left-aligned at once
/// (`busy`/`overage` are two-digit; `quiet`'s 0% stays right-aligned at
/// both tested widths), so this exercises `pad_single_digit_pct` /
/// the `dual-bar` block's mirrored padding on its own — width 20, `resets_at:
/// 10_800` forces LEFT alignment (same math as
/// `widgets_test::rate_widget_left_aligned_single_digit_pct_padded`), with
/// a single-digit 5H (4%) and a double-digit 7D (19%) pct so both digit
/// counts get checked in both widgets.
#[test]
fn rate_single_digit_left_aligned_matches_native() {
    let mut values = quiet_values();
    values.rate = RateValues {
        five_hour: Some(WindowValues {
            used_pct: 4.0,
            resets_at: NOW + 10_800,
        }),
        seven_day: Some(WindowValues {
            used_pct: 19.0,
            resets_at: NOW + 10_800,
        }),
        overage: false,
        overage_amount: None,
    };
    assert_equivalent("rate_5h", "single-digit-left", &values, 20);
    assert_equivalent("rate_7d", "single-digit-left", &values, 20);
}

#[test]
fn git_changes_matches_native() {
    check("git_changes", [40, 12]);
}

#[test]
fn git_branch_matches_native() {
    check("git_branch", [40, 12]);
}

#[test]
fn dirty_subdirs_matches_native() {
    check("dirty_subdirs", [40, 12]);
    // Also exercise narrow fallback widths (compact & minimal) and no-branch prefix.
    let mut no_branch = quiet_values();
    no_branch.git.branch = None;
    no_branch.dirty_subdirs = DirtySubdirsValues {
        count: 3,
        names: vec![
            "very-long-repo-name".to_string(),
            "alpha".to_string(),
            "beta".to_string(),
        ],
    };
    for width in [30, 12, 5] {
        assert_equivalent("dirty_subdirs", "no-branch-narrow", &no_branch, width);
    }
}

/// Comb-model-correction plan Task 3's parent-branch delta fallback
/// (parent-based per the 2026-09-03 glyph-alignment revision): `quiet_values`
/// already exercises the "workdir AND delta both zero -> nothing" arm (its
/// `GitValues` is all defaults past `branch`), so this pins the OTHER arm —
/// a clean workdir with a non-zero parent delta renders the branch-glyph
/// prefix (`\u{e0a0}`) in the relationship colour, then `+N -N` at FULL
/// brightness (no more dim styling), cell for cell identical between the
/// native and the generated default.
#[test]
fn git_changes_parent_delta_fallback_matches_native() {
    let mut values = quiet_values();
    values.git.branch_parent = Some("develop".to_string());
    values.git.lines_added_parent = 12;
    values.git.lines_removed_parent = 3;
    assert_equivalent("git_changes", "clean-with-parent-delta", &values, 40);
    assert_equivalent("git_changes", "clean-with-parent-delta", &values, 12);
}

/// `git_branch`'s `(parent)` parenthetical (2026-09-03, operator decision):
/// a resolved parent that differs from the current branch renders as a
/// trailing `" (parent)"` in the relationship colour, cell for cell
/// identical between the native and the generated default — proven with a
/// worktree AND ahead/behind both present, so the parenthetical's position
/// after every other optional segment is actually exercised.
#[test]
fn git_branch_parenthetical_present_matches_native() {
    let mut values = busy_values();
    values.git.branch_parent = Some("develop".to_string());
    assert_equivalent("git_branch", "with-parent", &values, 60);
    assert_equivalent("git_branch", "with-parent", &values, 12);
}

/// The parenthetical's two omission rules — `busy_values` and `overage_values`
/// already exercise "no parent resolved at all" (`branch_parent: None`)
/// implicitly via `check(...)`'s existing coverage; this makes both rules
/// explicit: an empty-string parent (the same falsy shape a comb miss
/// resolves to through `| default("")`) and a parent equal to the current
/// branch both omit the parenthetical, native and generated agreeing.
#[test]
fn git_branch_parenthetical_omitted_matches_native() {
    let mut empty_parent = busy_values();
    empty_parent.git.branch_parent = Some(String::new());
    assert_equivalent("git_branch", "empty-parent", &empty_parent, 60);

    let mut same_as_branch = busy_values();
    same_as_branch.git.branch_parent = same_as_branch.git.branch.clone();
    assert_equivalent("git_branch", "parent-equals-branch", &same_as_branch, 60);
}

#[test]
fn claude_changes_matches_native() {
    check("claude_changes", [40, 12]);
}

#[test]
fn cwd_matches_native() {
    check("cwd", [40, 12]);
}

/// Change A (operator decision 2026-09-02): `cwd_matches_native` above
/// proves cell-for-cell equality at both tested widths, but not which form
/// (full vs. elided) actually painted at each — this makes that explicit.
/// `busy_values`'s full form ("~/ws/claude/plugins/publishable/scanline")
/// is exactly 40 chars, so width 40 is the fits-exactly boundary and width
/// 12 forces the elided fallback.
#[test]
fn cwd_full_and_elided_forms_both_exercised() {
    let values = busy_values();
    let drawn = |width| -> String {
        parse_fragment(&generated_text("cwd", &values, width))
            .iter()
            .map(|c| c.ch)
            .collect()
    };
    let full = drawn(40);
    assert!(
        full.contains("~/ws/claude/plugins/publishable/scanline"),
        "width 40 (fits exactly) should show the full un-elided path: {full:?}"
    );
    let elided = drawn(12);
    assert!(
        elided.contains('\u{2026}'),
        "width 12 (too narrow for the full form) should fall back to the elided path: {elided:?}"
    );
}

#[test]
fn cache_hit_matches_native() {
    check("cache_hit", [20, 8]);
}

#[test]
fn cache_churn_matches_native() {
    check("cache_churn", [20, 8]);
}

/// `quiet_values`'s `CacheValues::default()` (both fields `None`) is the
/// no-usage-yet case — `check("cache_hit"/"cache_churn", ...)` above already
/// proves native == generated on it (both empty rows, cell-for-cell), but
/// this makes the "renders nothing" claim explicit rather than a
/// len-0-equals-len-0 coincidence, for both halves of the pair.
#[test]
fn cache_no_usage_renders_nothing_native_and_generated() {
    let values = quiet_values();
    for field in ["cache_hit", "cache_churn"] {
        assert_eq!(
            render_cells(&native_row(field, &values, 20)).trim_end(),
            "",
            "native scanline.{field} should paint nothing with no usage seen"
        );
        assert_eq!(
            text_of(&generated_row(field, &values, 20)).trim_end(),
            "",
            "generated scanline.{field} should paint nothing with no usage seen"
        );
    }
}

/// Prompt-cache health, native == generated: warm green, warm yellow, cold,
/// cold-without-observation, a recent miss (with and without a cause), an
/// old miss. `now` is `NOW`, so every time here is deterministic.
#[test]
fn cache_health_matches_native() {
    use agent_scanline::values::PromptCacheValues;
    let case = |f: &dyn Fn(&mut PromptCacheValues)| {
        let mut p = PromptCacheValues {
            warm: true,
            caching_observed: true,
            ttl_secs: 3600,
            ..Default::default()
        };
        f(&mut p);
        let mut v = quiet_values();
        v.cache = CacheValues {
            hit_pct: Some(99.0),
            churn: Some(1113),
            prompt: Some(p),
        };
        v
    };
    let cases: Vec<(&str, ScanlineValues)> = vec![
        ("warm_green", case(&|p| p.expires_at = Some(NOW + 47 * 60))),
        ("warm_yellow", case(&|p| p.expires_at = Some(NOW + 5 * 60))),
        ("warm_under_1m", case(&|p| p.expires_at = Some(NOW + 20))),
        (
            "warm_5m_yellow",
            case(&|p| {
                p.ttl_secs = 300;
                p.expires_at = Some(NOW + 50);
            }),
        ),
        (
            "cold_k",
            case(&|p| {
                p.warm = false;
                p.cold_tokens = Some(219_976);
            }),
        ),
        (
            "cold_m",
            case(&|p| {
                p.expires_at = Some(NOW - 1);
                p.cold_tokens = Some(2_500_000);
            }),
        ),
        (
            "cold_small",
            case(&|p| {
                p.warm = false;
                p.cold_tokens = Some(950);
            }),
        ),
        (
            "cold_unobserved",
            case(&|p| {
                p.warm = false;
                p.caching_observed = false;
                p.cold_tokens = Some(950);
            }),
        ),
        (
            "miss_recent",
            case(&|p| {
                p.misses = 1;
                p.last_miss_at = Some(NOW - 600);
                p.miss_label = Some("tools".into());
            }),
        ),
        (
            "miss_null_cause",
            case(&|p| {
                p.misses = 1;
                p.last_miss_at = Some(NOW - 5);
            }),
        ),
        (
            "miss_old",
            case(&|p| {
                p.misses = 1;
                p.last_miss_at = Some(NOW - 601);
                p.miss_label = Some("sys".into());
            }),
        ),
    ];
    for (name, values) in &cases {
        for field in ["cache_hit", "cache_churn"] {
            for width in [20, 8] {
                assert_equivalent(field, name, values, width);
            }
        }
    }
    // Spot-check the generated text itself, not just parity.
    assert_eq!(
        text_of(&generated_row("cache_hit", &cases[0].1, 20)).trim_end(),
        "▹99% ⏲ 47m"
    );
    assert_eq!(
        text_of(&generated_row("cache_churn", &cases[8].1, 20)).trim_end(),
        "+1.1k ✗ tools"
    );
}

#[test]
fn api_sparkline_matches_native() {
    check("api_sparkline", [24, 7]);
}

#[test]
fn api_status_matches_native() {
    check("api_status", [24, 7]);
}

// ─── wiring ─────────────────────────────────────────────────────────────────

/// Every template draws content for a populated fixture — proof this suite
/// is not passing vacuously on empty rows.
#[test]
fn every_template_draws_content_for_a_populated_fixture() {
    let values = busy_values();
    for field in agent_scanline::materialise::WIDGETS {
        assert!(
            !generated_text(field, &values, 24).is_empty(),
            "scanline.{field} drew nothing for a populated fixture"
        );
    }
}

// ─── full-layout equivalence ────────────────────────────────────────────────
//
// Per-widget paint equality (above) is necessary but NOT sufficient: a
// widget's MEASURE feeds the flexbox solve, so a generated default that
// paints perfectly can still shift its own column — and every sibling — if it
// measures differently from the native. This section renders the real
// `layout.html`/`style.css` twice over the same values, once through a
// `CombBinder` reading the real generated file and once through a
// `NativeBinder`, and demands the two grids be identical cell for cell.

/// The widths this compares at. 200 and 150 both keep the content-sized
/// stats column (col4: `claude_changes`/`git_changes`) visible — that pair
/// has no clamp at all now, so `max(own, sibling)` is what decides the
/// column width at either, not just the wider one; 150 additionally puts
/// the status column on its compact 7-cell breakpoint; 100 is below both
/// the stats and status breakpoints, so both are `display: none` and the
/// deferred pass must skip them.
const LAYOUT_WIDTHS: [usize; 3] = [200, 150, 100];

fn layout_rows_comb(values: &ScanlineValues, width: usize) -> CellGrid {
    let defaults = default_defaults(values.session.color);
    with_templates(values, |templates| {
        let mut binder = CombBinder { values, templates };
        let mut input = RenderInput {
            layout_src: DEFAULT_LAYOUT,
            style_src: DEFAULT_STYLE,
            defaults: &defaults,
            width,
            binder: &mut binder,
        };
        render(&mut input)
            .expect("comb render of the default layout")
            .grid
    })
}

fn layout_rows_native(values: &ScanlineValues, width: usize) -> CellGrid {
    let defaults = default_defaults(values.session.color);
    let mut binder = NativeBinder { values };
    let mut input = RenderInput {
        layout_src: DEFAULT_LAYOUT,
        style_src: DEFAULT_STYLE,
        defaults: &defaults,
        width,
        binder: &mut binder,
    };
    render(&mut input)
        .expect("native render of the default layout")
        .grid
}

fn default_defaults(session_color: Rgb) -> Vec<(String, String)> {
    let mut defaults = AppConfig::default().custom_defaults();
    defaults.extend(agent_scanline::config::session_color_defaults(
        session_color,
    ));
    defaults
}

#[test]
fn default_layout_matches_native_end_to_end() {
    for (name, values) in fixtures() {
        for width in LAYOUT_WIDTHS {
            let got = layout_rows_comb(&values, width);
            let want = layout_rows_native(&values, width);
            assert_eq!(
                got.height(),
                want.height(),
                "{name}@{width}: row count differs"
            );
            for y in 0..want.height() {
                let g = got.row_cells(y);
                let w = want.row_cells(y);
                for (x, (gc, wc)) in g.iter().zip(w).enumerate() {
                    if gc != wc {
                        panic!(
                            "{name}@{width}: row {y} cell {x} differs\n  generated: {}\n  \
                             native:    {}\n\n  generated: {:?}\n  native:    {:?}",
                            describe(gc),
                            describe(wc),
                            render_cells(g),
                            render_cells(w),
                        );
                    }
                }
            }
        }
    }
}

/// The reviewer's reproduction, pinned on its own — comb-model-correction
/// plan Task 5 moved this from the git pair (col3, `cwd`/`git_branch`, now
/// uncoupled — flex-grow handles its alignment instead) to the new coupled
/// pair (col4, `claude_changes`/`git_changes`): at width 200 with a diff
/// stat line long enough that `git_changes`'s own content — col4 has no
/// clamp at all — decides how wide it solves, row 1's `git_changes` would
/// be wider than row 0's `claude_changes` if either widget only measured
/// its own row. The natives keep the pair aligned by both measuring
/// `max(own, sibling)`; a `RenderableWidget` measuring only its own cells
/// does not, and row 0 shifts.
#[test]
fn wide_layout_with_heavy_diffstats_keeps_the_stats_column_aligned() {
    let mut values = busy_values();
    values.git.lines_added = 12345;
    values.git.lines_removed = 6789;
    values.git.files_changed = 42;
    values.workspace.lines_added = 3;
    values.workspace.lines_removed = 1;
    values.workspace.active_tool = None;
    values.workspace.running_agents = 0;

    let got = layout_rows_comb(&values, 200);
    let want = layout_rows_native(&values, 200);
    for y in 0..want.height() {
        assert_eq!(
            render_cells(got.row_cells(y)),
            render_cells(want.row_cells(y)),
            "row {y} text differs — the stats column measured differently"
        );
        assert_eq!(got.row_cells(y), want.row_cells(y), "row {y} cells differ");
    }
}
