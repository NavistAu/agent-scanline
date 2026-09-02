//! Gathers everything a render needs into a single [`ScanlineValues`] —
//! stdin fields, cached network data, git/transcript state — as a discrete
//! phase ahead of rendering. This is a straight move of logic that used to
//! live inline in `main.rs`; see that file's git history for provenance.

use std::path::Path;

use crate::bridge;
use crate::cache::{self, read_or_refresh};
use crate::color::{Rgb, named_session_color, session_color};
use crate::comb::Source;
use crate::config::{AppConfig, SessionColorMode, Theme};
use crate::git;
use crate::sources::cache_path;
use crate::stdin::StdinData;
use crate::timeutil::parse_iso_to_unix_secs;
use crate::transcript;
use crate::values::{
    ApiStatusValues, CacheValues, ContextValues, GitValues, ModelValues, OverageValues, PrValues,
    QuotaValues, RateValues, ScanlineValues, SessionColorSource, SessionValues, WindowValues,
    WorkspaceValues,
};

pub fn collect(data: &StdinData, config: &AppConfig) -> ScanlineValues {
    // ── Context window data ───────────────────────────────────────────────────
    let (remaining_pct, used_pct, ctx_size) = if let Some(ref cw) = data.context_window {
        let rem = cw.remaining_percentage.unwrap_or(100.0);
        let used = cw.used_percentage.unwrap_or(0.0);
        (rem, used, cw.context_window_size)
    } else {
        (100.0, 0.0, 200_000u64)
    };

    // Write context bridge file for GSD compaction hook
    bridge::write_bridge(&data.session_id, remaining_pct, used_pct);

    // ── Rate limits + overage detection ────────────────────────────────────────
    let is_overage = data
        .rate_limits
        .as_ref()
        .map(|rl| rl.five_hour.used_percentage >= 100.0)
        .unwrap_or(false);

    let five_hour_pct = data
        .rate_limits
        .as_ref()
        .map(|rl| rl.five_hour.used_percentage)
        .unwrap_or(0.0);

    let five_hour_resets_at = data
        .rate_limits
        .as_ref()
        .map(|rl| rl.five_hour.resets_at)
        .unwrap_or(0);

    let seven_day_pct = data
        .rate_limits
        .as_ref()
        .and_then(|rl| rl.seven_day.as_ref())
        .map(|w| w.used_percentage)
        .unwrap_or(0.0);

    let seven_day_resets_at = data
        .rate_limits
        .as_ref()
        .and_then(|rl| rl.seven_day.as_ref())
        .map(|w| w.resets_at)
        .unwrap_or(0);

    // ── Transcript ────────────────────────────────────────────────────────────
    let (transcript_info, new_offset) = if let Some(ref path_str) = data.transcript_path {
        let path = Path::new(path_str);

        // Load cached offset for this session
        let offset_cache_key = format!("transcript-pos-{}.json", data.session_id);
        let start_offset = cache_path(&offset_cache_key)
            .and_then(|p| cache::read_cache(&p))
            .and_then(|e| e.data.as_u64())
            .unwrap_or(0);

        let (info, new_off) =
            transcript::read_transcript(path, start_offset, Some(data.session_id.as_str()));

        // Save new offset back to cache
        if let Some(cache_p) = cache_path(&offset_cache_key) {
            let entry = cache::CacheEntry {
                fetched_at: cache::now_secs(),
                ttl_secs: 86400,
                data: serde_json::Value::Number(serde_json::Number::from(new_off)),
            };
            let _ = cache::write_cache_atomic(&cache_p, &entry);
        }

        (info, new_off)
    } else {
        (transcript::TranscriptInfo::default(), 0)
    };
    let _ = new_offset; // used indirectly via cache write above

    // ── Session color (/color) ────────────────────────────────────────────────
    // Persisted separately from transcript-pos: a colour seen in an earlier
    // delta must be remembered across renders. Seeding here (a full rescan
    // when no colour entry exists at all) is independent of activity seeding
    // below — it must never reset agent-pos or replay old subagent touches.
    let color_cache_key = format!("session-color-{}.json", data.session_id);
    let color_entry = cache_path(&color_cache_key).and_then(|p| cache::read_cache(&p));
    let seed_color = color_entry.is_none();
    let mut color_name: Option<String> = color_entry
        .as_ref()
        .and_then(|e| e.data.as_str())
        .map(str::to_string);

    if seed_color {
        if let Some(path_str) = data.transcript_path.as_deref() {
            let (seed_info, _) =
                transcript::read_transcript(Path::new(path_str), 0, Some(data.session_id.as_str()));
            color_name = seed_info.agent_color;
        }
        if let Some(cache_p) = cache_path(&color_cache_key) {
            let entry = cache::CacheEntry {
                fetched_at: cache::now_secs(),
                ttl_secs: 86400,
                data: match &color_name {
                    Some(name) => serde_json::Value::String(name.clone()),
                    None => serde_json::Value::Null,
                },
            };
            let _ = cache::write_cache_atomic(&cache_p, &entry);
        }
    }

    if let Some(delta_color) = transcript_info.agent_color {
        if let Some(cache_p) = cache_path(&color_cache_key) {
            let entry = cache::CacheEntry {
                fetched_at: cache::now_secs(),
                ttl_secs: 86400,
                data: serde_json::Value::String(delta_color.clone()),
            };
            let _ = cache::write_cache_atomic(&cache_p, &entry);
        }
        color_name = Some(delta_color);
    }

    // ── Cache stats (scanline.cache) ──────────────────────────────────────────
    // Piggybacks on the SAME transcript delta scanned above for the locus/
    // colour (comb-model-correction plan Task 4) — no second file walk.
    // Persisted the same way session colour is, so a render whose delta
    // carries no new assistant message still reports the last known stats.
    // Unlike colour, there is deliberately no full-rescan seeding path here:
    // a session with no usage seen yet (fresh cache, empty delta) renders
    // the widget blank until the next assistant message — an accepted v1
    // gap (plan Task 4), not a bug.
    let usage_cache_key = format!("cache-usage-{}.json", data.session_id);
    let mut cache_usage: Option<transcript::UsageStats> = cache_path(&usage_cache_key)
        .and_then(|p| cache::read_cache(&p))
        .and_then(|e| serde_json::from_value(e.data).ok());

    if let Some(usage) = transcript_info.last_usage {
        cache_usage = Some(usage);
        if let Some(cache_p) = cache_path(&usage_cache_key) {
            let entry = cache::CacheEntry {
                fetched_at: cache::now_secs(),
                ttl_secs: 86400,
                data: serde_json::to_value(usage).unwrap_or(serde_json::Value::Null),
            };
            let _ = cache::write_cache_atomic(&cache_p, &entry);
        }
    }

    // ── Git info / activity locus ─────────────────────────────────────────────
    let cwd = data
        .workspace
        .as_ref()
        .and_then(|w| w.current_dir.as_deref())
        .unwrap_or(".");

    // Where the agent last edited a file — fresh from this transcript delta,
    // else remembered from earlier renders. The session cwd goes stale with
    // models that never cd and work in worktrees via absolute paths; the edit
    // trail is the accurate signal for branch/worktree/path display.
    // Only accepted loci are persisted, so a stray edit outside the repo
    // family (e.g. ~/.claude/CLAUDE.md) doesn't evict a good worktree locus.
    let touched_cache_key = format!("activity-{}.json", data.session_id);
    let agent_pos_key = format!("agent-pos-{}.json", data.session_id);

    let activity_entry = cache_path(&touched_cache_key).and_then(|p| cache::read_cache(&p));
    // No activity entry means this session's earlier transcript lines were
    // consumed without touch extraction (first render with this binary, or a
    // fresh cache) — rescan the whole transcript once to seed the locus. A
    // null-data marker is written when nothing resolves, so the full scan
    // never repeats.
    let seeding = activity_entry.is_none();

    let mut agent_offsets: std::collections::HashMap<String, u64> = if seeding {
        Default::default()
    } else {
        cache_path(&agent_pos_key)
            .and_then(|p| cache::read_cache(&p))
            .and_then(|e| serde_json::from_value(e.data).ok())
            .unwrap_or_default()
    };
    let offsets_before = agent_offsets.clone();

    let mut candidates: Vec<String> = if seeding {
        data.transcript_path
            .as_deref()
            .map(|p| {
                transcript::read_transcript(Path::new(p), 0, None)
                    .0
                    .touched_files
            })
            .unwrap_or_default()
    } else {
        transcript_info.touched_files.clone()
    };

    // Subagent edits never appear in the main transcript; scan the session's
    // agent transcripts too. They come after the main-loop touches so the
    // reverse walk below prefers the most recently active agent's edits.
    if let Some(path_str) = data.transcript_path.as_deref() {
        let subagents_dir = Path::new(path_str).with_extension("").join("subagents");
        candidates.extend(transcript::scan_agent_touches(
            &subagents_dir,
            &mut agent_offsets,
        ));
    }
    if agent_offsets != offsets_before
        && let Some(cache_p) = cache_path(&agent_pos_key)
        && let Ok(v) = serde_json::to_value(&agent_offsets)
    {
        let entry = cache::CacheEntry {
            fetched_at: cache::now_secs(),
            ttl_secs: 86400,
            data: v,
        };
        let _ = cache::write_cache_atomic(&cache_p, &entry);
    }

    let locus = candidates
        .iter()
        .rev()
        .find_map(|f| git::resolve_activity_locus(cwd, f).map(|l| (f.as_str(), l)))
        .map(|(path, l)| {
            if let Some(cache_p) = cache_path(&touched_cache_key) {
                let entry = cache::CacheEntry {
                    fetched_at: cache::now_secs(),
                    ttl_secs: 86400,
                    data: serde_json::Value::String(path.to_string()),
                };
                let _ = cache::write_cache_atomic(&cache_p, &entry);
            }
            l
        })
        .or_else(|| {
            activity_entry
                .as_ref()
                .and_then(|e| e.data.as_str())
                .and_then(|f| git::resolve_activity_locus(cwd, f))
        });

    if seeding
        && locus.is_none()
        && let Some(cache_p) = cache_path(&touched_cache_key)
    {
        let entry = cache::CacheEntry {
            fetched_at: cache::now_secs(),
            ttl_secs: 86400,
            data: serde_json::Value::Null,
        };
        let _ = cache::write_cache_atomic(&cache_p, &entry);
    }
    let git_dir: &str = locus.as_ref().map(|l| l.root.as_str()).unwrap_or(cwd);

    let git_info = git::get_git_info(git_dir);

    // ── Lines changed from cost ───────────────────────────────────────────────
    let (lines_added, lines_removed) = data
        .cost
        .as_ref()
        .map(|c| (c.total_lines_added, c.total_lines_removed))
        .unwrap_or((0, 0));

    // ── Model name ────────────────────────────────────────────────────────────
    let model_name = format_model_name(&data.model.id, &data.model.display_name, ctx_size);

    // ── New stdin inputs (fast/thinking/effort, exceeds_200k, pr, remote) ──────
    let fast = data.fast_mode.unwrap_or(false);
    let thinking = data
        .thinking
        .as_ref()
        .and_then(|t| t.enabled)
        .unwrap_or(false);
    let effort = data
        .effort
        .as_ref()
        .and_then(|e| e.level.as_deref())
        .map(str::to_lowercase);
    let exceeds_200k = data.exceeds_200k_tokens.unwrap_or(false);
    let pr = data.pr.as_ref().map(|p| PrValues {
        number: p.number,
        url: p.url.clone(),
        review_state: p.review_state.clone(),
        kind: p.kind.clone(),
    });
    let remote_session_id = data.remote.as_ref().and_then(|r| r.session_id.clone());

    // ── Cached data sources ───────────────────────────────────────────────────
    let status_data = cache_path("status.json")
        .and_then(|p| read_or_refresh(&p, "status"))
        .map(|e| e.data);

    let incidents_data = cache_path("incidents.json")
        .and_then(|p| read_or_refresh(&p, "incidents"))
        .map(|e| e.data);

    let exchange_data = cache_path("exchange.json")
        .and_then(|p| read_or_refresh(&p, "exchange"))
        .map(|e| e.data);

    // Trigger auth refresh if needed
    if let Some(auth_path) = cache_path("auth.json") {
        let _ = read_or_refresh(&auth_path, "auth");
    }

    // ── AUD rate ──────────────────────────────────────────────────────────────
    let aud_rate: f64 = exchange_data
        .as_ref()
        .and_then(|d| d["rate"].as_f64())
        .unwrap_or(1.55);

    // ── Claude Usage script data (if available) ───────────────────────────────
    let claude_usage_data = cache_path("claude-usage.json")
        .and_then(|p| read_or_refresh(&p, "claude-usage"))
        .map(|e| e.data);

    // ── OAuth usage data (per-model quota meters) ─────────────────────────────
    let oauth_usage_data = cache_path("oauth-usage.json")
        .and_then(|p| read_or_refresh(&p, "oauth-usage"))
        .map(|e| e.data);

    // ── Status / incidents data ─────────────────────────────────────────────
    let empty_status = serde_json::Value::Null;
    let components = extract_components(status_data.as_ref().unwrap_or(&empty_status));

    let empty_incidents = serde_json::Value::Array(vec![]);
    let incidents: Vec<serde_json::Value> = incidents_data
        .as_ref()
        .and_then(|d| d.as_array().or_else(|| d["incidents"].as_array()))
        .unwrap_or_else(|| empty_incidents.as_array().unwrap())
        .clone();

    // ── Current time ─────────────────────────────────────────────────────────
    let now_secs = cache::now_secs();

    // ── Session border color ──────────────────────────────────────────────────
    let (border_color, color_source) = resolve_session_color(
        config.color.session,
        color_name.as_deref(),
        &data.session_id,
    );

    // ── Worktree name resolution ───────────────────────────────────────────────
    // Worktree name: stdin (Claude-managed worktrees) first, else filesystem
    // detection so manually-entered `git worktree` checkouts show too.
    let detected_worktree = git::detect_worktree_name(git_dir);
    let worktree_name = data
        .worktree
        .as_ref()
        .and_then(|wt| wt.name.as_deref().or(wt.branch.as_deref()))
        .or(detected_worktree.as_deref())
        .map(str::to_string);

    // ── Model quota meter ───────────────────────────────────────────────────────
    // When the current model has its own quota meter, the model line becomes a
    // quota bar (name + percentage); otherwise the plain model line.
    let model_meter = oauth_usage_data
        .as_ref()
        .and_then(|d| find_model_meter(d, &data.model.id, &data.model.display_name));
    let quota = model_meter.map(|meter| QuotaValues {
        pct: meter.pct,
        resets_at: meter.resets_at_secs,
    });

    // ── Overage amount ───────────────────────────────────────────────────────
    let overage_amount = if is_overage {
        let currency_code = &config.currency.code;
        let currency_rate = config.currency.fixed_rate.unwrap_or(aud_rate);
        // Try claude.ai prepaid balance first (amount in cents), fall back to session spend
        if let Some(amount_cents) = claude_usage_data
            .as_ref()
            .and_then(|d| d["amount"].as_f64())
        {
            let balance_usd = amount_cents / 100.0;
            // API returns currency — use it if it matches config, otherwise convert
            let api_currency = claude_usage_data
                .as_ref()
                .and_then(|d| d["currency"].as_str())
                .unwrap_or("USD");
            let value = if api_currency == currency_code.as_str() {
                balance_usd
            } else {
                balance_usd * currency_rate
            };
            Some(OverageValues {
                kind: "balance".to_string(),
                value,
                currency: currency_code.clone(),
            })
        } else {
            let cost_usd = data.cost.as_ref().map(|c| c.total_cost_usd).unwrap_or(0.0);
            if cost_usd > 0.0 {
                Some(OverageValues {
                    kind: "spent".to_string(),
                    value: cost_usd * currency_rate,
                    currency: currency_code.clone(),
                })
            } else {
                None
            }
        }
    } else {
        None
    };

    // ── Path display ─────────────────────────────────────────────────────────
    // Path display does two jobs: which project (main-repo root), and where
    // in it the agent is working (locus subdir, cyan when in a worktree).
    let home = std::env::var("HOME").unwrap_or_default();
    let (project_root, path, path_full, subdir, in_worktree) = match &locus {
        Some(l) => (
            l.project_root.clone(),
            shorten_path(&l.project_root, &home),
            substitute_home(&l.project_root, &home),
            l.subdir.clone(),
            l.in_worktree,
        ),
        None => (
            cwd.to_string(),
            shorten_path(cwd, &home),
            substitute_home(cwd, &home),
            String::new(),
            false,
        ),
    };

    ScanlineValues {
        now: now_secs,
        context: ContextValues {
            used_pct,
            remaining_pct,
            size: ctx_size,
            exceeds_200k,
        },
        model: ModelValues {
            id: data.model.id.clone(),
            display_name: data.model.display_name.clone(),
            short: model_name,
            quota,
            fast,
            thinking,
            effort,
        },
        session: SessionValues {
            id: data.session_id.clone(),
            name: transcript_info.session_name.clone(),
            agent: data.agent.as_ref().map(|a| a.name.clone()),
            color: border_color,
            color_name,
            color_source,
        },
        rate: RateValues {
            five_hour: data.rate_limits.as_ref().map(|_| WindowValues {
                used_pct: five_hour_pct,
                resets_at: five_hour_resets_at,
            }),
            seven_day: data
                .rate_limits
                .as_ref()
                .and_then(|rl| rl.seven_day.as_ref())
                .map(|_| WindowValues {
                    used_pct: seven_day_pct,
                    resets_at: seven_day_resets_at,
                }),
            overage: is_overage,
            overage_amount,
        },
        git: GitValues {
            branch: git_info.branch,
            ahead: git_info.ahead,
            behind: git_info.behind,
            dirty: git_info.dirty,
            modified: git_info.modified,
            added: git_info.added,
            deleted: git_info.deleted,
            untracked: git_info.untracked,
            lines_added: git_info.lines_added,
            lines_removed: git_info.lines_removed,
            files_changed: git_info.files_changed,
            worktree: worktree_name,
            branch_parent: git_info.branch_parent,
            lines_added_parent: git_info.lines_added_parent,
            lines_removed_parent: git_info.lines_removed_parent,
        },
        workspace: WorkspaceValues {
            project_root,
            path,
            path_full,
            subdir,
            in_worktree,
            lines_added,
            lines_removed,
            active_tool: transcript_info.active_tool,
            running_agents: transcript_info.running_agents,
        },
        api_status: ApiStatusValues {
            components,
            incidents,
        },
        vim_mode: data.vim.as_ref().map(|v| v.mode.clone()),
        messages: Vec::new(),
        cache: CacheValues {
            hit_pct: cache_usage.map(|u| u.hit_pct),
            churn: cache_usage.map(|u| u.churn),
        },
        pr,
        remote_session_id,
    }
}

