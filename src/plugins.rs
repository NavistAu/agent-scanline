//! Discovers widget-providing executables: one probe per plugin install
//! from `~/.claude/plugins/installed_plugins.json`, plus user drop-ins
//! under `$XDG_CONFIG_HOME/claude-scanline/widgets/` (spec §6). Task 8's
//! resync consumes the sorted [`WidgetSource`] list this produces to decide
//! whether the generated beachcomber config needs rewriting, and to
//! materialise `[providers.<name>]` stanzas from it.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::debug_log;

/// Names no discovered widget may take. `scanline` is the generated file's
/// own provider; `widget` is the pre-seeded `widget.width` eval namespace
/// the Task 9 deferred-width pass injects (spec §3.1); `env`/`cache` are
/// scanline's eval namespaces — all four would be unreachable as provider
/// names. The rest are beachcomber's built-in provider names — verified
/// against `beachcomber/src/provider/registry.rs`
/// (`Registry::new`/`with_config`, 2026-08-31): asdf, aws_profiles, battery,
/// direnv, gcloud_configs, git, hostname, kubecontext, load, mise, network,
/// python, sudo, talos, terraform, uname, uptime, user. A generated
/// `[providers.<name>]` under any of these would either be silently
/// unreachable (the eval namespaces) or collide with a real provider
/// registration — and the daemon rejects a `put` under any real provider,
/// so `scanline.*` templates and every plugin's stdin would break with it.
pub const RESERVED: &[&str] = &[
    "scanline",
    "widget",
    "env",
    "cache",
    "asdf",
    "aws_profiles",
    "battery",
    "direnv",
    "gcloud_configs",
    "git",
    "hostname",
    "kubecontext",
    "load",
    "mise",
    "network",
    "python",
    "sudo",
    "talos",
    "terraform",
    "uname",
    "uptime",
    "user",
];

/// Which of the two contracts (spec §6) a discovered executable implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Form {
    Simple,
    Complex,
}

/// Where a discovered *executable* came from — distinct from `bind::Origin`,
/// which says where a resolved *value* came from at render time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceOrigin {
    /// `key` is the raw `installed_plugins.json` key, `"name@marketplace"`.
    Plugin {
        key: String,
    },
    DropIn,
}

/// One discovered widget executable. Serde so `ResyncState` (Task 8) can
/// persist the whole list across renders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSource {
    pub name: String,
    pub form: Form,
    pub exec: PathBuf,
    pub origin: SourceOrigin,
}

/// Lowercase; every character outside `[a-z0-9_]` becomes `_`.
pub fn normalise_name(plugin: &str) -> String {
    plugin
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

const COMPLEX_CANDIDATES: &[&str] = &["scanline", "bin/scanline", "scripts/scanline"];
const SIMPLE_CANDIDATES: &[&str] = &["statusline", "bin/statusline", "scripts/statusline"];

/// All six candidate relative paths `probe` checks, complex before simple —
/// Task 8's drop-in fingerprint stats exactly this set per drop-in so a
/// `chmod +x` or shebang edit (neither of which touches the drop-in
/// directory's own mtime) is still detected.
pub(crate) fn candidate_paths() -> impl Iterator<Item = &'static str> {
    COMPLEX_CANDIDATES
        .iter()
        .chain(SIMPLE_CANDIDATES.iter())
        .copied()
}

/// Probe `dir` for a widget executable per spec §6's order: complex
/// (`scanline`, `bin/scanline`, `scripts/scanline`) before simple
/// (`statusline`, `bin/statusline`, `scripts/statusline`), first hit wins.
/// A candidate must be a regular, executable file whose first two bytes are
/// `#!` — never run through a guessed interpreter. A candidate that exists
/// but fails one of those checks is skipped with a debug line naming the
/// path and the reason; a candidate path that simply doesn't exist (the
/// common case for every unused probe slot) is skipped silently.
pub fn probe(dir: &Path) -> Option<(Form, PathBuf)> {
    for rel in COMPLEX_CANDIDATES {
        if let Some(exec) = probe_candidate(&dir.join(rel)) {
            return Some((Form::Complex, exec));
        }
    }
    for rel in SIMPLE_CANDIDATES {
        if let Some(exec) = probe_candidate(&dir.join(rel)) {
            return Some((Form::Simple, exec));
        }
    }
    None
}

fn probe_candidate(path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        debug_log!("plugins: skipping {} — not a regular file", path.display());
        return None;
    }
    if !is_executable(&meta) {
        debug_log!("plugins: skipping {} — not executable", path.display());
        return None;
    }
    if !has_shebang(path) {
        debug_log!("plugins: skipping {} — missing #! shebang", path.display());
        return None;
    }
    Some(path.to_path_buf())
}

#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &fs::Metadata) -> bool {
    true
}

fn has_shebang(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 2];
    f.read_exact(&mut buf).is_ok() && &buf == b"#!"
}

/// `~/.claude/plugins/installed_plugins.json`. `None` when `$HOME` isn't
/// set — the same condition that turns off the whole plugin subsystem
/// (Task 9).
pub fn installed_plugins_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".claude/plugins/installed_plugins.json"))
}

/// `$XDG_CONFIG_HOME/claude-scanline/widgets`.
pub fn dropins_dir() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("claude-scanline");
    Some(xdg_dirs.get_config_home()?.join("widgets"))
}

#[derive(Deserialize)]
struct InstalledPluginsFile {
    #[serde(default)]
    plugins: BTreeMap<String, Vec<InstallRecord>>,
}

