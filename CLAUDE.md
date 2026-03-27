# claude-statusline

## Toolchain

This project uses **mise** for toolchain management (see `mise.toml`).
Run `mise install` if a required tool version is missing.

## Build

- `cargo build` for debug
- `cargo build --release` for optimized binary
- `cargo test` to run all tests

## Architecture

Single binary, two modes:
- Default: reads Claude Code JSON from stdin, outputs ANSI statusline to stdout
- `refresh <source>`: background subprocess that fetches one cached data source

Render path is synchronous only — no network calls. Network happens in detached refresh subprocesses.
