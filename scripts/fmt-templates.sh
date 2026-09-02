#!/usr/bin/env bash
# Formats (or checks) the generated-default jinja templates in src/templates/.
#
# These files are emitted VERBATIM into beachcomber's conf.d/10-scanline.toml,
# so their on-disk shape is the shape a user reads. djlint indents `{% if %}`/
# `{% for %}` bodies and is idempotent; every tag in these templates carries
# `{%-`/`-%}` (or `{{-`/`-}}`) whitespace control on both edges, so the
# indentation it adds is eaten at render time and the output stays
# byte-identical. `tests/generated_equivalence_test.rs` is the real arbiter of
# that — it renders every template cell-for-cell against its native widget.
#
#   scripts/fmt-templates.sh            reformat in place
#   scripts/fmt-templates.sh --check    fail (exit 1) if anything is unformatted
#
# Exits 127 — distinct from djlint's own 1 — when uv/djlint can't be reached at
# all, so `tests/templates_fmt_test.rs` can skip rather than fail on a machine
# without uv or without network.
#
# Two djlint options are load-bearing rather than taste:
#   --no-function-formatting / --no-set-formatting  djlint otherwise injects a
#     stray space before a closing paren inside `{{ … }}` (`fg(th.dir) )`).
#     Harmless to jinja, but the point of this pass is readability.
# One construct djlint cannot be trusted with, so it is not written any more:
# an untrimmed `{%- if x %} {% endif -%}` whose payload is the literal space
# between the tags. djlint splits that across two lines, turning the space into
# a newline plus an indent. Say `{{- (" " if x else "") -}}` instead.
set -euo pipefail

DJLINT_VERSION=1.36.4

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

mode=--reformat
if [[ ${1:-} == --check ]]; then
	mode=--check
elif [[ $# -gt 0 ]]; then
	echo "usage: ${BASH_SOURCE[0]} [--check]" >&2
	exit 2
fi

if ! command -v uvx >/dev/null 2>&1; then
	echo "fmt-templates: uvx not found — skipping (install uv to enforce template formatting)" >&2
	exit 127
fi
if ! uvx --from "djlint==$DJLINT_VERSION" djlint --version >/dev/null 2>&1; then
	echo "fmt-templates: djlint $DJLINT_VERSION unavailable (offline?) — skipping" >&2
	exit 127
fi

exec uvx --from "djlint==$DJLINT_VERSION" djlint \
	--profile=jinja \
	--extension=jinja \
	--indent=4 \
	--no-function-formatting \
	--no-set-formatting \
	"$mode" \
	"$root/src/templates/"
