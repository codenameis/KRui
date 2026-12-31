#![cfg(test)]

use krui_controls::themes::{
    BuiltInTheme, CommonDefaultTheme, LiquidGlassTheme, Material3Theme, SLOT_COMMON_THEME,
    SLOT_LIQUID_GLASS_DEDICATED, SLOT_M3_DEDICATED, SLOT_TAILWIND_DEDICATED, TailwindTheme,
};
use ui::DefaultStylesheet;

#[test]
fn built_in_themes_expose_non_empty_static_css_and_distinct_markers() {
    let all = BuiltInTheme::all();
    assert_eq!(all.len(), 3);
    for theme in all {
        assert!(!theme.label().is_empty());
        assert!(!theme.slug().is_empty());
        assert!(
            theme.css().len() > 10_000,
            "unexpectedly tiny CSS for {}",
            theme.slug()
        );
    }
    assert_eq!(
        CommonDefaultTheme::initial().map(|(k, _)| k),
        Some(SLOT_COMMON_THEME)
    );
    assert_eq!(
        Material3Theme::initial().map(|(k, _)| k),
        Some(SLOT_M3_DEDICATED)
    );
    assert_eq!(
        TailwindTheme::initial().map(|(k, _)| k),
        Some(SLOT_TAILWIND_DEDICATED)
    );
    assert_eq!(
        LiquidGlassTheme::initial().map(|(k, _)| k),
        Some(SLOT_LIQUID_GLASS_DEDICATED)
    );
}

#[test]
fn liquid_glass_css_contains_no_svg_url_filter_or_mix_blend_mode() {
    let css = BuiltInTheme::LiquidGlass.css();
    assert!(
        !css.contains("url(#"),
        "Liquid Glass CSS must strip SVG url(#...) filters"
    );
    assert!(
        !css.contains("mix-blend-mode"),
        "Liquid Glass CSS must strip mix-blend-mode"
    );
    assert!(
        css.contains("backdrop-filter: blur("),
        "Liquid Glass CSS must use native backdrop-filter blur"
    );
}
