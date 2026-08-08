use std::io::Read;
use std::path::Path;

use claude_scanline::{
    bridge,
    cache::{self, read_or_refresh},
    color::{Rgb, fg_rgb, reset, session_color, visible_width},
    columns::{
        context::{
            find_model_meter, format_model_name, render_context_bar, render_model_line,
            render_model_quota_bar,
        },
        git_col::{render_git_bottom, render_git_top},
        rate_limits::{OverageAmount, consistent_text_align, render_dual_bar, render_overage_bar},
        status::{
            build_hourly_buckets, extract_components, render_sparkline, render_status_compact,
            render_status_sections,
        },
        workspace::{render_workspace_bottom, render_workspace_top, shorten_path},
    },
    config, git,
    layout::{ColumnDef, ColumnSizing, compute_layout_adaptive, fit_to_width, terminal_width},
    sources::cache_path,
    stdin, transcript,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Dispatch to refresh subcommand
    if args.get(1).map(String::as_str) == Some("refresh") {
        let source = args.get(2).map(String::as_str).unwrap_or("");
        let config = config::load_config();
        claude_scanline::sources::run_refresh(source, &config);
        return;
    }

    // Read stdin JSON
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let data: stdin::StdinData = match serde_json::from_str(&input) {
        Ok(d) => d,
        Err(_) => return,
    };

    // Load config and get terminal width
    let config = config::load_config();
    claude_scanline::debug::init(config.debug);
    // Claude Code prints its notification area on its own row below the
    // statusline, but it still insets the statusline itself: a 2-column left
    // indent and a 2-column right margin, truncating anything longer than
    // `$COLUMNS - 4` with an ellipsis. Reserve those 4 columns so the
    // right-most column isn't cut off.
    const CC_STATUSLINE_INSET: usize = 4;
    let width = terminal_width().saturating_sub(CC_STATUSLINE_INSET);

    // ── Context window data ───────────────────────────────────────────────────
    let (remaining_pct, used_pct, ctx_size) = if let Some(ref cw) = data.context_window {
        let rem = cw.remaining_percentage.unwrap_or(100.0);
        let used = cw.used_percentage.unwrap_or(0.0);
        (rem, used, cw.context_window_size)
    } else {
        (100.0, 0.0, 200_000u64)
    };

    let bar_used_pct = used_pct;

    // Write context bridge file for GSD compaction hook
    bridge::write_bridge(&data.session_id, remaining_pct, used_pct);

    // ── Rate limits + overage detection ──────────────────────────────────────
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

        let (info, new_off) = transcript::read_transcript(path, start_offset);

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
            .map(|p| transcript::read_transcript(Path::new(p), 0).0.touched_files)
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

    // ── Time remaining calculations ───────────────────────────────────────────
    let now_secs = cache::now_secs();

    let five_hour_remaining_secs = five_hour_resets_at.saturating_sub(now_secs);
    let seven_day_remaining_secs = seven_day_resets_at.saturating_sub(now_secs);

    // ── Session border color ──────────────────────────────────────────────────
    let border_color = session_color(&data.session_id);

    // ── Column layout ─────────────────────────────────────────────────────────
    // Two-line layout.
    //
    // Line 1: context bar     | 5H rate bar | +lines/files dirty | CC lines/tool/agents | sparkline
    // Line 2: model/flags/etc | 7D rate bar | branch ahead/behind | dir                 | status dots
    //
    // C1: context bar + model line (Fixed 28)
    // C2: rate limits / credit bar (Fixed 28)
    // C3: git diff + branch (Droppable 18)
    // C4: workspace (Flex, shrinks to 0)
    // C5: status sparkline + dots (Droppable 24)
    // C3: git diff + branch (rendered before layout so the column can size to
    // content — a worktree name would be useless truncated to a fixed 18).
    // Worktree name: stdin (Claude-managed worktrees) first, else filesystem
    // detection so manually-entered `git worktree` checkouts show too.
    let detected_worktree = git::detect_worktree_name(git_dir);
    let worktree_name = data
        .worktree
        .as_ref()
        .and_then(|wt| wt.name.as_deref().or(wt.branch.as_deref()))
        .or(detected_worktree.as_deref());
    let c3_top = render_git_top(&git_info, &config.colors);
    let c3_bot = render_git_bottom(&git_info, worktree_name, &config.colors);

    let bar_width = 28;
    // The workspace column (path) must keep a useful width before the status
    // column claims space; below this the status column goes compact (7) and
    // then drops entirely.
    const WORKSPACE_MIN: usize = 20;
    const STATUS_FULL: usize = 24;
    const STATUS_COMPACT: usize = 7;
    let git_width = visible_width(&c3_top)
        .max(visible_width(&c3_bot))
        .clamp(18, 36);
    let cols = vec![
        ColumnDef {
            sizing: ColumnSizing::Fixed(bar_width),
            min: bar_width,
        },
        ColumnDef {
            sizing: ColumnSizing::Fixed(bar_width),
            min: bar_width,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(git_width),
            min: git_width,
        },
        ColumnDef {
            sizing: ColumnSizing::Flex,
            min: WORKSPACE_MIN,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(STATUS_FULL),
            min: STATUS_FULL,
        },
    ];

    let use_borders = config.display.column_borders;
    let n_cols = cols.len();
    let (layout, status_compact) = if use_borders {
        // Each column: │ + space + content + space + │ = +4, plus 1 space between boxes, plus 2 indent
        let border_overhead = 2 + n_cols * 4 + n_cols.saturating_sub(1);
        compute_layout_adaptive(
            &cols,
            width.saturating_sub(border_overhead),
            0,
            4,
            STATUS_COMPACT,
        )
    } else {
        // ▐ + 3 spaces = 4 leading chars; compute_layout reserves 2 itself,
        // so pass width-2 to make the inner budget width-4.
        compute_layout_adaptive(&cols, width.saturating_sub(2), 5, 4, STATUS_COMPACT)
    };

    claude_scanline::debug_log!(
        "layout: width={} git_width={} widths={:?} dropped={:?} compact={}",
        width,
        git_width,
        layout.widths,
        layout.dropped,
        status_compact
    );

    // ── Sparkline (needs layout for C5 width) ───────────────────────────────
    // Sparkline chars map 1:1 to hours: 24 normally, 7 in compact mode.
    let c5_width = layout.widths[4];
    let sparkline_hours: usize = c5_width;

    let empty_incidents = serde_json::Value::Array(vec![]);
    let incidents_arr = incidents_data
        .as_ref()
        .and_then(|d| d.as_array().or_else(|| d["incidents"].as_array()))
        .unwrap_or_else(|| empty_incidents.as_array().unwrap());

    let sparkline_buckets = build_hourly_buckets(incidents_arr, sparkline_hours);

    // ── Render each column ────────────────────────────────────────────────────

    // C1: context bar + model line
    let c1_width = layout.widths[0];
    let c1_top = render_context_bar(bar_used_pct, c1_width, &config.colors);

    // Path display does two jobs: which project (main-repo root), and where
    // in it the agent is working (locus subdir, cyan when in a worktree).
    let short_dir = {
        let home = std::env::var("HOME").unwrap_or_default();
        match &locus {
            Some(l) => shorten_path(&l.project_root, &home),
            None => shorten_path(cwd, &home),
        }
    };

    // Fast mode and thinking mode not exposed in statusline JSON.
    let is_fast = false;
    let is_thinking = false;
    let agent_name = data.agent.as_ref().map(|a| a.name.as_str());
    let session_name = transcript_info.session_name.as_deref();

    // When the current model has its own quota meter, the model line becomes a
    // quota bar (name + percentage); otherwise the plain model line.
    let model_meter = oauth_usage_data
        .as_ref()
        .and_then(|d| find_model_meter(d, &data.model.id, &data.model.display_name));
    let c1_bot = if let Some(meter) = model_meter {
        let remaining = meter
            .resets_at_secs
            .map(|r| (r.max(0) as u64).saturating_sub(now_secs));
        render_model_quota_bar(&model_name, meter.pct, remaining, c1_width, &config.colors)
    } else {
        render_model_line(&model_name, is_fast, is_thinking, agent_name, session_name)
    };

    // C2: rate limits or credit bar (full width = layout.widths[1])
    let c2_width = layout.widths[1];
    let currency_code = &config.currency.code;
    let currency_rate = config.currency.fixed_rate.unwrap_or(aud_rate);

    let (c2_top, c2_bot) = if is_overage {
        // Try claude.ai prepaid balance first (amount in cents), fall back to session spend
        let overage_amount = if let Some(amount_cents) = claude_usage_data
            .as_ref()
            .and_then(|d| d["amount"].as_f64())
        {
            let balance_usd = amount_cents / 100.0;
            // API returns currency — use it if it matches config, otherwise convert
            let api_currency = claude_usage_data
                .as_ref()
                .and_then(|d| d["currency"].as_str())
                .unwrap_or("USD");
            if api_currency == currency_code.as_str() {
                OverageAmount::Balance(balance_usd)
            } else {
                OverageAmount::Balance(balance_usd * currency_rate)
            }
        } else {
            let cost_usd = data.cost.as_ref().map(|c| c.total_cost_usd).unwrap_or(0.0);
            if cost_usd > 0.0 {
                OverageAmount::Spent(cost_usd * currency_rate)
            } else {
                OverageAmount::None
            }
        };

        let align = consistent_text_align(
            None, // overage replaces the 5H bar
            Some((seven_day_pct, seven_day_remaining_secs)),
            c2_width,
        );
        let top = render_overage_bar(
            &overage_amount,
            currency_code,
            five_hour_remaining_secs,
            c2_width,
            &config.colors,
        );
        let bot = render_dual_bar(
            "7D",
            seven_day_pct,
            seven_day_remaining_secs,
            c2_width,
            &config.colors,
            align,
        );
        (top, bot)
    } else {
        let align = consistent_text_align(
            Some((five_hour_pct, five_hour_remaining_secs)),
            Some((seven_day_pct, seven_day_remaining_secs)),
            c2_width,
        );
        let top = render_dual_bar(
            "5H",
            five_hour_pct,
            five_hour_remaining_secs,
            c2_width,
            &config.colors,
            align,
        );
        let bot = render_dual_bar(
            "7D",
            seven_day_pct,
            seven_day_remaining_secs,
            c2_width,
            &config.colors,
            align,
        );
        (top, bot)
    };

    // C4: workspace
    let c4_top = render_workspace_top(
        lines_added,
        lines_removed,
        transcript_info.active_tool.as_deref(),
        transcript_info.running_agents,
        &config.colors,
    );
    let c4_bot = render_workspace_bottom(
        &short_dir,
        locus.as_ref().map(|l| l.subdir.as_str()),
        locus.as_ref().is_some_and(|l| l.in_worktree),
        &config.colors,
    );

    // C5: sparkline (top) + status sections (bottom, same width as sparkline)
    let c5_top = render_sparkline(&sparkline_buckets, &config.colors);
    let c5_bot = if status_compact {
        render_status_compact(&components, &config.colors)
    } else {
        render_status_sections(&components, sparkline_hours, &config.colors)
    };

    // ── Render output ─────────────────────────────────────────────────────────
    let sc = fg_rgb(border_color);
    let rst = reset();

    let cols_data_top = [
        (0, c1_top.as_str(), layout.widths[0]),
        (1, c2_top.as_str(), layout.widths[1]),
        (2, c3_top.as_str(), layout.widths[2]),
        (3, c4_top.as_str(), layout.widths[3]),
        (4, c5_top.as_str(), layout.widths[4]),
    ];
    let cols_data_bot = [
        (0, c1_bot.as_str(), layout.widths[0]),
        (1, c2_bot.as_str(), layout.widths[1]),
        (2, c3_bot.as_str(), layout.widths[2]),
        (3, c4_bot.as_str(), layout.widths[3]),
        (4, c5_bot.as_str(), layout.widths[4]),
    ];

    if use_borders {
        let dim_border = Rgb(border_color.0 / 2, border_color.1 / 2, border_color.2 / 2);
        let bc = fg_rgb(dim_border);

        let active_widths: Vec<usize> = (0..5)
            .filter(|i| !layout.dropped.contains(i) && layout.widths[*i] > 0)
            .map(|i| layout.widths[i])
            .collect();

        let top_parts: Vec<String> = active_widths
            .iter()
            .map(|w| format!("{bc}┌{}┐{rst}", "─".repeat(*w + 2)))
            .collect();
        let bot_parts: Vec<String> = active_widths
            .iter()
            .map(|w| format!("{bc}└{}┘{rst}", "─".repeat(*w + 2)))
            .collect();

        let content_row = |cols: &[(usize, &str, usize)]| -> String {
            cols.iter()
                .filter(|(idx, _, w)| *w > 0 && !layout.dropped.contains(idx))
                .map(|(_, content, w)| {
                    let fitted = fit_to_width(content, *w);
                    format!("{bc}│{rst} {fitted} {bc}│{rst}")
                })
                .collect::<Vec<_>>()
                .join(" ")
        };

        println!("{sc}▐{rst} {}", top_parts.join(" "));
        println!("{sc}▐{rst} {}", content_row(&cols_data_top));
        println!("{sc}▐{rst} {}", content_row(&cols_data_bot));
        println!("{sc}▐{rst} {}", bot_parts.join(" "));
    } else {
        // Simple padding-based layout: ▐ + 3 spaces + columns joined by padding.
        // The final clamp keeps a force-fit (or overestimated terminal width)
        // from overflowing and wrapping; truncation is ANSI-preserving.
        let row_width = width.saturating_sub(4);
        let compose = |cols: &[(usize, &str, usize)]| -> String {
            let pad = " ".repeat(layout.padding);
            let row = cols
                .iter()
                .filter(|(idx, _, w)| *w > 0 && !layout.dropped.contains(idx))
                .map(|(_, content, w)| fit_to_width(content, *w))
                .collect::<Vec<_>>()
                .join(&pad);
            fit_to_width(&row, row_width)
        };

        println!("{sc}▐{rst}   {}{rst}", compose(&cols_data_top));
        println!("{sc}▐{rst}   {}{rst}", compose(&cols_data_bot));
    }
}
