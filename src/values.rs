//! Facts a render knows, gathered once per render by `collect::collect` (spec
//! §5 "Plugins publish facts"). Plus two display derivations that already
//! live in the collect phase today and that plan 2's templates want as-is:
//! `model.short` and `workspace.path` — their raw inputs sit beside them.

use std::collections::BTreeMap;

use crate::color::Rgb;
use crate::stdin::Host;

fn is_claude_code(h: &Host) -> bool {
    *h == Host::ClaudeCode
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ScanlineValues {
    pub now: u64,
    /// Which CLI host produced this render (`claude_code` or `antigravity`).
    #[serde(default, skip_serializing_if = "is_claude_code")]
    pub host: Host,
    pub context: ContextValues,
    pub model: ModelValues,
    pub session: SessionValues,
    pub rate: RateValues,
    pub git: GitValues,
    pub workspace: WorkspaceValues,
    pub api_status: ApiStatusValues,
    pub vim_mode: Option<String>,
    pub messages: Vec<String>,
    /// Prompt-cache hit rate + churn from the transcript's most recent
    /// usage block (comb-model-correction plan Task 4). `#[serde(default)]`
    /// so pre-existing fixture JSON (golden/equivalence) without a `cache`
    /// key still deserialises.
    #[serde(default)]
    pub cache: CacheValues,
    /// The current branch's pull/merge request, when known (spec §9 — new
    /// input, no default widget).
    #[serde(default)]
    pub pr: Option<PrValues>,
    /// Remote session id (open feature request, claude-code issue #54981) —
    /// no default widget.
    #[serde(default)]
    pub remote_session_id: Option<String>,
    /// Antigravity CLI-specific telemetry (sandbox, artifacts, tasks, cost,
    /// quota buckets, agent state, cycle mode, plan tier). `None` for Claude
    /// Code sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy: Option<AgyValues>,
    /// Dirty child git repositories under the active workspace root.
    #[serde(default, skip_serializing_if = "DirtySubdirsValues::is_empty")]
    pub dirty_subdirs: DirtySubdirsValues,
}

/// Summary of child git repositories under the active workspace root that have
/// uncommitted changes (staged, unstaged, or untracked).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DirtySubdirsValues {
    /// Number of dirty child git repositories (0 when all are clean or none).
    #[serde(default)]
    pub count: usize,
    /// Sorted basenames of dirty child git repositories.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

impl DirtySubdirsValues {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Extra telemetry provided by Antigravity CLI (`agy`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgyValues {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_mode: Option<String>,
    #[serde(default)]
    pub sandbox_enabled: bool,
    #[serde(default)]
    pub artifact_count: u64,
    #[serde(default)]
    pub task_count: u64,
    #[serde(default)]
    pub pending_input_count: u64,
    #[serde(default)]
    pub tool_confirmation_pending: bool,
    #[serde(default)]
    pub subagents_running: usize,
    #[serde(default)]
    pub subagents_total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcs_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_estimated: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quotas: BTreeMap<String, AgyQuotaBucket>,
}

/// Normalized quota bucket from Antigravity CLI's `quota` map.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgyQuotaBucket {
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_in_seconds: Option<u64>,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ContextValues {
    pub used_pct: f64,
    pub remaining_pct: f64,
    pub size: u64,
    /// The fixed 200k-token ceiling has been crossed, independent of the
    /// model's actual context window size (`size`).
    #[serde(default)]
    pub exceeds_200k: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ModelValues {
    pub id: String,
    pub display_name: String,
    /// Display form: `format_model_name(id, display_name, size)`.
    pub short: String,
    pub quota: Option<QuotaValues>,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub thinking: bool,
    /// Reasoning effort level, lowercased at collect time (e.g. `"high"`).
    #[serde(default)]
    pub effort: Option<String>,
    /// stdin's `output_style.name`; `None` when absent or `"default"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_style: Option<String>,
}

/// The pull/merge request associated with the current branch, if any.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PrValues {
    pub number: Option<u64>,
    pub url: Option<String>,
    pub review_state: Option<String>,
    /// GitLab-only ("mr"); absent for GitHub.
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct QuotaValues {
    pub pct: f64,
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SessionValues {
    pub id: String,
    pub name: Option<String>,
    pub agent: Option<String>,
    pub color: Rgb,
    /// The `/color` name when known, regardless of whether `color_source`
    /// actually used it (e.g. `Hash` mode still records a known name here).
    #[serde(default)]
    pub color_name: Option<String>,
    /// Where `color` came from: the `/color` record (`Follow` mode, known
    /// name) or the session-id hash (everything else).
    #[serde(default)]
    pub color_source: SessionColorSource,
}

/// Where [`SessionValues::color`] was resolved from — an owned, serde-able
/// mirror of `config::SessionColorMode`'s outcome so fixture JSON (plan 1
/// Task 14) round-trips.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionColorSource {
    Color,
    #[default]
    Hash,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RateValues {
    pub five_hour: Option<WindowValues>,
    pub seven_day: Option<WindowValues>,
    pub overage: bool,
    pub overage_amount: Option<OverageValues>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WindowValues {
    pub used_pct: f64,
    pub resets_at: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OverageValues {
    /// "balance" or "spent".
    pub kind: String,
    pub value: f64,
    pub currency: String,
}

/// Mirrors `git::GitInfo`'s fields, plus the resolved worktree name.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct GitValues {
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
    pub worktree: Option<String>,
    /// The branch's resolved parent: the reflog's recorded fork source when
    /// it still names a distinct, existing local branch, else the
    /// repository's default branch (`origin/HEAD`, else `main`/`master`) —
    /// mirrors beachcomber's `lineage` source
    /// (`beachcomber/src/provider/git.rs`'s `GitLineage::execute`;
    /// `git::resolve_branch_parent` is the native mirror). `GitBranchWidget`
    /// shows it as a `(name)` parenthetical whenever it differs from
    /// `branch`; `None` when unresolvable (detached HEAD, no branch, no
    /// reflog fork-source and no default branch either).
    #[serde(default)]
    pub branch_parent: Option<String>,
    /// Lines added on the current branch since it diverged from
    /// `branch_parent` (`merge-base(branch_parent, HEAD)..HEAD`) — the
    /// parent-branch delta `GitChangesWidget` falls back to showing when the
    /// working tree is clean. `0` when there is no parent, no merge base, or
    /// the workdir isn't clean (never computed — see `git::get_git_info`'s
    /// doc).
    #[serde(default)]
    pub lines_added_parent: u64,
    /// Lines removed on the same delta — see [`Self::lines_added_parent`].
    #[serde(default)]
    pub lines_removed_parent: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceValues {
    /// The directory every comb read and the session put address: the
    /// activity locus root (or cwd), canonical. Not published: it is where
    /// the payload goes, not part of it.
    #[serde(skip)]
    pub root: String,
    /// Raw main-repo root (or cwd, with no activity locus).
    pub project_root: String,
    /// Display form: `shorten_path(project_root, $HOME)`.
    pub path: String,
    /// Un-elided display form: `substitute_home(project_root, $HOME)` — the
    /// same `~` substitution `path` gets, without `path`'s last-two-
    /// components truncation. `CwdWidget` paints this (plus the un-truncated
    /// `subdir`) instead of `path` whenever it fits the solved canvas width
    /// (operator decision 2026-09-02).
    #[serde(default)]
    pub path_full: String,
    pub subdir: String,
    pub in_worktree: bool,
    pub lines_added: u64,
    pub lines_removed: u64,
    pub active_tool: Option<String>,
    pub running_agents: usize,
}

/// The Claude status page, as the daemon's `claude_status` Sources shape it
/// (the drop-in's `[daemon.providers.claude_status]`): read through the
/// render's memo, the same reads the api templates make.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ApiStatusValues {
    /// `claude_status.status`: each component's status, by status-page id.
    #[serde(default)]
    pub status: std::collections::BTreeMap<String, String>,
    /// `claude_status.incidents`: each incident's impact and span.
    #[serde(default)]
    pub incidents: Vec<Incident>,
}

/// One status-page incident: its impact (`none`, `minor`, `major`,
/// `critical`) and its span in epoch seconds, open at either end when the
/// page gives no time (an ongoing incident has no `end`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Incident {
    #[serde(default)]
    pub impact: String,
    #[serde(default)]
    pub start: Option<i64>,
    #[serde(default)]
    pub end: Option<i64>,
}

/// Prompt-cache health, derived in `collect::collect` from the statusline
/// stdin (`prompt_cache`, `context_window.current_usage`) with the
/// transcript's last usage block as fallback. `hit_pct`/`churn` are `None`
/// together — never one without the other — when nothing has been seen for
/// this session yet; `scanline.cache_hit`/`scanline.cache_churn` render
/// nothing in that case (mirrors the git-widget blank-collapse convention).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CacheValues {
    /// Session-wide `prompt_cache.hit_ratio * 100` when stdin carries it,
    /// else `cache_read / (cache_read + cache_creation + input) * 100` of
    /// the last call.
    pub hit_pct: Option<f64>,
    /// The last call's `cache_creation_input_tokens` (prompt-cache churn).
    pub churn: Option<u64>,
    /// stdin's `prompt_cache`, when present (absent until the first API
    /// response).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptCacheValues>,
}

/// The `prompt_cache` object, reduced to what `cache_hit`/`cache_churn` draw.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PromptCacheValues {
    pub warm: bool,
    pub caching_observed: bool,
    /// `"5m"` -> 300, anything else (`"1h"`) -> 3600.
    pub ttl_secs: u64,
    /// Epoch seconds the cache goes cold.
    pub expires_at: Option<u64>,
    /// What rebuilding the cache would cost now (`recache_tokens_if_cold`).
    pub cold_tokens: Option<u64>,
    pub misses: u64,
    /// Epoch seconds of the last miss.
    pub last_miss_at: Option<u64>,
    /// The last miss's cause as a short label ([`miss_label`]); `None` when
    /// stdin had no `last_miss_cause`.
    pub miss_label: Option<String>,
}

/// Maps a `last_miss_cause.causes[0]` to its short label: `tools_changed` ->
/// `tools`, `system_prompt_changed` -> `sys`, `ttl_expired*` -> `ttl`,
/// `likely_server_side` -> `server`, anything else the text before its first
/// `_`. `None` (no cause listed) -> `miss`.
pub fn miss_label(cause: Option<&str>) -> String {
    match cause {
        None | Some("") => "miss".to_string(),
        Some("tools_changed") => "tools".to_string(),
        Some("system_prompt_changed") => "sys".to_string(),
        Some(c) if c.starts_with("ttl_expired") => "ttl".to_string(),
        Some("likely_server_side") => "server".to_string(),
        Some(c) => c.split('_').next().unwrap_or(c).to_string(),
    }
}
