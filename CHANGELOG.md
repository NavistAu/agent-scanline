# Changelog

All notable changes to `claude-scanline` will be documented in this file.

## [Unreleased]

### Added
- Native **Antigravity CLI (`agy`)** support with automatic host detection (`product: "antigravity"`), built-in `agy_layout.html`, `scanline.agy_activity` (mode pill `PLAN`/`EDITS`/`AUTO`, tool confirmation alerts, sandbox badge, background tasks/artifacts/queued inputs, live state dot), `scanline.agy_meta` (cost + subagent split, plan tier, non-git VCS), quota-bucket mapping to 5h/7d rate bars, transcript parsing for activity locus and cache hit rate, and `agy_statusline.<conversation_id>` publishing to comb.
- CI workflow (`cargo fmt`, `cargo clippy`, `cargo test`), `LICENSE`, `CODE_OF_CONDUCT.md`, `CONTRIBUTING.md`, and `SECURITY.md`.

### Changed
- Updated `libbeachcomber` dependency to `0.11` from crates.io and removed the temporary local `[patch.crates-io]` path override.

## [0.1.0] - 2026-03-30

### Added
- Configurable HTML/CSS ANSI statusline for Claude Code with flexbox layout (`taffy`), `@container` queries, background data refresh, beachcomber (`comb`) integration, and Claude Code plugin packaging.
