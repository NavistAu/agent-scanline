use std::io::Read;

use claude_scanline::{
    bind::NativeBinder,
    collect,
    comb::{self, Source},
    config, debug_log,
    layout::{statusline_width, terminal_width},
    render::{RenderInput, SourceFile, render},
    stdin,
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

    // Publish scanline.* for comb templates (spec §6). The locus root is the
    // activity locus `collect` already resolved into `workspace.project_root`
    // (raw path, not the display form); no locus means an empty string.
    // Simple connect-then-put here — Task 9 reorders this around resync.
    let locus_root = (!values.workspace.project_root.is_empty())
        .then(|| std::path::Path::new(&values.workspace.project_root));
    let mut comb_source = comb::CombSource::connect(locus_root);
    let put_payload = collect::put_payload(&values, &input);
    if !comb_source.put("scanline", put_payload, Some("5s")) {
        debug_log!("comb: put failed");
    }

    let sources = config::load_layout_sources();
    // Claude Code sets $COLUMNS to the full pane width but insets the
    // statusline itself — see `layout::CC_STATUSLINE_INSET`.
    let width = statusline_width(terminal_width());

    let mut defaults = config.custom_defaults();
    defaults.extend(config::session_color_defaults(values.session.color));

    let mut binder = NativeBinder { values: &values };
    let mut render_input = RenderInput {
        layout_src: sources.layout.as_ref(),
        style_src: sources.style.as_ref(),
        defaults: &defaults,
        width,
        binder: &mut binder,
    };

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
}