#[derive(Deserialize)]
struct InstallRecord {
    #[serde(rename = "installPath")]
    install_path: PathBuf,
}

/// Read and parse `installed_plugins.json`, in key order (already sorted —
/// see the module doc on `discover`'s collision ordering). A missing file
/// or unparsable JSON yields no records and one debug line.
fn read_installed_plugins(path: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let contents = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            debug_log!(
                "plugins: installed_plugins.json unreadable at {}: {e}",
                path.display()
            );
            return Vec::new();
        }
    };
    let parsed: InstalledPluginsFile = match serde_json::from_str(&contents) {
        Ok(p) => p,
        Err(e) => {
            debug_log!("plugins: installed_plugins.json unparsable: {e}");
            return Vec::new();
        }
    };
    parsed
        .plugins
        .into_iter()
        .map(|(key, records)| (key, records.into_iter().map(|r| r.install_path).collect()))
        .collect()
}

/// List drop-in directory names directly under `dropins`, sorted — `read_dir`
/// order isn't guaranteed and naming must be deterministic. Empty (no debug
/// line) if `dropins` doesn't exist: no drop-ins is the common case.
fn list_dropin_dirs(dropins: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dropins) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Resolve `base` against `taken`, appending `suffix` on the first collision
/// and `_2`, `_3`, ... after that. This is the "same collision machinery"
/// spec §6 uses both when two plugins (or drop-ins) normalise to the same
/// name and when a name collides with `RESERVED` — callers pre-seed `taken`
/// with `RESERVED` so both cases go through this one path. The resolved
/// name is inserted into `taken` before it's returned. `label` names the
/// colliding entry for the debug line.
fn assign_name(base: &str, suffix: &str, taken: &mut HashSet<String>, label: &str) -> String {
    if taken.insert(base.to_string()) {
        return base.to_string();
    }
    let with_suffix = format!("{base}_{suffix}");
    if taken.insert(with_suffix.clone()) {
        debug_log!(
            "plugins: {label} normalises to {base:?}, already taken — renamed to {with_suffix:?}"
        );
        return with_suffix;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{with_suffix}_{n}");
        if taken.insert(candidate.clone()) {
            debug_log!(
                "plugins: {label} normalises to {base:?}, already taken — renamed to {candidate:?}"
            );
            return candidate;
        }
        n += 1;
    }
}

/// Discover every widget executable: plugins first (in `installed_plugins.json`
/// key order), then drop-ins. Drop-ins are resolved second specifically so a
/// drop-in can shadow a plugin of the same final name — flipping the order
/// would make a plugin install "steal back" a name the user had deliberately
/// overridden. Reserved-name collisions and same-name collisions between two
/// plugins (or two drop-ins) both go through `assign_name`; a drop-in whose
/// final name equals an already-assigned plugin's name is a shadow, not a
/// rename — the plugin entry is removed instead. Sorted by name (the
/// underlying maps are keyed by name, so this falls out of iteration order).
pub fn discover(installed_plugins: &Path, dropins: &Path) -> Vec<WidgetSource> {
    let mut taken: HashSet<String> = RESERVED.iter().map(|s| s.to_string()).collect();
    let mut out: BTreeMap<String, WidgetSource> = BTreeMap::new();

    for (key, install_paths) in read_installed_plugins(installed_plugins) {
        let Some((form, exec)) = install_paths.iter().find_map(|p| probe(p)) else {
            continue;
        };
        let mut parts = key.splitn(2, '@');
        let plugin_part = parts.next().unwrap_or(&key);
        let marketplace_part = parts.next().unwrap_or("");
        let base = normalise_name(plugin_part);
        if base.is_empty() {
            // e.g. a key of "@marketplace" — plugin_part is empty, and
            // "" isn't in RESERVED, so `assign_name` would otherwise hand
            // it straight back out as a real (empty) provider name.
            debug_log!("plugins: skipping {key:?} — plugin part normalises to an empty name");
            continue;
        }
        let suffix = normalise_name(marketplace_part);
        let name = assign_name(&base, &suffix, &mut taken, &key);
        out.insert(
            name.clone(),
            WidgetSource {
                name,
                form,
                exec,
                origin: SourceOrigin::Plugin { key },
            },
        );
    }

    // Drop-ins get their own `taken` set, seeded with RESERVED only — a
    // collision with a plugin name is a shadow (handled below), not a
    // rename, so plugin names must not pre-seed this set.
    let mut dropin_taken: HashSet<String> = RESERVED.iter().map(|s| s.to_string()).collect();
    for dir_name in list_dropin_dirs(dropins) {
        if normalise_name(&dir_name) != dir_name {
            debug_log!(
                "plugins: skipping drop-in {dir_name:?} — directory name is not already normalised"
            );
            continue;
        }
        let Some((form, exec)) = probe(&dropins.join(&dir_name)) else {
            continue;
        };
        let name = assign_name(&dir_name, "dropin", &mut dropin_taken, &dir_name);
        if let Some(shadowed) = out.remove(&name) {
            let SourceOrigin::Plugin { key } = &shadowed.origin else {
                unreachable!("only a plugin entry can be shadowed — drop-ins don't collide here")
            };
            debug_log!("plugins: drop-in {dir_name:?} shadows plugin {key:?}");
        }
        out.insert(
            name.clone(),
            WidgetSource {
                name,
                form,
                exec,
                origin: SourceOrigin::DropIn,
            },
        );
    }

    out.into_values().collect()
}
