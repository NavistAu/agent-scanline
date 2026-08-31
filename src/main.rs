use std::io::Read;

use claude_scanline::{
    collect, config,
    layout::{statusline_width, terminal_width},
    render::{RenderInput, render},
    stdin, widgets,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Dispatch to refresh subcommand
    if args.get(1).map(String::as_str) == Some("refresh") {
        let source = args.get(2).map(String::as_str).unwrap_or("");
        let config = config::load_config();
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

    let verbose = args.iter().skip(1).any(|a| a == "--verbose");

    // Read stdin JSON
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let data: stdin::StdinData = match serde_json::from_str(&input) {
        Ok(d) => d,
        Err(_) => return,
    };

    let config = config::load_config();
    claude_scanline::debug::init(config.debug, verbose);

    let values = collect::collect(&data, &config);

    let sources = config::load_layout_sources();
    // Claude Code sets $COLUMNS to the full pane width but insets the
    // statusline itself — see `layout::CC_STATUSLINE_INSET`.
    let width = statusline_width(terminal_width());

    let mut defaults = config.custom_defaults();
    defaults.extend(config::session_color_defaults(values.session.color));

    let registry = |src: &str| widgets::native(src, &values);
    let render_input = RenderInput {
        layout_src: sources.layout.as_ref(),
        style_src: sources.style.as_ref(),
        defaults: &defaults,
        width,
        registry: &registry,
    };

    // Claude Code counts each `println!` as a separate status row, so every
    // row is printed on its own — never joined with an embedded `\n`.
    match render(&render_input) {
        Ok(out) => {
            for row in out.rows {
                println!("{row}");
            }
        }
        // A broken config must be visible (spec §7), not silently swallowed —
        // still exit 0 so Claude Code doesn't treat the statusline command
        // itself as failed.
        Err(e) => println!("claude-scanline: {e}"),
    }
}
