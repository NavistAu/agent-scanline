use claude_scanline::git::{GitInfo, parse_porcelain_v2};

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
