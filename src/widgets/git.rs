//! The git widget: diff stats + dirty dot (row 0) and branch/worktree/
//! ahead-behind (row 1) — ported cell-for-cell from the legacy `git_col` column.
//! Content-sized: `measure` returns the natural width of the wider row so
//! CSS min/max on the node does the clamping the old fixed-column layout
//! used to do.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::GitValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct GitWidget {
    pub git: GitValues,
}

/// A run of same-styled text, in paint order.
type Run = (String, CellStyle);

impl Widget for GitWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        // The palette only affects which Rgb each run is painted with, never
        // its text or char count, so any palette gives the correct width —
        // the real one (from PaintCtx) isn't available at measure time.
        let palette = ColorConfig::default();
        let top = top_runs(&self.git, &palette);
        let bottom = bottom_runs(&self.git, &palette);
        Size2 {
            w: runs_width(&top).max(runs_width(&bottom)),
            h: 2,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.git, ctx.palette);
        let bottom = bottom_runs(&self.git, ctx.palette);
        paint_runs(canvas, 0, &top);
        paint_runs(canvas, 1, &bottom);
    }
}

/// `scanline.git_changes`: row 0 of [`GitWidget`] (diff stats + dirty dot)
/// as a standalone 1-row widget. Shares [`top_runs`] with the aggregate —
/// this is a thin wrapper, not a reimplementation.
pub struct GitChangesWidget {
    pub git: GitValues,
}

impl Widget for GitChangesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let top = top_runs(&self.git, &palette);
        Size2 {
            w: runs_width(&top),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.git, ctx.palette);
        paint_runs(canvas, 0, &top);
    }
}

/// `scanline.git_branch`: row 1 of [`GitWidget`] (branch/worktree/
/// ahead-behind) as a standalone 1-row widget. Shares [`bottom_runs`] with
/// the aggregate — this is a thin wrapper, not a reimplementation.
pub struct GitBranchWidget {
    pub git: GitValues,
}

impl Widget for GitBranchWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let bottom = bottom_runs(&self.git, &palette);
        Size2 {
            w: runs_width(&bottom),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let bottom = bottom_runs(&self.git, ctx.palette);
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

/// Ported from the legacy `render_git_top`.
fn top_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    if !git.dirty && git.lines_added == 0 && git.lines_removed == 0 {
        return vec![];
    }

    let mut runs: Vec<Run> = Vec::new();

    if git.lines_added > 0 || git.lines_removed > 0 || git.files_changed > 0 {
        runs.push((
            format!("+{}/{}", git.lines_added, git.files_changed),
            style_fg(palette.green),
        ));
        runs.push((" ".to_string(), CellStyle::default()));
        runs.push((
            format!("-{}/{}", git.lines_removed, git.files_changed),
            style_fg(palette.red),
        ));
    }

    if git.dirty {
        if !runs.is_empty() {
            runs.push((" ".to_string(), CellStyle::default()));
        }
        runs.push(("●".to_string(), style_fg(palette.yellow)));
    }

    runs
}

/// Ported from the legacy `render_git_bottom`.
///
/// The char between the branch glyph and the branch name is a reserved icon
/// slot: a cyan `⌥` when in a worktree, a plain space otherwise, so the
/// branch text never shifts. When the worktree name is a substring of the
/// branch, that part of the branch is recoloured cyan instead of repeating
/// the name; otherwise the name is appended in cyan.
fn bottom_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    let worktree = git.worktree.as_deref().filter(|n| !n.is_empty());
    let mut runs: Vec<Run> = Vec::new();

    if let Some(branch) = &git.branch {
        runs.push(("\u{e0a0}".to_string(), style_fg(palette.purple)));
        match worktree {
            Some(_) => runs.push(("\u{2325}".to_string(), style_fg(palette.cyan))),
            None => runs.push((" ".to_string(), CellStyle::default())),
        }

        match worktree.and_then(|n| branch.find(n).map(|i| (n, i))) {
            Some((name, idx)) => {
                if idx > 0 {
                    runs.push((branch[..idx].to_string(), style_fg(palette.purple)));
                }
                runs.push((name.to_string(), style_fg(palette.cyan)));
                if idx + name.len() < branch.len() {
                    runs.push((
                        branch[idx + name.len()..].to_string(),
                        style_fg(palette.purple),
                    ));
                }
            }
            None => runs.push((branch.clone(), style_fg(palette.purple))),
        }

        if git.ahead > 0 {
            runs.push((" ".to_string(), CellStyle::default()));
            runs.push((format!("+{}\u{2191}", git.ahead), CellStyle::default()));
        }
        if git.behind > 0 {
            runs.push((" ".to_string(), CellStyle::default()));
            runs.push((format!("-{}\u{2193}", git.behind), CellStyle::default()));
        }

        if let Some(name) = worktree
            && !branch.contains(name)
        {
            runs.push((" ".to_string(), CellStyle::default()));
            runs.push((name.to_string(), style_fg(palette.cyan)));
        }
    } else if let Some(name) = worktree {
        runs.push(("\u{2325}".to_string(), style_fg(palette.cyan)));
        runs.push((name.to_string(), style_fg(palette.cyan)));
    }

    runs
}
