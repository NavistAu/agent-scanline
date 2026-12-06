use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

/// Parsed summary of a Claude Code transcript.
#[derive(Debug, Default, Clone)]
pub struct TranscriptInfo {
    /// The name of the most-recently active (not yet completed) tool, if any.
    pub active_tool: Option<String>,
    /// Number of agent subprocesses that have launched but not yet completed.
    pub running_agents: usize,
    /// Session name derived from a custom-title event or the slug field.
    pub session_name: Option<String>,
    /// Paths touched by Edit/Write/NotebookEdit tool_uses, in transcript
    /// order (consecutive repeats deduped) — where the agent's work actually
    /// is, which may differ from the session cwd (models that work via
    /// absolute paths in worktrees never move the cwd). The consumer walks
    /// this back-to-front for the most recent path it can accept.
    pub touched_files: Vec<String>,
    /// Name of the `/color` agent color (e.g. "purple") from the last
    /// accepted `agent-color` record for the session passed to
    /// `parse_transcript_lines`/`read_transcript`. `None` when no such
    /// record was seen, or when no session was given to filter by.
    pub agent_color: Option<String>,
    /// Prompt-cache stats (hit rate + churn) from the MOST RECENT
    /// `assistant` line's `message.usage` block seen in this scan — last one
    /// wins, matching [`Self::agent_color`]'s convention. `None` when no
    /// `assistant` line in the scanned range carried a `usage` block.
    /// Main-transcript only (comb-model-correction plan Task 4): subagent
    /// transcripts (`scan_agent_touches`) still scan for touched files, but
    /// deliberately not for usage — merging per-agent usage into one
    /// session-level stat is out of scope for v1.
    pub last_usage: Option<UsageStats>,
}

/// Prompt-cache hit rate and churn derived from one `assistant` line's
/// `message.usage` block (comb-model-correction plan Task 4):
/// `{"input_tokens":2,"cache_creation_input_tokens":1184,
/// "cache_read_input_tokens":588187,...}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UsageStats {
    /// `cache_read / (cache_read + cache_creation + input) * 100`. `0.0`
    /// when the denominator is `0`.
    pub hit_pct: f64,
    /// The last call's `cache_creation_input_tokens` — prompt-cache churn.
    pub churn: u64,
}

/// Internal representation of a single JSONL line in a Claude Code transcript.
#[derive(Debug, Deserialize)]
struct TranscriptLine {
    #[serde(rename = "type")]
    line_type: Option<String>,
    name: Option<String>,
    id: Option<String>,
    agent_id: Option<String>,
    status: Option<String>,
    title: Option<String>,
    slug: Option<String>,
    message: Option<serde_json::Value>,
    #[serde(rename = "agentColor")]
    agent_color: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    // Antigravity CLI (`PLANNER_RESPONSE`) fields:
    tool_calls: Option<Vec<AgyToolCall>>,
    input_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct AgyToolCall {
    name: Option<String>,
    args: Option<serde_json::Value>,
}

/// Tool names whose `file_path`-style input marks where work is happening.
const FILE_TOUCH_TOOLS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];

/// Antigravity CLI tool names whose `Path` / `TargetFile` arg marks where
/// file-editing work is happening.
const AGY_FILE_TOUCH_TOOLS: [&str; 5] = [
    "edit_file",
    "write_file",
    "replace_file_content",
    "multi_replace_file_content",
    "write_to_file",
];

