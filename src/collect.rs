//! Gathers everything a render needs into a single [`ScanlineValues`] —
//! stdin fields, cached network data, git/transcript state — as a discrete
//! phase ahead of rendering. This is a straight move of logic that used to
//! live inline in `main.rs`; see that file's git history for provenance.

use std::collections::BTreeMap;
use std::path::Path;

use crate::bridge;
use crate::cache::{self, read_or_refresh};
use crate::color::{Rgb, named_session_color, session_color};
use crate::comb::{self, Store};
use crate::config::{AppConfig, SessionColorMode, SessionTheme};
use crate::dirty_subdirs;
use crate::git;
use crate::sources::cache_path;
use crate::stdin::{Host, QuotaBucket, StdinData};
use crate::timeutil::parse_iso_to_unix_secs;
use crate::transcript;
use libbeachcomber::resolve::Fetch;

use crate::values::{
    AgyQuotaBucket, AgyValues, ApiStatusValues, CacheValues, ContextValues, DirtySubdirsValues,
    GitValues, ModelValues, OverageValues, PrValues, PromptCacheValues, QuotaValues, RateValues,
    ScanlineValues, SessionColorSource, SessionValues, WindowValues, WorkspaceValues,
};

/// Everything one render knows. `daemon` is the render's memo: comb's `git`
/// namespace and the daemon's `claude_status` are read through it at the
/// locus root, the same reads the templates make.
pub fn collect(data: &StdinData, config: &AppConfig, daemon: &mut dyn Fetch) -> ScanlineValues {
    let host = data.host();
    let session_id = data.effective_session_id();
    let now_secs = cache::now_secs();

    // ── Context window data ───────────────────────────────────────────────────
    let (remaining_pct, used_pct, ctx_size) = if let Some(ref cw) = data.context_window {
        let rem = cw.remaining_percentage.unwrap_or(100.0);
        let used = cw.used_percentage.unwrap_or(0.0);
        (rem, used, cw.context_window_size)
    } else {
        (100.0, 0.0, 200_000u64)
    };

    // Write context bridge file for GSD compaction hook (Claude Code only).
    if host == Host::ClaudeCode {
        bridge::write_bridge(session_id, remaining_pct, used_pct);
    }

    // ── Antigravity quota normalization ───────────────────────────────────────
    let agy_quotas = normalize_agy_quotas(data.quota.as_ref(), now_secs);

    // ── Rate limits + overage detection ────────────────────────────────────────
    let (five_hour_win, seven_day_win, agy_model_quota) = if data.rate_limits.is_some() {
        let fh = data
            .rate_limits
            .as_ref()
            .and_then(|rl| rl.five_hour.as_ref())
            .map(|w| WindowValues {
                used_pct: w.used_percentage,
                resets_at: w.resets_at,
            });
        let sd = data
            .rate_limits
            .as_ref()
            .and_then(|rl| rl.seven_day.as_ref())
            .map(|w| WindowValues {
                used_pct: w.used_percentage,
                resets_at: w.resets_at,
            });
        (fh, sd, None)
    } else if host == Host::Antigravity && !agy_quotas.is_empty() {
        map_agy_quotas_to_windows(&agy_quotas, &data.model.id, &data.model.display_name)
    } else {
        (None, None, None)
    };
    let is_overage = five_hour_win.as_ref().is_some_and(|w| w.used_pct >= 100.0);

    // ── Transcript ────────────────────────────────────────────────────────────
    let (transcript_info, new_offset) = if let Some(ref path_str) = data.transcript_path {
        let path = Path::new(path_str);

        // Load cached offset for this session
        let offset_cache_key = format!("transcript-pos-{session_id}.json");
        let start_offset = cache_path(&offset_cache_key)
            .and_then(|p| cache::read_cache(&p))
            .and_then(|e| e.data.as_u64())
            .unwrap_or(0);

        let (info, new_off) = transcript::read_transcript(path, start_offset, Some(session_id));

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
    let color_cache_key = format!("session-color-{session_id}.json");
    let color_entry = cache_path(&color_cache_key).and_then(|p| cache::read_cache(&p));
    let seed_color = color_entry.is_none();
    let mut color_name: Option<String> = color_entry
        .as_ref()
        .and_then(|e| e.data.as_str())
        .map(str::to_string);

    if seed_color {
        if let Some(path_str) = data.transcript_path.as_deref() {
            let (seed_info, _) =
                transcript::read_transcript(Path::new(path_str), 0, Some(session_id));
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
    let usage_cache_key = format!("cache-usage-{session_id}.json");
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
        .or(data.cwd.as_deref())
        .unwrap_or(".");

    // Where the agent last edited a file — fresh from this transcript delta,
    // else remembered from earlier renders. The session cwd goes stale with
    // models that never cd and work in worktrees via absolute paths; the edit
    // trail is the accurate signal for branch/worktree/path display.
    // Only accepted loci are persisted, so a stray edit outside the repo
    // family (e.g. ~/.claude/CLAUDE.md) doesn't evict a good worktree locus.
    let touched_cache_key = format!("activity-{session_id}.json");
    let agent_pos_key = format!("agent-pos-{session_id}.json");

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
    // The directory every comb read and the session put address: the locus
    // root as the filesystem names it (`/tmp` is `/private/tmp` on macOS).
    let root = Path::new(git_dir)
        .canonicalize()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| git_dir.to_string());

    let comb_git = comb::read(daemon, "git", Some(&root));
    let git_info = git::get_git_info(git_dir, comb_git.as_ref());

    // Dirty child git repositories under the workspace root: prefer the
    // background comb `gitstats.dirty_subdirs` Source, falling back to a
    // tightly bounded, XDG-cached native scan when comb is absent or cold.
    let dirty_subdirs = comb::read(daemon, "gitstats.dirty_subdirs", Some(&root))
        .and_then(|v| serde_json::from_value::<DirtySubdirsValues>(v).ok())
        .unwrap_or_else(|| dirty_subdirs::get_dirty_subdirs_fallback(&root));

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
        .or(data.model.effort.as_deref())
        .map(str::to_lowercase);
    let output_style = data
        .output_style
        .as_ref()
        .and_then(|o| o.name.clone())
        .or_else(|| data.cycle_mode.clone())
        .filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case("default"));
    let exceeds_200k = data.exceeds_200k_tokens.unwrap_or(false);
    let pr = data.pr.as_ref().map(|p| PrValues {
        number: p.number,
        url: p.url.clone(),
        review_state: p.review_state.clone(),
        kind: p.kind.clone(),
    });
    let remote_session_id = data.remote.as_ref().and_then(|r| r.session_id.clone());

    // ── Cached data sources (Claude Code only) ────────────────────────────────
    let (aud_rate, claude_usage_data, oauth_usage_data, api_status) = if host == Host::ClaudeCode {
        let exchange_data = cache_path("exchange.json")
            .and_then(|p| read_or_refresh(&p, "exchange"))
            .map(|e| e.data);

        // Trigger auth refresh if needed
        if let Some(auth_path) = cache_path("auth.json") {
            let _ = read_or_refresh(&auth_path, "auth");
        }

        let aud_rate: f64 = exchange_data
            .as_ref()
            .and_then(|d| d["rate"].as_f64())
            .unwrap_or(1.55);

        let claude_usage_data = cache_path("claude-usage.json")
            .and_then(|p| read_or_refresh(&p, "claude-usage"))
            .map(|e| e.data);

        let oauth_usage_data = cache_path("oauth-usage.json")
            .and_then(|p| read_or_refresh(&p, "oauth-usage"))
            .map(|e| e.data);

        let api_status = ApiStatusValues {
            status: comb::read(daemon, "claude_status.status", Some(&root))
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            incidents: comb::read(daemon, "claude_status.incidents", Some(&root))
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
        };

        (aud_rate, claude_usage_data, oauth_usage_data, api_status)
    } else {
        (1.55, None, None, ApiStatusValues::default())
    };

    // ── Session border color ──────────────────────────────────────────────────
    let (border_color, color_source) =
        resolve_session_color(config.color.session, color_name.as_deref(), session_id);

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
    let quota = model_meter
        .map(|meter| QuotaValues {
            pct: meter.pct,
            resets_at: meter.resets_at_secs,
        })
        .or(agy_model_quota);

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
            let cost_usd = data
                .cost
                .as_ref()
                .map(|c| c.effective_total_usd())
                .unwrap_or(0.0);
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

    // ── Antigravity-specific values ──────────────────────────────────────────
    let subagents_running = data
        .subagents
        .as_ref()
        .map(|list| list.iter().filter(|s| s.status == "running").count())
        .unwrap_or(0);
    let subagents_total = data.subagents.as_ref().map(Vec::len).unwrap_or(0);

    let active_tool = transcript_info
        .active_tool
        .or_else(|| agy_state_label(data.agent_state.as_deref()));
    let running_agents = subagents_running.max(transcript_info.running_agents);
    let session_name = data
        .conversation_title
        .clone()
        .filter(|t| !t.is_empty())
        .or_else(|| transcript_info.session_name.clone());

    let agy = (host == Host::Antigravity).then(|| AgyValues {
        agent_state: data.agent_state.clone(),
        cycle_mode: data.cycle_mode.clone(),
        sandbox_enabled: data.sandbox.as_ref().is_some_and(|s| s.enabled),
        artifact_count: data.artifact_count.unwrap_or(0),
        task_count: data.task_count.unwrap_or(0),
        pending_input_count: data.pending_input_count.unwrap_or(0),
        tool_confirmation_pending: data.tool_confirmation_pending.unwrap_or(false),
        subagents_running,
        subagents_total,
        plan_tier: data.plan_tier.clone().filter(|p| !p.is_empty()),
        vcs_type: data.vcs.as_ref().and_then(|v| v.vcs_type.clone()),
        cost_usd: data
            .cost
            .as_ref()
            .and_then(|c| c.total_usd)
            .filter(|&v| v > 0.0),
        subagent_cost_usd: data
            .cost
            .as_ref()
            .and_then(|c| c.subagent_usd)
            .filter(|&v| v > 0.0),
        cost_estimated: data
            .cost
            .as_ref()
            .and_then(|c| c.estimated)
            .unwrap_or(false),
        quotas: agy_quotas,
    });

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
        host,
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
            output_style,
        },
        session: SessionValues {
            id: session_id.to_string(),
            name: session_name,
            agent: data.agent.as_ref().map(|a| a.name.clone()),
            color: border_color,
            color_name,
            color_source,
        },
        rate: RateValues {
            five_hour: five_hour_win,
            seven_day: seven_day_win,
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
            root,
            project_root,
            path,
            path_full,
            subdir,
            in_worktree,
            lines_added,
            lines_removed,
            active_tool,
            running_agents,
        },
        api_status,
        vim_mode: data.vim.as_ref().map(|v| v.mode.clone()),
        messages: Vec::new(),
        cache: cache_values(data, cache_usage),
        pr,
        remote_session_id,
        agy,
        dirty_subdirs,
    }
}