// ─── Pure collect-phase helpers ─────────────────────────────────────────────
// Moved from the legacy context/status/workspace columns (deleted in Task 13) —
// these are only ever called from `collect()` above, so they live here
// rather than in `widgets/`. Most stay `pub` so `tests/collect_test.rs` can
// exercise them directly; `extract_components` has no external caller or
// test and stays private.

/// Resolves the rendered session color and where it came from. `Follow`
/// mode maps a known `/color` name to its fixed palette entry
/// (`color::named_session_color`) and reports `SessionColorSource::Color`;
/// `Hash` mode ignores `color_name` entirely, and `Follow` mode falls back
/// the same way when `color_name` is absent or unrecognized — both land on
/// today's `session_color` hash with `SessionColorSource::Hash`.
///
/// `pub` (not `pub(crate)`) to match this module's other pure helpers
/// (`format_model_name`, `shorten_path`, ...), which are `pub` solely so
/// `tests/session_color_test.rs` can exercise them directly as integration
/// tests — `pub(crate)` items aren't visible outside the crate.
pub fn resolve_session_color(
    mode: SessionColorMode,
    color_name: Option<&str>,
    session_id: &str,
) -> (Rgb, SessionColorSource) {
    if mode == SessionColorMode::Follow
        && let Some(rgb) = color_name.and_then(named_session_color)
    {
        return (rgb, SessionColorSource::Color);
    }
    (session_color(session_id), SessionColorSource::Hash)
}

