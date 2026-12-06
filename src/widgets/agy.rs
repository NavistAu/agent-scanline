//! Antigravity CLI (`agy`) native widgets:
//! - `scanline.agy_activity`: live agent telemetry (tool confirmation alert,
//!   sandbox indicator, running background tasks, artifacts, queued messages,
//!   or idle/state badge).
//! - `scanline.agy_meta`: session cost estimate (including subagent split),
//!   plan tier, and non-git VCS badge (`jj`/`hg`).
//!
//! Both mirror `api_sparkline`/`api_status`'s 24-cell wide / 7-cell compact
//! measure so they drop cleanly into col5 of `agy_layout.html`.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::AgyValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

type Run = (String, CellStyle);

fn style_fg(fg: crate::color::Rgb, bold: bool, dim: bool) -> CellStyle {
    CellStyle {
        fg: Some(fg),
        bold,
        dim,
        ..Default::default()
    }
}

fn paint_runs_right_or_left(canvas: &mut Canvas, runs: &[Run]) {
    let mut x = 0;
    let width = canvas.width();
    for (text, style) in runs {
        if x >= width {
            break;
        }
        x += canvas.put_str(x, 0, text, *style);
    }
}

fn runs_width(runs: &[Run]) -> usize {
    runs.iter().map(|(s, _)| visible_width(s)).sum()
}

/// `scanline.agy_activity`: Antigravity live activity & alerts strip.
pub struct AgyActivityWidget {
    pub agy: Option<AgyValues>,
}

impl Widget for AgyActivityWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let Some(agy) = &self.agy else {
            return Size2 { w: 0, h: 1 };
        };
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        let _ = agy;
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let Some(agy) = &self.agy else {
            return;
        };
        let width = canvas.width();
        let wide = width >= 24;
        let runs = activity_runs(agy, wide, ctx.palette);
        paint_runs_right_or_left(canvas, &runs);
    }
}

fn mode_badge(mode: &str, wide: bool, palette: &ColorConfig) -> Option<Run> {
    let m = mode.trim();
    if m.is_empty() || m.eq_ignore_ascii_case("default") {
        return None;
    }
    let (label, bg) = match m.to_ascii_lowercase().as_str() {
        "plan" => (if wide { "PLAN" } else { "PLN" }.to_string(), palette.blue),
        "accept-edits" => (
            if wide { "EDITS" } else { "EDT" }.to_string(),
            palette.yellow,
        ),
        "auto" => (
            if wide { "AUTO" } else { "AUT" }.to_string(),
            palette.orange,
        ),
        other => {
            let up = other.to_ascii_uppercase();
            let text = if wide {
                up
            } else {
                up.chars().take(3).collect()
            };
            (text, palette.purple)
        }
    };
    Some((
        label,
        CellStyle {
            bg: Some(bg),
            fg: Some(palette.bar_dark_fg),
            bold: true,
            ..Default::default()
        },
    ))
}

fn activity_runs(agy: &AgyValues, wide: bool, palette: &ColorConfig) -> Vec<Run> {
    let mut parts: Vec<Run> = Vec::new();

    if agy.tool_confirmation_pending {
        let label = if wide { "⚠ CONFIRM" } else { "⚠" };
        parts.push((label.to_string(), style_fg(palette.yellow, true, false)));
    }

    if let Some(mode) = agy
        .cycle_mode
        .as_deref()
        .and_then(|m| mode_badge(m, wide, palette))
    {
        parts.push(mode);
    }

    let mut has_counters = agy.tool_confirmation_pending;

    if agy.sandbox_enabled {
        has_counters = true;
        let label = if wide { "SBX" } else { "S" };
        parts.push((
            label.to_string(),
            CellStyle {
                bg: Some(palette.cyan),
                fg: Some(palette.bar_dark_fg),
                bold: true,
                ..Default::default()
            },
        ));
    }

    if agy.task_count > 0 {
        has_counters = true;
        parts.push((
            format!("⚙{}", agy.task_count),
            style_fg(palette.blue, false, false),
        ));
    }

    if agy.artifact_count > 0 {
        has_counters = true;
        parts.push((
            format!("◆{}", agy.artifact_count),
            style_fg(palette.purple, false, false),
        ));
    }

    if agy.pending_input_count > 0 {
        has_counters = true;
        parts.push((
            format!("✉{}", agy.pending_input_count),
            style_fg(palette.yellow, false, false),
        ));
    }

    let mut runs: Vec<Run> = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        runs.push(part);
    }

    if !has_counters {
        let (dot, label, col) = match agy.agent_state.as_deref() {
            Some("error") => ("●", if wide { " ERROR" } else { " ERR" }, palette.red),
            Some("working") => ("●", if wide { " WORK" } else { " WRK" }, palette.blue),
            Some("tool_use") => ("●", if wide { " TOOL" } else { " TL" }, palette.cyan),
            Some("reviewing") => ("●", if wide { " REVIEW" } else { " REV" }, palette.purple),
            _ => ("●", if wide { " READY" } else { " RDY" }, palette.green),
        };
        if !runs.is_empty() {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        runs.push((dot.to_string(), style_fg(col, true, false)));
        runs.push((label.to_string(), style_fg(col, false, true)));
    }

    runs
}

/// `scanline.agy_meta`: Antigravity session cost, plan tier, and non-git VCS.
pub struct AgyMetaWidget {
    pub agy: Option<AgyValues>,
}

impl Widget for AgyMetaWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        let Some(agy) = &self.agy else {
            return Size2 { w: 0, h: 1 };
        };
        let requested = avail.width.unwrap_or(24);
        let w = if requested < 24 { 7 } else { 24 };
        let _ = agy;
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let Some(agy) = &self.agy else {
            return;
        };
        let width = canvas.width();
        let wide = width >= 24;
        let runs = meta_runs(agy, wide, width, ctx.palette);
        paint_runs_right_or_left(canvas, &runs);
    }
}

fn meta_runs(agy: &AgyValues, wide: bool, width: usize, palette: &ColorConfig) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();

    if let Some(cost) = agy.cost_usd {
        let prefix = if agy.cost_estimated { "~$" } else { "$" };
        let cost_str = format!("{prefix}{cost:.2}");
        runs.push((cost_str, style_fg(palette.dir, false, false)));

        if wide && let Some(sub) = agy.subagent_cost_usd {
            let sub_str = format!(" (+${sub:.2})");
            if runs_width(&runs) + visible_width(&sub_str) <= width {
                runs.push((sub_str, style_fg(palette.dir, false, true)));
            }
        }
    }

    if wide
        && let Some(vcs) = agy.vcs_type.as_deref()
        && !vcs.is_empty()
        && vcs != "git"
    {
        if !runs.is_empty() {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        runs.push((vcs.to_string(), style_fg(palette.cyan, false, false)));
    }

    if let Some(tier) = agy.plan_tier.as_deref() {
        let sep = if runs.is_empty() { "" } else { " " };
        if runs_width(&runs) + sep.len() + visible_width(tier) <= width {
            if !sep.is_empty() {
                runs.push((" ".to_string(), CellStyle::default()));
            }
            runs.push((tier.to_string(), style_fg(palette.purple, false, true)));
        }
    }

    runs
}
