//! The workspace primitives: `scanline.claude_changes` (`+N -N`, spinner +
//! tool, running-agent count) and `scanline.cwd` (the project path with the
//! activity subdir) — ported cell-for-cell from the legacy `workspace`
//! column's two rows.
//!
//! Layout shuffle (comb-model-correction plan Task 5): the two are no
//! longer column-mates. `cwd` now pairs with `git_branch` in the flex-grow
//! identity column (col3) — see [`CwdWidget`], own-content measure,
//! unchanged. `claude_changes` now pairs with `git_changes` in the
//! content-sized stats column (col4) — see [`ClaudeChangesWidget`]'s
//! cross-widget coupling note.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{GitValues, WorkspaceValues};
use crate::widgets::git;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

type Run = (String, CellStyle);

const SPINNER_CHARS: [char; 4] = ['◐', '◓', '◑', '◒'];

/// `scanline.claude_changes`: `+N -N`, spinner + tool, running-agent count,
/// as a standalone 1-row widget.
///
/// **Cross-widget coupling** (Task 5, comb-model-correction plan): this is
/// now the content-sized col4 stats pair with [`git::GitChangesWidget`], not
/// with [`CwdWidget`] (they were never coupled, and still aren't — col3's
/// alignment comes from identical flex CSS, see [`CwdWidget`]'s doc).
/// `measure` returns `max(own, sibling)` — its own [`top_runs`] width, or
/// [`git::content_width`]'s if that's wider — so it clamps through
/// `#claude_changes`'s CSS identically to `GitChangesWidget`'s measure.
pub struct ClaudeChangesWidget {
    pub workspace: WorkspaceValues,
    pub git: GitValues,
    pub now: u64,
}

impl Widget for ClaudeChangesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let palette = ColorConfig::default();
        let own = runs_width(&top_runs(&self.workspace, self.now, &palette));
        let sibling = git::content_width(&self.git, &palette);
        Size2 {
            w: own.max(sibling),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let top = top_runs(&self.workspace, self.now, ctx.palette);
        paint_runs(canvas, 0, &top);
    }
}

/// `scanline.cwd`: the project path with the activity subdir, as a
/// standalone 1-row widget.
///
/// **No coupling**: this is now the flex-grow col3 identity pair with
/// `GitBranchWidget` (see this module's doc) — same as before the shuffle,
/// this primitive was never cross-coupled either way.
pub struct CwdWidget {
    pub workspace: WorkspaceValues,
}

impl Widget for CwdWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        // Unchanged by the width-aware full-path paint below (operator
        // decision 2026-09-02): measure always sizes to the elided form, so
        // layout solving is unaffected — only paint picks the un-elided form
        // when the SOLVED width has room for it. See `paint` below.
        let palette = ColorConfig::default();
        let bottom = bottom_runs(&self.workspace, &palette);
        Size2 {
            w: runs_width(&bottom),
            h: 1,
        }
    }

    /// Full (un-elided) path when the solved canvas has room for it, else
    /// the elided form (pre-2026-09-02 behaviour) — operator decision
    /// 2026-09-02. `measure` above is untouched, so this never changes what
    /// the flexbox solve gives `#cwd`; it only changes what gets painted
    /// into whatever width the solve produced (typically wider than the
    /// elided form's own min-content width, since `#cwd` is `flex-grow: 1`
    /// in the default stylesheet).
    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let width = canvas.width();
        let fits = full_line(&self.workspace).chars().count() <= width;
        let bottom = if fits {
            bottom_runs_full(&self.workspace, ctx.palette)
        } else {
            bottom_runs(&self.workspace, ctx.palette)
        };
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

/// `scanline.claude_changes`'s own content width — what
/// [`ClaudeChangesWidget`] would paint, independent of its col4 sibling.
/// Exposed for [`git::GitChangesWidget`]'s half of the cross-widget coupling
/// (see this module's doc): it needs to know this widget's width without
/// constructing one. `now` only ever selects a spinner glyph — all four are
/// one cell wide — so it never actually changes this width, but it's
/// threaded through anyway rather than assumed, in case that stops being
/// true.
pub(crate) fn content_width(workspace: &WorkspaceValues, now: u64, palette: &ColorConfig) -> usize {
    runs_width(&top_runs(workspace, now, palette))
}

fn paint_runs(canvas: &mut Canvas, y: usize, runs: &[Run]) {
    let mut x = 0;
    for (text, style) in runs {
        x += canvas.put_str(x, y, text, *style);
    }
}