/// A per-model quota meter from the OAuth usage endpoint.
#[derive(Debug, PartialEq)]
pub struct ModelMeter {
    /// Utilization percentage (0–100, may exceed 100).
    pub pct: f64,
    /// Unix epoch seconds when the window resets, if parseable.
    pub resets_at_secs: Option<i64>,
}

/// Finds the per-model weekly quota meter matching the current model, if any.
///
/// Scans the `limits[]` array of the `/api/oauth/usage` response for
/// `weekly_scoped` entries and matches the meter's model display name (e.g.
/// "Fable") against the session's model id/display name, case-insensitively.
pub fn find_model_meter(
    usage: &serde_json::Value,
    model_id: &str,
    model_display: &str,
) -> Option<ModelMeter> {
    let limits = usage["limits"].as_array()?;
    let id_lc = model_id.to_lowercase();
    let display_lc = model_display.to_lowercase();

    for limit in limits {
        if limit["kind"].as_str() != Some("weekly_scoped") {
            continue;
        }
        let Some(meter_name) = limit["scope"]["model"]["display_name"].as_str() else {
            continue;
        };
        let name_lc = meter_name.to_lowercase();
        if name_lc.is_empty() || (!id_lc.contains(&name_lc) && !display_lc.contains(&name_lc)) {
            continue;
        }
        let pct = limit["percent"].as_f64()?;
        let resets_at_secs = limit["resets_at"].as_str().and_then(parse_iso_to_unix_secs);
        return Some(ModelMeter {
            pct,
            resets_at_secs,
        });
    }
    None
}