// ─── Pure collect-phase helpers ─────────────────────────────────────────────
// Moved from the legacy context/status/workspace columns (deleted in Task 13) —
// these are only ever called from `collect()` above, so they live here
// rather than in `widgets/`. They stay `pub` so `tests/collect_test.rs` can
// exercise them directly.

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

/// Maps Antigravity CLI's `agent_state` to a compact spinner label, or `None`
/// when idle.
fn agy_state_label(state: Option<&str>) -> Option<String> {
    match state {
        Some("tool_use") => Some("tool".to_string()),
        Some("working") => Some("working".to_string()),
        Some("reviewing") => Some("review".to_string()),
        Some("authenticating") => Some("auth".to_string()),
        Some("initializing") => Some("init".to_string()),
        Some("error") => Some("error".to_string()),
        _ => None,
    }
}

/// Normalizes Antigravity CLI's `quota` map into [`AgyQuotaBucket`] entries.
pub fn normalize_agy_quotas(
    raw: Option<&BTreeMap<String, QuotaBucket>>,
    now_secs: u64,
) -> BTreeMap<String, AgyQuotaBucket> {
    let mut out = BTreeMap::new();
    let Some(map) = raw else {
        return out;
    };
    for (key, b) in map {
        let Some(rem_frac) = b.remaining_fraction else {
            continue;
        };
        let remaining_pct = (rem_frac * 100.0).clamp(0.0, 100.0);
        let used_pct = (100.0 - remaining_pct).clamp(0.0, 100.0);
        let resets_at = b
            .reset_time
            .as_deref()
            .and_then(parse_iso_to_unix_secs)
            .and_then(|s| u64::try_from(s).ok())
            .or_else(|| b.reset_in_seconds.map(|d| now_secs.saturating_add(d)));
        out.insert(
            key.clone(),
            AgyQuotaBucket {
                used_pct,
                remaining_pct,
                resets_at,
                reset_in_seconds: b.reset_in_seconds,
                disabled: b.disabled.unwrap_or(false),
            },
        );
    }
    out
}

