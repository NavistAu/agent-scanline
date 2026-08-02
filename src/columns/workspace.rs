use std::time::{SystemTime, UNIX_EPOCH};

use crate::color::{fg_rgb, reset};
use crate::config::ColorConfig;

const SPINNER_CHARS: [char; 4] = ['◐', '◓', '◑', '◒'];

/// Shorten a path for display.
pub fn shorten_path(path: &str, home: &str) -> String {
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

    let (root, tail) = if replaced.starts_with('/') {
        ("/", replaced.trim_start_matches('/'))
    } else if replaced.starts_with('~') {
        (
            "~",
            replaced.trim_start_matches('~').trim_start_matches('/'),
        )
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

pub fn render_workspace_top(
    lines_added: u64,
    lines_removed: u64,
    active_tool: Option<&str>,
    running_agents: usize,
    colors: &ColorConfig,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if lines_added > 0 || lines_removed > 0 {
        parts.push(format!(
            "{}+{}{}",
            fg_rgb(colors.green),
            lines_added,
            reset()
        ));
        parts.push(format!(
            "{}-{}{}",
            fg_rgb(colors.red),
            lines_removed,
            reset()
        ));
    }

    if let Some(tool) = active_tool {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let spinner = SPINNER_CHARS[(secs % 4) as usize];
        parts.push(format!(
            "{}{} {}{}",
            fg_rgb(colors.blue),
            spinner,
            tool,
            reset()
        ));
    }

    if running_agents > 0 {
        parts.push(format!("\u{23f3}{}", running_agents));
    }

    parts.join(" ")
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

/// Bottom line: `project/subdir` where `subdir` is where the agent is
/// actually working, relative to the repo/worktree root. When the activity is
/// inside a linked worktree the subdir is drawn in cyan (matching the
/// worktree indicator in the git column) — the worktree path segment itself
/// is elided, so `project/.worktrees/tree/subdir` reads as `project/subdir`.
pub fn render_workspace_bottom(
    short_dir: &str,
    subdir: Option<&str>,
    subdir_in_worktree: bool,
    colors: &ColorConfig,
) -> String {
    let mut out = format!("{}{}{}", fg_rgb(colors.dir), short_dir, reset());
    if let Some(sub) = subdir.filter(|s| !s.is_empty()) {
        let color = if subdir_in_worktree {
            colors.cyan
        } else {
            colors.dir
        };
        out.push_str(&format!(
            "{}/{}{}",
            fg_rgb(color),
            shorten_subdir(sub),
            reset()
        ));
    }
    out
}
