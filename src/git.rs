use std::process::Command;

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
}

/// Runs `git status --porcelain=v2 --branch` in `cwd` and returns parsed git state.
/// Returns a default (empty) `GitInfo` on any failure.
pub fn get_git_info(cwd: &str) -> GitInfo {
    let output = Command::new("git")
        .args(["status", "--porcelain=v2", "--branch"])
        .current_dir(cwd)
        .output();

    match output {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            parse_porcelain_v2(&text)
        }
        _ => GitInfo::default(),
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
