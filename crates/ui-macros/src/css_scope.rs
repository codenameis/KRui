//! Compile-time CSS scoper delegating directly to `krui_css_engine::css_scope`.

pub(crate) fn scope_component_css(css: &str, kebab_tag: &str) -> syn::Result<String> {
    krui_css_engine::css_scope::scope_component_css(css, kebab_tag)
        .map_err(|msg| syn::Error::new(proc_macro2::Span::call_site(), msg))
}

#[cfg(test)]
mod tests {
    use super::scope_component_css;

    #[test]
    fn statement_at_rules_do_not_swallow_following_rules() {
        let css = "@layer reset, components;\n@import \"tokens.css\";\n.btn { color: red; }";
        let out = scope_component_css(css, "my-card").expect("scoped css");
        assert!(out.contains("@layer reset, components;\n"));
        assert!(out.contains(".btn[data-c=\"my-card\"] { color: red; }"));
    }

    #[test]
    fn host_scopes_to_root_attr_and_functional_pseudos_scope_cleanly() {
        let css = ".row:has(> .badge) { gap: 4px; }\nitem-chip::part(badge):hover { opacity: 1; }\n:host(.active) { display: flex; }";
        let out = scope_component_css(css, "main-page").expect("scoped css");
        assert!(out.contains(".row[data-c=\"main-page\"]:has(> .badge[data-c=\"main-page\"])"));
        assert!(out.contains(
            "[data-tag=\"item-chip\"][data-host-c=\"main-page\"] [part~=\"badge\"]:hover"
        ));
        assert!(out.contains(
            "[data-tag=\"item-chip\"][data-host-c=\"main-page\"][part~=\"badge\"]:hover"
        ));
        assert!(out.contains(".active[data-c-root=\"main-page\"]"));
    }

    #[test]
    fn multibyte_korean_comments_and_strings_do_not_panic() {
        let css = "/* 한글 주석 테스트 */\n.카드 { content: \"가나다\"; color: #fff; }\n.카드:is(.활성) { opacity: 1; }";
        let out = scope_component_css(css, "ko-card").expect("scoped korean css");
        assert!(out.contains(".카드[data-c=\"ko-card\"]"));
        assert!(out.contains(":is(.활성[data-c=\"ko-card\"])"));
    }
}
