//! Fast, bounded scanner for child git repositories with uncommitted changes.
//!
//! Scans subdirectories of the active workspace root (depth `1..=max_depth`,
//! never the root itself — the root is already covered by the normal git
//! widget) and reports any child repo whose working tree has staged, unstaged,
//! or untracked files.
//!
//! In normal operation the beachcomber (`comb`) daemon runs the matching
//! `[daemon.providers.gitstats.sources.dirty_subdirs]` Source in the
//! background on a 20s poll. When `comb` is unavailable or has not populated
//! the key yet, [`get_dirty_subdirs_fallback`] runs this Rust scanner with a
//! tight wall-time budget and caches the result under XDG cache for 20s so
//! repeated renders stay fast.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::cache;
use crate::debug_log;
use crate::sources::cache_path;
use crate::values::DirtySubdirsValues;

/// Default maximum directory depth below the workspace root (depth 1 = direct
/// child, depth 3 = `root/a/b/c`, e.g. `~/ws/agent/plugins/29c` from `~/ws`).
pub const DEFAULT_MAX_DEPTH: usize = 3;

/// Maximum number of child git repositories checked in a single scan.
pub const DEFAULT_MAX_REPOS: usize = 64;

/// Wall-time budget for a full scan.
pub const DEFAULT_TIME_BUDGET: Duration = Duration::from_millis(1500);

/// Tighter wall-time budget for the synchronous native fallback when `comb` is
/// absent.
pub const FALLBACK_TIME_BUDGET: Duration = Duration::from_millis(150);

/// Cache TTL (seconds) for the native fallback's XDG cache entry.
pub const FALLBACK_CACHE_TTL_SECS: u64 = 20;

/// Directory names never descended into while searching for child git repos.
pub const SKIP_DIRS: &[&str] = &[
    ".git",
    ".worktrees",
    "node_modules",
    "target",
    "_archive",
    ".venv",
    "dist",
    "build",
];

/// Bounds for [`scan_dirty_subdirs`].
#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    pub max_depth: usize,
    pub max_repos: usize,
    pub time_budget: Duration,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_repos: DEFAULT_MAX_REPOS,
            time_budget: DEFAULT_TIME_BUDGET,
        }
    }
}

impl ScanOptions {
    /// Tighter bounds for synchronous fallback when `comb` is absent.
    pub fn fallback() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_repos: DEFAULT_MAX_REPOS,
            time_budget: FALLBACK_TIME_BUDGET,
        }
    }
}

/// Scans child directories of `root` (never `root` itself) up to
/// `opts.max_depth` for git repositories with uncommitted changes.
///
/// Breadth-first so shallower repos are always checked before deeper ones if
/// `opts.max_repos` or `opts.time_budget` is reached. Never follows symlinks,
/// skips [`SKIP_DIRS`], and stops descending once a directory contains `.git`.
pub fn scan_dirty_subdirs(root: &Path, opts: ScanOptions) -> DirtySubdirsValues {
    if opts.max_depth == 0 || opts.max_repos == 0 || !root.is_dir() {
        return DirtySubdirsValues::default();
    }

    let deadline = Instant::now() + opts.time_budget;
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0));

    let mut repos_checked = 0usize;
    let mut dirty_names: Vec<String> = Vec::new();

    while let Some((dir, depth)) = queue.pop_front() {
        if Instant::now() >= deadline || repos_checked >= opts.max_repos {
            debug_log!(
                "dirty_subdirs: scan budget reached (checked={repos_checked}, dirty={})",
                dirty_names.len()
            );
            break;
        }

        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };

        // Sort sibling directory entries for deterministic traversal when the
        // repo cap or time budget cuts the walk short.
        let mut children: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            // `file_type()` does not follow symlinks; skip symlinks and non-dirs.
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            children.push((name, entry.path()));
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));

        let next_depth = depth + 1;
        for (name, path) in children {
            if Instant::now() >= deadline || repos_checked >= opts.max_repos {
                break;
            }

            // `.git` can be either a directory (normal repo) or a file (linked
            // worktree / submodule). `symlink_metadata` checks presence without
            // following broken symlinks.
            if fs::symlink_metadata(path.join(".git")).is_ok() {
                repos_checked += 1;
                if is_repo_dirty(&path) {
                    dirty_names.push(name);
                }
                // Do not descend into a git repository's subdirectories.
                continue;
            }

            if next_depth < opts.max_depth {
                queue.push_back((path, next_depth));
            }
        }
    }

    dirty_names.sort();
    DirtySubdirsValues {
        count: dirty_names.len(),
        names: dirty_names,
    }
}

/// Checks whether the git repository at `repo_dir` has any uncommitted changes
/// (staged, unstaged, or untracked files).
fn is_repo_dirty(repo_dir: &Path) -> bool {
    Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "true")
        .env("SSH_ASKPASS", "true")
        .env("GCM_INTERACTIVE", "Never")
        .current_dir(repo_dir)
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

/// Native fallback when `comb` is unavailable or has not populated
/// `gitstats.dirty_subdirs`: reads a per-root XDG cache entry (20s TTL), or
/// runs a tightly bounded scan and caches the result.
pub fn get_dirty_subdirs_fallback(root: &str) -> DirtySubdirsValues {
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return DirtySubdirsValues::default();
    }

    let cache_key = format!("dirty-subdirs-{:016x}.json", fnv1a_64(root.as_bytes()));
    if let Some(path) = cache_path(&cache_key)
        && let Some(entry) = cache::read_cache(&path)
        && !cache::is_stale(&entry)
        && let Ok(parsed) = serde_json::from_value::<DirtySubdirsValues>(entry.data)
    {
        return parsed;
    }

    let result = scan_dirty_subdirs(root_path, ScanOptions::fallback());

    if let Some(path) = cache_path(&cache_key)
        && let Ok(data) = serde_json::to_value(&result)
    {
        let entry = cache::CacheEntry {
            fetched_at: cache::now_secs(),
            ttl_secs: FALLBACK_CACHE_TTL_SECS,
            data,
        };
        let _ = cache::write_cache_atomic(&path, &entry);
    }

    result
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
