use claude_statusline::git::{parse_porcelain_v2, GitInfo};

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
