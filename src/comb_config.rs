//! What scanline reads of beachcomber's config files directly, not through
//! the daemon: where they live, and which leaves the user's own
//! `config.toml` sets — the leaves `materialise::generate` must leave out of
//! its drop-in, which composes after `config.toml` and would override them.
//! Read only when the drop-in is regenerated, never per render: the
//! templates themselves come from the daemon.

use std::path::{Path, PathBuf};

/// Beachcomber's config directory. Mirrors `Config::config_path()` in
/// beachcomber's own `src/config.rs`: `xdg::BaseDirectories::with_prefix
/// ("beachcomber").get_config_home()`, falling back to
/// `$HOME/.config/beachcomber` when XDG resolution fails. There is no env
/// override. `get_config_home()` resolves `$XDG_CONFIG_HOME`, or else
/// `std::env::home_dir()` (`$HOME`, falling back to a passwd-database
/// lookup when `$HOME` is unset) joined with `.config` — so it (and this
/// function) return `None` only when neither `$XDG_CONFIG_HOME` nor `$HOME`
/// is set *and* the passwd database has no home directory for the current
/// user — the same condition that turns off materialise's generated-file
/// resync (`materialise::resync_if_needed`).
pub fn beachcomber_config_dir() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("beachcomber");
    if let Some(dir) = xdg_dirs.get_config_home() {
        return Some(dir);
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".config").join("beachcomber"))
}

/// Every leaf `<dir>/config.toml` sets, as its key path (`client`,
/// `providers`, `scanline`, `template`, `model`): each value that is not a
/// table, an array included. A missing or unparsable `config.toml` sets
/// nothing (beachcomber refuses an unparsable one itself).
pub fn user_leaves_in(dir: &Path) -> Vec<Vec<String>> {
    let Ok(content) = std::fs::read_to_string(dir.join("config.toml")) else {
        return Vec::new();
    };
    let Ok(table) = content.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut leaves = Vec::new();
    collect_leaves(&table, &mut Vec::new(), &mut leaves);
    leaves
}

fn collect_leaves(table: &toml::Table, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    for (key, value) in table {
        at.push(key.clone());
        match value {
            toml::Value::Table(inner) => collect_leaves(inner, at, out),
            _ => out.push(at.clone()),
        }
        at.pop();
    }
}

/// [`user_leaves_in`] of [`beachcomber_config_dir`]; empty when the config
/// dir can't be resolved.
pub fn user_leaves() -> Vec<Vec<String>> {
    match beachcomber_config_dir() {
        Some(dir) => user_leaves_in(&dir),
        None => Vec::new(),
    }
}
