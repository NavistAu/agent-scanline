//! scanline draws beachcomber's recorded cells through its own code path.
//!
//! `tests/fixtures/one-tree/` is beachcomber's scanline fixture (its README
//! is beside the original, `libbeachcomber/tests/fixtures/scanline/`): six
//! states, the twelve widgets at three width sets, and the cells the
//! phase-6 drop-in draws for each — 216 rows, two of them pinned to what
//! phase 6 draws on purpose. beachcomber's own check renders the fixture's
//! copy of the drop-in over a map. This one renders the drop-in scanline
//! *generates*, the way a render does: [`Templates`] over the render's
//! [`Memo`], each widget deferred by a [`CombBinder`] and drawn at its width
//! by `resolve_deferred`, then painted as the engine paints it.
//!
//! The daemon's half runs here too: the Sources' `result` lines shape the
//! status page and the worktree name from the bodies the harness served.

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use claude_scanline::bind::{Binder, CombBinder, DeferredOutcome, Resolution};
use claude_scanline::comb::Memo;
use claude_scanline::config::ColorConfig;
use claude_scanline::template::Templates;
use claude_scanline::values::ScanlineValues;
use libbeachcomber::engine::{EngineCtx, engine_env, with_ctx};
use libbeachcomber::eval::eval_line;
use serde_json::{Map, Value, json};

/// The directory every read addresses.
const LOCUS: &str = "/scanline/locus";

/// Wide enough for any recorded row: a widget's content is compared whole,
/// as the fixture records it, and the cells past it must be blank.
const CANVAS: usize = 80;

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/one-tree/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// The drop-in's daemon line at `path`, as the generated file holds it.
fn daemon_line(path: &str) -> String {
    let doc: toml::Table = claude_scanline::materialise::generate(&[], &ColorConfig::default())
        .parse()
        .unwrap();
    let json = serde_json::to_value(doc).unwrap();
    path.split('.')
        .fold(&json["daemon"]["providers"], |v, k| &v[k])
        .as_str()
        .unwrap_or_else(|| panic!("no daemon line {path}"))
        .to_string()
}

/// One daemon line over `data`, evaluated as a Source evaluates it.
fn source_line(path: &str, data: &Value, now: SystemTime) -> Option<Value> {
    let env = engine_env();
    let src = daemon_line(path);
    let ctx = Arc::new(EngineCtx {
        now,
        ..EngineCtx::default()
    });
    with_ctx(ctx, || eval_line(&env, &src, &json!({ "data": data })))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Every recorded row of `state` drawn through scanline's own path.
fn draws_the_recorded_cells(state_name: &str) {
    let states = fixture("states.json");
    let cells = fixture("cells.json");
    let state = &states["states"][state_name];
    let now = UNIX_EPOCH + Duration::from_secs(state["now"].as_u64().unwrap());

    let mut daemon = support::drop_in_daemon();
    daemon.data.insert("git".into(), state["git"].clone());
    let worktree = source_line(
        "gitstats.sources.worktree.result.worktree",
        &state["git_file"],
        now,
    );
    assert_eq!(
        worktree.as_ref(),
        state["gitstats"].get("worktree"),
        "{state_name}: the worktree name"
    );
    let mut gitstats = Map::new();
    gitstats.extend(worktree.map(|w| ("worktree".to_string(), w)));
    daemon
        .data
        .insert("gitstats".into(), Value::Object(gitstats));
    let mut claude_status = Map::new();
    for (source, field) in [("summary", "status"), ("incidents", "incidents")] {
        let line = format!("claude_status.sources.{source}.result.{field}");
        if let Some(v) = source_line(&line, &state[source], now) {
            claude_status.insert(field.to_string(), v);
        }
    }
    daemon
        .data
        .insert("claude_status".into(), Value::Object(claude_status));

    let env: HashMap<String, String> = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mut comb = Memo::new(daemon);
    let mut templates = Templates::new(&mut comb, &state["put"], LOCUS, env, now, false);
    let values = ScanlineValues::default();
    let mut binder = CombBinder {
        values: &values,
        templates: &mut templates,
    };

    let mut wrong = Vec::new();
    let mut rows = 0;
    for (set, widths) in states["widths"].as_object().unwrap() {
        for entry in widths.as_array().unwrap() {
            let (widget, width) = (entry[0].as_str().unwrap(), entry[1].as_u64().unwrap());
            let row = format!("{state_name}/{set}/{widget}/{width}");
            let src = format!("scanline.{widget}");
            rows += 1;

            assert!(
                matches!(binder.resolve(&src, 0, 0), Ok(Resolution::Deferred { .. })),
                "{row}: a widget with a template defers"
            );
            let drawn = match binder.resolve_deferred(&src, width as usize, 0, 0) {
                Ok(DeferredOutcome::Evaluated(widget)) => widget,
                Ok(DeferredOutcome::Fallback(_)) => panic!("{row}: the template failed"),
                Err(e) => panic!("{row}: {e}"),
            };
            let got = support::chars(&support::paint_row(
                drawn.as_ref(),
                CANVAS,
                &ColorConfig::default(),
            ));
            let runs = cells["pinned"].get(&row).unwrap_or(&cells["rows"][&row]);
            let want: Vec<(char, String)> = runs
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|run| {
                    let look = run[1].as_str().unwrap().to_string();
                    run[0]
                        .as_str()
                        .unwrap()
                        .chars()
                        .map(move |c| (c, look.clone()))
                        .collect::<Vec<_>>()
                })
                .collect();
            let (drawn, past) = got.split_at(want.len().min(got.len()));
            let blank = past.iter().all(|(c, look)| *c == ' ' && look.is_empty());
            if drawn != want.as_slice() || !blank {
                wrong.push(format!(
                    "{row}\n  want |{}|\n  got  |{}|",
                    support::text(&want),
                    support::text(&got).trim_end()
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} rows differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!(rows, 36, "twelve widgets at each of three width sets");
}

/// A busy session: a quota bar with a reset, both rate windows, three
/// incidents, a worktree locus with a subdir, an active tool and agents,
/// cache stats.
#[test]
fn state_a_draws_the_recorded_cells() {
    draws_the_recorded_cells("A");
}

/// A balance overage, no quota, no components or incidents, no cache stats, a
/// long agent name, a clean tree with a parent delta.
#[test]
fn state_b_draws_the_recorded_cells() {
    draws_the_recorded_cells("B");
}

/// No rate windows, a quota with no reset time, two components (one status
/// the colour table does not know), an incident outside the window and one
/// with no timestamps.
#[test]
fn state_c_draws_the_recorded_cells() {
    draws_the_recorded_cells("C");
}

/// A "spent" overage, a 7-day window 30 s from its reset.
#[test]
fn state_d_draws_the_recorded_cells() {
    draws_the_recorded_cells("D");
}

/// A bare overage, no 5-hour window, a quota at 150% past its reset, 0%
/// context.
#[test]
fn state_e_draws_the_recorded_cells() {
    draws_the_recorded_cells("E");
}

/// The live status page's 50 incidents and 6 components, fetched 2026-10-26.
#[test]
fn state_r_draws_the_recorded_cells() {
    draws_the_recorded_cells("R");
}
