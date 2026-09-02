use claude_scanline::markup::{NodeKind, parse_layout};

// ─── Test: NodeKind tag round-trip ──────────────────────────────────────────

#[test]
fn node_kind_tag_and_from_tag_round_trip() {
    let kinds = [
        NodeKind::Statusline,
        NodeKind::Row,
        NodeKind::Box,
        NodeKind::Widget,
        NodeKind::Text,
    ];
    for k in kinds {
        assert_eq!(NodeKind::from_tag(k.tag()), Some(k));
    }
    assert_eq!(NodeKind::from_tag("bogus"), None);
}

// ─── Behaviour 1: roxmltree parse errors map to MarkupError ─────────────────

#[test]
fn unclosed_tag_is_a_markup_error() {
    let err = parse_layout("<statusline><row></statusline>").unwrap_err();
    // roxmltree reports the position of the mismatched close tag.
    assert_eq!(err.line, 1);
    assert_eq!(err.col, 18);
    assert!(!err.message.is_empty());
    assert_eq!(
        format!("{}", err),
        format!("{}:{}: {}", err.line, err.col, err.message)
    );
}

#[test]
fn doctype_is_rejected() {
    // `Document::parse` disallows DTDs by default, which is also the
    // billion-laughs guard: no entity expansion ever happens.
    let src = "<!DOCTYPE statusline [<!ENTITY x \"y\">]><statusline></statusline>";
    assert!(parse_layout(src).is_err());
}

// ─── Behaviour 2: root element must be <statusline> ─────────────────────────

#[test]
fn wrong_root_element_is_an_error() {
    let err = parse_layout("<row></row>").unwrap_err();
    assert_eq!(
        err.message,
        "root element must be <statusline>, found <row>"
    );
    assert_eq!(err.line, 1);
    assert_eq!(err.col, 1);
}

// ─── Behaviour 3: unknown tags, including namespaced ones ───────────────────

#[test]
fn unknown_tag_is_an_error() {
    let err = parse_layout("<statusline><frobnicate/></statusline>").unwrap_err();
    assert_eq!(err.message, "unknown tag <frobnicate>");
}