/// Maps normalized Antigravity quota buckets onto scanline's 5h / 7d rate
/// windows and optional per-model quota meter.
///
/// `agy` can report multiple model-family buckets at once (e.g. `3p-5h`,
/// `3p-weekly`, `gemini-5h`, `gemini-weekly`). Because `BTreeMap` sorts
/// `"3p-*"` before `"gemini-*"`, we prefer buckets matching the active model
/// family (`"gemini-"` for Gemini models, `"3p-"` for third-party models)
/// and deprioritize untouched epoch-0 buckets (`resets_at == 0`).
pub fn map_agy_quotas_to_windows(
    quotas: &BTreeMap<String, AgyQuotaBucket>,
    model_id: &str,
    model_display: &str,
) -> (
    Option<WindowValues>,
    Option<WindowValues>,
    Option<QuotaValues>,
) {
    let id_lc = model_id.to_lowercase();
    let display_lc = model_display.to_lowercase();
    let is_gemini = id_lc.contains("gemini") || display_lc.contains("gemini");
    let preferred_prefix = if is_gemini { "gemini-" } else { "3p-" };

    // Rank candidates: preferred family prefix first, then active (non-epoch-0)
    // reset timestamps, then everything else.
    let mut ranked: Vec<(&String, &AgyQuotaBucket)> =
        quotas.iter().filter(|(_, b)| !b.disabled).collect();
    ranked.sort_by_key(|(k, b)| {
        let kl = k.to_lowercase();
        let family_rank: u8 = if kl.starts_with(preferred_prefix) {
            0
        } else {
            1
        };
        let active_rank: u8 = if b.resets_at.unwrap_or(0) > 0 || b.used_pct > 0.0 {
            0
        } else {
            1
        };
        (family_rank, active_rank, kl)
    });

    let mut five_hour: Option<WindowValues> = None;
    let mut seven_day: Option<WindowValues> = None;
    let mut model_quota: Option<QuotaValues> = None;

    for (key, b) in &ranked {
        let k = key.to_lowercase();
        let win = WindowValues {
            used_pct: b.used_pct,
            resets_at: b.resets_at.unwrap_or(0),
        };
        let is_short = k.contains("5h")
            || k.contains("hour")
            || k.contains("short")
            || b.reset_in_seconds.is_some_and(|s| s > 0 && s <= 86400);
        let is_weekly = k.contains("weekly")
            || k.contains("7d")
            || b.reset_in_seconds.is_some_and(|s| s > 86400);

        if is_short && five_hour.is_none() {
            five_hour = Some(win);
        } else if is_weekly && seven_day.is_none() {
            seven_day = Some(win);
        } else if model_quota.is_none()
            && !k.is_empty()
            && (id_lc.contains(&k) || display_lc.contains(&k))
        {
            model_quota = Some(QuotaValues {
                pct: b.used_pct,
                resets_at: b.resets_at.map(|r| r as i64),
            });
        }
    }

    // If a single bucket didn't match short/weekly heuristics, show it on the
    // 7D slot so the user still sees their quota bar.
    if five_hour.is_none()
        && seven_day.is_none()
        && let Some((_, b)) = ranked.first()
    {
        seven_day = Some(WindowValues {
            used_pct: b.used_pct,
            resets_at: b.resets_at.unwrap_or(0),
        });
    }

    (five_hour, seven_day, model_quota)
}

