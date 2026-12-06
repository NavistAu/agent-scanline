use std::io::Read;
use std::time::{Duration, Instant, UNIX_EPOCH};

use claude_scanline::{
    bind::CombBinder,
    collect,
    comb::{self, Daemon, Memo},
    config, debug_log,
    layout::{statusline_width_for, terminal_width},
    materialise,
    render::{RenderInput, SourceFile, render},
    stdin,
    template::Templates,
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

/// Resyncs materialise's generated `10-scanline.toml` when anything it is
/// generated from has moved. The daemon reloads a changed drop-in in place,
/// and puts survive the reload, so this needs no ordering against the
/// connection. A no-op (one debug line) when `$HOME`/XDG can't resolve a
/// cache dir for the resync state.
fn resync_materialise(colors: &config::ColorConfig) {
    let Some(state_path) = materialise::state_path() else {
        debug_log!("materialise: disabled (no home)");
        return;
    };
    let mut state = materialise::load_state(&state_path);
    let outcome = materialise::resync_if_needed(&mut state, &state_path, colors);
    if outcome.ran {
        let file_status = if outcome.wrote {
            "file written"
        } else {
            "unchanged"
        };
        debug_log!("materialise: resync ran ({file_status})");
    } else {
        debug_log!("materialise: no resync");
    }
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
        // Printing nothing makes Claude Code drop the statusline with no clue why.
        Err(e) => {
            debug_log!("stdin: parse failed: {e}");
            println!("claude-scanline: unreadable status input: {e}");
            return;
        }
    };

    // Step 1: the drop-in the widgets render from.
    let t_resync = Instant::now();
    resync_materialise(&config.colors);
    let resync_us = t_resync.elapsed().as_micros();

    // Step 2: one session for the render, and the memo every read of the
    // render goes through — the natives' and the templates' alike.
    let mut comb = Memo::new(Daemon::connect());
    match comb.inner().down() {
        None => debug_log!("comb: connect ok"),
        Some(e) => debug_log!("comb: connect unavailable ({e})"),
    }

    // Feed claude-comb before anything can fail: a render bug must not cost the
    // other consumers the session's facts. Best effort, never affects the output.
    if let Ok(raw) = serde_json::from_str::<serde_json::Value>(&input) {
        let ok = collect::publish_statusline(&mut comb, &raw);
        debug_log!("comb: put claude_statusline ok={ok}");
    }

    let values = collect::collect(&data, &config, &mut comb);

    // Step 3: publish scanline.* — the session's facts at the locus root,
    // the global ones to the global entry.
    let payload = collect::put_payload(&values, &input);
    let t_put = Instant::now();
    let (put_session_ok, put_global_ok) = collect::publish_scanline(
        &mut comb,
        &collect::session_payload(&payload),
        &collect::global_payload(&payload),
        &values.workspace.root,
    );
    let put_us = t_put.elapsed().as_micros();
    debug_log!(
        "comb: put session={} global={}",
        if put_session_ok { "ok" } else { "failed" },
        if put_global_ok { "ok" } else { "failed" }
    );

    // Step 4: the templates, on the render's clock — the one the natives
    // read.
    let t_templates = Instant::now();
    let mut templates = Templates::new(
        &mut comb,
        &payload,
        &values.workspace.root,
        std::env::vars().collect(),
        UNIX_EPOCH + Duration::from_secs(values.now),
        comb::EXEC,
    );
    let templates_us = t_templates.elapsed().as_micros();

    let host = data.host();
    let sources = config::load_layout_sources_for(host);
    // Prefer `terminal_width` from stdin when the host provides it (agy);
    // otherwise probe `$COLUMNS` / tty. Each host gets its own frame inset.
    let raw_width = data
        .terminal_width
        .filter(|&w| w > 0)
        .unwrap_or_else(terminal_width);
    let width = statusline_width_for(raw_width, host);

    let mut defaults = config.custom_defaults();
    defaults.extend(config::session_color_defaults(values.session.color));

    // Step 5.
    let mut binder = CombBinder {
        values: &values,
        templates: &mut templates,
    };
    let mut render_input = RenderInput {
        layout_src: sources.layout.as_ref(),
        style_src: sources.style.as_ref(),
        defaults: &defaults,
        width,
        binder: &mut binder,
    };

    debug_log!("main: resync={resync_us}µs put={put_us}µs templates={templates_us}µs");

    let rendered = render(&mut render_input);
    debug_log!("comb: {} distinct reads this render", comb.asked());

    // Claude Code counts each `println!` as a separate status row, so every
    // row is printed on its own — never joined with an embedded `\n`.
    match rendered {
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

}