#[test]
fn namespaced_tag_is_unknown() {
    let err =
        parse_layout(r#"<statusline xmlns:a="urn:x"><a:row></a:row></statusline>"#).unwrap_err();
    assert_eq!(err.message, "unknown tag <row> in namespace \"urn:x\"");
}

#[test]
fn default_namespace_root_message_names_the_namespace() {
    let err = parse_layout(r#"<statusline xmlns="urn:y"></statusline>"#).unwrap_err();
    assert_eq!(
        err.message,
        "root element must be <statusline>, found <statusline> in namespace \"urn:y\""
    );
}

// ─── Behaviour 4: attribute whitelist, src required/forbidden, class split ──

#[test]
fn unknown_attribute_is_an_error() {
    let err = parse_layout(r#"<statusline><row data-x="1"></row></statusline>"#).unwrap_err();
    assert_eq!(err.message, "unknown attribute \"data-x\" on <row>");
}

#[test]
fn namespaced_attribute_is_rejected_by_qualified_spelling() {
    // `xml:` needs no xmlns declaration, so `xml:id` acting as a silent
    // alias for `id` (or `xml:lang` misreporting as bare "lang") would be
    // a real footgun. It must be rejected, named the way the user wrote
    // it, and positioned at the attribute itself.
    let err = parse_layout(r#"<statusline><row xml:id="x"></row></statusline>"#).unwrap_err();
    assert_eq!(err.message, "unknown attribute \"xml:id\" on <row>");
    assert_eq!(err.line, 1);
    assert_eq!(err.col, 18);
}

#[test]
fn src_required_on_widget() {
    let err = parse_layout(r#"<statusline><widget/></statusline>"#).unwrap_err();
    assert_eq!(err.message, "src is required on <widget>");
}

#[test]
fn src_forbidden_outside_widget() {
    let err =
        parse_layout(r#"<statusline><row src="scanline.context"></row></statusline>"#).unwrap_err();
    assert_eq!(err.message, "src is not allowed on <row>");
}

#[test]
fn class_splits_on_whitespace_and_drops_empty_tokens() {
    let root = parse_layout(r#"<statusline><row class="  a   b  "></row></statusline>"#).unwrap();
    let row = &root.children[0];
    assert_eq!(row.classes, vec!["a".to_string(), "b".to_string()]);
}

// ─── Behaviour 5: id uniqueness ──────────────────────────────────────────────

#[test]
fn duplicate_id_is_an_error_at_the_second_occurrence() {
    let src = "<statusline>\n  <row id=\"x\"></row>\n  <box id=\"x\"></box>\n</statusline>";
    let err = parse_layout(src).unwrap_err();
    assert_eq!(err.message, "duplicate id \"x\"");
    // Line 3, at the `id` of the second (`<box>`) element, not the first.
    assert_eq!(err.line, 3);
    assert_eq!(err.col, 8);
}

// ─── Behaviour 6: <widget> must have no children ─────────────────────────────

#[test]
fn widget_with_child_element_is_an_error_positioned_at_the_child() {
    let src = "<statusline><widget src=\"x\">\n  <row></row>\n</widget></statusline>";
    let err = parse_layout(src).unwrap_err();
    assert_eq!(err.message, "<widget> cannot have children");
    // Positioned at the offending `<row>`, not at the `<widget>` itself.
    assert_eq!(err.line, 2);
    assert_eq!(err.col, 3);
}

#[test]
fn widget_with_nonwhitespace_text_is_an_error() {
    let err = parse_layout(r#"<statusline><widget src="x">hi</widget></statusline>"#).unwrap_err();
    assert_eq!(err.message, "text is only allowed inside <text>");
}

// ─── widgets-auto: removed (comb-model-correction plan Task 2) ──────────────

#[test]
fn widgets_auto_tag_is_a_removed_tag_error() {
    // `<widgets-auto/>` was a real tag before the plugin-subsystem
    // decommission removed plugin discovery out from under it; a user's
    // ejected layout may still have one, so it gets a specific, actionable
    // error rather than the generic "unknown tag" message.
    let err =
        parse_layout(r#"<statusline><widgets-auto class="plugin"/></statusline>"#).unwrap_err();
    assert_eq!(
        err.message,
        "widgets-auto was removed; place widgets by name — see README's plugin section"
    );
}

#[test]
fn widgets_auto_tag_with_children_is_still_the_removed_tag_error() {
    // The removed-tag check fires before children are ever inspected, so a
    // `<widgets-auto>` with content gets the same actionable message, not
    // "cannot have children".
    let err = parse_layout(r#"<statusline><widgets-auto><row></row></widgets-auto></statusline>"#)
        .unwrap_err();
    assert_eq!(
        err.message,
        "widgets-auto was removed; place widgets by name — see README's plugin section"
    );
}

// ─── Behaviour 7: <text> content rules ───────────────────────────────────────

#[test]
fn text_cannot_contain_elements() {
    let err = parse_layout(r#"<statusline><text><row></row></text></statusline>"#).unwrap_err();
    assert_eq!(err.message, "<text> cannot contain elements");
}

#[test]
fn text_preserves_whitespace_verbatim() {
    let root = parse_layout(r#"<statusline><text> foo </text></statusline>"#).unwrap();
    let text = &root.children[0];
    assert_eq!(text.kind, NodeKind::Text);
    assert_eq!(text.text.as_deref(), Some(" foo "));
}

#[test]
fn empty_text_is_some_empty_string() {
    let root = parse_layout(r#"<statusline><text></text></statusline>"#).unwrap();
    assert_eq!(root.children[0].text.as_deref(), Some(""));
}

#[test]
fn text_concatenates_around_comment() {
    let root = parse_layout(r#"<statusline><text>foo<!--x-->bar</text></statusline>"#).unwrap();
    assert_eq!(root.children[0].text.as_deref(), Some("foobar"));
}

// ─── Behaviour 8: text/comments/PI between structural tags ──────────────────

#[test]
fn whitespace_only_text_between_structural_tags_is_ignored() {
    let root = parse_layout("<statusline>\n  <row></row>\n</statusline>").unwrap();
    assert_eq!(root.children.len(), 1);
}

#[test]
fn nonwhitespace_text_between_structural_tags_is_an_error() {
    let err = parse_layout("<statusline>hi<row></row></statusline>").unwrap_err();
    assert_eq!(err.message, "text is only allowed inside <text>");
}

#[test]
fn comment_between_structural_tags_is_ignored() {
    let root = parse_layout("<statusline><!--c--><row></row></statusline>").unwrap();
    assert_eq!(root.children.len(), 1);
}

#[test]
fn processing_instruction_is_an_error() {
    let err = parse_layout("<statusline><?pi data?><row></row></statusline>").unwrap_err();
    assert_eq!(err.message, "processing instructions are not allowed");
}

#[test]
fn processing_instruction_inside_text_is_an_error() {
    let err = parse_layout("<statusline><text><?pi data?></text></statusline>").unwrap_err();
    assert_eq!(err.message, "processing instructions are not allowed");
}

#[test]
fn processing_instruction_inside_widget_is_an_error() {
    let err = parse_layout(r#"<statusline><widget src="x"><?pi data?></widget></statusline>"#)
        .unwrap_err();
    assert_eq!(err.message, "processing instructions are not allowed");
}

// ─── Behaviour 9: positions come from Document::text_pos_at ────────────────

#[test]
fn error_position_points_at_offending_node() {
    let src = "<statusline>\n  <bogus/>\n</statusline>";
    let err = parse_layout(src).unwrap_err();
    assert_eq!(err.line, 2);
    assert_eq!(err.col, 3);
}

// ─── Full tree shape: spec §4 example layout ────────────────────────────────

#[test]
fn spec_example_layout_parses_to_expected_tree_shape() {
    let src = r#"<statusline>
  <row style="height: 2">
    <widget id="context" src="scanline.context"/>
    <widget id="rate-limits" src="scanline.rate"/>
    <box id="workspace">
      <text>{{ scanline.workspace.path }}</text>
      <text class="branch">{{ scanline.git.branch }}</text>
    </box>
    <widget id="status" src="scanline.api_status"/>
  </row>
</statusline>"#;

    let root = parse_layout(src).expect("valid layout should parse");
    assert_eq!(root.kind, NodeKind::Statusline);
    assert_eq!(root.children.len(), 1);

    let row = &root.children[0];
    assert_eq!(row.kind, NodeKind::Row);
    assert_eq!(row.inline_style.as_deref(), Some("height: 2"));
    assert_eq!(row.children.len(), 4);

    let context = &row.children[0];
    assert_eq!(context.kind, NodeKind::Widget);
    assert_eq!(context.id.as_deref(), Some("context"));
    assert_eq!(context.src.as_deref(), Some("scanline.context"));
    assert!(context.children.is_empty());

    let rate_limits = &row.children[1];
    assert_eq!(rate_limits.kind, NodeKind::Widget);
    assert_eq!(rate_limits.id.as_deref(), Some("rate-limits"));
    assert_eq!(rate_limits.src.as_deref(), Some("scanline.rate"));

    let workspace = &row.children[2];
    assert_eq!(workspace.kind, NodeKind::Box);
    assert_eq!(workspace.id.as_deref(), Some("workspace"));
    assert_eq!(workspace.children.len(), 2);

    let path_text = &workspace.children[0];
    assert_eq!(path_text.kind, NodeKind::Text);
    assert_eq!(
        path_text.text.as_deref(),
        Some("{{ scanline.workspace.path }}")
    );
    assert!(path_text.classes.is_empty());

    let branch_text = &workspace.children[1];
    assert_eq!(branch_text.kind, NodeKind::Text);
    assert_eq!(
        branch_text.text.as_deref(),
        Some("{{ scanline.git.branch }}")
    );
    assert_eq!(branch_text.classes, vec!["branch".to_string()]);

    let status = &row.children[3];
    assert_eq!(status.kind, NodeKind::Widget);
    assert_eq!(status.id.as_deref(), Some("status"));
    assert_eq!(status.src.as_deref(), Some("scanline.api_status"));
}
