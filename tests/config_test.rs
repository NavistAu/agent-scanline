use claude_statusline::config::load_config_from_str;

#[test]
fn parse_full_config() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-abc123"
anthropic_org_id = "org-xyz"

[currency]
code = "USD"
fixed_rate = 1.5

[credits]
limit = 100.0
"#;
    let config = load_config_from_str(toml).expect("should parse full config");
    assert_eq!(config.auth.anthropic_admin_key, "sk-ant-admin-abc123");
    assert_eq!(config.auth.anthropic_org_id, "org-xyz");
    assert_eq!(config.currency.code, "USD");
    assert_eq!(config.currency.fixed_rate, Some(1.5));
    assert_eq!(config.credits.limit, 100.0);
}

#[test]
fn parse_config_with_cmd_prefix() {
    let toml = r#"
[auth]
anthropic_admin_key = "cmd:op read op://vault/item/field"
anthropic_org_id = "org-abc"
"#;
    let config = load_config_from_str(toml).expect("should parse config with cmd prefix");
    assert_eq!(
        config.auth.anthropic_admin_key,
        "cmd:op read op://vault/item/field"
    );
}

#[test]
fn parse_config_with_fixed_rate() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-test"
anthropic_org_id = "org-test"

[currency]
code = "EUR"
fixed_rate = 0.62
"#;
    let config = load_config_from_str(toml).expect("should parse config with fixed rate");
    assert_eq!(config.currency.code, "EUR");
    assert_eq!(config.currency.fixed_rate, Some(0.62));
}

#[test]
fn config_defaults_when_missing_optional() {
    let toml = r#"
[auth]
anthropic_admin_key = "sk-ant-admin-only"
anthropic_org_id = "org-only"
"#;
    let config = load_config_from_str(toml).expect("should parse config with only auth");
    assert_eq!(config.auth.anthropic_admin_key, "sk-ant-admin-only");
    // currency defaults
    assert_eq!(config.currency.code, "AUD");
    assert_eq!(config.currency.fixed_rate, None);
    // credits defaults
    assert_eq!(config.credits.limit, 0.0);
}
