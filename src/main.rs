use std::io::Read;
use std::path::Path;

use claude_statusline::{
    bridge,
    cache::{self, read_or_refresh},
    color::session_color,
    columns::{
        context::{
            autocompact_adjusted_usage, format_model_name, render_context_bar, render_model_line,
        },
        messages::render_messages,
        rate_limits::{render_credit_bar, render_dual_bar},
        status::{build_hourly_buckets, extract_components, render_sparkline, render_status_dots},
        vim_mode::render_vim_mode,
        workspace::{render_workspace_bottom, render_workspace_top, shorten_path},
    },
    config, git,
    layout::{
        ColumnDef, ColumnSizing, compute_layout, fit_to_width, render_bordered_frame,
        terminal_width,
    },
    sources::cache_path,
    stdin, transcript,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Dispatch to refresh subcommand
    if args.get(1).map(String::as_str) == Some("refresh") {
        let source = args.get(2).map(String::as_str).unwrap_or("");
        let config = config::load_config();
        claude_statusline::sources::run_refresh(source, &config);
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
    let width = terminal_width();

    // ── Context window data ───────────────────────────────────────────────────
    let (remaining_pct, used_pct, ctx_size) = if let Some(ref cw) = data.context_window {
        let rem = cw.remaining_percentage.unwrap_or(100.0);
        let used = cw.used_percentage.unwrap_or(0.0);
        (rem, used, cw.context_window_size)
    } else {
        (100.0, 0.0, 200_000u64)
    };

    let bar_used_pct = autocompact_adjusted_usage(remaining_pct);

    // Write context bridge file for GSD compaction hook
    bridge::write_bridge(&data.session_id, remaining_pct, used_pct);

    // ── Vim mode ──────────────────────────────────────────────────────────────
    let vim_mode: Option<&str> = data.vim.as_ref().map(|v| v.mode.as_str());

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

    // ── Git info ──────────────────────────────────────────────────────────────
    let cwd = data
        .workspace
        .as_ref()
        .and_then(|w| w.current_dir.as_deref())
        .unwrap_or(".");

    let git_info = git::get_git_info(cwd);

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

    let credits_data = cache_path("credits.json")
        .and_then(|p| read_or_refresh(&p, "credits"))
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

    // ── Credits info ──────────────────────────────────────────────────────────
    let credit_balance: f64 = credits_data
        .as_ref()
        .and_then(|d| d["balance"].as_f64())
        .unwrap_or(0.0);

    let credit_limit = config.credits.limit;

    let cost_usd = data.cost.as_ref().map(|c| c.total_cost_usd).unwrap_or(0.0);
    let credit_spent_aud = cost_usd * aud_rate;

    // ── Status / incidents data ───────────────────────────────────────────────
    let sparkline_hours: usize = if width >= 140 {
        24
    } else if width >= 100 {
        12
    } else {
        6
    };

    let empty_incidents = serde_json::Value::Array(vec![]);
    let incidents_arr = incidents_data
        .as_ref()
        .and_then(|d| d.as_array().or_else(|| d["incidents"].as_array()))
        .unwrap_or_else(|| empty_incidents.as_array().unwrap());

    let sparkline_buckets = build_hourly_buckets(incidents_arr, sparkline_hours);

    let empty_status = serde_json::Value::Null;
    let components = extract_components(status_data.as_ref().unwrap_or(&empty_status));

    // ── Time remaining calculations ───────────────────────────────────────────
    let now_secs = cache::now_secs();

    let five_hour_remaining_secs = five_hour_resets_at.saturating_sub(now_secs);
    let seven_day_remaining_secs = seven_day_resets_at.saturating_sub(now_secs);

    // ── Session border color ──────────────────────────────────────────────────
    let border_color = session_color(&data.session_id);

    // ── Column layout ─────────────────────────────────────────────────────────
    // C1: vim mode (Fixed 8)
    // C2: context bar + model line (Fixed 22)
    // C3: workspace (Flex min 20)
    // C4: rate limits / credit bar (Fixed 26)
    // C5: messages (Droppable 20)
    // C6: status sparkline + dots (Droppable 16)
    let cols = vec![
        ColumnDef {
            sizing: ColumnSizing::Fixed(8),
            min: 8,
        },
        ColumnDef {
            sizing: ColumnSizing::Fixed(22),
            min: 22,
        },
        ColumnDef {
            sizing: ColumnSizing::Flex,
            min: 20,
        },
        ColumnDef {
            sizing: ColumnSizing::Fixed(26),
            min: 26,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(20),
            min: 20,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(16),
            min: 16,
        },
    ];

    let layout = compute_layout(&cols, width, 1);

    // ── Render each column ────────────────────────────────────────────────────

    // C1: vim mode
    let (c1_top, c1_bot) = render_vim_mode(vim_mode, is_overage);

    // C2: context bar + model line
    let c2_width = layout.widths[1];
    // bar_chars = column width minus " XX%" label (space + up to 3 digits + %)
    let bar_chars = c2_width.saturating_sub(5);
    let c2_top = render_context_bar(bar_used_pct, bar_chars);

    let short_dir = {
        let home = std::env::var("HOME").unwrap_or_default();
        shorten_path(cwd, &home)
    };

    let is_fast = data.model.id.contains("haiku");
    let is_thinking = data.model.id.contains("thinking");
    let agent_name = data.agent.as_ref().map(|a| a.name.as_str());
    let session_name = transcript_info.session_name.as_deref();

    let c2_bot = render_model_line(&model_name, is_fast, is_thinking, agent_name, session_name);

    // C3: workspace
    let worktree_branch = data.worktree.as_ref().and_then(|wt| wt.branch.as_deref());
    let c3_top = render_workspace_top(
        lines_added,
        lines_removed,
        git_info.dirty,
        transcript_info.active_tool.as_deref(),
        transcript_info.running_agents,
    );
    let c3_bot = render_workspace_bottom(&short_dir, &git_info, worktree_branch);

    // C4: rate limits or credit bar (full width = layout.widths[3])
    let c4_width = layout.widths[3];
    let (c4_top, c4_bot) = if is_overage {
        let bar = render_credit_bar(credit_spent_aud, credit_limit, "AUD", c4_width);
        (bar, format!("balance: ${:.2}", credit_balance))
    } else {
        let top = render_dual_bar("5H", five_hour_pct, five_hour_remaining_secs, c4_width);
        let bot = render_dual_bar("7D", seven_day_pct, seven_day_remaining_secs, c4_width);
        (top, bot)
    };

    // C5: messages (empty for now)
    let messages: Vec<String> = vec![];
    let (c5_top, c5_bot) = render_messages(&messages);

    // C6: sparkline + status dots
    let c6_top = render_sparkline(&sparkline_buckets);
    let c6_bot = render_status_dots(&components);

    // ── Compose lines ─────────────────────────────────────────────────────────
    let line1 = compose_line(
        &[
            (0, &c1_top, layout.widths[0]),
            (1, &c2_top, layout.widths[1]),
            (2, &c3_top, layout.widths[2]),
            (3, &c4_top, layout.widths[3]),
            (4, &c5_top, layout.widths[4]),
            (5, &c6_top, layout.widths[5]),
        ],
        &layout.dropped,
        layout.padding,
    );

    let line2 = compose_line(
        &[
            (0, &c1_bot, layout.widths[0]),
            (1, &c2_bot, layout.widths[1]),
            (2, &c3_bot, layout.widths[2]),
            (3, &c4_bot, layout.widths[3]),
            (4, &c5_bot, layout.widths[4]),
            (5, &c6_bot, layout.widths[5]),
        ],
        &layout.dropped,
        layout.padding,
    );

    // ── Render bordered frame ─────────────────────────────────────────────────
    let output = render_bordered_frame(&line1, &line2, width, border_color);
    print!("{output}");
}

/// Compose a single display line from column (index, content, width) tuples.
/// Dropped columns (width == 0 or index in dropped) are skipped.
/// Columns are joined with `padding` spaces between each non-dropped pair.
fn compose_line(cols: &[(usize, &str, usize)], dropped: &[usize], padding: usize) -> String {
    let pad = " ".repeat(padding);
    let mut parts: Vec<String> = Vec::new();

    for &(idx, content, w) in cols {
        if w == 0 || dropped.contains(&idx) {
            continue;
        }
        parts.push(fit_to_width(content, w));
    }

    parts.join(&pad)
}
