use std::time::{SystemTime, UNIX_EPOCH};

use crate::color::{dim, fg_rgb, reset, Rgb};
use crate::git::GitInfo;

// Colors
const GREEN: Rgb = Rgb(0x98, 0xc3, 0x79);
const RED: Rgb = Rgb(0xe0, 0x6c, 0x75);
const YELLOW: Rgb = Rgb(0xe5, 0xc0, 0x7b);
const BLUE: Rgb = Rgb(0x61, 0xaf, 0xef);
const PURPLE: Rgb = Rgb(0xc6, 0x78, 0xdd);

const SPINNER_CHARS: [char; 4] = ['◐', '◓', '◑', '◒'];

/// Replace the home directory prefix with `~`, and if the resulting path has
/// more than 3 components, abbreviate to `<root>/…/<last two components>`.
pub fn shorten_path(path: &str, home: &str) -> String {
    // Replace home prefix with ~
    let replaced = if !home.is_empty() && path.starts_with(home) {
        let rest = &path[home.len()..];
        if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~{rest}")
        }
    } else {
        path.to_string()
    };

    // Split into components, stripping leading separator
    let (root, tail) = if replaced.starts_with('/') {
        ("/", replaced.trim_start_matches('/'))
    } else if replaced.starts_with('~') {
        ("~", replaced.trim_start_matches('~').trim_start_matches('/'))
    } else {
        ("", replaced.as_str())
    };

    let parts: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();

    let sep = if root.ends_with('/') { "" } else { "/" };

    if parts.len() <= 2 {
        if parts.is_empty() {
            root.to_string()
        } else {
            format!("{root}{sep}{}", parts.join("/"))
        }
    } else {
        let last_two = &parts[parts.len() - 2..];
        format!("{root}{sep}\u{2026}/{}", last_two.join("/"))
    }
}

/// Renders the top line of the workspace column.
///
/// Contains:
/// - Green `+N` / red `-N` for lines added/removed
/// - Yellow `●` if git is dirty
/// - Blue spinner + tool name if an active tool is present
/// - `⏳N` for running agents if > 0
pub fn render_workspace_top(
    lines_added: u64,
    lines_removed: u64,
    git_dirty: bool,
    active_tool: Option<&str>,
    running_agents: usize,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    // Lines added / removed
    if lines_added > 0 || lines_removed > 0 {
        parts.push(format!(
            "{}+{}{}",
            fg_rgb(GREEN),
            lines_added,
            reset()
        ));
        parts.push(format!(
            "{}-{}{}",
            fg_rgb(RED),
            lines_removed,
            reset()
        ));
    }

    // Dirty indicator
    if git_dirty {
        parts.push(format!("{}●{}", fg_rgb(YELLOW), reset()));
    }

    // Active tool spinner
    if let Some(tool) = active_tool {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let spinner = SPINNER_CHARS[(secs % 4) as usize];
        parts.push(format!("{}{} {}{}", fg_rgb(BLUE), spinner, tool, reset()));
    }

    // Running agents
    if running_agents > 0 {
        parts.push(format!("\u{23f3}{}", running_agents));
    }

    parts.join(" ")
}

/// Renders the bottom line of the workspace column.
///
/// Contains:
/// - Directory with folder icon (dim)
/// - Git branch name (purple, powerline branch symbol U+E0A0)
/// - Ahead/behind indicators
/// - Worktree indicator if `worktree_branch` is Some
pub fn render_workspace_bottom(
    short_dir: &str,
    git: &GitInfo,
    worktree_branch: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    // Directory with folder icon
    parts.push(format!("{}\u{1f4c1} {}{}", dim(), short_dir, reset()));

    // Branch info
    if let Some(branch) = &git.branch {
        // U+E0A0 is the powerline branch symbol
        parts.push(format!(
            "{}\u{e0a0} {}{}",
            fg_rgb(PURPLE),
            branch,
            reset()
        ));

        // Ahead/behind
        if git.ahead > 0 {
            parts.push(format!("+{}\u{2191}", git.ahead));
        }
        if git.behind > 0 {
            parts.push(format!("-{}\u{2193}", git.behind));
        }
    }

    // Worktree indicator
    if worktree_branch.is_some() {
        parts.push(format!("\u{2325}wt"));
    }

    parts.join(" ")
}
