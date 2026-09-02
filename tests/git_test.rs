use claude_scanline::git::{GitInfo, branch_parent, parse_porcelain_v2};

#[test]
fn parse_clean_repo() {
    let input = "\
# branch.oid abc123\n\
# branch.head main\n\
# branch.upstream origin/main\n\
# branch.ab +0 -0\n\
";
    let info = parse_porcelain_v2(input);
    assert_eq!(info.branch, Some("main".to_string()));
    assert_eq!(info.ahead, 0);
    assert_eq!(info.behind, 0);
    assert!(!info.dirty);
    assert_eq!(info.modified, 0);
    assert_eq!(info.added, 0);
    assert_eq!(info.deleted, 0);
    assert_eq!(info.untracked, 0);
}

#[test]
fn parse_dirty_repo() {
    let input = "\
# branch.oid abc123\n\
# branch.head main\n\
# branch.upstream origin/main\n\
# branch.ab +3 -1\n\
1 MM N... 100644 100644 100644 aaa bbb file1.txt\n\
1 .M N... 100644 100644 100644 ccc ddd file2.txt\n\
? untracked_file.txt\n\
";
    let info = parse_porcelain_v2(input);
    assert_eq!(info.branch, Some("main".to_string()));
    assert_eq!(info.ahead, 3);
    assert_eq!(info.behind, 1);
    assert!(info.dirty);
    // file1.txt: XY = MM → 2 modified counts
    // file2.txt: XY = .M → 1 modified count
    assert_eq!(info.modified, 3);
    assert_eq!(info.untracked, 1);
}

#[test]
fn parse_detached_head() {
    let input = "\
# branch.oid deadbeef\n\
# branch.head (detached)\n\
# branch.ab +0 -0\n\
";
    let info = parse_porcelain_v2(input);
    assert_eq!(info.branch, Some("(detached)".to_string()));
    assert_eq!(info.ahead, 0);
    assert_eq!(info.behind, 0);
    assert!(!info.dirty);
}

#[test]
fn parse_empty_output() {
    let info = parse_porcelain_v2("");
    assert_eq!(info, GitInfo::default());
    assert!(info.branch.is_none());
    assert_eq!(info.ahead, 0);
    assert_eq!(info.behind, 0);
    assert!(!info.dirty);
}

// ─── worktree detection ──────────────────────────────────────────────────────

use claude_scanline::git::{detect_worktree_name, worktree_name_from_gitdir};

#[test]
fn gitdir_linked_worktree() {
    let content = "gitdir: /home/u/repo/.git/worktrees/my-feature\n";
    assert_eq!(
        worktree_name_from_gitdir(content),
        Some("my-feature".to_string())
    );
}

#[test]
fn gitdir_not_a_worktree_path() {
    // e.g. a submodule gitdir pointer
    assert_eq!(
        worktree_name_from_gitdir("gitdir: /home/u/repo/.git/modules/sub\n"),
        None
    );
}

#[test]
fn gitdir_garbage_content() {
    assert_eq!(worktree_name_from_gitdir("not a gitdir file"), None);
    assert_eq!(worktree_name_from_gitdir(""), None);
}

#[test]
fn detect_main_worktree_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join(".git")).unwrap();
    let sub = tmp.path().join("src");
    std::fs::create_dir(&sub).unwrap();
    assert_eq!(detect_worktree_name(sub.to_str().unwrap()), None);
}

#[test]
fn detect_linked_worktree_walks_up() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join(".git"),
        "gitdir: /main/repo/.git/worktrees/fix-123\n",
    )
    .unwrap();
    let sub = tmp.path().join("src/columns");
    std::fs::create_dir_all(&sub).unwrap();
    assert_eq!(
        detect_worktree_name(sub.to_str().unwrap()),
        Some("fix-123".to_string())
    );
}

#[test]
fn detect_no_repo_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(detect_worktree_name(tmp.path().to_str().unwrap()), None);
}

// --- activity locus tests ---

use claude_scanline::git::{main_repo_from_gitdir, resolve_activity_locus};

