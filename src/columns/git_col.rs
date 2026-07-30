use crate::color::{fg_rgb, reset};
use crate::config::ColorConfig;
use crate::git::GitInfo;

/// Top line: diff stats from comb — `+lines/files -lines/files` + dirty dot.
pub fn render_git_top(git: &GitInfo, colors: &ColorConfig) -> String {
    if !git.dirty && git.lines_added == 0 && git.lines_removed == 0 {
        return String::new();
    }

    let mut parts: Vec<String> = Vec::new();

    if git.lines_added > 0 || git.lines_removed > 0 || git.files_changed > 0 {
        parts.push(format!(
            "{}+{}/{}{}",
            fg_rgb(colors.green),
            git.lines_added,
            git.files_changed,
            reset()
        ));
        parts.push(format!(
            "{}-{}/{}{}",
            fg_rgb(colors.red),
            git.lines_removed,
            git.files_changed,
            reset()
        ));
    }

    if git.dirty {
        parts.push(format!("{}●{}", fg_rgb(colors.yellow), reset()));
    }

    parts.join(" ")
}

/// Bottom line: branch + ahead/behind + worktree name.
pub fn render_git_bottom(
    git: &GitInfo,
    worktree: Option<&str>,
    colors: &ColorConfig,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(branch) = &git.branch {
        parts.push(format!(
            "{}\u{e0a0} {}{}",
            fg_rgb(colors.purple),
            branch,
            reset()
        ));

        if git.ahead > 0 {
            parts.push(format!("+{}\u{2191}", git.ahead));
        }
        if git.behind > 0 {
            parts.push(format!("-{}\u{2193}", git.behind));
        }
    }

    if let Some(name) = worktree {
        parts.push(format!(
            "{}\u{2325}{}{}",
            fg_rgb(colors.cyan),
            name,
            reset()
        ));
    }

    parts.join(" ")
}
