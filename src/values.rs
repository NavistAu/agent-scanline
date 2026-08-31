//! Facts a render knows, gathered once per render by `collect::collect` (spec
//! §5 "Plugins publish facts"). Plus two display derivations that already
//! live in the collect phase today and that plan 2's templates want as-is:
//! `model.short` and `workspace.path` — their raw inputs sit beside them.

use crate::color::Rgb;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ScanlineValues {
    pub now: u64,
    pub context: ContextValues,
    pub model: ModelValues,
    pub session: SessionValues,
    pub rate: RateValues,
    pub git: GitValues,
    pub workspace: WorkspaceValues,
    pub api_status: ApiStatusValues,
    pub vim_mode: Option<String>,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ContextValues {
    pub used_pct: f64,
    pub remaining_pct: f64,
    pub size: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ModelValues {
    pub id: String,
    pub display_name: String,
    /// Display form: `format_model_name(id, display_name, size)`.
    pub short: String,
    pub quota: Option<QuotaValues>,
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
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceValues {
    /// Raw main-repo root (or cwd, with no activity locus).
    pub project_root: String,
    /// Display form: `shorten_path(project_root, $HOME)`.
    pub path: String,
    pub subdir: String,
    pub in_worktree: bool,
    pub lines_added: u64,
    pub lines_removed: u64,
    pub active_tool: Option<String>,
    pub running_agents: usize,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ApiStatusValues {
    pub components: Vec<(String, String)>,
    pub incidents: Vec<serde_json::Value>,
}