/// Builds tmp/repo (main repo with src/) and tmp/repo/.worktrees/feat
/// (linked worktree with src/columns/), returning (tmp, repo_path).
fn locus_fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let wt = repo.join(".worktrees/feat");
    std::fs::create_dir_all(wt.join("src/columns")).unwrap();
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}/.git/worktrees/feat\n", repo.display()),
    )
    .unwrap();
    (tmp, repo)
}

#[test]
fn locus_same_repo_subdir() {
    let (_tmp, repo) = locus_fixture();
    let touched = repo.join("src/a.rs");
    let locus = resolve_activity_locus(repo.to_str().unwrap(), touched.to_str().unwrap()).unwrap();
    assert_eq!(locus.root, repo.to_str().unwrap());
    assert_eq!(locus.subdir, "src");
    assert!(!locus.in_worktree);
    assert_eq!(locus.project_root, repo.to_str().unwrap());
}

#[test]
fn locus_in_linked_worktree() {
    let (_tmp, repo) = locus_fixture();
    let touched = repo.join(".worktrees/feat/src/columns/x.rs");
    let locus = resolve_activity_locus(repo.to_str().unwrap(), touched.to_str().unwrap()).unwrap();
    assert_eq!(locus.root, repo.join(".worktrees/feat").to_str().unwrap());
    assert_eq!(locus.subdir, "src/columns");
    assert!(locus.in_worktree);
    assert_eq!(locus.project_root, repo.to_str().unwrap());
}

#[test]
fn locus_foreign_repo_rejected() {
    let (tmp, repo) = locus_fixture();
    let other = tmp.path().join("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    std::fs::create_dir_all(other.join("lib")).unwrap();
    let touched = other.join("lib/y.rs");
    assert_eq!(
        resolve_activity_locus(repo.to_str().unwrap(), touched.to_str().unwrap()),
        None
    );
}

#[test]
fn locus_missing_dir_rejected() {
    let (_tmp, repo) = locus_fixture();
    let touched = repo.join(".worktrees/removed/src/z.rs");
    assert_eq!(
        resolve_activity_locus(repo.to_str().unwrap(), touched.to_str().unwrap()),
        None
    );
}

#[test]
fn locus_cwd_in_worktree_edit_in_main() {
    let (_tmp, repo) = locus_fixture();
    let cwd = repo.join(".worktrees/feat");
    let touched = repo.join("src/a.rs");
    let locus = resolve_activity_locus(cwd.to_str().unwrap(), touched.to_str().unwrap()).unwrap();
    assert_eq!(locus.root, repo.to_str().unwrap());
    assert!(!locus.in_worktree);
}

#[test]
fn main_repo_from_gitdir_parses() {
    assert_eq!(
        main_repo_from_gitdir("gitdir: /home/u/repo/.git/worktrees/feat\n"),
        Some("/home/u/repo".to_string())
    );
    assert_eq!(main_repo_from_gitdir("gitdir: /home/u/repo/.git\n"), None);
    assert_eq!(main_repo_from_gitdir("junk"), None);
}

// ─── branch_parent (comb-model-correction plan Task 3; parent-based per the
// 2026-09-03 glyph-alignment revision — mirrors beachcomber's
// `GitLineage::execute` parent resolution, `beachcomber/src/provider/git.rs`)
// ────────────────────────────────────────────────────────────────────────

/// Runs `git <args>` in `cwd`, panicking with stderr on failure — a test-only
/// helper, unrelated to `git.rs`'s own defensive `git_cmd` (private to the
/// crate, so tests can't reuse it; the extra env vars it sets don't matter
/// for a throwaway local repo).
fn git(cwd: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git must be on PATH to run this test");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(path: &std::path::Path, contents: &str) {
    std::fs::write(path, contents).unwrap();
}

/// Commits everything currently staged in `cwd` with a fixed, throwaway
/// identity (irrelevant for a local-only fixture repo).
fn commit(cwd: &std::path::Path, message: &str) {
    git(
        cwd,
        &[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ],
    );
}

/// A repo on `main` with one commit, then a `feature` branch two commits
/// ahead (each appending one line to `file.txt`, no removals) — so the
/// branch-vs-default delta is a known, small (+2, -0). `feature` is created
/// with `checkout -b feature` (no explicit start point), so its reflog
/// records the fork source as literally `HEAD`, not `main` by name — a case
/// `git.rs`'s reflog-parent resolution must fall through on (see
/// `git::read_reflog_parent`'s doc), landing on the default-branch
/// fallback.
fn delta_fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    git(root, &["checkout", "-q", "-b", "main"]);
    write(&root.join("file.txt"), "line1\n");
    git(root, &["add", "file.txt"]);
    commit(root, "initial");
    git(root, &["checkout", "-q", "-b", "feature"]);
    write(&root.join("file.txt"), "line1\nline2\n");
    git(root, &["add", "file.txt"]);
    commit(root, "add line2");
    write(&root.join("file.txt"), "line1\nline2\nline3\n");
    git(root, &["add", "file.txt"]);
    commit(root, "add line3");
    tmp
}

