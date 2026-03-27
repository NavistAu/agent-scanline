use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct StdinData {
    pub model: Model,
    pub session_id: String,
    pub version: String,
    #[serde(default)]
    pub vim: Option<VimState>,
    #[serde(default)]
    pub context_window: Option<ContextWindow>,
    #[serde(default)]
    pub rate_limits: Option<RateLimits>,
    #[serde(default)]
    pub cost: Option<Cost>,
    #[serde(default)]
    pub workspace: Option<Workspace>,
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentInfo>,
    #[serde(default)]
    pub worktree: Option<WorktreeInfo>,
}

#[derive(Debug, Deserialize)]
pub struct Model {
    pub id: String,
    pub display_name: String,
}

#[derive(Debug, Deserialize)]
pub struct VimState {
    pub mode: String,
}

#[derive(Debug, Deserialize)]
pub struct ContextWindow {
    pub context_window_size: u64,
    #[serde(default)]
    pub remaining_percentage: Option<f64>,
    #[serde(default)]
    pub total_input_tokens: Option<u64>,
    #[serde(default)]
    pub total_output_tokens: Option<u64>,
    #[serde(default)]
    pub used_percentage: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct RateLimits {
    pub five_hour: RateWindow,
    #[serde(default)]
    pub seven_day: Option<RateWindow>,
}

#[derive(Debug, Deserialize)]
pub struct RateWindow {
    pub used_percentage: f64,
    pub resets_at: u64,
}

#[derive(Debug, Deserialize)]
pub struct Cost {
    #[serde(default)]
    pub total_cost_usd: f64,
    #[serde(default)]
    pub total_lines_added: u64,
    #[serde(default)]
    pub total_lines_removed: u64,
}

#[derive(Debug, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub current_dir: Option<String>,
    #[serde(default)]
    pub project_dir: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AgentInfo {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct WorktreeInfo {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
}