/// Autocompact-adjusted context usage percentage. No production caller —
/// kept from the legacy context column.
pub fn autocompact_adjusted_usage(remaining_pct: f64) -> f64 {
    let raw_used = 100.0 - remaining_pct;
    let scale = ((raw_used - 5.0) / (50.0 - 5.0)).clamp(0.0, 1.0);
    let usable_pct = (1.0 - 0.165) * 100.0;
    let adjusted = scale * raw_used / usable_pct * 100.0;
    adjusted.round()
}

/// Formats a short model identifier.
pub fn format_model_name(model_id: &str, display_name: &str, context_size: u64) -> String {
    let version = extract_version(model_id);

    let tier = if context_size >= 1_000_000 {
        "1M".to_string()
    } else {
        let k = context_size / 1_000;
        format!("{}K", k)
    };

    let family = display_name
        .split_whitespace()
        .next()
        .unwrap_or(display_name);

    format!("{}{}-{}", family, version, tier)
}

fn extract_version(model_id: &str) -> String {
    let clean = model_id.split('[').next().unwrap_or(model_id);
    let parts: Vec<&str> = clean.split('-').collect();
    let numeric_parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()) && p.len() <= 2)
        .collect();

    if numeric_parts.len() >= 2 {
        format!("{}.{}", numeric_parts[0], numeric_parts[1])
    } else if numeric_parts.len() == 1 {
        numeric_parts[0].to_string()
    } else {
        String::new()
    }
}