/// A repo on `main` (one commit), then `intermediate` (one commit ahead of
/// `main`), then `feature` created with an EXPLICIT start point
/// (`checkout -b feature intermediate`) so its reflog names `intermediate`
/// by name, not `HEAD` — the case [`delta_fixture`] deliberately does NOT
/// exercise. `intermediate` differs from the repo's default branch (`main`),
/// so a test can tell "reflog parent wins" apart from "fell back to
/// default" by which name comes back. `feature`'s delta against
/// `intermediate` is a known, small (+1, -0); against `main` it's (+2, -0)
/// (both of `intermediate`'s and `feature`'s own commits).
fn parent_fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    git(root, &["checkout", "-q", "-b", "main"]);
    write(&root.join("file.txt"), "line1\n");
    git(root, &["add", "file.txt"]);
    commit(root, "initial");
    git(root, &["checkout", "-q", "-b", "intermediate"]);
    write(&root.join("file.txt"), "line1\nline2\n");
    git(root, &["add", "file.txt"]);
    commit(root, "add line2");
    git(root, &["checkout", "-q", "-b", "feature", "intermediate"]);
    write(&root.join("file.txt"), "line1\nline2\nline3\n");
    git(root, &["add", "file.txt"]);
    commit(root, "add line3");
    tmp
}

#[test]
fn branch_parent_reflog_named_branch_wins_over_default() {
    let tmp = parent_fixture();
    assert_eq!(
        branch_parent(tmp.path().to_str().unwrap()),
        (Some("intermediate".to_string()), 1, 0)
    );
}

#[test]
fn branch_parent_falls_back_to_default_when_recorded_source_is_head() {
    let tmp = delta_fixture();
    assert_eq!(
        branch_parent(tmp.path().to_str().unwrap()),
        (Some("main".to_string()), 2, 0)
    );
}

#[test]
fn branch_parent_falls_back_to_default_when_recorded_branch_no_longer_exists() {
    let tmp = parent_fixture();
    git(tmp.path(), &["branch", "-D", "intermediate"]);
    assert_eq!(
        branch_parent(tmp.path().to_str().unwrap()),
        (Some("main".to_string()), 2, 0)
    );
}

#[test]
fn branch_parent_on_the_default_branch_itself_has_zero_delta() {
    let tmp = delta_fixture();
    git(tmp.path(), &["checkout", "-q", "main"]);
    assert_eq!(
        branch_parent(tmp.path().to_str().unwrap()),
        (Some("main".to_string()), 0, 0)
    );
}

#[test]
fn branch_parent_none_with_no_default_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    git(root, &["checkout", "-q", "-b", "custom"]);
    write(&root.join("f.txt"), "x\n");
    git(root, &["add", "f.txt"]);
    commit(root, "only commit");
    assert_eq!(branch_parent(root.to_str().unwrap()), (None, 0, 0));
}

#[test]
fn branch_parent_none_outside_a_repo() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(branch_parent(tmp.path().to_str().unwrap()), (None, 0, 0));
}
