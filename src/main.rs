use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::time::Instant;

use claude_scanline::{
    bind::CombBinder,
    collect,
    comb::{CachedSource, CombSource},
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
       claude-scanline render bar|spark|span [flags]
       claude-scanline --help

With no arguments, reads a Claude Code statusline JSON blob from stdin and
renders an ANSI statusline to stdout. --verbose enables debug logging to
stderr for a one-off run, without touching config.toml's debug setting.

`render bar`/`render spark`/`render span` are generic SGR fragment
renderers with no scanline-specific inputs (no stdin/config/cache) — run
`claude-scanline render <cmd> --help` for a command's flags.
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

/// Step 1 (plan 2 Task 9): resolves the plugin-subsystem paths and, if they
/// all resolve, resyncs and loads state, logging the appropriate `plugins:`
/// debug line. Returns `None` when the subsystem is off for this render (no
/// `$HOME`/XDG) — the state and its path come back as one value, rather than
/// two separately-set variables that could in principle disagree about
/// whether the subsystem is on.
fn resync_plugins() -> Option<(materialise::ResyncState, PathBuf)> {
    let (state_path, installed, dropins) = match plugin_paths() {
        Some((state_path, installed, dropins, _generated)) => (state_path, installed, dropins),
        None => {
            debug_log!("plugins: disabled (no home)");
            return None;
        }
    };
    let mut state = materialise::load_state(&state_path);
    let user_defined = comb_config::user_provider_names();
    let outcome =
        materialise::resync_if_needed(&mut state, &state_path, &installed, &dropins, &user_defined);
    if outcome.ran {
        let file_status = if outcome.wrote {
            "file written"
        } else {
            "unchanged"
        };
        debug_log!(
            "plugins: resync ran ({} sources, {file_status})",
            state.sources.len()
        );
    } else {
        debug_log!("plugins: no resync");
    }
    Some((state, state_path))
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
        // Generic SGR fragment renderers: pure argv → stdout, no
        // stdin/config/cache — dispatched immediately, before config load,
        // same as --help above.
        Some("render") => {
            let code = claude_scanline::render_cli::run(&args[2..]);
            std::process::exit(code);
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
    let (mut state, state_path_for_record) = match resync_plugins() {
        Some((state, path)) => (state, Some(path)),
        None => (materialise::ResyncState::default(), None),
    };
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
    let local = collect::put_payload(&values, &input, &config);
    let session_payload = collect::session_payload(&local);
    let global_payload = collect::global_payload(&local);
    let t_put = Instant::now();
    let (put_session_ok, put_global_ok) = collect::publish_scanline(
        &mut comb_source,
        &session_payload,
        &global_payload,
        &values.workspace.project_root,
        &values.session.id,
    );
    let put_us = t_put.elapsed().as_micros();
    debug_log!(
        "comb: put session={} global={}",
        if put_session_ok { "ok" } else { "failed" },
        if put_global_ok { "ok" } else { "failed" }
    );

    let mut source = CachedSource::new(&mut comb_source);

    // Step 3: auto sources come from `state.sources` — scanline's own
    // persisted discovery, never from the daemon's cache listing.
    let (auto, seen) = materialise::build_auto_sources(&state.sources, &mut source);
    let plugin_names: HashSet<String> = state.sources.iter().map(|s| s.name.clone()).collect();
    debug_log!(
        "plugins: auto=[{}]",
        auto.iter()
            .map(|(id, src)| format!("{id}={src}"))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // Step 4.
    // `_sourced` rather than the plain reader: the widget path needs each
    // definition's provenance to tell a generated default (silent fallback
    // on an environmental failure) from a user override (loud) — spec §3.1's
    // carve-out.
    let templates = TemplateEngine::from_config(
        comb_config::user_virtual_fields_sourced(),
        std::env::vars().collect(),
        materialise::generated_path(),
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
