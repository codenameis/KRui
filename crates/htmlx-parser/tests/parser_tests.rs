//! Integration tests for `krui-htmlx-parser` public parsing, UTF-16 spans, and `d:*` attributes.

use krui_htmlx_parser::{TemplateNode, TextPart, parse_htmlx_standalone};

#[test]
fn utf16_korean_spans_match_vscode_coordinates() -> Result<(), String> {
    let src = "<div>\n  <span>한글 테스트</span>\n</div>";
    let parsed = parse_htmlx_standalone(src).map_err(|e| format!("valid htmlx: {e:?}"))?;
    let [TemplateNode::Element(span_el)] = parsed.root.children.as_slice() else {
        return Err("expected single child span".to_string());
    };
    assert_eq!(span_el.tag, "span");
    assert_eq!(span_el.span.line, 2);
    assert_eq!(span_el.span.column, 3);
    assert_eq!(span_el.span.end_line, 2);
    // "  <span>한글 테스트</span>" -> 21 UTF-16 code units, exclusive col = 22
    assert_eq!(span_el.span.end_column, 22);
    assert!(span_el.span.contains_line_col(2, 10));
    assert!(!span_el.span.contains_line_col(1, 1));
    Ok(())
}

#[test]
fn parses_design_time_attrs_including_if_value_and_count() -> Result<(), String> {
    let src = r#"<div>
          <input type="text" d:value="미리보기" d:class.is-active="true" />
          <span d:text="예시">orig</span>
          <img d:src="data:image/png;base64,AAAA" />
          <template if="flag" d:if="true"><b>on</b></template>
          <template else><b>off</b></template>
          <template each="item in items" key="item.id" d:count="4"><li>{{ item.name }}</li></template>
        </div>"#;
    let parsed = parse_htmlx_standalone(src).map_err(|e| format!("design attrs valid: {e:?}"))?;
    let children = &parsed.root.children;
    assert!(matches!(
        &children[0],
        TemplateNode::Element(el)
            if el.attrs.design.value.as_deref() == Some("미리보기")
            && el.attrs.design.class_toggles == vec![("is-active".to_string(), true)]
    ));
    assert!(matches!(
        &children[1],
        TemplateNode::Element(el) if el.attrs.design.text.as_deref() == Some("예시")
    ));
    assert!(matches!(
        &children[2],
        TemplateNode::Element(el) if el.attrs.design.src.as_deref() == Some("data:image/png;base64,AAAA")
    ));
    assert!(matches!(
        &children[3],
        TemplateNode::If {
            design_if: Some(true),
            ..
        }
    ));
    assert!(matches!(
        &children[4],
        TemplateNode::Each {
            design_count: Some(4),
            ..
        }
    ));
    Ok(())
}

#[test]
fn rejects_invalid_design_attrs_and_mixed_template_attrs() {
    for bad in [
        r#"<div><template if="true" d:if="yes"><span></span></template></div>"#,
        r#"<div><template if="true" each="x in xs" key="x.id"><span></span></template></div>"#,
        r#"<div><template if="true" bogus="1"><span></span></template></div>"#,
        r#"<div><template if="true"><span></span></template><template else bogus="1"><span></span></template></div>"#,
        r#"<div><img d:src="javascript:alert(1)" /></div>"#,
        r#"<div><span d:if="true"></span></div>"#,
    ] {
        assert!(
            parse_htmlx_standalone(bad).is_err(),
            "expected error for {bad}"
        );
    }
}

#[test]
fn rejects_non_canonical_custom_tag_and_decodes_entities_after_split() -> Result<(), String> {
    let Err(err) = parse_htmlx_standalone(r#"<div><chart-3d-card /></div>"#) else {
        return Err("expected non-canonical tag error".to_string());
    };
    assert!(
        err.message.contains("<chart3d-card>"),
        "got {}",
        err.message
    );

    let parsed = parse_htmlx_standalone(r#"<div>&#123;&#123;x&#125;&#125; &amp; ok</div>"#)
        .map_err(|e| format!("escaped braces remain literal: {e:?}"))?;
    let Some(parts) = parsed.root.inline_text else {
        return Err("expected inline text".to_string());
    };
    assert_eq!(parts, vec![TextPart::Literal("{{x}} & ok".to_string())]);
    Ok(())
}

#[test]
fn rejects_invalid_custom_prop_and_event_names() {
    for bad in [
        r#"<div><my-card :foo:bar="x" /></div>"#,
        r#"<div><my-card @foo:bar="on_x" /></div>"#,
        r#"<div><my-card :1bad="x" /></div>"#,
        r#"<div><my-card @1bad="on_x" /></div>"#,
    ] {
        assert!(
            parse_htmlx_standalone(bad).is_err(),
            "expected error for {bad}"
        );
    }
}
