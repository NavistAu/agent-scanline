//! The workspace widget: `+N -N`, spinner + tool, running-agent count (row
//! 0) and the project path with the activity subdir (row 1) — ported
//! cell-for-cell from the legacy `workspace` column. Content-sized like
//! `git`.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::WorkspaceValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct WorkspaceWidget {
    pub workspace: WorkspaceValues,
    pub now: u64,
}

type Run = (String, CellStyle);

const SPINNER_CHARS: [char; 4] = ['◐', '◓', '◑', '◒'];

impl Widget for WorkspaceWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        // The palette only affects which Rgb each run is painted with, never
        // its text or char count, so any palette gives the correct width —
        // the real one (from PaintCtx) isn't available at measure time.
        let palette = ColorConfig::default();
        let top = top_runs(&self.workspace, self.now, &palette);
        let bottom = bottom_runs(&self.workspace, &palette);
        Size2 {
            w: runs_width(&top).max(runs_width(&bottom)),
            h: 2,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.workspace, self.now, ctx.palette);
        let bottom = bottom_runs(&self.workspace, ctx.palette);
        paint_runs(canvas, 0, &top);
        paint_runs(canvas, 1, &bottom);
    }
}

/// `scanline.claude_changes`: row 0 of [`WorkspaceWidget`] (`+N -N`,
/// spinner + tool, running-agent count) as a standalone 1-row widget.
/// Shares [`top_runs`] with the aggregate — this is a thin wrapper, not a
/// reimplementation.
pub struct ClaudeChangesWidget {
    pub workspace: WorkspaceValues,
    pub now: u64,
}

impl Widget for ClaudeChangesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let top = top_runs(&self.workspace, self.now, &palette);
        Size2 {
            w: runs_width(&top),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.workspace, self.now, ctx.palette);
        paint_runs(canvas, 0, &top);
    }
}

/// `scanline.cwd`: row 1 of [`WorkspaceWidget`] (the project path with the
/// activity subdir) as a standalone 1-row widget. Shares [`bottom_runs`]
/// with the aggregate — this is a thin wrapper, not a reimplementation.
pub struct CwdWidget {
    pub workspace: WorkspaceValues,
}

impl Widget for CwdWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let bottom = bottom_runs(&self.workspace, &palette);
        Size2 {
            w: runs_width(&bottom),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let bottom = bottom_runs(&self.workspace, ctx.palette);
        paint_runs(canvas, 0, &bottom);
    }
}

fn style_fg(fg: crate::color::Rgb) -> CellStyle {
    CellStyle {
        fg: Some(fg),
        ..Default::default()
    }
}

fn runs_width(runs: &[Run]) -> usize {
    runs.iter().map(|(s, _)| visible_width(s)).sum()
}

fn paint_runs(canvas: &mut Canvas, y: usize, runs: &[Run]) {
    let mut x = 0;
    for (text, style) in runs {
        x += canvas.put_str(x, y, text, *style);
    }
}

/// Ported from the legacy `render_workspace_top`; the spinner frame
/// uses `now % 4` instead of reading the clock.
fn top_runs(w: &WorkspaceValues, now: u64, palette: &ColorConfig) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();

    if w.lines_added > 0 || w.lines_removed > 0 {
        runs.push((format!("+{}", w.lines_added), style_fg(palette.green)));
        runs.push((" ".to_string(), CellStyle::default()));
        runs.push((format!("-{}", w.lines_removed), style_fg(palette.red)));
    }

    if let Some(tool) = &w.active_tool {
        if !runs.is_empty() {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        let spinner = SPINNER_CHARS[(now % 4) as usize];
        runs.push((format!("{spinner} {tool}"), style_fg(palette.blue)));
    }

    if w.running_agents > 0 {
        if !runs.is_empty() {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        runs.push((
            format!("\u{23f3}{}", w.running_agents),
            CellStyle::default(),
        ));
    }

    runs
}

/// Shorten a root-relative subdir to its last two components.
fn shorten_subdir(subdir: &str) -> String {
    let parts: Vec<&str> = subdir.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        parts.join("/")
    } else {
        format!("\u{2026}/{}", parts[parts.len() - 2..].join("/"))
    }
}

/// Ported from the legacy `render_workspace_bottom`.
///
/// When the activity is inside a linked worktree the subdir is drawn in cyan
/// (matching the worktree indicator in the git widget) — the worktree path
/// segment itself is elided, so `project/.worktrees/tree/subdir` reads as
/// `project/subdir`.
fn bottom_runs(w: &WorkspaceValues, palette: &ColorConfig) -> Vec<Run> {
    let mut runs: Vec<Run> = vec![(w.path.clone(), style_fg(palette.dir))];
    if !w.subdir.is_empty() {
        let color = if w.in_worktree {
            palette.cyan
        } else {
            palette.dir
        };
        runs.push((format!("/{}", shorten_subdir(&w.subdir)), style_fg(color)));
    }
    runs
}
