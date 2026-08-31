use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::time::Instant;

use claude_scanline::{
    bind::CombBinder,
    collect,
    comb::{CachedSource, CombSource, Source},
    comb_config, config, debug_log,
    layout::{statusline_width, terminal_width},
    materialise, plugins,
    render::{RenderInput, SourceFile, render},
    stdin,
    template::TemplateEngine,
};

const USAGE: &str = "\
Usage: claude-scanline [--verbose]
       claude-scanline refresh <source>
       claude-scanline eject [--force]
       claude-scanline --help

With no arguments, reads a Claude Code statusline JSON blob from stdin and
renders an ANSI statusline to stdout. --verbose enables debug logging to
stderr for a one-off run, without touching config.toml's debug setting.
";

/// The four paths the plugin subsystem needs; `None` if any can't be
/// resolved (no `$HOME`/XDG — a bare env), which turns the whole subsystem
/// off for this render (plan 2 Task 9 step 1).
fn plugin_paths() -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    Some((
        materialise::state_path()?,
        plugins::installed_plugins_path()?,
        plugins::dropins_dir()?,
        materialise::generated_path()?,
    ))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let verbose = args.iter().skip(1).any(|a| a == "--verbose");

    // Usage guard: anything on args[1] that isn't a recognized subcommand or
    // `--verbose` would otherwise fall through to statusline mode and block
    // on stdin forever — an apparent hang for `--help`/`--version`/a typo'd
    // subcommand. Validate before doing any real work.
    match args.get(1).map(String::as_str) {
        Some("--help") | Some("-h") | Some("help") => {
            print!("{USAGE}");
            return;
        }
        Some("refresh") | Some("eject") | Some("--verbose") | None => {}
        Some(_) => {
            eprint!("{USAGE}");
            std::process::exit(2);
        }
    }

    // Config and debug are resolved once, ahead of every dispatch — refresh
    // is where a failing background fetch trace matters most, so it gets
    // debug behaviour exactly like statusline and eject do.
    let config = config::load_config();
    claude_scanline::debug::init(config.debug, verbose);

    // Dispatch to refresh subcommand
    if args.get(1).map(String::as_str) == Some("refresh") {
        let source = args.get(2).map(String::as_str).unwrap_or("");
        claude_scanline::sources::run_refresh(source, &config);
        return;
    }

    // Dispatch to eject subcommand: writes the built-in default layout.html
    // and style.css to the XDG config dir for the user to customize.
    if args.get(1).map(String::as_str) == Some("eject") {
        let force = args.iter().skip(2).any(|a| a == "--force");
        match config::eject(force) {
            Ok(outcome) => {
                let mut failed = false;
                for (path, result) in [outcome.layout, outcome.style] {
                    match result {
                        Ok(config::EjectStatus::Wrote) => println!("wrote {}", path.display()),
                        Ok(config::EjectStatus::Skipped) => println!(
                            "skipped {} (already exists; use --force to overwrite)",
                            path.display()
                        ),
                        Err(e) => {
                            eprintln!("claude-scanline: {e}");
                            failed = true;
                        }
                    }
                }
                if failed {
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("claude-scanline: eject failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Read stdin JSON
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    claude_scanline::debug::dump_stdin(&input);
    let data: stdin::StdinData = match serde_json::from_str(&input) {
        Ok(d) => d,
        Err(_) => return,
    };

    let values = collect::collect(&data, &config);

    // Step 1 (plan 2 Task 9): resync the plugin subsystem *before* comb is
    // contacted. Writing 10-scanline.toml makes beachcomber restart (spec
    // §6), which would drop a session opened before it and discard a `put`
    // made on that session — doing the file write first means only the
    // render that changes the plugin set pays the reconnect backoff, and its
    // `put` lands on the new daemon.
    let t_resync = Instant::now();
    let mut state = materialise::ResyncState::default();
    let mut state_path_for_record: Option<PathBuf> = None;
    match plugin_paths() {
        Some((state_path, installed, dropins, generated)) => {
            let mut loaded = materialise::load_state(&state_path);
            let user_defined = comb_config::user_provider_names();
            let before = std::fs::read_to_string(&generated).ok();
            if materialise::resync_if_needed(
                &mut loaded,
                &state_path,
                &installed,
                &dropins,
                &user_defined,
            ) {
                let after = std::fs::read_to_string(&generated).ok();
                let file_status = if after == before {
                    "unchanged"
                } else {
                    "file written"
                };
                debug_log!(
                    "plugins: resync ran ({} sources, {file_status})",
                    loaded.sources.len()
                );
            } else {
                debug_log!("plugins: no resync");
            }
            state = loaded;
            state_path_for_record = Some(state_path);
        }
        None => debug_log!("plugins: disabled (no home)"),
    }
    let resync_us = t_resync.elapsed().as_micros();

    // Step 2: publish scanline.* for comb templates (spec §6). The locus
    // root is the activity locus `collect` already resolved into
    // `workspace.project_root` (raw path, not the display form); no locus
    // means an empty string.
    let locus_root = (!values.workspace.project_root.is_empty())
        .then(|| std::path::Path::new(&values.workspace.project_root));
    let mut comb_source = CombSource::connect(locus_root);
    match comb_source.connect_error() {
        None => debug_log!("comb: connect ok"),
        Some(e) => debug_log!("comb: connect unavailable ({e})"),
    }
    let local = collect::put_payload(&values, &input);
    let t_put = Instant::now();
    let put_ok = comb_source.put("scanline", local.clone(), Some("5s"));
    let put_us = t_put.elapsed().as_micros();
    debug_log!("comb: put {}", if put_ok { "ok" } else { "failed" });

    let mut source = CachedSource::new(&mut comb_source);

    // Step 3: auto sources come from `state.sources` — scanline's own
    // persisted discovery, never from the daemon's cache listing.
    let mut auto: Vec<(String, String)> = Vec::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    for ws in &state.sources {
        match ws.form {
            plugins::Form::Simple => auto.push((ws.name.clone(), format!("{}.value", ws.name))),
            plugins::Form::Complex => {
                let (widgets, _fetch) = source.get(&format!("{}.widgets", ws.name));
                if let Some(obj) = widgets.as_ref().and_then(|v| v.as_object()) {
                    for key in obj.keys() {
                        auto.push((
                            format!("{}-{key}", ws.name),
                            format!("{}.widgets.{key}", ws.name),
                        ));
                    }
                }
                let (ttl, _fetch) = source.get(&format!("{}.ttl", ws.name));
                if let Some(ttl) = ttl.and_then(|v| v.as_str().map(str::to_string)) {
                    seen.insert(ws.name.clone(), ttl);
                }
            }
        }
    }
    let plugin_names: HashSet<String> = state.sources.iter().map(|s| s.name.clone()).collect();
    debug_log!(
        "plugins: auto=[{}]",
        auto.iter()
            .map(|(id, src)| format!("{id}={src}"))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // Step 4.
    let templates = TemplateEngine::new(
        comb_config::user_virtual_fields(),
        std::env::vars().collect(),
    );

    let sources = config::load_layout_sources();
    // Claude Code sets $COLUMNS to the full pane width but insets the
    // statusline itself — see `layout::CC_STATUSLINE_INSET`.
    let width = statusline_width(terminal_width());

    let mut defaults = config.custom_defaults();
    defaults.extend(config::session_color_defaults(values.session.color));

    // Step 5.
    let mut binder = CombBinder {
        values: &values,
        local,
        source: &mut source,
        templates: &templates,
        auto,
        plugin_names,
    };
    let mut render_input = RenderInput {
        layout_src: sources.layout.as_ref(),
        style_src: sources.style.as_ref(),
        defaults: &defaults,
        width,
        binder: &mut binder,
    };

    debug_log!("main: resync={resync_us}µs put={put_us}µs");

    // Claude Code counts each `println!` as a separate status row, so every
    // row is printed on its own — never joined with an embedded `\n`.
    match render(&mut render_input) {
        Ok(out) => {
            for row in out.rows {
                println!("{row}");
            }
        }
        // A broken config must be visible (spec §7), not silently swallowed —
        // still exit 0 so Claude Code doesn't treat the statusline command
        // itself as failed. Name the file as "yours" only when the error
        // actually names a file the user edited — a `SourceFile::Layout`/
        // `Style` error against the built-in default (or a file-agnostic
        // `LoadError::Layout` solve error) gets the plain message.
        Err(e) => {
            let named_user_file = match e.source_file() {
                Some(SourceFile::Layout) if sources.layout_from_file => Some("layout.html"),
                Some(SourceFile::Style) if sources.style_from_file => Some("style.css"),
                _ => None,
            };
            match named_user_file {
                Some(file) => println!("claude-scanline (your {file}): {e}"),
                None => println!("claude-scanline: {e}"),
            }
        }
    }

    // Step 6: skipped when the plugin subsystem is off (step 1).
    if let Some(state_path) = state_path_for_record {
        materialise::record_observed_ttls(&mut state, &state_path, &seen);
    }
}
