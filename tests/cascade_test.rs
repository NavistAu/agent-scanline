// Task 6: computed styles (src/style/cascade.rs).

use std::collections::HashMap;

use claude_scanline::color::Rgb;
use claude_scanline::config::AppConfig;
use claude_scanline::markup::parse_layout;
use claude_scanline::style::cascade::{ContainerWidths, StyledNode, StyledTree, compute};
use claude_scanline::style::parse::{DeclTarget, Declaration, StyleSource, parse_stylesheet};
use claude_scanline::style::value::{
    Align, BorderStyle, Display, FlexDirection, Length, LengthAuto, Property, TextAlign,
};

fn root_widths(w: usize) -> ContainerWidths {
    let mut m = HashMap::new();
    m.insert(0, w);
    m
}

fn find_by_id<'t>(tree: &'t StyledTree, id: &str) -> &'t StyledNode {
    tree.nodes
        .iter()
        .find(|n| n.node.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no node with id {id:?}"))
}

fn find_by_class<'t>(tree: &'t StyledTree, class: &str) -> &'t StyledNode {
    tree.nodes
        .iter()
        .find(|n| n.node.classes.iter().any(|c| c == class))
        .unwrap_or_else(|| panic!("no node with class {class:?}"))
}

/// `var(--a, var(--a, var(--a, ... "red" ...)))`, `n` levels deep, where
/// `--a` is always undefined — each substitution pass strips exactly one
/// wrapper, so this resolves to `"red"` in exactly `n` passes (or errors if
/// `n` exceeds the 8-pass cap).
fn var_fallback_chain(n: u32) -> String {
    let mut s = "red".to_string();
    for _ in 0..n {
        s = format!("var(--a, {s})");
    }
    s
}

#[test]
fn ua_defaults_apply() {
    let root = parse_layout("<statusline><row><box></box></row></statusline>").unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(999)).unwrap();

    let statusline = out.tree.root();
    assert_eq!(statusline.layout.display, Display::Flex);
    assert_eq!(statusline.layout.flex_direction, FlexDirection::Column);
    assert_eq!(statusline.layout.flex_grow, 0.0);
    assert_eq!(statusline.layout.flex_shrink, 1.0);
    assert_eq!(statusline.layout.flex_basis, LengthAuto::Auto);
    assert_eq!(statusline.layout.align_items, Align::Stretch);
    assert_eq!(statusline.layout.align_content, Align::Stretch);
    assert_eq!(statusline.layout.width, LengthAuto::Auto);
    assert_eq!(statusline.paint.text_align, TextAlign::Left);
    assert!(!statusline.paint.ellipsis);
    assert_eq!(statusline.paint.border_style, BorderStyle::Solid);
    assert_eq!(statusline.paint.color, None);

    let row = &out.tree.nodes[1];
    assert_eq!(row.layout.display, Display::Flex);
    assert_eq!(row.layout.flex_direction, FlexDirection::Row);

    let box_node = &out.tree.nodes[2];
    assert_eq!(box_node.layout.display, Display::Flex);
    assert_eq!(box_node.layout.flex_direction, FlexDirection::Row);
}

