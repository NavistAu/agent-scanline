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

/// Bottom line: branch + ahead/behind + worktree indicator.
///
/// The char between the branch glyph and the branch name is a reserved icon
/// slot: a cyan `⌥` when in a worktree, a plain space otherwise, so the
/// branch text never shifts. When the worktree name is a substring of the
/// branch, that part of the branch is recoloured cyan instead of repeating
/// the name; otherwise the name is appended in cyan.
pub fn render_git_bottom(git: &GitInfo, worktree: Option<&str>, colors: &ColorConfig) -> String {
    let worktree = worktree.filter(|n| !n.is_empty());
    let mut parts: Vec<String> = Vec::new();

    let icon = match worktree {
        Some(_) => format!("{}\u{2325}{}", fg_rgb(colors.cyan), reset()),
        None => " ".to_string(),
    };

    if let Some(branch) = &git.branch {
        let branch_txt = match worktree.and_then(|n| branch.find(n).map(|i| (n, i))) {
            Some((name, idx)) => format!(
                "{}{}{}{}{}{}{}",
                fg_rgb(colors.purple),
                &branch[..idx],
                fg_rgb(colors.cyan),
                name,
                fg_rgb(colors.purple),
                &branch[idx + name.len()..],
                reset()
            ),
            None => format!("{}{}{}", fg_rgb(colors.purple), branch, reset()),
        };
        parts.push(format!(
            "{}\u{e0a0}{}{}{}",
            fg_rgb(colors.purple),
            reset(),
            icon,
            branch_txt
        ));

        if git.ahead > 0 {
            parts.push(format!("+{}\u{2191}", git.ahead));
        }
        if git.behind > 0 {
            parts.push(format!("-{}\u{2193}", git.behind));
        }

        if let Some(name) = worktree
            && !branch.contains(name)
        {
            parts.push(format!("{}{}{}", fg_rgb(colors.cyan), name, reset()));
        }
    } else if let Some(name) = worktree {
        parts.push(format!(
            "{}\u{2325}{}{}",
            fg_rgb(colors.cyan),
            name,
            reset()
        ));
    }

    parts.join(" ")
}
