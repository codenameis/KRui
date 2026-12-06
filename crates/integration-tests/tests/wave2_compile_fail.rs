//! Wave 2 compiler diagnostic verification for deprecated DSL tags/attrs,
//! mixed-quote rejection, and valid mixed string interpolation preservation.

#![forbid(unsafe_code)]

use krui_compiler::{
    compile_krui_source, compile_krui_source_with_options, CompileOptions, UnknownComponentPolicy,
};

#[test]
fn rejects_deprecated_template_bind_and_on_colon_with_clear_diagnostics() {
    let err_tpl = compile_krui_source(r#"<template name="Card"><div/></template><Card/>"#)
        .expect_err("<template> must be rejected");
    assert!(
        err_tpl.message.contains("<component"),
        "expected `<component` hint, got: {}",
        err_tpl.message
    );
    assert_eq!(err_tpl.line, 1);

    for (src, needle) in [
        (r#"<input bind_value={x} />"#, "bind:value"),
        (r#"<input bind-value={x} />"#, "bind:value"),
        (r#"<input bind_checked={flag} />"#, "bind:checked"),
        (r#"<input bind-checked={flag} />"#, "bind:checked"),
        (r#"<button on:click={cb}>Tap</button>"#, "onclick"),
    ] {
        let err = compile_krui_source(src).expect_err("legacy attr on HTML element must fail");
        assert!(
            err.message.contains(needle),
            "expected `{needle}` for `{src}`, got: {}",
            err.message
        );
    }

    let comp_opts = CompileOptions {
        unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
        ..CompileOptions::default()
    };
    for (src, needle) in [
        (r#"<TextField bind_value={x} />"#, "bind:value"),
        (r#"<TextField bind-value={x} />"#, "bind:value"),
        (r#"<CheckboxField bind_checked={flag} />"#, "bind:checked"),
        (r#"<CheckboxField bind-checked={flag} />"#, "bind:checked"),
        (r#"<MyBtn on:click={cb} />"#, "onclick"),
    ] {
        let err = compile_krui_source_with_options(src, comp_opts)
            .expect_err("legacy attr on component call must fail");
        assert!(
            err.message.contains(needle),
            "expected `{needle}` for `{src}`, got: {}",
            err.message
        );
    }
}

#[test]
fn rejects_mixed_quoted_bindings_and_preserves_string_interpolations() {
    for src in [
        r#"<button disabled="{flag}">A</button>"#,
        r#"<input value="{text}" />"#,
        r#"<button onclick="{cb}">B</button>"#,
        r#"<input bind:value="{text}" />"#,
        r#"<input bind:checked="{flag}" />"#,
    ] {
        let err = compile_krui_source(src).expect_err("mixed quoted binding must fail");
        assert!(
            err.message.contains("Mixed quoted binding")
                || err.message.contains("without quotes"),
            "unexpected diagnostic for `{src}`: {}",
            err.message
        );
    }

    let comp_err = compile_krui_source(
        r#"<component name="Card" title=""><div>{title}</div></component><Card title="{x}" />"#,
    )
    .expect_err("mixed quoted component prop must fail");
    assert!(
        comp_err.message.contains("Mixed quoted binding")
            || comp_err.message.contains("without quotes"),
        "unexpected component diagnostic: {}",
        comp_err.message
    );

    // Valid mixed multi-part string interpolations MUST continue to compile cleanly.
    compile_krui_source(
        r#"
        <div class="card {active}" style="transform: translateX({x}px);">
            <input placeholder="총 {n}건" />
        </div>
        "#,
    )
    .expect("valid mixed string interpolations must compile");
}