#[test]
fn specificity_beats_order() {
    let root = parse_layout(r#"<statusline><box id="x" class="y"></box></statusline>"#).unwrap();
    // The id rule comes first in source order but has higher specificity
    // than the class rule that follows it — specificity must still win.
    let sheet = parse_stylesheet("#x { color: blue; } .y { color: red; }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let box_node = find_by_id(&out.tree, "x");
    assert_eq!(box_node.paint.color, Some(Rgb(0x00, 0x00, 0xff)));
}

#[test]
fn order_breaks_ties() {
    let root = parse_layout(r#"<statusline><box class="y"></box></statusline>"#).unwrap();
    let sheet = parse_stylesheet(".y { color: red; } .y { color: blue; }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let box_node = find_by_class(&out.tree, "y");
    assert_eq!(box_node.paint.color, Some(Rgb(0x00, 0x00, 0xff)));
}

#[test]
fn inline_beats_stylesheet() {
    let root =
        parse_layout(r#"<statusline><box class="y" style="color: green"></box></statusline>"#)
            .unwrap();
    let sheet = parse_stylesheet(".y { color: red; }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let box_node = find_by_class(&out.tree, "y");
    assert_eq!(box_node.paint.color, Some(Rgb(0x00, 0x80, 0x00)));
}

#[test]
fn matching_container_beats_any_specificity() {
    let root =
        parse_layout(r#"<statusline><box id="status" class="foo"></box></statusline>"#).unwrap();
    // The unconditioned rule has much higher specificity (id + class) than
    // the containered one (class only), but a matching @container rule
    // beats any specificity per spec §4.
    let sheet = parse_stylesheet(
        "#status.foo { display: flex; }\n\
         @container (max-width: 200) { .foo { display: none } }",
    )
    .unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(150)).unwrap();
    let node = find_by_id(&out.tree, "status");
    assert_eq!(node.layout.display, Display::None);
}

#[test]
fn non_matching_container_rule_is_ignored() {
    let root =
        parse_layout(r#"<statusline><box id="status" class="foo"></box></statusline>"#).unwrap();
    let sheet = parse_stylesheet(
        "#status.foo { display: flex; }\n\
         @container (max-width: 200) { .foo { display: none } }",
    )
    .unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(300)).unwrap();
    let node = find_by_id(&out.tree, "status");
    assert_eq!(node.layout.display, Display::Flex);
    assert!(!out.needs_tier2);
}

#[test]
fn unknown_container_width_sets_needs_tier2() {
    let root = parse_layout(
        r#"<statusline><box id="inner" style="container-type: inline-size; width: 10">
             <box class="target"></box>
           </box></statusline>"#,
    )
    .unwrap();
    let sheet = parse_stylesheet("@container (max-width: 50) { .target { color: red } }").unwrap();
    // Root width is known but the inner container's own width is not.
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert!(out.needs_tier2);
    let target = find_by_class(&out.tree, "target");
    assert_eq!(target.paint.color, None);
}

#[test]
fn named_container_absent_never_matches_and_no_tier2() {
    let root = parse_layout(r#"<statusline><box class="target"></box></statusline>"#).unwrap();
    let sheet =
        parse_stylesheet("@container foo (max-width: 50) { .target { color: red } }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert!(!out.needs_tier2);
    let target = find_by_class(&out.tree, "target");
    assert_eq!(target.paint.color, None);
}

#[test]
fn inherited_props_only() {
    let root = parse_layout(
        r#"<statusline><box style="color: red; width: 10"><text></text></box></statusline>"#,
    )
    .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let text = &out.tree.nodes[2];
    assert_eq!(text.paint.color, Some(Rgb(0xff, 0x00, 0x00)));
    assert_eq!(text.layout.width, LengthAuto::Auto);
}

#[test]
fn var_with_fallback_and_without() {
    let root = parse_layout(
        r#"<statusline>
             <box id="a" style="color: var(--missing, green)"></box>
             <box id="b" style="color: var(--defined)"></box>
           </statusline>"#,
    )
    .unwrap();
    let sheet = parse_stylesheet(":root { --defined: blue; }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(
        find_by_id(&out.tree, "a").paint.color,
        Some(Rgb(0x00, 0x80, 0x00))
    );
    assert_eq!(
        find_by_id(&out.tree, "b").paint.color,
        Some(Rgb(0x00, 0x00, 0xff))
    );
}

#[test]
fn inline_custom_property_is_visible_to_inline_var_and_children() {
    let root = parse_layout(
        r#"<statusline>
             <box id="a" style="--x: red; color: var(--x)">
               <text id="t" style="color: var(--x)"></text>
             </box>
           </statusline>"#,
    )
    .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(
        find_by_id(&out.tree, "a").paint.color,
        Some(Rgb(0xff, 0x00, 0x00))
    );
    assert_eq!(
        find_by_id(&out.tree, "t").paint.color,
        Some(Rgb(0xff, 0x00, 0x00))
    );
}

#[test]
fn shorthand_expands_after_var_substitution() {
    let root = parse_layout(r#"<statusline><box style="padding: var(--pad)"></box></statusline>"#)
        .unwrap();
    let sheet = parse_stylesheet(":root { --pad: 1 2; }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let box_node = &out.tree.nodes[1];
    assert_eq!(box_node.layout.padding.top, Length::Cells(1));
    assert_eq!(box_node.layout.padding.right, Length::Cells(2));
    assert_eq!(box_node.layout.padding.bottom, Length::Cells(1));
    assert_eq!(box_node.layout.padding.left, Length::Cells(2));
}

#[test]
fn unresolved_var_is_load_error_with_position() {
    let root =
        parse_layout(r#"<statusline><box style="color: var(--nope)"></box></statusline>"#).unwrap();
    let box_line = root.children[0].line;
    let box_col = root.children[0].col;
    let sheet = parse_stylesheet("").unwrap();
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
    assert_eq!(err.source, StyleSource::Inline);
    assert_eq!(err.line, box_line);
    assert_eq!(err.col, box_col);
    assert!(
        err.message.contains("--nope"),
        "message was {:?}",
        err.message
    );
}

#[test]
fn var_cycle_is_error() {
    // A genuine mutual reference between two custom properties (`--a: var(--b);
    // --b: var(--a);`) can no longer even be constructed: vars resolve at
    // definition time against what's already in scope (see
    // `unresolvable_var_in_custom_property_errors_at_its_declaration`), so
    // whichever is declared first fails immediately as an unresolved
    // forward reference — there's no way to get both names into scope
    // first. A fallback chain deep enough to outrun the substitution cap is
    // the remaining way to hit "cycle or too many levels": each pass peels
    // one wrapper off `var(--a, var(--a, ...))`, so a chain this deep
    // cannot fully unwind within 8 passes.
    let chain = var_fallback_chain(20);
    let root = parse_layout(&format!(
        r#"<statusline><box style="color: {chain}"></box></statusline>"#
    ))
    .unwrap();
    let box_line = root.children[0].line;
    let box_col = root.children[0].col;
    let sheet = parse_stylesheet("").unwrap();
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
    assert_eq!(err.source, StyleSource::Inline);
    assert_eq!(err.line, box_line);
    assert_eq!(err.col, box_col);
    assert!(
        err.message.contains("cycle"),
        "message was {:?}",
        err.message
    );
    assert!(
        err.message.contains("var("),
        "message was {:?}",
        err.message
    );
}

#[test]
fn var_fallback_seven_levels_resolves_within_cap() {
    let chain = var_fallback_chain(7);
    let root = parse_layout(&format!(
        r#"<statusline><box style="color: {chain}"></box></statusline>"#
    ))
    .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(out.tree.nodes[1].paint.color, Some(Rgb(0xff, 0x00, 0x00)));
}

#[test]
fn var_fallback_nine_levels_exceeds_cap() {
    let chain = var_fallback_chain(9);
    let root = parse_layout(&format!(
        r#"<statusline><box style="color: {chain}"></box></statusline>"#
    ))
    .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    assert!(compute(&root, &sheet, &[], &root_widths(200)).is_err());
}

#[test]
fn unterminated_var_call_is_error() {
    let root =
        parse_layout(r#"<statusline><box style="color: var(--x"></box></statusline>"#).unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
    assert!(
        err.message.contains("unterminated"),
        "message was {:?}",
        err.message
    );
}

#[test]
fn var_call_requires_identifier_boundary() {
    // "notavar(--x)" must not be mistaken for a var() call just because it
    // ends in the substring "var(--x)" — --x is undefined, so treating it
    // as a real call would error; the raw text should pass through
    // untouched instead.
    let root = parse_layout("<statusline></statusline>").unwrap();
    let sheet = parse_stylesheet(":root { --weird: notavar(--x); }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(
        out.tree.root().vars.get("--weird"),
        Some(&"notavar(--x)".to_string())
    );
}

#[test]
fn vars_resolve_var_chains_at_definition_time() {
    // `--red: var(--brand)` must resolve against `--brand` right away
    // (`--brand` is declared first, so it's already in scope) — the palette
    // built from `vars` later must see the fully-resolved literal, not an
    // unexpanded `var(--brand)`.
    let root = parse_layout("<statusline></statusline>").unwrap();
    let sheet = parse_stylesheet(":root { --brand: #ff0000; --red: var(--brand); }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(
        out.tree.root().vars.get("--red"),
        Some(&"#ff0000".to_string())
    );
    assert_eq!(out.tree.palette(0).red, Rgb(0xff, 0x00, 0x00));
}

#[test]
fn unresolvable_var_in_custom_property_errors_at_its_declaration() {
    let root = parse_layout("<statusline></statusline>").unwrap();
    let sheet = parse_stylesheet(":root { --a: var(--nope); }").unwrap();
    let decl_pos = (
        sheet.rules[0].declarations[0].line,
        sheet.rules[0].declarations[0].col,
    );
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
    assert_eq!(err.source, StyleSource::Stylesheet);
    assert_eq!((err.line, err.col), decl_pos);
    assert!(
        err.message.contains("--nope"),
        "message was {:?}",
        err.message
    );
}

#[test]
fn config_colors_become_root_vars_and_palette() {
    let app_config = AppConfig::default();
    let defaults = app_config.custom_defaults();
    let root = parse_layout("<statusline></statusline>").unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &defaults, &root_widths(200)).unwrap();

    let vars = &out.tree.root().vars;
    let palette = out.tree.palette(0);
    let c = &app_config.colors;
    for (name, expected) in [
        ("--green", c.green),
        ("--yellow", c.yellow),
        ("--orange", c.orange),
        ("--red", c.red),
        ("--blue", c.blue),
        ("--purple", c.purple),
        ("--cyan", c.cyan),
        ("--dir", c.dir),
        ("--bar-empty", c.bar_empty),
        ("--bar-dark-fg", c.bar_dark_fg),
        ("--bar-label-fg", c.bar_label_fg),
    ] {
        assert_eq!(
            vars.get(name),
            Some(&expected.to_hex()),
            "vars[{name}] round-trip"
        );
    }
    assert_eq!(palette.green, c.green);
    assert_eq!(palette.yellow, c.yellow);
    assert_eq!(palette.orange, c.orange);
    assert_eq!(palette.red, c.red);
    assert_eq!(palette.blue, c.blue);
    assert_eq!(palette.purple, c.purple);
    assert_eq!(palette.cyan, c.cyan);
    assert_eq!(palette.dir, c.dir);
    assert_eq!(palette.bar_empty, c.bar_empty);
    assert_eq!(palette.bar_dark_fg, c.bar_dark_fg);
    assert_eq!(palette.bar_label_fg, c.bar_label_fg);
}

#[test]
fn lint_rejects_content_sized_container() {
    // container-type set from an INLINE style: the lint error must carry
    // that source, not a hardcoded Stylesheet.
    let root =
        parse_layout(r#"<statusline><box style="container-type: inline-size"></box></statusline>"#)
            .unwrap();
    let box_line = root.children[0].line;
    let box_col = root.children[0].col;
    let sheet = parse_stylesheet("").unwrap();
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
    assert_eq!(err.source, StyleSource::Inline);
    assert_eq!(err.line, box_line);
    assert_eq!(err.col, box_col);
    assert!(
        err.message.contains("inline-size"),
        "message was {:?}",
        err.message
    );
}

#[test]
fn lint_accepts_fixed_width_container() {
    let root = parse_layout(
        r#"<statusline>
             <box style="container-type: inline-size; width: 10"></box>
             <box style="container-type: inline-size; flex-basis: 5; flex-grow: 0"></box>
           </statusline>"#,
    )
    .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    assert!(compute(&root, &sheet, &[], &root_widths(200)).is_ok());
}

#[test]
fn spec_example_computes() {
    // §4's example layout and stylesheet, verbatim (same stylesheet the
    // style_test spec_example test parses).
    let layout = r#"
<statusline>
  <row style="height: 2">
    <widget id="context" src="scanline.context"/>
    <widget id="rate-limits" src="scanline.rate"/>
    <box id="workspace">
      <text>{{ scanline.workspace.path }}</text>
      <text class="branch">{{ scanline.git.branch }}</text>
    </box>
    <widget id="status" src="scanline.api_status"/>
    <widget id="clock" src="chronoclaude.widgets.clock" class="plugin"/>
  </row>
</statusline>
"#;
    let style = "\
:root      { --session-color: #7aa2f7; --green: #9ece6a; }
#workspace { flex-grow: 1; min-width: 20 }
.branch    { color: cyan }
.plugin    { flex-shrink: 1; min-width: 6 }

@container (max-width: 100) { #status { display: none } }
@container (max-width: 80)  { .plugin { display: none } }
";
    let root = parse_layout(layout).unwrap();
    let sheet = parse_stylesheet(style).unwrap();
    // Between the two breakpoints: #status hides, .plugin stays visible
    // (its own unconditioned min-width rule still applies).
    let out = compute(&root, &sheet, &[], &root_widths(90)).unwrap();
    assert!(!out.needs_tier2);

    let status = find_by_id(&out.tree, "status");
    assert_eq!(status.layout.display, Display::None);

    let plugin = find_by_class(&out.tree, "plugin");
    assert_eq!(plugin.layout.display, Display::Flex);
    assert_eq!(plugin.layout.flex_shrink, 1.0);
    assert_eq!(plugin.layout.min_width, LengthAuto::Len(Length::Cells(6)));

    let workspace = find_by_id(&out.tree, "workspace");
    assert_eq!(workspace.layout.flex_grow, 1.0);
    assert_eq!(
        workspace.layout.min_width,
        LengthAuto::Len(Length::Cells(20))
    );

    let branch = find_by_class(&out.tree, "branch");
    assert_eq!(branch.paint.color, Some(Rgb(0x00, 0xff, 0xff)));

    let vars = &out.tree.root().vars;
    assert_eq!(vars.get("--session-color"), Some(&"#7aa2f7".to_string()));
    assert_eq!(vars.get("--green"), Some(&"#9ece6a".to_string()));
}

// ─── Task 5: miss semantics — collapse and defaults ─────────────────────────

#[test]
fn collapsed_node_without_width_is_display_none() {
    let mut root = parse_layout(r#"<statusline><box id="target"></box></statusline>"#).unwrap();
    root.children[0].collapsed = true;
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let target = find_by_id(&out.tree, "target");
    assert_eq!(target.layout.display, Display::None);
}

#[test]
fn collapsed_node_with_stylesheet_min_width_stays() {
    let mut root = parse_layout(r#"<statusline><box id="target"></box></statusline>"#).unwrap();
    root.children[0].collapsed = true;
    // An author-written stylesheet rule holds the gap open even on a miss
    // (spec §3: "A plugin-declared min_width ... does not reserve space for
    // an absent one" — but a *stylesheet* min-width still does).
    let sheet = parse_stylesheet("#target { min-width: 5 }").unwrap();
    let out = compute(&root, &sheet, &[], &root_widths(200)).unwrap();
    let target = find_by_id(&out.tree, "target");
    assert_ne!(target.layout.display, Display::None);
    assert_eq!(target.layout.min_width, LengthAuto::Len(Length::Cells(5)));
}

#[test]
fn node_defaults_lose_to_stylesheet() {
    let make_defaults = || {
        vec![Declaration {
            property: DeclTarget::Prop(Property::MinWidth),
            raw: "8".to_string(),
            line: 1,
            col: 1,
        }]
    };

    // With no competing stylesheet rule, the default does apply.
    let mut undisputed =
        parse_layout(r#"<statusline><box id="target"></box></statusline>"#).unwrap();
    undisputed.children[0].defaults = make_defaults();
    let out = compute(
        &undisputed,
        &parse_stylesheet("").unwrap(),
        &[],
        &root_widths(200),
    )
    .unwrap();
    assert_eq!(
        find_by_id(&out.tree, "target").layout.min_width,
        LengthAuto::Len(Length::Cells(8))
    );

    // A stylesheet rule targeting the same property beats it.
    let mut contested =
        parse_layout(r#"<statusline><box id="target"></box></statusline>"#).unwrap();
    contested.children[0].defaults = make_defaults();
    let sheet = parse_stylesheet("#target { min-width: 20 }").unwrap();
    let out = compute(&contested, &sheet, &[], &root_widths(200)).unwrap();
    assert_eq!(
        find_by_id(&out.tree, "target").layout.min_width,
        LengthAuto::Len(Length::Cells(20))
    );
}
