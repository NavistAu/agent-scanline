// Task 6: computed styles (src/style/cascade.rs).

use std::collections::HashMap;

use claude_scanline::color::Rgb;
use claude_scanline::config::AppConfig;
use claude_scanline::markup::parse_layout;
use claude_scanline::style::cascade::{ContainerWidths, StyledNode, StyledTree, compute};
use claude_scanline::style::parse::{StyleSource, parse_stylesheet};
use claude_scanline::style::value::{
    Align, BorderStyle, Display, FlexDirection, Length, LengthAuto, TextAlign,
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
    let root =
        parse_layout(r#"<statusline><box style="color: var(--a)"></box></statusline>"#).unwrap();
    let sheet = parse_stylesheet(":root { --a: var(--b); --b: var(--a); }").unwrap();
    assert!(compute(&root, &sheet, &[], &root_widths(200)).is_err());
}

#[test]
fn config_colors_become_root_vars_and_palette() {
    let app_config = AppConfig::default();
    let defaults = app_config.custom_defaults();
    let root = parse_layout("<statusline></statusline>").unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let out = compute(&root, &sheet, &defaults, &root_widths(200)).unwrap();

    let vars = &out.tree.root().vars;
    assert_eq!(vars.get("--green"), Some(&app_config.colors.green.to_hex()));

    let palette = out.tree.palette(0);
    assert_eq!(palette.green, app_config.colors.green);
    assert_eq!(palette.red, app_config.colors.red);
}

#[test]
fn lint_rejects_content_sized_container() {
    let root =
        parse_layout(r#"<statusline><box style="container-type: inline-size"></box></statusline>"#)
            .unwrap();
    let sheet = parse_stylesheet("").unwrap();
    let err = compute(&root, &sheet, &[], &root_widths(200)).unwrap_err();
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
    <widgets-auto class="plugin"/>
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