/// Extract known component statuses from a status page JSON payload.
fn extract_components(data: &serde_json::Value) -> Vec<(String, String)> {
    const KNOWN: &[(&str, &str)] = &[
        ("rwppv331jlwc", "claude.ai"),
        ("k8w3r06qmzrp", "API"),
        ("yyzkbfz2thpt", "CC"),
    ];

    let components = match data["components"].as_array() {
        Some(arr) => arr,
        None => return vec![],
    };

    let mut results: Vec<(String, String)> = Vec::new();

    for (id, label) in KNOWN {
        for comp in components {
            if comp["id"].as_str() == Some(id) {
                let status = comp["status"].as_str().unwrap_or("operational").to_string();
                results.push((label.to_string(), status));
                break;
            }
        }
    }

    results
}

/// Builds the full `scanline.*` local payload: `values` flattened to a JSON
/// object, plus the raw stdin text under `"stdin"` as a string (spec §6
/// "Stdin is republished as a string, not an object" — templates get
/// `scanline.stdin` as text, not a nested object of Claude Code's own stdin
/// shape), plus `"theme"` (spec §3.3, plan Task 7): `config`'s `[colors]`
/// palette and the resolved session colour pair, as `#rrggbb` strings — see
/// [`Theme`](crate::config::Theme). `"git"` is dropped: comb's own git
/// provider owns path-keyed git facts (decisions of record), and since
/// Task 3 re-pointed the generated git-widget virtual defaults
/// (`materialise.rs`'s `expr_git_changes`/`expr_git_branch`) at that
/// provider's `git.*`/`gitstats.*` refs instead of `scanline.git.*`, nothing
/// left needs it in the in-process eval context either — so the eval
/// context now matches the publish exactly.
///
/// This is a superset of both comb puts, not a put payload itself
/// (comb-model-correction plan Task 1): it is what `main.rs` hands to the
/// template engine as `local`, so in-process `scanline.*` template
/// resolution (`template::scanline_local`) can answer any ref regardless of
/// which comb slot it would end up in. `main.rs` derives the two real put
/// payloads from this value's output via
/// [`session_payload`]/[`global_payload`], rather than building them
/// independently, so there is exactly one place that assembles `values`
/// into JSON.
pub fn put_payload(
    values: &ScanlineValues,
    raw_stdin: &str,
    config: &AppConfig,
) -> serde_json::Value {
    let mut payload = serde_json::to_value(values).unwrap_or(serde_json::Value::Null);
    if let Some(obj) = payload.as_object_mut() {
        obj.remove("git");
        obj.insert(
            "stdin".to_string(),
            serde_json::Value::String(raw_stdin.to_string()),
        );
        let theme = Theme::new(&config.colors, values.session.color);
        obj.insert(
            "theme".to_string(),
            serde_json::to_value(theme).unwrap_or(serde_json::Value::Null),
        );
    }
    payload
}

