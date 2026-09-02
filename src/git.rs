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
    /// Branch-vs-default-branch delta — see [`crate::values::GitValues::delta_added`].
    pub delta_added: u64,
    /// See [`Self::delta_added`].
    pub delta_removed: u64,
}

/// Returns git info, trying beachcomber first, falling back to `git status`.
///
/// The branch-vs-default delta (comb-model-correction plan Task 3) is always
/// computed locally — never through comb, which has no equivalent field —
/// and only when the working tree is otherwise clean (not dirty, no
/// unstaged diff lines): that is the only state `GitChangesWidget` ever
/// shows it in, so a dirty tree never pays the extra `git merge-base`/`git
/// diff` subprocess cost.
pub fn get_git_info(cwd: &str) -> GitInfo {
    let mut info = if let Some(info) = try_comb(cwd) {
        debug_log!("git: comb hit — branch={:?}", info.branch);
        info
    } else {
        debug_log!("git: comb miss, falling back to subprocess");
        get_git_info_subprocess(cwd)
    };
    if !info.dirty && info.lines_added == 0 && info.lines_removed == 0 {
        let (added, removed) = branch_delta(cwd);
        info.delta_added = added;
        info.delta_removed = removed;
    }
    info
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

/// Resolves the default branch's ref for `cwd`: `origin/HEAD`, then `main`,
/// then `master` — the first that exists. `None` when none do (or `cwd`
/// isn't a git repo at all). Mirrors the gitstats generated provider's shell
/// script (`materialise::GITSTATS_SCRIPT`) — kept in lockstep by hand, since
/// there is no shared implementation between a Rust binary and a POSIX
/// shell one-liner.
fn default_branch_ref(cwd: &str) -> Option<&'static str> {
    const CANDIDATES: [(&str, &str); 3] = [
        ("refs/remotes/origin/HEAD", "origin/HEAD"),
        ("refs/heads/main", "main"),
        ("refs/heads/master", "master"),
    ];
    for (verify_ref, rev) in CANDIDATES {
        let exists = git_cmd(cwd)
            .args(["rev-parse", "--verify", "-q", verify_ref])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if exists {
            return Some(rev);
        }
    }
    None
}

/// Lines added/removed on the current branch since it diverged from the
/// default branch (`merge-base(default, HEAD)..HEAD`) — see
/// [`crate::values::GitValues::delta_added`]. `(0, 0)` when there is no
/// default branch, no merge base, or any step fails.
pub fn branch_delta(cwd: &str) -> (u64, u64) {
    let Some(default_ref) = default_branch_ref(cwd) else {
        return (0, 0);
    };
    let Ok(mb_output) = git_cmd(cwd)
        .args(["merge-base", default_ref, "HEAD"])
        .output()
    else {
        return (0, 0);
    };
    if !mb_output.status.success() {
        return (0, 0);
    }
    let merge_base = String::from_utf8_lossy(&mb_output.stdout)
        .trim()
        .to_string();
    if merge_base.is_empty() {
        return (0, 0);
    }

    let range = format!("{merge_base}..HEAD");
    let Ok(diff_output) = git_cmd(cwd).args(["diff", "--numstat", &range]).output() else {
        return (0, 0);
    };
    if !diff_output.status.success() {
        return (0, 0);
    }
    parse_numstat_totals(&String::from_utf8_lossy(&diff_output.stdout))
}

/// Sums `git diff --numstat`'s `<added>\t<removed>\t<path>` lines. A binary
/// file's `-` placeholder parses as `0`, same as `parse_int().unwrap_or(0)`
/// everywhere else in this module.
fn parse_numstat_totals(output: &str) -> (u64, u64) {
    let mut added = 0u64;
    let mut removed = 0u64;
    for line in output.lines() {
        let mut parts = line.splitn(3, '\t');
        if let (Some(a), Some(r)) = (parts.next(), parts.next()) {
            added += a.parse::<u64>().unwrap_or(0);
            removed += r.parse::<u64>().unwrap_or(0);
        }
    }
    (added, removed)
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
                delta_added: 0,
                delta_removed: 0,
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
    let path = content
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))?
        .trim();
    let mut parts = path.split('/').rev();
    let name = parts.next()?;
    if parts.next()? == "worktrees" && !name.is_empty() {
        Some(name.to_string())
    } else {
        None
    }
}

/// Where the agent's file activity actually is, resolved against `cwd`'s
/// repo family. Lets git status/branch/worktree come from the place work is
/// happening rather than the (often stale) session cwd.
#[derive(Debug, PartialEq)]
pub struct ActivityLocus {
    /// Repo or worktree root to run git queries in.
    pub root: String,
    /// Activity dir relative to `root` ("" when at root).
    pub subdir: String,
    /// True when `root` is a linked worktree (`.git` is a gitdir file).
    pub in_worktree: bool,
    /// Main-repo root of the family — the "project" for path display.
    pub project_root: String,
}

/// Walks up from `dir` to the nearest directory containing `.git`
/// (dir or gitdir file).
fn find_repo_root(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut cur = dir;
    loop {
        if cur.join(".git").exists() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// Extracts the main-repo root from a linked worktree's gitdir file contents
/// (`gitdir: <main>/.git/worktrees/<name>` → `<main>`).
pub fn main_repo_from_gitdir(content: &str) -> Option<String> {
    let path = content
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))?
        .trim();
    let (main, _) = path.split_once("/.git/worktrees/")?;
    if main.is_empty() {
        None
    } else {
        Some(main.to_string())
    }
}

/// Main-repo root for a repo/worktree root: the gitdir target's repo for a
/// linked worktree, the root itself otherwise.
fn family_root(root: &std::path::Path) -> std::path::PathBuf {
    let dotgit = root.join(".git");
    if dotgit.is_file()
        && let Ok(content) = std::fs::read_to_string(&dotgit)
        && let Some(main) = main_repo_from_gitdir(&content)
    {
        return std::path::PathBuf::from(main);
    }
    root.to_path_buf()
}

/// Resolves the activity locus for `touched_file` (last file the agent
/// edited) against the session `cwd`. Returns `None` — meaning "fall back to
/// cwd behavior" — when the touched file's dir no longer exists, either side
/// isn't a git repo, or the two belong to different repo families.
pub fn resolve_activity_locus(cwd: &str, touched_file: &str) -> Option<ActivityLocus> {
    let locus_dir = std::path::Path::new(touched_file).parent()?;
    if !locus_dir.is_dir() {
        return None;
    }
    let locus_root = find_repo_root(locus_dir)?;
    let cwd_root = find_repo_root(std::path::Path::new(cwd))?;

    let locus_family = family_root(&locus_root);
    let cwd_family = family_root(&cwd_root);
    let canon = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if canon(&locus_family) != canon(&cwd_family) {
        debug_log!(
            "git/locus: family mismatch {:?} vs {:?}",
            locus_family,
            cwd_family
        );
        return None;
    }

    let subdir = locus_dir
        .strip_prefix(&locus_root)
        .ok()?
        .to_string_lossy()
        .into_owned();
    Some(ActivityLocus {
        root: locus_root.to_string_lossy().into_owned(),
        subdir,
        in_worktree: locus_root.join(".git").is_file(),
        project_root: cwd_family.to_string_lossy().into_owned(),
    })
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
