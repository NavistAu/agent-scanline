use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct StdinData {
    #[serde(default, deserialize_with = "or_default")]
    pub model: Model,
    #[serde(default, deserialize_with = "or_default")]
    pub session_id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub version: String,
    #[serde(default, deserialize_with = "lenient")]
    pub vim: Option<VimState>,
    #[serde(default, deserialize_with = "lenient")]
    pub context_window: Option<ContextWindow>,
    #[serde(default, deserialize_with = "lenient")]
    pub rate_limits: Option<RateLimits>,
    #[serde(default, deserialize_with = "lenient")]
    pub cost: Option<Cost>,
    #[serde(default, deserialize_with = "lenient")]
    pub workspace: Option<Workspace>,
    #[serde(default, deserialize_with = "lenient")]
    pub transcript_path: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub agent: Option<AgentInfo>,
    #[serde(default, deserialize_with = "lenient")]
    pub worktree: Option<WorktreeInfo>,
    /// Top-level bool. Verified 2026-09-01 against
    /// https://code.claude.com/docs/en/statusline.md.
    #[serde(default, deserialize_with = "lenient")]
    pub fast_mode: Option<bool>,
    /// Object `{ "level": "low"|"medium"|"high"|"xhigh"|"max" }`; absent
    /// when the model has no effort parameter. Verified 2026-09-01 against
    /// https://code.claude.com/docs/en/statusline.md.
    #[serde(default, deserialize_with = "lenient")]
    pub effort: Option<Effort>,
    /// Object `{ "enabled": bool }`. Verified 2026-09-01 against
    /// https://code.claude.com/docs/en/statusline.md.
    #[serde(default, deserialize_with = "lenient")]
    pub thinking: Option<Thinking>,
    /// Top-level bool — a fixed 200k-token threshold, independent of the
    /// model's actual context window size. Verified 2026-09-01 against
    /// https://code.claude.com/docs/en/statusline.md.
    #[serde(default, deserialize_with = "lenient")]
    pub exceeds_200k_tokens: Option<bool>,
    /// Object, snake_case fields. Absent outside a repo, before a PR
    /// exists, or after merge; `review_state` and `kind` are independently
    /// absent (`kind` is GitLab-only — "mr" — and absent for GitHub).
    /// Verified 2026-09-01 against
    /// https://code.claude.com/docs/en/statusline.md.
    #[serde(default, deserialize_with = "lenient")]
    pub pr: Option<PrInfo>,
    #[serde(default, deserialize_with = "lenient")]
    pub prompt_cache: Option<PromptCache>,
    #[serde(default, deserialize_with = "lenient")]
    pub output_style: Option<OutputStyle>,
    /// NOT in the documented schema (open feature request, claude-code
    /// issue #54981). Kept as a lenient placeholder that is always None
    /// today.
    #[serde(default, deserialize_with = "lenient")]
    pub remote: Option<RemoteInfo>,
}

/// [`lenient`] for fields with no `Option`: a bad or absent value becomes
/// `T::default()` (an empty string), so only the widgets using it go blank.
fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(lenient(d)?.unwrap_or_default())
}

/// Deserialise as `serde_json::Value` first, then try `T`; any shape that is
/// not `T` becomes `None` instead of failing the whole payload. `#[serde(default)]`
/// alone only covers an ABSENT key — a present key with the wrong shape still
/// needs this to avoid blanking the whole statusline.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(d)?;
    // A JSON array can accidentally satisfy a derived struct's Deserialize
    // impl through its positional (tuple-like) visit_seq fallback — e.g. an
    // empty array `[]` succeeds against a struct whose fields are all
    // `Option`. None of these fields is ever an array in any valid shape,
    // so treat one as a shape mismatch outright rather than let it through.
    if value.is_array() {
        return Ok(None);
    }
    Ok(serde_json::from_value::<T>(value).ok())
}

/// Reasoning effort level requested for the active model, when it has one.
#[derive(Debug, Deserialize)]
pub struct Effort {
    #[serde(default)]
    pub level: Option<String>,
}

/// Whether extended thinking is on for this turn.
#[derive(Debug, Deserialize)]
pub struct Thinking {
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// The pull/merge request associated with the current branch, if any.
#[derive(Debug, Deserialize)]
pub struct PrInfo {
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub review_state: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// Not in the documented statusline schema (open feature request,
/// claude-code issue #54981) — always `None` today. Kept as a lenient
/// placeholder so a future Claude Code release that starts sending it
/// parses without a code change; consumers (Task 4) must treat `None` as
/// "unsupported", not "not remote".
#[derive(Debug, Deserialize)]
pub struct RemoteInfo {
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Model {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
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
    /// Null before the first call, null-or-all-zeros after `/compact`.
    #[serde(default, deserialize_with = "lenient")]
    pub current_usage: Option<CurrentUsage>,
}

/// The last API call's token usage.
#[derive(Debug, Deserialize)]
pub struct CurrentUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
}

/// Session-wide prompt-cache health; absent until the first API response.
#[derive(Debug, Deserialize)]
pub struct PromptCache {
    #[serde(default)]
    pub warm: bool,
    #[serde(default)]
    pub caching_observed: bool,
    /// `"5m"` or `"1h"`.
    #[serde(default)]
    pub ttl: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub misses: u64,
    #[serde(default)]
    pub hit_ratio: Option<f64>,
    #[serde(default)]
    pub last_miss_at: Option<u64>,
    #[serde(default, deserialize_with = "lenient")]
    pub last_miss_cause: Option<MissCause>,
    #[serde(default)]
    pub recache_tokens_if_cold: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct MissCause {
    #[serde(default)]
    pub causes: Vec<String>,
}

/// `{ "name": "default" | ... }`.
#[derive(Debug, Deserialize)]
pub struct OutputStyle {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RateLimits {
    /// Absent on plans without a 5-hour window (Ultra, formerly Max 20x).
    #[serde(default, deserialize_with = "lenient")]
    pub five_hour: Option<RateWindow>,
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