/// Formats a short model identifier.
pub fn format_model_name(model_id: &str, display_name: &str, context_size: u64) -> String {
    let tier = if context_size >= 1_000_000 {
        Some("1M".to_string())
    } else if context_size > 0 {
        Some(format!("{}K", context_size / 1_000))
    } else {
        None
    };

    if let Some(gemini) = format_gemini_model_name(model_id, display_name, tier.as_deref()) {
        return gemini;
    }

    let version = extract_version(model_id);
    let tier = tier.unwrap_or_else(|| "0K".to_string());

    let family = display_name
        .split_whitespace()
        .next()
        .unwrap_or(display_name);

    format!("{}{}-{}", family, version, tier)
}

/// Compact formatter for Gemini / Antigravity model names such as
/// `"Gemini 4 Argon (Medium)"` -> `"G4-Argon-1M"` or
/// `"Gemini 3.8 Flash (High)"` -> `"G3.8-Flash-1M"`.
fn format_gemini_model_name(
    model_id: &str,
    display_name: &str,
    tier: Option<&str>,
) -> Option<String> {
    let source = if !display_name.is_empty() {
        display_name
    } else {
        model_id
    };
    let lower = source.to_lowercase();
    if !lower.starts_with("gemini") {
        return None;
    }

    // Strip any trailing parenthetical like "(Medium)" or "(1M context)".
    let base = source.split('(').next().unwrap_or(source).trim();
    let tokens: Vec<&str> = base
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|t| !t.is_empty())
        .collect();

    // tokens[0] is "Gemini"/"gemini". Find version token(s) and variant word.
    let mut version = String::new();
    let mut variant: Option<String> = None;
    for &tok in tokens.iter().skip(1) {
        let is_ver = tok.chars().all(|c| c.is_ascii_digit() || c == '.')
            && tok.chars().any(|c| c.is_ascii_digit());
        if is_ver && version.is_empty() {
            version = tok.to_string();
        } else if !is_ver && variant.is_none() {
            // Skip bare effort words if they appear in raw IDs like `gemini-4-neon-medium`.
            let tl = tok.to_lowercase();
            if !matches!(tl.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
                let mut chars = tok.chars();
                let capitalized = chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect())
                    .unwrap_or_default();
                variant = Some(capitalized);
            }
        }
    }

    let mut out = format!("G{version}");
    if let Some(v) = variant {
        out.push('-');
        out.push_str(&v);
    }
    if let Some(t) = tier {
        out.push('-');
        out.push_str(t);
    }
    Some(out)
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

