//! The git primitives: `scanline.git_changes` (diff stats + dirty dot, or a
//! clean-tree parent-branch delta) and `scanline.git_branch`
//! (branch/worktree/ahead-behind/parent), ported cell-for-cell from the
//! legacy `git_col` column's two rows.
//!
//! Layout shuffle (comb-model-correction plan Task 5): the two are no longer
//! column-mates. `git_branch` now pairs with `cwd` in the flex-grow identity
//! column (col3) — see [`GitBranchWidget`], own-content measure, no
//! coupling. `git_changes` now pairs with `claude_changes` in the
//! content-sized stats column (col4) — see [`GitChangesWidget`]'s
//! cross-widget coupling note.
//!
//! **Glyph-aligned stats column + relationship colour** (2026-09-03,
//! operator decision): every state of `git_changes` now leads with a 2-cell
//! glyph prefix (see [`top_runs`]/[`parent_runs`]) so its `+N -N` numbers
//! column-align with [`workspace::top_runs`]'s pencil-prefixed
//! `claude_changes` across rows. The clean-tree fallback switched from a
//! branch-vs-*default*-branch delta to a branch-vs-*parent*-branch delta
//! (mirroring beachcomber's `lineage` source's parent resolution —
//! `git::resolve_branch_parent` is the native mirror), and `git_branch`
//! gained a matching `(parent)` parenthetical (see [`bottom_runs`]). Both
//! use `palette.purple` as the "relationship colour": the natural first
//! choice was `palette.cyan` at normal (non-dim) brightness, but
//! [`bottom_runs`] already paints the worktree name in bright
//! (non-dim) cyan, so cyan would collide with an existing, unrelated
//! meaning; purple doesn't collide with anything else in this widget's
//! *non-branch-text* vocabulary (it collides with the branch-name text
//! itself, but the parenthetical's own parens already disambiguate that
//! visually).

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
/// counted file implies `dirty`) falls back to the parent-branch delta
/// (comb-model-correction plan Task 3; parent-based per the 2026-09-03
/// glyph-alignment revision) instead of rendering nothing.
///
/// **Glyph-aligned stats column** (2026-09-03, operator decision): every
/// non-blank state of this widget leads with a 2-cell glyph prefix (glyph +
/// one literal space) so the `+N -N` numbers start at the same column
/// regardless of mode — matching [`workspace::top_runs`]'s pencil prefix and
/// [`parent_runs`]'s branch-glyph prefix below. The dirty dot is that
/// prefix here (moved from its old trailing position) and, unlike the old
/// trailing dot, always leads whenever this branch runs at all — the branch
/// is only ever entered when `dirty || lines_added > 0 || lines_removed >
/// 0`, so there is always *something* to report even on the rare
/// stats-but-not-dirty edge case.
fn top_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    if !git.dirty && git.lines_added == 0 && git.lines_removed == 0 {
        return parent_runs(git, palette);
    }

    let mut runs: Vec<Run> = vec![("\u{25cf} ".to_string(), style_fg(palette.yellow))];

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

    runs
}

/// The parent-branch delta [`top_runs`] falls back to on a clean working
/// tree (comb-model-correction plan Task 3; parent-based per the 2026-09-03
/// glyph-alignment revision, operator decision): the SAME powerline branch
/// glyph [`bottom_runs`] uses (U+E0A0), in the relationship colour
/// (`palette.purple` — `palette.cyan` collides with [`bottom_runs`]'s own
/// bright-cyan worktree-name styling, so this uses the non-colliding
/// alternative; see the widget module's doc), then `+N -N` at NORMAL
/// brightness — no dimming (operator: "let's not dim things if we can"; the
/// glyph plus `git_branch`'s parenthetical now carry the "not uncommitted
/// work" signal that dimming used to). Empty when the branch has no parent
/// delta either (fresh branch, clean tree) — the existing blank-collapse
/// behaviour.
fn parent_runs(git: &GitValues, palette: &ColorConfig) -> Vec<Run> {
    if git.lines_added_parent == 0 && git.lines_removed_parent == 0 {
        return vec![];
    }
    vec![
        ("\u{e0a0} ".to_string(), style_fg(palette.purple)),
        (
            format!("+{}", git.lines_added_parent),
            style_fg(palette.green),
        ),
        (" ".to_string(), CellStyle::default()),
        (
            format!("-{}", git.lines_removed_parent),
            style_fg(palette.red),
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
///
/// Trailing `(parent)` parenthetical (2026-09-03, operator decision): a bare
/// `(name)` — no glyph inside it — in the relationship colour
/// (`palette.purple`; see the module doc), appended after everything else
/// (worktree tail included) whenever `git.branch_parent` resolves to
/// something other than empty or the current branch itself. Omitted
/// entirely otherwise, same blank-when-inapplicable convention as the rest
/// of this function.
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

        if let Some(parent) = git.branch_parent.as_deref().filter(|p| !p.is_empty())
            && parent != branch
        {
            runs.push((" (".to_string(), style_fg(palette.purple)));
            runs.push((parent.to_string(), style_fg(palette.purple)));
            runs.push((")".to_string(), style_fg(palette.purple)));
        }
    } else if let Some(name) = worktree {
        runs.push(("\u{2325}".to_string(), style_fg(palette.cyan)));
        runs.push((name.to_string(), style_fg(palette.cyan)));
    }

    runs
}
