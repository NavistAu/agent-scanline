//! The git primitives: `scanline.git_changes` (diff stats + dirty dot) and
//! `scanline.git_branch` (branch/worktree/ahead-behind), ported cell-for-cell
//! from the legacy `git_col` column's two rows. Content-sized: each
//! primitive's `measure` returns the natural width of the wider of the two
//! rows (not just its own) so CSS min/max on the node clamps both to the
//! same width — see the cross-row coupling note on [`GitChangesWidget`].

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::GitValues;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// A run of same-styled text, in paint order.
type Run = (String, CellStyle);

/// `scanline.git_changes`: diff stats + dirty dot, as a standalone 1-row
/// widget. Shares [`top_runs`] with [`GitBranchWidget`] — this is a thin
/// wrapper, not a reimplementation.
///
/// **Cross-row coupling** (Task 5): `measure` returns `top.max(bottom)` —
/// both rows' content width, not just this row's own — so it clamps
/// through `#git_changes`'s CSS identically to [`GitBranchWidget`]'s
/// measure. The default layout gives both primitives the same min/max-width
/// rule; without matching measure formulas the two rows could solve to
/// different widths (row 0's content is often shorter than row 1's branch
/// text) and the git column would misalign between the two body rows,
/// unlike the old aggregate, which measured `top.max(bottom)` once for the
/// whole two-row unit.
pub struct GitChangesWidget {
    pub git: GitValues,
}

impl Widget for GitChangesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let top = top_runs(&self.git, &palette);
        let bottom = bottom_runs(&self.git, &palette);
        Size2 {
            w: runs_width(&top).max(runs_width(&bottom)),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.git, ctx.palette);
        paint_runs(canvas, 0, &top);
    }
}

/// `scanline.git_branch`: branch/worktree/ahead-behind, as a standalone
/// 1-row widget. Shares [`bottom_runs`] with [`GitChangesWidget`] — this is
/// a thin wrapper, not a reimplementation.
///
/// **Cross-row coupling** (Task 5): see [`GitChangesWidget`]'s doc — this
/// measures `top.max(bottom)` too, for the same reason.
pub struct GitBranchWidget {
    pub git: GitValues,
}

impl Widget for GitBranchWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let top = top_runs(&self.git, &palette);
        let bottom = bottom_runs(&self.git, &palette);
        Size2 {
            w: runs_width(&top).max(runs_width(&bottom)),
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

/// A dim run, optionally coloured — the branch-vs-default delta fallback's
/// styling (comb-model-correction plan Task 3): dim distinguishes "branch
/// total vs default branch" from the bright, undimmed "uncommitted work"
/// styling [`top_runs`] otherwise uses.
fn style_dim(fg: Option<crate::color::Rgb>) -> CellStyle {
    CellStyle {
        fg,
        dim: true,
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

/// Ported from the legacy `render_git_top`. A clean working tree (not dirty,
/// no unstaged diff lines — the same three-number check the early return
/// always used; `files_changed > 0` is impossible here too, since any
/// counted file implies `dirty`) falls back to the branch-vs-default delta
/// (comb-model-correction plan Task 3) instead of rendering nothing.
fn top_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    if !git.dirty && git.lines_added == 0 && git.lines_removed == 0 {
        return delta_runs(git, palette);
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

/// The branch-vs-default-branch delta [`top_runs`] falls back to on a clean
/// working tree (comb-model-correction plan Task 3, operator decision
/// 2026-09-02): `⎇ +N -N`, dim throughout so it reads as "branch total"
/// rather than the bright, undimmed "uncommitted work" the dirty-tree runs
/// above use. Empty when the branch has no delta either (fresh branch, clean
/// tree) — the existing blank-collapse behaviour.
fn delta_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    if git.delta_added == 0 && git.delta_removed == 0 {
        return vec![];
    }
    vec![
        ("\u{2387} ".to_string(), style_dim(None)),
        (
            format!("+{}", git.delta_added),
            style_dim(Some(palette.green)),
        ),
        (" ".to_string(), style_dim(None)),
        (
            format!("-{}", git.delta_removed),
            style_dim(Some(palette.red)),
        ),
    ]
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
