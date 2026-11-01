// The two guards that keep `src/templates/*.jinja` honest.
//
// **Duplication.** libbeachcomber's `eval` compiles one standalone expression
// with no loader, so a template cannot `{% include %}` anything: a fragment
// two templates share is COPIED into both files, fenced by a pair of jinja
// comments (`{#- <name>:begin -#}` … `{#- <name>:end -#}`). These tests are
// what stops the copies drifting — they run everywhere, no tooling needed.
//
// **Formatting.** `scripts/fmt-templates.sh --check` re-runs the pinned djlint
// in check mode. It needs `uvx`, so it SKIPS (with a printed note) rather than
// fails on a machine without uv or without network; a dev box or CI runner
// with uv gets real enforcement.
//
// Neither of these is the semantic gate — `tests/generated_equivalence_test.rs`
// is, by rendering every template cell-for-cell against its native widget.
// These two only keep the source readable and the copies in step.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

/// The twelve row primitives, one `<field>.jinja` each — a plain literal
/// rather than an import, so the file set is pinned independently of
/// `materialise`'s own list (same convention as `tests/materialise_test.rs`).
const GENERATED_ROW_PRIMITIVES: &[&str] = &[
    "context_bar",
    "model",
    "rate_5h",
    "rate_7d",
    "git_changes",
    "git_branch",
    "claude_changes",
    "cwd",
    "api_sparkline",
    "api_status",
    "cache_hit",
    "cache_churn",
];

/// Every fenced shared block and how many copies of it exist, pinned. The
/// count matters as much as the equality: a block that quietly loses a copy
/// (an inlined bar, say) still passes an all-copies-match test.
///
/// `bar-cells` at 7: context_bar, model, rate_5h's overage arm, and two inside
/// each of the two `dual-bar` copies.
const SHARED_BLOCKS: &[(&str, usize)] = &[
    ("bar-cells", 8),
    ("defer", 5),
    ("dual-bar", 2),
    ("parse-iso", 2),
    ("rate-preamble", 2),
    ("status-color", 2),
    ("time-str", 3),
    ("usage-color", 3),
];

fn templates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/templates")
}

fn template_files() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(templates_dir())
        .expect("src/templates must exist")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jinja"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// One fenced copy: where it came from, and its body with each line's leading
/// whitespace stripped.
///
/// Dedenting is deliberate, not laziness. djlint indents a block to whatever
/// nesting depth it sits at — `dual-bar` is inside rate_5h's `{%- else -%}`
/// and at top level in rate_7d, so those two copies differ by exactly four
/// leading spaces per line. Indentation between trimmed tags is render-neutral
/// (every tag in these templates carries `{%-`/`-%}` or `{{-`/`-}}` on both
/// edges), so it is the one difference that must not count as drift.
struct Copy {
    file: String,
    line: usize,
    body: String,
}

/// Every `{#- name:begin -#}` … `{#- name:end -#}` pair across every template,
/// grouped by name. A nested block of a *different* name is part of the outer
/// block's body, which is what makes `dual-bar` (containing a `usage-color`, a
/// `time-str` and two `bar-cells`) comparable as one unit.
fn extract_blocks() -> BTreeMap<String, Vec<Copy>> {
    let mut blocks: BTreeMap<String, Vec<Copy>> = BTreeMap::new();
    for (file, text) in template_files() {
        let lines: Vec<&str> = text.lines().collect();
        let mut open: Vec<(String, usize)> = Vec::new();
        for (i, raw) in lines.iter().enumerate() {
            let t = raw.trim();
            let Some(rest) = t
                .strip_prefix("{#-")
                .and_then(|r| r.strip_suffix("-#}"))
                .map(str::trim)
            else {
                continue;
            };
            if let Some(name) = rest.strip_suffix(":begin") {
                open.push((name.to_string(), i));
            } else if let Some(name) = rest.strip_suffix(":end") {
                let pos = open
                    .iter()
                    .rposition(|(n, _)| n == name)
                    .unwrap_or_else(|| panic!("{file}:{}: `{name}:end` with no open begin", i + 1));
                let (_, start) = open.remove(pos);
                let body = lines[start + 1..i]
                    .iter()
                    .map(|l| l.trim_start())
                    .collect::<Vec<_>>()
                    .join("\n");
                blocks.entry(name.to_string()).or_default().push(Copy {
                    file: file.clone(),
                    line: start + 1,
                    body,
                });
            }
        }
        assert!(
            open.is_empty(),
            "{file}: unclosed shared-block fences: {:?}",
            open.iter().map(|(n, _)| n).collect::<Vec<_>>()
        );
    }
    blocks
}

#[test]
fn shared_block_copies_are_identical() {
    for (name, copies) in extract_blocks() {
        let first = &copies[0];
        for c in &copies[1..] {
            assert_eq!(
                c.body, first.body,
                "shared block `{name}` has drifted: {}:{} differs from {}:{}",
                c.file, c.line, first.file, first.line
            );
        }
    }
}

#[test]
fn shared_blocks_have_the_pinned_number_of_copies() {
    let blocks = extract_blocks();
    let found: Vec<(String, usize)> = blocks
        .iter()
        .map(|(name, copies)| (name.clone(), copies.len()))
        .collect();
    let expected: Vec<(String, usize)> = SHARED_BLOCKS
        .iter()
        .map(|(n, c)| ((*n).to_string(), *c))
        .collect();
    assert_eq!(
        found, expected,
        "the shared-block census moved — update SHARED_BLOCKS if that was intended"
    );
}

#[test]
fn every_primitive_has_a_template_file_and_nothing_else_does() {
    let mut found: Vec<String> = template_files()
        .into_iter()
        .map(|(name, _)| name.trim_end_matches(".jinja").to_string())
        .collect();
    found.sort();
    let mut expected: Vec<String> = GENERATED_ROW_PRIMITIVES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    expected.sort();
    assert_eq!(
        found, expected,
        "src/templates/*.jinja must be exactly one file per generated primitive"
    );
}

/// Skipped — loudly, not silently — when `uvx` or the pinned djlint can't be
/// reached (exit 127 from the script, distinct from djlint's own 1).
#[test]
fn templates_are_djlint_formatted() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/fmt-templates.sh");
    let out = match Command::new("bash").arg(&script).arg("--check").output() {
        Ok(out) => out,
        Err(e) => {
            println!("skipping: could not run {}: {e}", script.display());
            return;
        }
    };
    if out.status.code() == Some(127) {
        println!(
            "skipping: {}",
            String::from_utf8_lossy(&out.stderr).trim_end()
        );
        return;
    }
    assert!(
        out.status.success(),
        "src/templates/*.jinja is not djlint-formatted — run scripts/fmt-templates.sh\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}
