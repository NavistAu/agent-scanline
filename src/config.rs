use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
pub struct AppConfig {
    pub auth: AuthConfig,
    #[serde(default)]
    pub currency: CurrencyConfig,
    #[serde(default)]
    pub credits: CreditsConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            auth: AuthConfig::default(),
            currency: CurrencyConfig::default(),
            credits: CreditsConfig::default(),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct AuthConfig {
    #[serde(default)]
    pub anthropic_admin_key: String,
    #[serde(default)]
    pub anthropic_org_id: String,
}

#[derive(Debug, Deserialize)]
pub struct CurrencyConfig {
    #[serde(default = "default_currency_code")]
    pub code: String,
    pub fixed_rate: Option<f64>,
}

fn default_currency_code() -> String {
    "AUD".to_string()
}

impl Default for CurrencyConfig {
    fn default() -> Self {
        Self {
            code: default_currency_code(),
            fixed_rate: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CreditsConfig {
    #[serde(default = "default_credits_limit")]
    pub limit: f64,
}

fn default_credits_limit() -> f64 {
    0.0
}

impl Default for CreditsConfig {
    fn default() -> Self {
        Self {
            limit: default_credits_limit(),
        }
    }
}

pub fn load_config_from_str(s: &str) -> Result<AppConfig, toml::de::Error> {
    toml::from_str(s)
}

pub fn config_path() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("claude-statusline");
    Some(xdg_dirs.get_config_home()?.join("config.toml"))
}

pub fn load_config() -> AppConfig {
    let path = match config_path() {
        Some(p) => p,
        None => return AppConfig::default(),
    };

    let contents = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return AppConfig::default(),
    };

    load_config_from_str(&contents).unwrap_or_default()
}
