//! The git primitives: `scanline.git_changes` (diff stats + dirty dot) and
//! `scanline.git_branch` (branch/worktree/ahead-behind), ported cell-for-cell
//! from the legacy `git_col` column's two rows.
//!
//! Layout shuffle (comb-model-correction plan Task 5): the two are no longer
//! column-mates. `git_branch` now pairs with `cwd` in the flex-grow identity
//! column (col3) — see [`GitBranchWidget`], own-content measure, no
//! coupling. `git_changes` now pairs with `claude_changes` in the
//! content-sized stats column (col4) — see [`GitChangesWidget`]'s
//! cross-widget coupling note.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{GitValues, WorkspaceValues};
use crate::widgets::workspace;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// A run of same-styled text, in paint order.
type Run = (String, CellStyle);

/// `scanline.git_changes`: diff stats + dirty dot, as a standalone 1-row
/// widget.
///
/// **Cross-widget coupling** (Task 5, comb-model-correction plan): this is
/// now the content-sized col4 stats pair with [`workspace::ClaudeChangesWidget`],
/// not with [`GitBranchWidget`] (that coupling moved — see this module's
/// doc). `measure` returns `max(own, sibling)` — its own [`top_runs`] width,
/// or [`workspace::content_width`]'s if that's wider — so it clamps through
/// `#git_changes`'s CSS identically to `ClaudeChangesWidget`'s measure. The
/// default layout gives both primitives the same min/max-width rule;
/// without matching measure formulas the two rows could solve to different
/// widths (one row's content is often shorter than the other's) and the
/// stats column would misalign between the two body rows.
pub struct GitChangesWidget {
    pub git: GitValues,
    pub workspace: WorkspaceValues,
    pub now: u64,
}

impl Widget for GitChangesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let own = runs_width(&top_runs(&self.git, &palette));
        let sibling = workspace::content_width(&self.workspace, self.now, &palette);
        Size2 {
            w: own.max(sibling),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.git, ctx.palette);
        paint_runs(canvas, 0, &top);
    }
}

/// `scanline.git_branch`: branch/worktree/ahead-behind, as a standalone
/// 1-row widget.
///
/// **No coupling** (Task 5, comb-model-correction plan): this is now the
/// flex-grow col3 identity pair with `CwdWidget`, not [`GitChangesWidget`]
/// (that coupling moved — see this module's doc). Both `#cwd`/`#git_branch`
/// get the identical `flex-grow` CSS rule, and every other column already
/// solves to equal width on both rows, so the two rows' remaining space —
/// and thus their solved widths — come out equal without measure coupling.
/// `measure` returns its own content width alone.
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

/// `scanline.git_changes`'s own content width — what [`GitChangesWidget`]
/// would paint, independent of its col4 sibling. Exposed for
/// [`workspace::ClaudeChangesWidget`]'s half of the cross-widget coupling
/// (see this module's doc): it needs to know this widget's width without
/// constructing one.
pub(crate) fn content_width(git: &GitValues, palette: &ColorConfig) -> usize {
    runs_width(&top_runs(git, palette))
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