/// Ported from the legacy `render_workspace_top`; the spinner frame
/// uses `now % 4` instead of reading the clock.
///
/// **Glyph-aligned stats column** (2026-09-03, operator decision): whenever
/// this row has anything to show, it now leads with a 2-cell pencil prefix
/// (U+270E, plain foreground — width-1, verified with `UnicodeWidthChar`, so
/// no ambiguous-width fallback is needed) so its `+N -N` numbers start at
/// the same column as `git.rs`'s `top_runs` dot/branch-glyph prefixes in the
/// paired col4 stats row. An idle row (nothing to show at all) stays
/// entirely blank — the pencil is a content prefix, not a permanent mode
/// indicator like the dirty dot in that sibling function.
fn top_runs(w: &WorkspaceValues, now: u64, palette: &ColorConfig) -> Vec<Run> {
    let mut content: Vec<Run> = Vec::new();

    if w.lines_added > 0 || w.lines_removed > 0 {
        content.push((format!("+{}", w.lines_added), style_fg(palette.green)));
        content.push((" ".to_string(), CellStyle::default()));
        content.push((format!("-{}", w.lines_removed), style_fg(palette.red)));
    }

    if let Some(tool) = &w.active_tool {
        if !content.is_empty() {
            content.push((" ".to_string(), CellStyle::default()));
        }
        let spinner = SPINNER_CHARS[(now % 4) as usize];
        content.push((format!("{spinner} {tool}"), style_fg(palette.blue)));
    }

    if w.running_agents > 0 {
        if !content.is_empty() {
            content.push((" ".to_string(), CellStyle::default()));
        }
        content.push((
            format!("\u{23f3}{}", w.running_agents),
            CellStyle::default(),
        ));
    }

    if content.is_empty() {
        return content;
    }

    let mut runs: Vec<Run> = vec![("\u{270e} ".to_string(), CellStyle::default())];
    runs.append(&mut content);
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

/// The subdir portion's style: cyan when the activity is inside a linked
/// worktree (matching the worktree indicator in the git widget), the
/// project's own color otherwise — either way FADED (`dim`) relative to the
/// project portion, which stays full-strength (operator decision
/// 2026-09-02). The worktree path segment itself is elided, so
/// `project/.worktrees/tree/subdir` reads as `project/subdir`.
fn subdir_style(w: &WorkspaceValues, palette: &ColorConfig) -> CellStyle {
    let fg = if w.in_worktree {
        palette.cyan
    } else {
        palette.dir
    };
    CellStyle {
        fg: Some(fg),
        dim: true,
        ..Default::default()
    }
}

/// Ported from the legacy `render_workspace_bottom` (elided subdir form —
/// see [`bottom_runs_full`] for the un-elided sibling [`CwdWidget::paint`]
/// picks between).
fn bottom_runs(w: &WorkspaceValues, palette: &ColorConfig) -> Vec<Run> {
    let mut runs: Vec<Run> = vec![(w.path.clone(), style_fg(palette.dir))];
    if !w.subdir.is_empty() {
        runs.push((
            format!("/{}", shorten_subdir(&w.subdir)),
            subdir_style(w, palette),
        ));
    }
    runs
}

/// Un-elided companion to [`bottom_runs`]: `path_full` plus the whole
/// (un-shortened) `subdir`, same per-part styling. See [`CwdWidget::paint`].
fn bottom_runs_full(w: &WorkspaceValues, palette: &ColorConfig) -> Vec<Run> {
    let mut runs: Vec<Run> = vec![(w.path_full.clone(), style_fg(palette.dir))];
    if !w.subdir.is_empty() {
        runs.push((format!("/{}", w.subdir), subdir_style(w, palette)));
    }
    runs
}

/// The plain-text (unstyled) concatenation of the un-elided path form —
/// what [`CwdWidget::paint`] measures against the solved canvas width to
/// decide whether the full form fits. Char count, not [`visible_width`]: a
/// generated `scanline.cwd` default (`src/templates/cwd.jinja`) makes this
/// same fits/doesn't-fit call in a MiniJinja expression, whose `length`
/// filter is a char count — matching that exactly is what keeps the
/// generated default cell-for-cell identical to this native (see
/// `materialise`'s module doc). Real difference only for a path containing
/// a wide character (CJK, emoji, ...), same residual assumption
/// `widgets::context::paint_model_quota_bar`'s doc already accepts for the
/// model name field.
fn full_line(w: &WorkspaceValues) -> String {
    if w.subdir.is_empty() {
        w.path_full.clone()
    } else {
        format!("{}/{}", w.path_full, w.subdir)
    }
}
