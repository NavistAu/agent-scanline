// Plan 2 Task 10: equivalence between the generated virtual-field defaults
// (`src/templates/*.jinja`) and the native widgets they stand in for.
//
// Each test evaluates one generated expression through the REAL Task 9
// resolution path — `TemplateEngine::eval_widget_result` over an engine built
// from a fixture beachcomber config dir holding the file `materialise::
// generate` actually writes — paints the resulting fragment into a grid, and
// asserts CELL-FOR-CELL equality against the corresponding native widget's
// paint at the same width and the same `ScanlineValues`.
//
// This is the semantic gate for anything done to those template files: they
// are pure jinja, nothing spawns a process, and the only thing that matters
// about their on-disk shape (indentation from `scripts/fmt-templates.sh`, the
// shared-block comment fences) is that it renders to the same cells. If it
// doesn't, one of these fails.
//
// **Why `eval_widget_result`, not `render_widget`** (harness design, operator
// decision 2026-09-03): production widget resolution now warns and falls
// through UNIFORMLY on any failure — eval error, exec failure, or an empty
// result — via `TemplateEngine::render_widget`, which folds every one of
// those into a plain `None` (the same shape as "no virtual field defined at
// all"). That is exactly the right policy for a running statusline, and
// exactly the wrong one for this harness: if these tests called
// `render_widget`, a broken expression would silently "pass" by falling back
// to the native it's supposed to be checked against, making the whole suite
// vacuous. `eval_widget_result` is `render_widget`'s raw, non-swallowing
// sibling — same eval, but `Some(Ok(cells))` / `Some(Err(msg))` / `None` stay
// distinct, so a broken expression fails LOUDLY here, with the real message,
// exactly as this suite's job requires. `every_generated_default_evaluates_
// to_content_for_a_populated_fixture` below additionally proves the
// PRODUCTION wrapper doesn't diverge from the raw one on well-formed input —
// structurally guaranteed by `render_widget`'s implementation (it calls
// `eval_widget_result` and folds only `Err`/empty), so this is a regression
// pin, not a live risk.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use claude_scanline::bind::{CombBinder, NativeBinder};
use claude_scanline::color::Rgb;
use claude_scanline::comb::MapSource;
use claude_scanline::comb_config;
use claude_scanline::config::{AppConfig, ColorConfig, DEFAULT_LAYOUT, DEFAULT_STYLE};
use claude_scanline::grid::{Canvas, Cell, CellGrid, Rect};
use claude_scanline::materialise;
use claude_scanline::render::{RenderInput, render};
use claude_scanline::style::cascade::PaintProps;
use claude_scanline::style::value::{BorderStyle, TextAlign};
use claude_scanline::template::TemplateEngine;
use claude_scanline::values::*;
use claude_scanline::widgets::{PaintCtx, Widget, native};
use claude_scanline::{collect, materialise as m};

// ─── engine ─────────────────────────────────────────────────────────────────

/// Writes the real generated `conf.d/10-scanline.toml` into `dir` and reads it
/// back the way `main.rs` does.
fn engine_in(dir: &Path) -> TemplateEngine {
    let content = m::generate(&BTreeSet::new(), &BTreeSet::new());
    let path = materialise::generated_path_in(dir);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &content).unwrap();

    let fields = comb_config::user_virtual_fields_in(dir);
    assert!(
        !fields.is_empty(),
        "the generated file should define virtual fields"
    );
    TemplateEngine::new(fields, HashMap::new())
}

// ─── painting ───────────────────────────────────────────────────────────────

fn paint_props() -> PaintProps {
    PaintProps {
        color: None,
        background: None,
        bold: false,
        italic: false,
        underline: false,
        text_align: TextAlign::Left,
        ellipsis: false,
        border_color: None,
        border_style: BorderStyle::Solid,
    }
}

fn paint_row(widget: &dyn Widget, width: usize, palette: &ColorConfig) -> Vec<Cell> {
    let props = paint_props();
    let vars: HashMap<String, String> = HashMap::new();
    let ctx = PaintCtx {
        paint: &props,
        palette,
        vars: &vars,
    };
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
        widget.paint(&mut canvas, &ctx);
    }
    grid.row_cells(0).to_vec()
}

fn native_row(field: &str, values: &ScanlineValues, width: usize) -> Vec<Cell> {
    let src = format!("scanline.{field}");
    let widget = native(&src, values).unwrap_or_else(|| panic!("no native for {src}"));
    paint_row(widget.as_ref(), width, &ColorConfig::default())
}