/// The render's `scanline.*` data: `values` as JSON, less what is not
/// scanline's to publish, plus the raw stdin text under `"stdin"` (a string,
/// not an object of Claude Code's own shape) and the session colour pair
/// under `"theme"` ([`SessionTheme`]; the palette half of `scanline.theme`
/// is the drop-in's). Left out: `git` (comb's git provider owns path-keyed
/// git facts), `now` (templates read `now()`, the render's clock), and
/// `api_status` (the status page is the daemon's `claude_status`).
///
/// Both puts are split from this one value ([`session_payload`],
/// [`global_payload`]), and every in-process `scanline.*` read answers from
/// it, so a template reads exactly what the daemon was given.
pub fn put_payload(values: &ScanlineValues, raw_stdin: &str) -> serde_json::Value {
    let mut payload = serde_json::to_value(values).unwrap_or(serde_json::Value::Null);
    if let Some(obj) = payload.as_object_mut() {
        for key in ["git", "now", "api_status", "dirty_subdirs"] {
            obj.remove(key);
        }
        obj.insert(
            "stdin".to_string(),
            serde_json::Value::String(raw_stdin.to_string()),
        );
        obj.insert(
            "theme".to_string(),
            serde_json::to_value(SessionTheme::new(values.session.color))
                .unwrap_or(serde_json::Value::Null),
        );
    }
    payload
}

/// Top-level keys of [`put_payload`]'s output that go to the global entry
/// (scanline-one-tree §3.1): the 5h/7d rate windows (and, nested inside
/// `rate`, the credit-balance overage estimate) and the session colour pair.
const GLOBAL_KEYS: &[&str] = &["rate", "theme"];

/// The session put's payload: every field of [`put_payload`]'s output
/// except [`GLOBAL_KEYS`]. Filtering by exclusion means a future
/// session-scoped field lands here without a code change.
pub fn session_payload(local: &serde_json::Value) -> serde_json::Value {
    filter_object(local, |key| !GLOBAL_KEYS.contains(&key))
}

/// The global put's payload: exactly the [`GLOBAL_KEYS`] fields.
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

/// Publishes a render's two comb puts, each with a `5s` ttl, so a closed
/// session's facts are evicted: `session` (built by [`session_payload`]) at
/// `root`, the locus root — a real directory, so `comb get scanline` from
/// inside the project reads it — and `global` (built by [`global_payload`])
/// to the global entry. Returns `(session_put_ok, global_put_ok)`; a failed
/// put degrades silently here — the caller debug-logs, never aborts the
/// render.
pub fn publish_scanline(
    store: &mut dyn Store,
    session: &serde_json::Value,
    global: &serde_json::Value,
    root: &str,
) -> (bool, bool) {
    let session_ok = store.put("scanline", session.clone(), Some("5s"), Some(root));
    let global_ok = store.put("scanline", global.clone(), Some("5s"), None);
    (session_ok, global_ok)
}

