# Security Policy

## Reporting a vulnerability

Report privately via GitHub Security Advisories:
`https://github.com/navistau/claude-scanline/security/advisories/new`

Do not open a public issue for a suspected vulnerability.

## Supported versions

Only the latest release is supported. Please upgrade before reporting, if possible.

## In scope

- The `claude-scanline` binary (stdin/transcript parsing, config/layout/CSS loading, comb publishing, and background cache refreshes).
- The plugin install hook (`plugin/hooks/ensure-binary.sh`) binary-download path.

## Out of scope

- Claude Code, Antigravity CLI, or beachcomber (`comb`) themselves — report those upstream.
- Vulnerabilities in third-party crates — report upstream; a heads-up here is welcome so dependencies can be bumped.