/// Top-level keys of [`put_payload`]'s output that are genuinely global —
/// account/world/config-level data, not scoped to any one session
/// (decisions of record, 2026-09-02): the 5h/7d rate windows (and, nested
/// inside `rate`, the credit-balance overage estimate — there is no
/// separate top-level credits/exchange field), API status, and the
/// resolved theme palette.
const GLOBAL_KEYS: &[&str] = &["rate", "api_status", "theme"];

/// The session put's payload (comb-model-correction plan Task 1): every
/// field of [`put_payload`]'s output except the global fields
/// ([`GLOBAL_KEYS`]) — context, model, session identity (colour/name/agent),
/// workspace (locus path info plus transcript-derived changes/tool/agent
/// counts, and the lines-added/removed derived from Claude Code's `cost`
/// stdin field), vim mode, messages, pr/remote-session info, and the raw
/// stdin string. `put_payload` already drops `git` entirely — comb's own
/// git provider owns path-keyed git facts, so scanline never publishes it
/// (decisions of record) — so there is nothing left to exclude for it here.
/// Filtering by exclusion (rather than an enumerated allow-list) means a
/// future session-scoped field — e.g. a later cache-stats field — lands
/// here automatically without a code change, as long as it isn't added to
/// `GLOBAL_KEYS`.
pub fn session_payload(local: &serde_json::Value) -> serde_json::Value {
    filter_object(local, |key| !GLOBAL_KEYS.contains(&key))
}

