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
    /// The branch's resolved parent — see
    /// [`crate::values::GitValues::branch_parent`]. `None` when comb has no
    /// `lineage` data and the native mirror below couldn't resolve one
    /// either (detached HEAD, no branch, no reflog fork-source and no
    /// default branch).
    pub branch_parent: Option<String>,
    /// Lines added on HEAD since it diverged from `branch_parent` — see
    /// [`crate::values::GitValues::lines_added_parent`].
    pub lines_added_parent: u64,
    /// See [`Self::lines_added_parent`].
    pub lines_removed_parent: u64,
}

/// Returns git info, trying beachcomber first, falling back to `git status`.
///
/// The parent branch NAME (comb-model-correction plan Task 3; parent-based
/// per the 2026-09-03 glyph-alignment revision) is resolved whenever comb
/// didn't already supply one — regardless of workdir dirtiness, since
/// `GitBranchWidget`'s parenthetical shows it unconditionally. The line
/// counts against that parent are only computed when the working tree is
/// otherwise clean (not dirty, no unstaged diff lines) — that is the only
/// state `GitChangesWidget` ever shows them in, so a dirty tree never pays
/// the extra `git merge-base`/`git diff` subprocess cost for them.
pub fn get_git_info(cwd: &str) -> GitInfo {
    let mut info = if let Some(info) = try_comb(cwd) {
        debug_log!("git: comb hit — branch={:?}", info.branch);
        info
    } else {
        debug_log!("git: comb miss, falling back to subprocess");
        get_git_info_subprocess(cwd)
    };
    if info.branch_parent.is_none()
        && let Some(branch) = info.branch.as_deref().filter(|b| !b.is_empty())
        && let Some((name, rev)) = resolve_branch_parent(cwd, branch)
    {
        info.branch_parent = Some(name);
        if !info.dirty && info.lines_added == 0 && info.lines_removed == 0 {
            let (added, removed) = lines_since(cwd, &rev);
            info.lines_added_parent = added;
            info.lines_removed_parent = removed;
        }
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

/// Whether `refs/heads/<branch>` resolves locally. Mirrors beachcomber's
/// `local_branch_exists` (`beachcomber/src/provider/git.rs`).
fn local_branch_exists(cwd: &str, branch: &str) -> bool {
    git_cmd(cwd)
        .args([
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// The repository's default branch as (display name, revision to compare
/// against). Mirrors beachcomber's `detect_default_branch`
/// (`beachcomber/src/provider/git.rs`): prefers the local `origin/HEAD`
/// symref — giving both the resolved branch NAME and `origin/<name>` as the
/// comparison rev, so a checkout sitting ON the default branch still
/// measures its unpushed work — else the first of `main`/`master` that
/// exists locally (name and rev the same). One deliberate substitution:
/// beachcomber reads `<commondir>/refs/remotes/origin/HEAD` directly (it's a
/// daemon, avoiding subprocess spawns matters); this asks git for the same
/// symref instead (`git symbolic-ref`), since scanline already spawns a git
/// subprocess per fact anyway — same resolution, one way to get there.
fn default_branch(cwd: &str) -> Option<(String, String)> {
    let out = git_cmd(cwd)
        .args(["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"])
        .output()
        .ok()?;
    if out.status.success() {
        let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if let Some(name) = full.strip_prefix("origin/").filter(|n| !n.is_empty()) {
            return Some((name.to_string(), full));
        }
    }
    ["main", "master"]
        .into_iter()
        .find(|name| local_branch_exists(cwd, name))
        .map(|name| (name.to_string(), name.to_string()))
}

/// The branch a branch was forked from, per the oldest entry of its reflog.
/// Mirrors beachcomber's `read_reflog_parent`
/// (`beachcomber/src/provider/git.rs`) — kept in lockstep by hand, the same
/// as `detect_worktree_name`/`worktree_name_from_gitdir` mirrors comb's
/// gitdir-worktree parse (see that pair's docs): beachcomber is the source
/// of truth, this must be updated whenever that algorithm changes. One
/// deliberate substitution, for the same reason as [`default_branch`]'s:
/// beachcomber locates the common dir by parsing `.git`/`commondir` files
/// directly; this asks git (`git rev-parse --git-common-dir`) instead of
/// re-implementing that resolution a second time — same target directory,
/// reached via subprocess rather than a file walk.
fn read_reflog_parent(cwd: &str, branch: &str) -> Option<String> {
    // `branch` comes from HEAD verbatim; keep a malformed one from walking
    // out of the reflog directory. Git's own refname rules already forbid
    // these.
    if branch
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return None;
    }
    let common_dir = git_common_dir(cwd)?;
    let mut reflog = common_dir.join("logs").join("refs").join("heads");
    for component in branch.split('/') {
        reflog.push(component);
    }
    let contents = std::fs::read_to_string(&reflog).ok()?;

    // `<old> <new> <name> <email> <ts> <tz>\t<message>`
    let message = contents.lines().next()?.split_once('\t')?.1;
    let candidate = message.strip_prefix("branch: Created from ")?.trim();

    if candidate.is_empty() || candidate == "HEAD" || is_hex_oid(candidate) {
        return None;
    }
    Some(candidate.to_string())
}

fn is_hex_oid(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// `git rev-parse --git-common-dir`, resolved against `cwd` when relative
/// (the usual case). `None` outside a repo or on any subprocess failure.
fn git_common_dir(cwd: &str) -> Option<std::path::PathBuf> {
    let output = git_cmd(cwd)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let p = std::path::Path::new(&raw);
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::path::Path::new(cwd).join(p)
    })
}

/// (name, rev) of `branch`'s resolved parent. Mirrors beachcomber's
/// `GitLineage::execute` parent selection (`beachcomber/src/provider/git.rs`):
/// the reflog's recorded fork source when it still names a distinct,
/// existing local branch; otherwise the default branch.
fn resolve_branch_parent(cwd: &str, branch: &str) -> Option<(String, String)> {
    if let Some(p) =
        read_reflog_parent(cwd, branch).filter(|p| p != branch && local_branch_exists(cwd, p))
    {
        return Some((p.clone(), p));
    }
    default_branch(cwd)
}

/// Lines added/removed on HEAD since it diverged from `rev` — see
/// [`crate::values::GitValues::lines_added_parent`]. Mirrors beachcomber's
/// `lines_since`/`merge_base` (`beachcomber/src/provider/git.rs`):
/// fork-point first (`rev`'s own reflog, so it still finds the right point
/// after `rev` has been rebased), falling back to a plain `merge-base` when
/// the fork-point has nothing to say (pruned reflog, fresh clone). `(0, 0)`
/// when there is no merge base or any step fails.
fn lines_since(cwd: &str, rev: &str) -> (u64, u64) {
    let Some(point) = merge_base(cwd, rev) else {
        return (0, 0);
    };
    let range = format!("{point}..HEAD");
    let Ok(diff_output) = git_cmd(cwd).args(["diff", "--numstat", &range]).output() else {
        return (0, 0);
    };
    if !diff_output.status.success() {
        return (0, 0);
    }
    parse_numstat_totals(&String::from_utf8_lossy(&diff_output.stdout))
}

fn merge_base(cwd: &str, rev: &str) -> Option<String> {
    let fork_point = git_cmd(cwd)
        .args(["merge-base", "--fork-point", rev, "HEAD"])
        .output();
    if let Some(point) = first_line_if_success(fork_point) {
        return Some(point);
    }
    let plain = git_cmd(cwd).args(["merge-base", rev, "HEAD"]).output();
    first_line_if_success(plain)
}

fn first_line_if_success(output: Result<std::process::Output, std::io::Error>) -> Option<String> {
    let output = output.ok().filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

/// Test-facing convenience wrapper: resolves the current branch itself
/// (`git symbolic-ref --short -q HEAD`), then calls
/// [`resolve_branch_parent`] and [`lines_since`] — mirrors the shape of the
/// old `branch_delta(cwd)` this replaces, for tests that just want to point
/// it at a repo. Production code (`get_git_info`) calls
/// [`resolve_branch_parent`] directly, since it already knows the branch
/// from `GitInfo::branch`.
pub fn branch_parent(cwd: &str) -> (Option<String>, u64, u64) {
    let Ok(out) = git_cmd(cwd)
        .args(["symbolic-ref", "--short", "-q", "HEAD"])
        .output()
    else {
        return (None, 0, 0);
    };
    if !out.status.success() {
        return (None, 0, 0);
    }
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if branch.is_empty() {
        return (None, 0, 0);
    }
    let Some((name, rev)) = resolve_branch_parent(cwd, &branch) else {
        return (None, 0, 0);
    };
    let (added, removed) = lines_since(cwd, &rev);
    (Some(name), added, removed)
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
            // `branch_parent`/`lines_added_parent`/`lines_removed_parent`
            // come from comb's `lineage` source when present (a daemon build
            // that carries it, and it's had a chance to poll at least once);
            // absent on an older daemon or before the first poll, in which
            // case `get_git_info`'s caller falls back to the native mirror —
            // see that function's doc.
            let branch_parent = data
                .get_str("branch_parent")
                .map(String::from)
                .filter(|s| !s.is_empty());
            let (lines_added_parent, lines_removed_parent) = if branch_parent.is_some() {
                (
                    data.get_i64("lines_added_parent").unwrap_or(0) as u64,
                    data.get_i64("lines_removed_parent").unwrap_or(0) as u64,
                )
            } else {
                (0, 0)
            };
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
                branch_parent,
                lines_added_parent,
                lines_removed_parent,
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
