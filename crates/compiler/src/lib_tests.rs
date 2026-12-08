use super::*;

#[test]
fn stylesheet_order_and_import_font_face_collection_work() {
    let tmp_dir = std::env::temp_dir().join(format!("krui_stylo_compiler_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(tmp_dir.join("fonts")).expect("create font dir");
    let imported_css = tmp_dir.join("tokens.css");
    let font_file = tmp_dir.join("fonts").join("ui.ttf");
    let krui_path = tmp_dir.join("page.krui");

    std::fs::write(&font_file, b"DUMMY_TTF_BYTES").expect("write dummy font");
    std::fs::write(
        &imported_css,
        "@font-face { font-family: \"UI\"; src: url(\"./fonts/ui.ttf\") format(\"truetype\"); }\n:root { --accent: #2563eb; }\n",
    )
    .expect("write tokens.css");

    let src = r#"
        <link rel="krui-preset" href="krui://preset/unstyled" />
        <link rel="stylesheet" href="tokens.css" />
        <component name="Button"><style>.local-btn { padding: 8px; }</style><button class="local-btn"><slot/></button></component>
        <style>.box { font-family: "UI"; color: var(--accent); }</style>
        <div class="box"><Button>확인</Button></div>
    "#;
    let doc = compile_krui_source_from_path(&krui_path, src).expect("compile path doc");
    assert!(doc.unstyled);
    assert_eq!(doc.embedded_font_files.len(), 1);
    assert!(doc
        .external_css_paths
        .iter()
        .any(|p| p.ends_with("tokens.css")));
    assert!(doc.stylesheets[0].starts_with("@layer components"));
    assert!(doc
        .stylesheets
        .iter()
        .any(|s| s.contains("url(\"krui://inline/")));

    let err_preset =
        compile_krui_source(r#"<link rel="krui-preset" href="krui://preset/fluent" /><div/>"#)
            .expect_err("removed preset URI must return helpful CompileError");
    assert!(err_preset.message.contains("krui://preset/unstyled"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn recursive_import_cycle_fails_with_file_and_line() {
    let tmp_dir = std::env::temp_dir().join(format!("krui_import_cycle_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");
    let a = tmp_dir.join("a.css");
    let b = tmp_dir.join("b.css");
    let krui_path = tmp_dir.join("page.krui");
    std::fs::write(&a, "@import \"b.css\";\n.a { color: red; }\n").expect("write a");
    std::fs::write(&b, "@import \"a.css\";\n.b { color: blue; }\n").expect("write b");
    let err = compile_krui_source_from_path(&krui_path, "<link href=\"a.css\" /><div/>")
        .expect_err("cyclic @import must fail");
    assert!(err.message.contains("Cyclic CSS `@import`"), "{err}");
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn rejects_non_finite_float_deep_nesting_and_rows_overflow() {
    let overflow_float = format!("<div>{{{}.0}}</div>", "9".repeat(320));
    let err_inf = compile_krui_source(&overflow_float).expect_err("10^320 float should fail");
    assert!(
        err_inf.message.contains("Invalid float literal"),
        "{err_inf}"
    );

    let deep_expr = format!("<div>{{{}a{}}}</div>", "(".repeat(70), ")".repeat(70));
    let err_expr_depth = compile_krui_source(&deep_expr).expect_err("deep expr must fail");
    assert!(err_expr_depth.message.contains("depth"), "{err_expr_depth}");

    let deep_html = format!(
        "{}<span>x</span>{}",
        "<div>".repeat(135),
        "</div>".repeat(135)
    );
    let err_html_depth = compile_krui_source(&deep_html).expect_err("deep html must fail");
    assert!(err_html_depth.message.contains("depth"), "{err_html_depth}");

    let err_rows = compile_krui_source(r#"<textarea rows="999999999"></textarea>"#)
        .expect_err("rows overflow must fail");
    assert!(err_rows.message.contains("rows"), "{err_rows}");
}

#[test]
fn preserves_comment_trimmed_text_outer_braces_canonical_props_and_multi_scope_css() {
    let comment_doc =
        compile_krui_source("<div><!-- note -->  hello  </div>").expect("comment doc");
    assert_eq!(
        comment_doc.roots[0].text_parts,
        vec![CompiledTextPart::Static("hello".to_string())]
    );

    let comp_doc = compile_krui_source_with_options(
        "<MyComp handler={|x| { x }} />",
        CompileOptions {
            unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
            ..CompileOptions::default()
        },
    )
    .expect("rust component closure prop");
    let CompiledNodeKind::ComponentCall(call) = &comp_doc.roots[0].kind else {
        panic!("expected component call");
    };
    assert_eq!(call.props[0].raw_expr, "|x| { x }");

    let dup_err = compile_krui_source_with_options(
        r#"<MyComp val="a" bind:val={sig} />"#,
        CompileOptions {
            unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
            ..CompileOptions::default()
        },
    )
    .expect_err("duplicate canonical prop must fail");
    assert!(
        dup_err.message.contains("Duplicate prop `val`"),
        "{dup_err}"
    );

    let tmp_dir = std::env::temp_dir().join(format!("krui_multi_scope_css_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");
    std::fs::write(tmp_dir.join("shared.css"), ".x { color: red; }\n").expect("shared css");
    std::fs::write(
        tmp_dir.join("Alpha.krui"),
        "<link rel=\"stylesheet\" href=\"shared.css\" /><div>a</div>",
    )
    .expect("Alpha");
    std::fs::write(
        tmp_dir.join("Beta.krui"),
        "<link rel=\"stylesheet\" href=\"shared.css\" /><div>b</div>",
    )
    .expect("Beta");
    let main_path = tmp_dir.join("main.krui");
    let main_doc = compile_krui_source_from_path(&main_path, "<div><Alpha/><Beta/></div>")
        .expect("two components sharing css");
    let scoped_count = main_doc
        .stylesheets
        .iter()
        .filter(|s| s.contains(".x") && (s.contains("Alpha") || s.contains("Beta")))
        .count();
    assert_eq!(scoped_count, 2, "stylesheets: {:?}", main_doc.stylesheets);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
