//! `scanline.dirty_subdirs`: lights up when any child git repository under
//! the active workspace root has uncommitted changes (staged, unstaged, or
//! untracked), and stays completely blank (0-width) when all child repos are
//! clean or none exist.

use crate::color::visible_width;
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellStyle};
use crate::values::{DirtySubdirsValues, GitValues};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

type Run = (String, CellStyle);

/// `scanline.dirty_subdirs`: compact warning indicator for dirty child git
/// repositories beneath the active cwd.
pub struct DirtySubdirsWidget {
    pub dirty_subdirs: DirtySubdirsValues,
    pub git: GitValues,
}

impl DirtySubdirsWidget {
    fn has_branch(&self) -> bool {
        self.git
            .branch
            .as_deref()
            .is_some_and(|b| !b.is_empty())
            || self
                .git
                .worktree
                .as_deref()
                .is_some_and(|w| !w.is_empty())
    }
}

impl Widget for DirtySubdirsWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        if self.dirty_subdirs.count == 0 {
            return Size2 { w: 0, h: 1 };
        }
        let palette = ColorConfig::default();
        let runs = dirty_runs(&self.dirty_subdirs, self.has_branch(), usize::MAX, &palette);
        Size2 {
            w: runs_width(&runs),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        if self.dirty_subdirs.count == 0 {
            return;
        }
        let runs = dirty_runs(
            &self.dirty_subdirs,
            self.has_branch(),
            canvas.width(),
            ctx.palette,
        );
        let mut x = 0;
        for (text, style) in &runs {
            x += canvas.put_str(x, 0, text, *style);
        }
    }
}

fn runs_width(runs: &[Run]) -> usize {
    runs.iter().map(|(s, _)| visible_width(s)).sum()
}

fn dirty_runs(
    ds: &DirtySubdirsValues,
    has_branch: bool,
    width: usize,
    palette: &ColorConfig,
) -> Vec<Run> {
    if ds.count == 0 {
        return Vec::new();
    }

    let prefix = if has_branch { "  " } else { "" };
    let first = ds.names.first().map(String::as_str).unwrap_or("");
    let full = if !first.is_empty() {
        if ds.count == 1 {
            first.to_string()
        } else {
            format!("{first} +{}", ds.count - 1)
        }
    } else {
        format!("{} dirty", ds.count)
    };
    let compact = format!("{} dirty", ds.count);
    let minimal = ds.count.to_string();

    let base_w = visible_width(prefix) + 2; // "● " is 2 cells
    let label = if base_w + visible_width(&full) <= width {
        full
    } else if base_w + visible_width(&compact) <= width {
        compact
    } else {
        minimal
    };

    let mut runs: Vec<Run> = Vec::new();
    if !prefix.is_empty() {
        runs.push((prefix.to_string(), CellStyle::default()));
    }
    runs.push((
        "\u{25cf} ".to_string(),
        CellStyle {
            fg: Some(palette.orange),
            bold: true,
            ..Default::default()
        },
    ));
    runs.push((
        label,
        CellStyle {
            fg: Some(palette.yellow),
            ..Default::default()
        },
    ));
    runs
}
