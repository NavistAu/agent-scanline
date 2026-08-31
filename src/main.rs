use std::io::Read;

use claude_scanline::{
    collect,
    color::{Rgb, fg_rgb, reset, visible_width},
    columns::{
        context::{render_context_bar, render_model_line, render_model_quota_bar},
        git_col::{render_git_bottom, render_git_top},
        rate_limits::{OverageAmount, consistent_text_align, render_dual_bar, render_overage_bar},
        status::{
            build_hourly_buckets, render_sparkline, render_status_compact, render_status_sections,
        },
        workspace::{render_workspace_bottom, render_workspace_top},
    },
    config, git,
    layout::{
        ColumnDef, ColumnSizing, compute_layout_adaptive, fit_to_width, statusline_width,
        terminal_width,
    },
    stdin,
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

    // Dispatch to eject subcommand: writes the built-in default layout.html
    // and style.css to the XDG config dir for the user to customize.
    if args.get(1).map(String::as_str) == Some("eject") {
        let force = args.iter().skip(2).any(|a| a == "--force");
        match config::eject(force) {
            Ok(outcome) => {
                let mut failed = false;
                for (path, result) in [outcome.layout, outcome.style] {
                    match result {
                        Ok(config::EjectStatus::Wrote) => println!("wrote {}", path.display()),
                        Ok(config::EjectStatus::Skipped) => println!(
                            "skipped {} (already exists; use --force to overwrite)",
                            path.display()
                        ),
                        Err(e) => {
                            eprintln!("claude-scanline: {e}");
                            failed = true;
                        }
                    }
                }
                if failed {
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("claude-scanline: eject failed: {e}");
                std::process::exit(1);
            }
        }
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
    // statusline, but it still insets the statusline itself — see
    // `CC_STATUSLINE_INSET`.
    let width = statusline_width(terminal_width());

    let values = collect::collect(&data, &config);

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
    // Temporary: main.rs still renders through the old column functions until
    // Task 13; this rebuilds their input shape from ScanlineValues.
    let git_info = git::GitInfo {
        branch: values.git.branch.clone(),
        ahead: values.git.ahead,
        behind: values.git.behind,
        dirty: values.git.dirty,
        modified: values.git.modified,
        added: values.git.added,
        deleted: values.git.deleted,
        untracked: values.git.untracked,
        lines_added: values.git.lines_added,
        lines_removed: values.git.lines_removed,
        files_changed: values.git.files_changed,
    };
    let worktree_name = values.git.worktree.as_deref();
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

    // `column_borders` moved to CSS (`widget { border: ... }`, spec §4) and
    // AppConfig::display was removed in Task 12; this whole legacy render
    // path — borders included — is deleted in Task 13.
    let use_borders = false;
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

    let sparkline_buckets = build_hourly_buckets(&values.api_status.incidents, sparkline_hours);

    // ── Render each column ────────────────────────────────────────────────────

    // C1: context bar + model line
    let c1_width = layout.widths[0];
    let c1_top = render_context_bar(values.context.used_pct, c1_width, &config.colors);

    // Fast mode and thinking mode not exposed in statusline JSON.
    let is_fast = false;
    let is_thinking = false;
    let agent_name = values.session.agent.as_deref();
    let session_name = values.session.name.as_deref();

    // When the current model has its own quota meter, the model line becomes a
    // quota bar (name + percentage); otherwise the plain model line.
    let c1_bot = if let Some(ref quota) = values.model.quota {
        let remaining = quota
            .resets_at
            .map(|r| (r.max(0) as u64).saturating_sub(values.now));
        render_model_quota_bar(
            &values.model.short,
            quota.pct,
            remaining,
            c1_width,
            &config.colors,
        )
    } else {
        render_model_line(
            &values.model.short,
            is_fast,
            is_thinking,
            agent_name,
            session_name,
        )
    };

    // C2: rate limits or credit bar (full width = layout.widths[1])
    let c2_width = layout.widths[1];
    let currency_code = &config.currency.code;

    let five_hour_pct = values
        .rate
        .five_hour
        .as_ref()
        .map(|w| w.used_pct)
        .unwrap_or(0.0);
    let five_hour_resets_at = values
        .rate
        .five_hour
        .as_ref()
        .map(|w| w.resets_at)
        .unwrap_or(0);
    let seven_day_pct = values
        .rate
        .seven_day
        .as_ref()
        .map(|w| w.used_pct)
        .unwrap_or(0.0);
    let seven_day_resets_at = values
        .rate
        .seven_day
        .as_ref()
        .map(|w| w.resets_at)
        .unwrap_or(0);
    let five_hour_remaining_secs = five_hour_resets_at.saturating_sub(values.now);
    let seven_day_remaining_secs = seven_day_resets_at.saturating_sub(values.now);

    let (c2_top, c2_bot) = if values.rate.overage {
        // Temporary: main.rs still renders through the old column functions
        // until Task 13; this rebuilds their input shape from ScanlineValues.
        let overage_amount = match &values.rate.overage_amount {
            Some(ov) if ov.kind == "balance" => OverageAmount::Balance(ov.value),
            Some(ov) if ov.kind == "spent" => OverageAmount::Spent(ov.value),
            _ => OverageAmount::None,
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
        values.workspace.lines_added,
        values.workspace.lines_removed,
        values.workspace.active_tool.as_deref(),
        values.workspace.running_agents,
        &config.colors,
    );
    let c4_bot = render_workspace_bottom(
        &values.workspace.path,
        Some(values.workspace.subdir.as_str()),
        values.workspace.in_worktree,
        &config.colors,
    );

    // C5: sparkline (top) + status sections (bottom, same width as sparkline)
    let c5_top = render_sparkline(&sparkline_buckets, &config.colors);
    let c5_bot = if status_compact {
        render_status_compact(&values.api_status.components, &config.colors)
    } else {
        render_status_sections(
            &values.api_status.components,
            sparkline_hours,
            &config.colors,
        )
    };

    // ── Render output ─────────────────────────────────────────────────────────
    let sc = fg_rgb(values.session.color);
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
        let dim_border = Rgb(
            values.session.color.0 / 2,
            values.session.color.1 / 2,
            values.session.color.2 / 2,
        );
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
