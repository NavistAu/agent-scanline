# Contributing to claude-scanline

Thanks for your interest in contributing!

## Getting started

```sh
git clone https://github.com/navistau/claude-scanline.git
cd claude-scanline
cargo test
cargo build --release
```

## Checks before opening a PR

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Branch workflow

- **`develop`** is the integration branch — open PRs against `develop`.
- **`main`** is the release branch; merges from `develop` to `main` are gated on CI.

## Scope & design bar

- Keep statusline renders fast and non-blocking (network refreshes happen asynchronously in background helpers or via `comb`).
- Malformed or partial stdin payloads must degrade gracefully rather than blanking the statusline.
- Keep new config options optional with sensible defaults.
