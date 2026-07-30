use crate::debug_log;
use libbeachcomber::{Client, ClientConfig, CombResult};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Default, PartialEq)]
pub struct GitInfo {
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub dirty: bool,
    pub modified: u32,
    pub added: u32,
    pub deleted: u32,
    pub untracked: u32,
    /// Total lines added in unstaged diff (from comb, 0 on subprocess fallback).
    pub lines_added: u64,
    /// Total lines removed in unstaged diff (from comb, 0 on subprocess fallback).
    pub lines_removed: u64,
    /// Total changed file count: staged + unstaged (from comb, 0 on subprocess fallback).
    pub files_changed: u32,
}

/// Returns git info, trying beachcomber first, falling back to `git status`.
pub fn get_git_info(cwd: &str) -> GitInfo {
    if let Some(info) = try_comb(cwd) {
        debug_log!("git: comb hit — branch={:?}", info.branch);
        return info;
    }
    debug_log!("git: comb miss, falling back to subprocess");
    get_git_info_subprocess(cwd)
}

/// Runs `git status --porcelain=v2 --branch` in `cwd` and returns parsed git state.
/// Returns a default (empty) `GitInfo` on any failure.
/// Builds a `git` command with defensive env vars for statusline-safe invocation:
/// - `GIT_OPTIONAL_LOCKS=0`: prevents `.git/index.lock` contention with concurrent user git ops.
/// - `GIT_TERMINAL_PROMPT=0`: never prompt on tty for credentials.
/// - `GIT_ASKPASS=true` / `SSH_ASKPASS=true`: suppress GUI credential prompts.
/// - `GCM_INTERACTIVE=Never`: disables interactive Git Credential Manager flows.
fn git_cmd(cwd: &str) -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "true")
        .env("SSH_ASKPASS", "true")
        .env("GCM_INTERACTIVE", "Never")
        .current_dir(cwd);
    cmd
}

fn get_git_info_subprocess(cwd: &str) -> GitInfo {
    let output = git_cmd(cwd)
        .args(["status", "--porcelain=v2", "--branch"])
        .output();

    match output {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            parse_porcelain_v2(&text)
        }
        _ => GitInfo::default(),
    }
}

// ─── beachcomber integration ─────────────────────────────────────────────────

/// Try to get git info from beachcomber via the client crate.
fn try_comb(cwd: &str) -> Option<GitInfo> {
    let abs_cwd = match std::path::Path::new(cwd).canonicalize() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(e) => {
            debug_log!("git/comb: canonicalize({cwd}) failed: {e}");
            return None;
        }
    };

    debug_log!("git/comb: querying path={abs_cwd}");

    let client = Client::with_config(ClientConfig {
        timeout: Duration::from_millis(50),
        auto_start: true,
    });

    match client.get("git", Some(&abs_cwd)) {
        Ok(CombResult::Hit {
            data,
            age_ms,
            stale,
        }) => {
            debug_log!("git/comb: hit age={age_ms}ms stale={stale}");
            let staged = data.get_i64("staged").unwrap_or(0) as u32;
            let unstaged = data.get_i64("unstaged").unwrap_or(0) as u32;
            Some(GitInfo {
                branch: data.get_str("branch").map(String::from),
                ahead: data.get_i64("ahead").unwrap_or(0) as u32,
                behind: data.get_i64("behind").unwrap_or(0) as u32,
                dirty: data.get_bool("dirty").unwrap_or(false),
                modified: unstaged,
                added: staged,
                deleted: 0,
                untracked: data.get_i64("untracked").unwrap_or(0) as u32,
                lines_added: data.get_i64("lines_added").unwrap_or(0) as u64,
                lines_removed: data.get_i64("lines_removed").unwrap_or(0) as u64,
                files_changed: (staged + unstaged) as u32,
            })
        }
        Ok(CombResult::Miss) => {
            debug_log!("git/comb: cache miss");
            None
        }
        Err(e) => {
            debug_log!("git/comb: error: {e}");
            None
        }
    }
}

/// Returns the linked-worktree name for `cwd`, or `None` in a main worktree.
///
/// Pure filesystem detection (no subprocess): walks up from `cwd` looking for
/// `.git`. In a linked worktree `.git` is a file containing
/// `gitdir: <main>/.git/worktrees/<name>`; the final path component is the
/// worktree name.
pub fn detect_worktree_name(cwd: &str) -> Option<String> {
    let mut dir = std::path::Path::new(cwd);
    loop {
        let dotgit = dir.join(".git");
        if dotgit.is_file() {
            let content = std::fs::read_to_string(&dotgit).ok()?;
            return worktree_name_from_gitdir(&content);
        }
        if dotgit.is_dir() {
            return None;
        }
        dir = dir.parent()?;
    }
}

/// Extracts the worktree name from the contents of a `.git` gitdir file.
pub fn worktree_name_from_gitdir(content: &str) -> Option<String> {
    let path = content.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let mut parts = path.split('/').rev();
    let name = parts.next()?;
    if parts.next()? == "worktrees" && !name.is_empty() {
        Some(name.to_string())
    } else {
        None
    }
}

/// Parses the output of `git status --porcelain=v2 --branch`.
pub fn parse_porcelain_v2(output: &str) -> GitInfo {
    let mut info = GitInfo::default();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            info.branch = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            // Format: "+N -M"
            let mut parts = rest.split_whitespace();
            if let (Some(ahead_str), Some(behind_str)) = (parts.next(), parts.next()) {
                if let Ok(a) = ahead_str.trim_start_matches('+').parse::<u32>() {
                    info.ahead = a;
                }
                if let Ok(b) = behind_str.trim_start_matches('-').parse::<u32>() {
                    info.behind = b;
                }
            }
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            // Changed tracked entry. XY status is in field index 1 (space-separated).
            // Format: "1 XY sub mH mI mW hH hI path"
            // The XY field is position 1 (0-indexed after split).
            if let Some(xy) = line.split_whitespace().nth(1) {
                let xy_bytes = xy.as_bytes();
                let x = xy_bytes.first().copied().unwrap_or(b'.');
                let y = xy_bytes.get(1).copied().unwrap_or(b'.');
                for status_byte in [x, y] {
                    match status_byte {
                        b'M' => info.modified += 1,
                        b'A' => info.added += 1,
                        b'D' => info.deleted += 1,
                        _ => {}
                    }
                }
            }
            info.dirty = true;
        } else if line.starts_with("? ") {
            info.untracked += 1;
            info.dirty = true;
        } else if line.starts_with("u ") {
            info.dirty = true;
        }
    }

    info
}
