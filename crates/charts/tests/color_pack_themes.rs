#![forbid(unsafe_code)]

use krui_charts::{ChartColorPack, ChartTheme, MarketConvention, ThemePresetKind};
use krui_style::{Color, ColorScheme};

fn srgb_to_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn contrast_ratio(a: Color, b: Color) -> f64 {
    let lum = |c: Color| {
        0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
    };
    let la = lum(a);
    let lb = lum(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

type ColorPackCase = (&'static str, ChartColorPack, (u8, u8, u8), (u8, u8, u8));

fn color_pack_cases() -> [ColorPackCase; 8] {
    [
        (
            "default",
            ChartColorPack::Default,
            (0x25, 0x63, 0xeb),
            (0x60, 0xa5, 0xfa),
        ),
        (
            "ocean",
            ChartColorPack::Ocean,
            (0x25, 0x63, 0xeb),
            (0x60, 0xa5, 0xfa),
        ),
        (
            "emerald",
            ChartColorPack::Emerald,
            (0x04, 0x78, 0x57),
            (0x34, 0xd3, 0x99),
        ),
        (
            "rose",
            ChartColorPack::Rose,
            (0xbe, 0x12, 0x3c),
            (0xfb, 0x71, 0x85),
        ),
        (
            "amber",
            ChartColorPack::Amber,
            (0xb4, 0x53, 0x09),
            (0xfb, 0xbf, 0x24),
        ),
        (
            "violet",
            ChartColorPack::Violet,
            (0x6d, 0x28, 0xd9),
            (0xa7, 0x8b, 0xfa),
        ),
        (
            "cyan",
            ChartColorPack::Cyan,
            (0x0e, 0x74, 0x90),
            (0x22, 0xd3, 0xee),
        ),
        (
            "slate",
            ChartColorPack::Slate,
            (0x18, 0x18, 0x1b),
            (0xf4, 0xf4, 0xf5),
        ),
    ]
}

#[test]
fn chart_color_packs_roundtrip_slugs_and_match_css_accents() {
    for (slug, pack, light_rgb, dark_rgb) in color_pack_cases() {
        assert_eq!(ChartColorPack::from_slug(slug), pack);
        assert_eq!(pack.slug(), slug);

        let light = ChartTheme::from_color_pack(pack, ColorScheme::Light);
        let dark = ChartTheme::from_color_pack(pack, ColorScheme::Dark);
        assert_eq!(
            (light.palette[0].r, light.palette[0].g, light.palette[0].b),
            light_rgb,
            "pack={slug} light palette[0]"
        );
        assert_eq!(
            (dark.palette[0].r, dark.palette[0].g, dark.palette[0].b),
            dark_rgb,
            "pack={slug} dark palette[0]"
        );

        let light_fg_cr = contrast_ratio(light.surface.background, light.surface.foreground);
        let dark_fg_cr = contrast_ratio(dark.surface.background, dark.surface.foreground);
        assert!(
            light_fg_cr >= 4.5,
            "pack={slug} light contrast {light_fg_cr:.2}"
        );
        assert!(
            dark_fg_cr >= 4.5,
            "pack={slug} dark contrast {dark_fg_cr:.2}"
        );

        let light_badge_cr = contrast_ratio(light.interaction.badge_bg, light.interaction.badge_fg);
        let dark_badge_cr = contrast_ratio(dark.interaction.badge_bg, dark.interaction.badge_fg);
        assert!(
            light_badge_cr >= 4.5,
            "pack={slug} light badge contrast {light_badge_cr:.2}"
        );
        assert!(
            dark_badge_cr >= 4.5,
            "pack={slug} dark badge contrast {dark_badge_cr:.2}"
        );
    }

    assert_eq!(
        ChartColorPack::from_slug("unknown-pack"),
        ChartColorPack::Default
    );
    assert_eq!(
        ChartColorPack::from_slug("CUSTOM"),
        ChartColorPack::CustomHue(250.0)
    );
}

#[test]
fn with_color_pack_preserves_financial_convention_and_restores_default() {
    let base = ChartTheme::from_preset(ThemePresetKind::TradingDarkUs);
    assert_eq!(base.financial.convention, MarketConvention::UsEu);
    assert!(base.is_dark);

    let themed = base.with_color_pack(ChartColorPack::Emerald);
    assert_eq!(themed.financial.convention, MarketConvention::UsEu);
    assert_eq!(themed.preset, ThemePresetKind::TradingDarkUs);
    assert!(themed.is_dark);
    assert_eq!(
        (
            themed.palette[0].r,
            themed.palette[0].g,
            themed.palette[0].b
        ),
        (0x34, 0xd3, 0x99)
    );

    let restored = themed.with_color_pack(ChartColorPack::Default);
    assert_eq!(restored, base);

    assert_ne!(
        ChartColorPack::Default.surface_tokens(false),
        ChartColorPack::Ocean.surface_tokens(false)
    );
    assert_eq!(
        ChartColorPack::Default.surface_tokens(false),
        ChartTheme::light().surface
    );
    assert_eq!(
        ChartColorPack::Default.surface_tokens(true),
        ChartTheme::dark().surface
    );
    assert_eq!(
        ChartColorPack::Default.series_palette(false),
        ChartTheme::light().palette
    );
}

#[test]
fn custom_oklch_hue_handles_non_finite_and_wrapping_safely() {
    let fallback =
        ChartTheme::from_color_pack(ChartColorPack::CustomHue(f32::NAN), ColorScheme::Light);
    let default_custom =
        ChartTheme::from_color_pack(ChartColorPack::CustomHue(250.0), ColorScheme::Light);
    assert_eq!(fallback.palette, default_custom.palette);

    let wrapped_neg = ChartColorPack::CustomHue(-30.0).accent_color(false);
    let wrapped_pos = ChartColorPack::CustomHue(330.0).accent_color(false);
    let wrapped_high = ChartColorPack::CustomHue(690.0).accent_color(false);
    assert_eq!(wrapped_neg, wrapped_pos);
    assert_eq!(wrapped_high, wrapped_pos);

    let green = ChartColorPack::CustomHue(145.0).accent_color(false);
    let coral = ChartColorPack::CustomHue(25.0).accent_color(false);
    assert!(green.g > green.r && green.g > green.b);
    assert!(coral.r > coral.b);
    assert_ne!(green, coral);
}
