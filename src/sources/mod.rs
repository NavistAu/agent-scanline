pub mod anthropic;
pub mod claude_usage;
pub mod exchange;
pub mod oauth_usage;
pub mod op;

use crate::cache;
use crate::config::AppConfig;
use std::path::PathBuf;

pub fn cache_path(filename: &str) -> Option<PathBuf> {
    Some(cache::cache_dir()?.join(filename))
}

pub fn run_refresh(source: &str, config: &AppConfig) {
    match source {
        "credits" => anthropic::refresh_credits(config),
        "exchange" => exchange::refresh_exchange(config),
        "auth" => op::refresh_auth(config),
        "claude-usage" => claude_usage::refresh_credits(),
        "oauth-usage" => oauth_usage::refresh_usage(),
        _ => eprintln!("Unknown refresh source: {source}"),
    }
}