/// A `MapSource` serving `git.*`/`gitstats.*` consistent with `values.git`
/// (comb-model-correction plan Task 3; parent-based per the 2026-09-03
/// glyph-alignment revision): `git_changes`/`git_branch`'s generated
/// defaults now read comb's own `git.*` provider (branch/ahead/behind/dirty/
/// lines_added/lines_removed/staged/unstaged, plus the lineage source's
/// `branch_parent`/`lines_added_parent`/`lines_removed_parent` for the
/// clean-tree delta fallback and `git_branch`'s parenthetical) and the
/// `gitstats` prototype provider (just `worktree` — the deltas were
/// superseded when comb's lineage source landed upstream) instead of the
/// in-process `scanline.git.*` payload, so proving generated == native
/// requires the fixture to serve both.
///
/// `staged`/`unstaged` are synthesised as `(0, files_changed)` rather than
/// derived from `GitValues::added`/`modified`: the fixtures below set
/// `files_changed` directly, independent of `added`/`modified` (as real
/// `git::try_comb` output never would, `files_changed` there is exactly
/// `staged + unstaged`) — this keeps the fixture's own invariant
/// (`fc == staged + unstaged`, the formula `git_changes.jinja` uses) true
/// for whatever `files_changed` a fixture (or a test mutating one) sets, the
/// split between the two comb fields being otherwise unobserved by the
/// widget. `gitstats`'s numeric field is a string, matching its real
/// `output = "kv"` wire shape.
///
/// `branch_parent`/`lines_added_parent`/`lines_removed_parent` are inserted
/// as a group, OMITTED entirely when `g.branch_parent` is `None` — matching
/// beachcomber's real `GitLineage::execute`, which only ever calls
/// `SourceResult::insert` for these three together (`beachcomber/src/provider/
/// git.rs`), never emits an explicit JSON `null`. This distinction is
/// load-bearing: `git_branch.jinja`/`git_changes.jinja`'s `| default("")` only
/// replaces a genuinely UNDEFINED ref, not an explicit `none` — sending
/// `"branch_parent": null` here (as a naive `Option<String>` serialisation
/// would) leaves `bp`/`da`/`dr` as `none` past the `default()` call, and a
/// bare `~` string-concat then stringifies that as the literal text `None`
/// (proven live: an earlier draft of this fixture produced a `(None)`
/// parenthetical instead of no parenthetical at all).
fn git_source_for(values: &ScanlineValues) -> MapSource {
    let g = &values.git;
    let mut git_json = serde_json::json!({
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
        git_json["branch_parent"] = serde_json::json!(parent);
        git_json["lines_added_parent"] = serde_json::json!(g.lines_added_parent);
        git_json["lines_removed_parent"] = serde_json::json!(g.lines_removed_parent);
    }
    let mut source = MapSource::default();
    source.insert("git", git_json);
    source.insert(
        "gitstats",
        serde_json::json!({
            "worktree": g.worktree.clone().unwrap_or_default(),
        }),
    );
    source
}

/// Evaluates the generated default for `field` with `widget.width` bound to
/// `width`, fragment-parses it, and paints it into a `width`-wide row.
fn generated_row(
    engine: &TemplateEngine,
    field: &str,
    values: &ScanlineValues,
    width: usize,
) -> Vec<Cell> {
    let local = collect::put_payload(values, "raw-stdin-placeholder", &AppConfig::default());
    let mut source = git_source_for(values);
    let mut extra = HashMap::new();
    extra.insert("widget.width".to_string(), serde_json::json!(width));

    let rendered = engine
        .eval_widget_result("scanline", field, &local, &mut source, &extra)
        .unwrap_or_else(|| panic!("scanline.{field}: no virtual field found"))
        .unwrap_or_else(|e| panic!("scanline.{field} failed to evaluate at width {width}: {e}"));

    paint_row(&rendered, width, &ColorConfig::default())
}

/// Renders the generated fragment WITHOUT painting it — the raw text, for a
/// failure message that shows what the expression actually produced.
fn generated_text(field: &str, values: &ScanlineValues, width: usize) -> String {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let local = collect::put_payload(values, "raw-stdin-placeholder", &AppConfig::default());
    let mut source = git_source_for(values);
    let mut extra = HashMap::new();
    extra.insert("widget.width".to_string(), serde_json::json!(width));
    match engine.eval_widget_result("scanline", field, &local, &mut source, &extra) {
        Some(Ok(w)) => w.cells.iter().map(|c| c.ch).collect(),
        Some(Err(e)) => format!("<error: {e}>"),
        None => "<no virtual field>".to_string(),
    }
}

fn render_cells(cells: &[Cell]) -> String {
    cells
        .iter()
        .map(|c| if c.ch == '\0' { ' ' } else { c.ch })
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
fn assert_equivalent(
    engine: &TemplateEngine,
    field: &str,
    fixture: &str,
    values: &ScanlineValues,
    width: usize,
) {
    let got = generated_row(engine, field, values, width);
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
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    for (name, values) in fixtures() {
        for width in widths {
            assert_equivalent(&engine, field, name, &values, width);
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
            components: vec![
                ("claude.ai".to_string(), "operational".to_string()),
                ("API".to_string(), "degraded_performance".to_string()),
                ("CC".to_string(), "major_outage".to_string()),
            ],
            incidents: vec![
                serde_json::json!({
                    "impact": "major",
                    "created_at": iso(NOW - 9 * 3600),
                    "resolved_at": iso(NOW - 6 * 3600),
                }),
                serde_json::json!({
                    "impact": "minor",
                    "created_at": iso(NOW - 4 * 3600),
                    "resolved_at": iso(NOW - 3600),
                }),
                // Entirely before the 24h window — must not colour anything.
                serde_json::json!({
                    "impact": "critical",
                    "created_at": iso(NOW - 90 * 3600),
                    "resolved_at": iso(NOW - 80 * 3600),
                }),
            ],
        },
        vim_mode: Some("INSERT".to_string()),
        messages: Vec::new(),
        // High hit rate (green band, >= 80) with a k-abbreviated churn.
        cache: CacheValues {
            hit_pct: Some(93.0),
            churn: Some(1834),
        },
        pr: None,
        remote_session_id: None,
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
            components: vec![
                ("claude.ai".to_string(), "partial_outage".to_string()),
                ("CC".to_string(), "operational".to_string()),
            ],
            incidents: vec![serde_json::json!({
                "impact": "critical",
                "created_at": iso(NOW - 2 * 3600),
                "resolved_at": iso(NOW),
            })],
        },
        vim_mode: None,
        messages: Vec::new(),
        // Low hit rate (red band, < 50) with a plain (sub-1000) churn.
        cache: CacheValues {
            hit_pct: Some(42.0),
            churn: Some(950),
        },
        pr: None,
        remote_session_id: None,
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
    }
}

/// Unix seconds → the `YYYY-MM-DDTHH:MM:SSZ` form the status page emits, so a
/// fixture can place an incident at a known offset from `NOW`.
fn iso(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days` — days since the Unix epoch to a
/// `(year, month, day)` triple.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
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
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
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
    assert_equivalent(&engine, "rate_5h", "single-digit-left", &values, 20);
    assert_equivalent(&engine, "rate_7d", "single-digit-left", &values, 20);
}

#[test]
fn git_changes_matches_native() {
    check("git_changes", [40, 12]);
}

#[test]
fn git_branch_matches_native() {
    check("git_branch", [40, 12]);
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
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let mut values = quiet_values();
    values.git.branch_parent = Some("develop".to_string());
    values.git.lines_added_parent = 12;
    values.git.lines_removed_parent = 3;
    assert_equivalent(
        &engine,
        "git_changes",
        "clean-with-parent-delta",
        &values,
        40,
    );
    assert_equivalent(
        &engine,
        "git_changes",
        "clean-with-parent-delta",
        &values,
        12,
    );
}

/// `git_branch`'s `(parent)` parenthetical (2026-09-03, operator decision):
/// a resolved parent that differs from the current branch renders as a
/// trailing `" (parent)"` in the relationship colour, cell for cell
/// identical between the native and the generated default — proven with a
/// worktree AND ahead/behind both present, so the parenthetical's position
/// after every other optional segment is actually exercised.
#[test]
fn git_branch_parenthetical_present_matches_native() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let mut values = busy_values();
    values.git.branch_parent = Some("develop".to_string());
    assert_equivalent(&engine, "git_branch", "with-parent", &values, 60);
    assert_equivalent(&engine, "git_branch", "with-parent", &values, 12);
}

/// The parenthetical's two omission rules — `busy_values` and `overage_values`
/// already exercise "no parent resolved at all" (`branch_parent: None`)
/// implicitly via `check(...)`'s existing coverage; this makes both rules
/// explicit: an empty-string parent (the same falsy shape a comb miss
/// resolves to through `| default("")`) and a parent equal to the current
/// branch both omit the parenthetical, native and generated agreeing.
#[test]
fn git_branch_parenthetical_omitted_matches_native() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());

    let mut empty_parent = busy_values();
    empty_parent.git.branch_parent = Some(String::new());
    assert_equivalent(&engine, "git_branch", "empty-parent", &empty_parent, 60);

    let mut same_as_branch = busy_values();
    same_as_branch.git.branch_parent = same_as_branch.git.branch.clone();
    assert_equivalent(
        &engine,
        "git_branch",
        "parent-equals-branch",
        &same_as_branch,
        60,
    );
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
    let full = generated_text("cwd", &values, 40);
    assert!(
        full.contains("~/ws/claude/plugins/publishable/scanline"),
        "width 40 (fits exactly) should show the full un-elided path: {full:?}"
    );
    let elided = generated_text("cwd", &values, 12);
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
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let values = quiet_values();
    for field in ["cache_hit", "cache_churn"] {
        assert_eq!(
            render_cells(&native_row(field, &values, 20)).trim_end(),
            "",
            "native scanline.{field} should paint nothing with no usage seen"
        );
        assert_eq!(
            render_cells(&generated_row(&engine, field, &values, 20)).trim_end(),
            "",
            "generated scanline.{field} should paint nothing with no usage seen"
        );
    }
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

/// Every generated default must evaluate to non-empty content for a
/// populated fixture — proof this is not a vacuous pass. Under the uniform
/// warn-and-fallback policy `render_widget` (the PRODUCTION entry point,
/// unlike the rest of this suite's `eval_widget_result`) cannot itself
/// distinguish "evaluated fine" from "failed and silently fell back to the
/// native" — both return a widget-shaped `Some`, by design (that's the
/// point of the uniform policy: a caller painting a statusline shouldn't
/// have to care which happened). This test instead pins that the raw,
/// non-swallowing path evaluates every primitive to non-empty `Ok` content
/// on a populated fixture, which is what makes `render_widget`'s `Some`
/// meaningful rather than a fallback in disguise — a regression here means a
/// primitive would render via its (probably differently-shaped) native
/// instead of its own expression on every real render, silently.
#[test]
fn every_generated_default_evaluates_to_content_for_a_populated_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let values = busy_values();
    let local = collect::put_payload(&values, "raw-stdin-placeholder", &AppConfig::default());
    for field in PRIMITIVES {
        let mut source = git_source_for(&values);
        let mut extra = HashMap::new();
        extra.insert("widget.width".to_string(), serde_json::json!(24));
        match engine.eval_widget_result("scanline", field, &local, &mut source, &extra) {
            Some(Ok(widget)) => assert!(
                !widget.cells.is_empty(),
                "scanline.{field}: evaluated to an empty result on a populated fixture — \
                 render_widget would now silently fall back to the native"
            ),
            Some(Err(e)) => panic!("scanline.{field}: {e}"),
            None => panic!("scanline.{field}: no virtual field found"),
        }
    }
}

const PRIMITIVES: &[&str] = &[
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

/// EVERY generated default must defer to post-solve — the generated-default
/// contract (see `materialise`'s module doc): a deferred node binds a
/// `DeferredWidget`, whose `measure` delegates to the native of the same
/// `src`, so the solve is native-identical by construction and the expression
/// owns paint alone. A non-deferred one binds a `RenderableWidget` instead,
/// which measures the sum of its own painted cells — and that is NOT what
/// several natives measure (`ClaudeChangesWidget::measure`/
/// `GitChangesWidget::measure`/`CacheHitWidget::measure`/
/// `CacheChurnWidget::measure` each return `max(own, sibling)` to keep their
/// content-sized column's two rows the same width), so it misaligns the
/// layout even when every cell it paints is correct.
///
/// Five of the twelve do not use the width for anything and carry
/// `{%- set _w = widget.width -%}` purely as the marker. Seven read it for
/// real. This test does not care which: it pins that all twelve defer, so a
/// future primitive added without the marker fails here rather than in a
/// layout nobody diffed.
#[test]
fn every_generated_default_is_width_deferred() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    for field in PRIMITIVES {
        let defers = engine
            .widget_defers("scanline", field)
            .unwrap_or_else(|| panic!("scanline.{field} is not a virtual field"));
        assert!(
            defers,
            "scanline.{field} does not reference widget.width, so it binds a RenderableWidget \
             and measures its own cells instead of measuring like the native — add the \
             `defer` marker block (see materialise's generated-default contract)"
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

fn layout_rows_comb(engine: &TemplateEngine, values: &ScanlineValues, width: usize) -> CellGrid {
    let local = collect::put_payload(values, "raw-stdin-placeholder", &AppConfig::default());
    let mut source = git_source_for(values);
    let defaults = default_defaults(values.session.color);
    let mut binder = CombBinder {
        values,
        local,
        source: &mut source,
        templates: engine,
    };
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
    defaults.extend(claude_scanline::config::session_color_defaults(
        session_color,
    ));
    defaults
}

#[test]
fn default_layout_matches_native_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    for (name, values) in fixtures() {
        for width in LAYOUT_WIDTHS {
            let got = layout_rows_comb(&engine, &values, width);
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
    let dir = tempfile::tempdir().unwrap();
    let engine = engine_in(dir.path());
    let mut values = busy_values();
    values.git.lines_added = 12345;
    values.git.lines_removed = 6789;
    values.git.files_changed = 42;
    values.workspace.lines_added = 3;
    values.workspace.lines_removed = 1;
    values.workspace.active_tool = None;
    values.workspace.running_agents = 0;

    let got = layout_rows_comb(&engine, &values, 200);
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