/// Antigravity transcript `tool_calls[].args` values are often JSON-encoded
/// strings inside JSON strings (e.g. `"\"/path/to/file.rs\""`). Unwrap one
/// layer of JSON string quoting when present.
fn extract_agy_path(args: &serde_json::Value) -> Option<String> {
    let raw = args
        .get("Path")
        .or_else(|| args.get("TargetFile"))
        .or_else(|| args.get("file_path"))
        .and_then(|v| v.as_str())?;
    let trimmed = raw.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        serde_json::from_str::<String>(trimmed).ok()
    } else if !trimmed.is_empty() {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn collect_touched_in_agy_calls(calls: &[AgyToolCall], out: &mut Vec<String>) {
    for call in calls {
        if !call
            .name
            .as_deref()
            .is_some_and(|n| AGY_FILE_TOUCH_TOOLS.contains(&n))
        {
            continue;
        }
        let Some(args) = call.args.as_ref() else {
            continue;
        };
        if let Some(path) = extract_agy_path(args)
            && out.last().map(String::as_str) != Some(path.as_str())
        {
            out.push(path);
        }
    }
}

/// Extracts [`UsageStats`] from an `assistant` line's `message.usage` block,
/// if present. All three token counts default to `0` when the sub-key is
/// missing, rather than requiring the whole block to be well-formed — a
/// partially-shaped `usage` object still yields a stat rather than being
/// silently dropped.
fn extract_usage(message: &serde_json::Value) -> Option<UsageStats> {
    let usage = message.get("usage")?;
    let field = |k: &str| usage.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
    let input = field("input_tokens");
    let creation = field("cache_creation_input_tokens");
    let read = field("cache_read_input_tokens");
    let denom = input + creation + read;
    let hit_pct = if denom == 0 {
        0.0
    } else {
        (read as f64 / denom as f64) * 100.0
    };
    Some(UsageStats {
        hit_pct,
        churn: creation,
    })
}

/// Append the file paths touched by Edit/Write/NotebookEdit tool_uses inside
/// an `assistant` line's `message.content` array, deduping consecutive
/// repeats.
fn collect_touched_in_message(message: &serde_json::Value, out: &mut Vec<String>) {
    let Some(content) = message.get("content").and_then(|c| c.as_array()) else {
        return;
    };
    for item in content {
        if item["type"].as_str() != Some("tool_use") {
            continue;
        }
        if !item["name"]
            .as_str()
            .is_some_and(|n| FILE_TOUCH_TOOLS.contains(&n))
        {
            continue;
        }
        let Some(input) = item.get("input") else {
            continue;
        };
        if let Some(path) = input["file_path"]
            .as_str()
            .or_else(|| input["notebook_path"].as_str())
            && out.last().map(String::as_str) != Some(path)
        {
            out.push(path.to_string());
        }
    }
}

/// Parse a slice of raw JSON lines and return a `TranscriptInfo` summary.
///
/// Rules:
/// - `tool_use` with `status == "started"` → add `id → name` to active tools map
/// - `tool_result` → remove matching `id` from active tools map
/// - `agent_launch` → add `agent_id` to running-agents set
/// - `agent_complete` → remove `agent_id` from running-agents set
/// - `custom-title` → set `session_name` from the `title` field
/// - Fallback: any line with a `slug` field sets `session_name` if not yet set
/// - `agent-color` → set `agent_color` from `agentColor` when the record's
///   `sessionId` is present and equals `session_id`; ignored entirely when
///   `session_id` is `None`. The last accepted record wins.
/// - `assistant` with a `message.usage` block → set `last_usage`
///   ([`UsageStats`]); the last one seen wins, same as `agent_color`. A
///   line with no `usage` block leaves `last_usage` unchanged.
/// - Malformed JSON lines are silently skipped
pub fn parse_transcript_lines(lines: &[String], session_id: Option<&str>) -> TranscriptInfo {
    let mut active_tools: HashMap<String, String> = HashMap::new();
    let mut running_agent_ids: HashSet<String> = HashSet::new();
    let mut session_name: Option<String> = None;
    let mut touched_files: Vec<String> = Vec::new();
    let mut agent_color: Option<String> = None;
    let mut last_usage: Option<UsageStats> = None;

    for raw in lines {
        let line: TranscriptLine = match serde_json::from_str(raw) {
            Ok(l) => l,
            Err(_) => continue,
        };

        match line.line_type.as_deref() {
            Some("tool_use") => {
                if line.status.as_deref() == Some("started") {
                    if let (Some(id), Some(name)) = (line.id.clone(), line.name.clone()) {
                        active_tools.insert(id, name);
                    }
                }
            }
            Some("tool_result") => {
                if let Some(id) = &line.id {
                    active_tools.remove(id);
                }
            }
            Some("agent_launch") => {
                if let Some(agent_id) = line.agent_id.clone() {
                    running_agent_ids.insert(agent_id);
                }
            }
            Some("agent_complete") => {
                if let Some(agent_id) = &line.agent_id {
                    running_agent_ids.remove(agent_id);
                }
            }
            Some("custom-title") => {
                if let Some(title) = line.title.clone() {
                    session_name = Some(title);
                }
            }
            Some("assistant") => {
                if let Some(message) = line.message.as_ref() {
                    collect_touched_in_message(message, &mut touched_files);
                    if let Some(usage) = extract_usage(message) {
                        last_usage = Some(usage);
                    }
                }
            }
            Some("agent-color") => {
                if let (Some(sid), Some(color)) = (session_id, line.agent_color.clone())
                    && line.session_id.as_deref() == Some(sid)
                {
                    agent_color = Some(color);
                }
            }
            Some("PLANNER_RESPONSE") => {
                if let Some(calls) = line.tool_calls.as_deref() {
                    collect_touched_in_agy_calls(calls, &mut touched_files);
                }
                if line.input_tokens.is_some() || line.cache_read_tokens.is_some() {
                    let input = line.input_tokens.unwrap_or(0);
                    let read = line.cache_read_tokens.unwrap_or(0);
                    let denom = input + read;
                    if denom > 0 {
                        last_usage = Some(UsageStats {
                            hit_pct: (read as f64 / denom as f64) * 100.0,
                            churn: 0,
                        });
                    }
                }
            }
            _ => {}
        }

        // Fallback slug → session_name (only if not already set by a custom-title)
        if session_name.is_none() {
            if let Some(slug) = line.slug.clone() {
                session_name = Some(slug);
            }
        }
    }

    let active_tool = active_tools.into_values().next();

    TranscriptInfo {
        active_tool,
        running_agents: running_agent_ids.len(),
        session_name,
        touched_files,
        agent_color,
        last_usage,
    }
}

/// Open the transcript file at `path`, seek to `start_offset`, read remaining
/// lines, parse them, and return the resulting `TranscriptInfo` together with
/// the new byte offset (end of file). `session_id` is passed through to
/// `parse_transcript_lines` to filter `agent-color` records.
pub fn read_transcript(
    path: &Path,
    start_offset: u64,
    session_id: Option<&str>,
) -> (TranscriptInfo, u64) {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return (TranscriptInfo::default(), start_offset),
    };

    let mut reader = BufReader::new(file);

    if reader.seek(SeekFrom::Start(start_offset)).is_err() {
        return (TranscriptInfo::default(), start_offset);
    }

    let mut lines: Vec<String> = Vec::new();
    let mut buf = String::new();

    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(_) => lines.push(buf.trim_end_matches('\n').to_string()),
            Err(_) => break,
        }
    }

    let new_offset = reader.stream_position().unwrap_or(start_offset);

    let info = parse_transcript_lines(&lines, session_id);
    (info, new_offset)
}

/// Scan subagent transcripts (`<session dir>/subagents/*.jsonl`) for touched
/// file paths. Each file is read from its cached offset in `offsets` (keyed
/// by file name, updated in place); files are visited in mtime order so the
/// returned paths end with the most recently active agent's touches. Returns
/// an empty Vec when the directory doesn't exist.
pub fn scan_agent_touches(subagents_dir: &Path, offsets: &mut HashMap<String, u64>) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(subagents_dir) else {
        return Vec::new();
    };

    let mut files: Vec<(std::time::SystemTime, String, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                return None;
            }
            let name = path.file_name()?.to_str()?.to_string();
            let mtime = e.metadata().ok()?.modified().ok()?;
            Some((mtime, name, path))
        })
        .collect();
    files.sort();

    let mut touched: Vec<String> = Vec::new();
    for (_, name, path) in files {
        let start = offsets.get(&name).copied().unwrap_or(0);
        let (info, new_off) = read_transcript(&path, start, None);
        touched.extend(info.touched_files);
        offsets.insert(name, new_off);
    }
    touched
}