/// The global put's payload: exactly the [`GLOBAL_KEYS`] fields. This data
/// is genuinely global — not a "latest" mirror of the session payload —
/// which is the whole rationale for a pathless put now that every other put
/// is session-keyed.
pub fn global_payload(local: &serde_json::Value) -> serde_json::Value {
    filter_object(local, |key| GLOBAL_KEYS.contains(&key))
}

/// Shared filtering helper behind [`session_payload`]/[`global_payload`]:
/// copies `value`'s top-level object entries whose key passes `keep`.
/// `value` not being an object (never happens for [`put_payload`]'s output)
/// yields an empty object rather than panicking.
fn filter_object(value: &serde_json::Value, keep: impl Fn(&str) -> bool) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    if let Some(obj) = value.as_object() {
        for (k, v) in obj {
            if keep(k.as_str()) {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::Value::Object(out)
}

/// Publishes a render's two comb puts (comb-model-correction plan Task 1,
/// superseding spec §3.4's "identical payload twice" design): `session`
/// (built by [`session_payload`]) goes to the session-keyed slot
/// (`"<project_root>#<session_id>"`), which separates concurrent sessions
/// sharing one cwd; `global` (built by [`global_payload`]) goes to the
/// pathless slot. The pathless put is no longer a "latest" mirror kept
/// alive for session-blind daemon-side readers (the plugin subsystem those
/// readers belonged to is decommissioned — comb-model-correction plan
/// Task 2) — it is a separate, smaller payload, because this data (rate windows,
/// API status, theme) is genuinely global. A path-keyed put and a pathless
/// put on the same provider name land in different slots: the global slot
/// holds only `global`'s fields, the session slot only `session`'s — a
/// reader of one must not expect the other's fields, and that is the
/// intended model, not a bug.
///
/// Returns `(session_put_ok, global_put_ok)`; a failed put degrades
/// silently here, same as before — the caller is expected to debug-log,
/// not abort the render, on `false`.
pub fn publish_scanline(
    source: &mut dyn Source,
    session: &serde_json::Value,
    global: &serde_json::Value,
    project_root: &str,
    session_id: &str,
) -> (bool, bool) {
    let session_path = format!("{project_root}#{session_id}");
    let session_ok = source.put("scanline", session.clone(), Some("5s"), Some(&session_path));
    let global_ok = source.put("scanline", global.clone(), Some("5s"), None);
    (session_ok, global_ok)
}

/// The `~` substitution half of [`shorten_path`], split out so
/// `WorkspaceValues::path_full` (the un-truncated display form) can share it
/// instead of re-truncating `shorten_path`'s own output.
pub fn substitute_home(path: &str, home: &str) -> String {
    if !home.is_empty() && path.starts_with(home) {
        let rest = &path[home.len()..];
        if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~{rest}")
        }
    } else {
        path.to_string()
    }
}

/// Shorten a path for display.
pub fn shorten_path(path: &str, home: &str) -> String {
    let replaced = substitute_home(path, home);

    let (root, tail) = if replaced.starts_with('/') {
        ("/", replaced.trim_start_matches('/'))
    } else if replaced.starts_with('~') {
        (
            "~",
            replaced.trim_start_matches('~').trim_start_matches('/'),
        )
    } else {
        ("", replaced.as_str())
    };

    let parts: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();
    let sep = if root.ends_with('/') { "" } else { "/" };

    if parts.len() <= 2 {
        if parts.is_empty() {
            root.to_string()
        } else {
            format!("{root}{sep}{}", parts.join("/"))
        }
    } else {
        let last_two = &parts[parts.len() - 2..];
        format!("{root}{sep}\u{2026}/{}", last_two.join("/"))
    }
}
