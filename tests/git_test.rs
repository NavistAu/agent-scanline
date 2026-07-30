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
