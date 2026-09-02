//! User-defined virtual fields and provider names, read directly from
//! beachcomber's own composed config (`config.toml` + `conf.d/*.toml`) —
//! not through the daemon. Templates resolve virtual-field expressions
//! against this at render time; Task 8's generate/resync consume the
//! provider-name half directly, and the virtual-field half through the
//! `_excluding` variants (which leave the generated `10-scanline.toml`
//! itself out of the composition, so its own prior output never suppresses
//! its own regeneration — see `materialise`'s module doc).

use std::collections::BTreeSet;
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

/// List `*.toml` files directly inside `dir`, sorted in lexical filename
/// order. Empty if `dir` doesn't exist or can't be read — a conf.d
/// directory is optional. Mirrors beachcomber's own `Config::conf_d_files`.
fn conf_d_files(dir: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files
}

/// One virtual field's *effective* definition, with provenance: the
/// `(provider, field)` key, its expression, and the config file whose
/// definition won the composition.
///
/// The file is what the revision's generated-default carve-out turns on
/// (spec §3.1): a definition that byte-equals the stanza scanline would
/// generate falls back to the native silently only when it actually came
/// from the generated `10-scanline.toml` — a byte-identical copy the user
/// layered from their own file is an override like any other, and must fail
/// loud. Provenance is therefore per *definition*, not per key.
pub type SourcedVirtualField = ((String, String), (String, PathBuf));

/// The composition order beachcomber itself uses: `config.toml` (if present)
/// then every `conf.d/*.toml` in lexical filename order. `exclude_filename`
/// drops one conf.d file from the composition (`config.toml` is never
/// excluded — the generated file only ever lives in conf.d).
fn composed_files(dir: &Path, exclude_filename: Option<&str>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let config_toml = dir.join("config.toml");
    if config_toml.is_file() {
        files.push(config_toml);
    }
    files.extend(conf_d_files(&dir.join("conf.d")).into_iter().filter(
        |p| match exclude_filename {
            Some(name) => p.file_name().and_then(|n| n.to_str()) != Some(name),
            None => true,
        },
    ));
    files
}

/// Parses every `[providers.<p>.virtual]` string entry out of `files` (read
/// in order, later files overwriting the `(provider, field)` pairs of
/// earlier ones), recording which file each surviving definition came from.
/// Unparsable files are skipped, matching beachcomber's own lenient
/// composition posture. Output is sorted by `(provider, field)`.
fn collect_virtual_fields(files: Vec<PathBuf>) -> Vec<SourcedVirtualField> {
    let mut fields: std::collections::BTreeMap<(String, String), (String, PathBuf)> =
        std::collections::BTreeMap::new();

    for file in files {
        let Ok(content) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(value) = toml::from_str::<toml::Value>(&content) else {
            continue;
        };
        let Some(providers) = value.get("providers").and_then(|v| v.as_table()) else {
            continue;
        };
        for (provider, table) in providers {
            let Some(virtual_table) = table.get("virtual").and_then(|v| v.as_table()) else {
                continue;
            };
            for (field, expr) in virtual_table {
                if let Some(expr) = expr.as_str() {
                    fields.insert(
                        (provider.clone(), field.clone()),
                        (expr.to_string(), file.clone()),
                    );
                }
            }
        }
    }

    fields.into_iter().collect()
}

/// [`collect_virtual_fields`]'s output without the provenance half — what
/// every caller that only needs `(key, expression)` pairs wants.
fn drop_provenance(fields: Vec<SourcedVirtualField>) -> Vec<((String, String), String)> {
    fields
        .into_iter()
        .map(|(key, (expr, _file))| (key, expr))
        .collect()
}

/// Every `[providers.<p>.virtual]` string entry across `config.toml` (if
/// present) and `conf.d/*.toml` (in lexical filename order), later files
/// overwriting the `(provider, field)` pairs of earlier ones. Unparsable
/// files are skipped, matching beachcomber's own lenient composition
/// posture. Output is sorted by `(provider, field)`.
pub fn user_virtual_fields_in(dir: &Path) -> Vec<((String, String), String)> {
    drop_provenance(user_virtual_fields_in_sourced(dir))
}

/// [`user_virtual_fields_in`], each definition carrying the file it came
/// from — see [`SourcedVirtualField`].
pub fn user_virtual_fields_in_sourced(dir: &Path) -> Vec<SourcedVirtualField> {
    collect_virtual_fields(composed_files(dir, None))
}

/// `user_virtual_fields_in(dir)`, but a conf.d file named `exclude_filename`
/// is left out of the composition entirely (`config.toml` is never
/// excluded — the generated file only ever lives in conf.d). Materialise's
/// generation skip decision (Task 8) uses this to keep last run's own
/// `10-scanline.toml` from masquerading as a user override: composing
/// through the plain reader above would see the generated file's own
/// previously-written entries and treat every one of them as permanently
/// user-defined, blocking regeneration forever.
pub fn user_virtual_fields_in_excluding(
    dir: &Path,
    exclude_filename: &str,
) -> Vec<((String, String), String)> {
    drop_provenance(collect_virtual_fields(composed_files(
        dir,
        Some(exclude_filename),
    )))
}

/// `user_virtual_fields_in(beachcomber_config_dir())`; empty when the
/// config dir can't be resolved. Templates then run on builtin virtual
/// fields only.
pub fn user_virtual_fields() -> Vec<((String, String), String)> {
    match beachcomber_config_dir() {
        Some(dir) => user_virtual_fields_in(&dir),
        None => Vec::new(),
    }
}

/// `user_virtual_fields_in_sourced(beachcomber_config_dir())`; empty when
/// the config dir can't be resolved. This is what `main.rs` feeds
/// [`crate::template::TemplateEngine::from_config`], since the widget path
/// needs each definition's provenance for the generated-default carve-out.
pub fn user_virtual_fields_sourced() -> Vec<SourcedVirtualField> {
    match beachcomber_config_dir() {
        Some(dir) => user_virtual_fields_in_sourced(&dir),
        None => Vec::new(),
    }
}

/// `user_virtual_fields_in_excluding(beachcomber_config_dir(), exclude_filename)`;
/// empty when the config dir can't be resolved.
pub fn user_virtual_fields_excluding(exclude_filename: &str) -> Vec<((String, String), String)> {
    match beachcomber_config_dir() {
        Some(dir) => user_virtual_fields_in_excluding(&dir, exclude_filename),
        None => Vec::new(),
    }
}

/// Every top-level `[providers.<name>]` table in `config.toml` alone (not
/// `conf.d` — that's where the generated file itself lives). Unparsable or
/// absent `config.toml` yields an empty set.
pub fn user_provider_names_in(dir: &Path) -> BTreeSet<String> {
    let Ok(content) = std::fs::read_to_string(dir.join("config.toml")) else {
        return BTreeSet::new();
    };
    let Ok(value) = toml::from_str::<toml::Value>(&content) else {
        return BTreeSet::new();
    };
    value
        .get("providers")
        .and_then(|v| v.as_table())
        .map(|t| t.keys().cloned().collect())
        .unwrap_or_default()
}

/// `user_provider_names_in(beachcomber_config_dir())`; empty when the
/// config dir can't be resolved.
pub fn user_provider_names() -> BTreeSet<String> {
    match beachcomber_config_dir() {
        Some(dir) => user_provider_names_in(&dir),
        None => BTreeSet::new(),
    }
}