/// The statusline-only fields claude-comb reads (`claude_statusline.<sid>`).
const STATUSLINE_FIELDS: [&str; 9] = [
    "prompt_cache",
    "rate_limits",
    "context_window",
    "model",
    "effort",
    "output_style",
    "thinking",
    "fast_mode",
    "vim",
];

/// Extra statusline fields Antigravity CLI provides, published to
/// `agy_statusline.<sid>` so consumers like `pulse` get live telemetry
/// (confirmations, subagents, tasks, cost, agent state).
const AGY_STATUSLINE_EXTRA_FIELDS: [&str; 9] = [
    "agent_state",
    "tool_confirmation_pending",
    "subagents",
    "task_count",
    "cost",
    "conversation_title",
    "cycle_mode",
    "sandbox",
    "artifact_count",
];

/// How long a session's statusline facts outlive its last render. Renders come
/// at least every `refreshInterval` (15s), so this is a few missed ones;
/// liveness itself is claude-comb's `claude.sessions` check, not this.
const STATUSLINE_TTL: &str = "5m";

/// Puts the statusline's own facts, verbatim from `raw` (the stdin JSON), to
/// the global entry `claude_statusline.<session_id>` (or
/// `agy_statusline.<session_id>` for Antigravity). Whether it was put;
/// false for a missing or empty session id, or a failed put (debug-logged).
pub fn publish_statusline(store: &mut dyn Store, raw: &serde_json::Value) -> bool {
    let Some(sid) = raw
        .get("session_id")
        .or_else(|| raw.get("conversation_id"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let is_agy = raw.get("product").and_then(|v| v.as_str()) == Some("antigravity");
    let mut facts: serde_json::Map<_, _> = STATUSLINE_FIELDS
        .iter()
        .filter_map(|k| raw.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect();
    if is_agy {
        for k in AGY_STATUSLINE_EXTRA_FIELDS {
            if let Some(v) = raw.get(k) {
                facts.insert(k.to_string(), v.clone());
            }
        }
    }
    let ns = if is_agy {
        "agy_statusline"
    } else {
        "claude_statusline"
    };
    let key = libbeachcomber::key::push(ns, sid);
    store.put(
        &key,
        serde_json::Value::Object(facts),
        Some(STATUSLINE_TTL),
        None,
    )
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

/// Prompt-cache values from stdin, the transcript's last usage block as
/// fallback. `current_usage` (null, or all zeros after `/compact`, counts as
/// empty) feeds churn and the per-call hit %; `prompt_cache.hit_ratio`
/// (session-wide) overrides the hit %.
pub fn cache_values(data: &StdinData, transcript: Option<transcript::UsageStats>) -> CacheValues {
    let per_call = data
        .context_window
        .as_ref()
        .and_then(|c| c.current_usage.as_ref())
        .filter(|u| u.input_tokens + u.cache_creation_input_tokens + u.cache_read_input_tokens > 0)
        .map(|u| {
            let total = u.input_tokens + u.cache_creation_input_tokens + u.cache_read_input_tokens;
            transcript::UsageStats {
                hit_pct: u.cache_read_input_tokens as f64 / total as f64 * 100.0,
                churn: u.cache_creation_input_tokens,
            }
        })
        .or(transcript);
    let pc = data.prompt_cache.as_ref();
    CacheValues {
        hit_pct: pc
            .and_then(|p| p.hit_ratio)
            .map(|r| r * 100.0)
            .or(per_call.map(|u| u.hit_pct)),
        churn: per_call.map(|u| u.churn),
        prompt: pc.map(|p| PromptCacheValues {
            warm: p.warm,
            caching_observed: p.caching_observed,
            ttl_secs: if p.ttl.as_deref() == Some("5m") {
                300
            } else {
                3600
            },
            expires_at: p.expires_at,
            cold_tokens: p.recache_tokens_if_cold,
            misses: p.misses,
            last_miss_at: p.last_miss_at,
            miss_label: p
                .last_miss_cause
                .as_ref()
                .map(|c| crate::values::miss_label(c.causes.first().map(String::as_str))),
        }),
    }
}
