//! Built-in pure-CSS themes and [`ui::DefaultStylesheet`] markers for managed theme slots.

#[cfg(any(
    feature = "theme-material3",
    feature = "theme-tailwind",
    feature = "theme-liquid-glass"
))]
use ui::DefaultStylesheet;

/// Managed slot key used by shared/common pages that swap themes dynamically at runtime.
pub const SLOT_COMMON_THEME: &str = "krui-controls-common-theme";
/// Managed slot key owned exclusively by Material 3 Expressive dedicated pages.
pub const SLOT_M3_DEDICATED: &str = "krui-controls-m3-dedicated";
/// Managed slot key owned exclusively by Tailwind CSS dedicated pages.
pub const SLOT_TAILWIND_DEDICATED: &str = "krui-controls-tailwind-dedicated";
/// Managed slot key owned exclusively by Liquid Glass dedicated pages.
pub const SLOT_LIQUID_GLASS_DEDICATED: &str = "krui-controls-liquid-glass-dedicated";

/// Static normalized Material 3 Expressive stylesheet (derived from MIT Beer CSS).
#[cfg(feature = "theme-material3")]
pub const MATERIAL3_EXPRESSIVE_CSS: &str = include_str!("../themes/material3-expressive.css");

/// Static normalized Tailwind CSS v4 stylesheet (tree-shaken via `@tailwindcss/cli`).
#[cfg(feature = "theme-tailwind")]
pub const TAILWIND_CSS: &str = include_str!("../themes/tailwind.css");

/// Static normalized Liquid Glass stylesheet (purified from MIT `@dpawlikowski/liquid-glass`).
#[cfg(feature = "theme-liquid-glass")]
pub const LIQUID_GLASS_CSS: &str = include_str!("../themes/liquid-glass.css");

/// Identifier for KRui's built-in pure-CSS design systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInTheme {
    #[cfg(feature = "theme-material3")]
    Material3Expressive,
    #[cfg(feature = "theme-tailwind")]
    TailwindCss,
    #[cfg(feature = "theme-liquid-glass")]
    LiquidGlass,
}

impl BuiltInTheme {
    /// Returns the human-readable display label for this theme.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            #[cfg(feature = "theme-material3")]
            Self::Material3Expressive => "Material 3 Expressive",
            #[cfg(feature = "theme-tailwind")]
            Self::TailwindCss => "Tailwind CSS",
            #[cfg(feature = "theme-liquid-glass")]
            Self::LiquidGlass => "Liquid Glass",
        }
    }

    /// Returns the stable machine-readable slug for this theme.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            #[cfg(feature = "theme-material3")]
            Self::Material3Expressive => "material3-expressive",
            #[cfg(feature = "theme-tailwind")]
            Self::TailwindCss => "tailwind",
            #[cfg(feature = "theme-liquid-glass")]
            Self::LiquidGlass => "liquid-glass",
        }
    }

    /// Returns the normalized static CSS payload for this theme.
    #[must_use]
    pub const fn css(self) -> &'static str {
        match self {
            #[cfg(feature = "theme-material3")]
            Self::Material3Expressive => MATERIAL3_EXPRESSIVE_CSS,
            #[cfg(feature = "theme-tailwind")]
            Self::TailwindCss => TAILWIND_CSS,
            #[cfg(feature = "theme-liquid-glass")]
            Self::LiquidGlass => LIQUID_GLASS_CSS,
        }
    }

    /// Returns all enabled built-in themes in canonical display order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            #[cfg(feature = "theme-material3")]
            Self::Material3Expressive,
            #[cfg(feature = "theme-tailwind")]
            Self::TailwindCss,
            #[cfg(feature = "theme-liquid-glass")]
            Self::LiquidGlass,
        ]
    }
}

/// Default managed stylesheet marker for common pages (starts on Material 3 Expressive).
#[cfg(feature = "theme-material3")]
pub struct CommonDefaultTheme;

#[cfg(feature = "theme-material3")]
impl DefaultStylesheet for CommonDefaultTheme {
    fn initial() -> Option<(&'static str, &'static str)> {
        Some((SLOT_COMMON_THEME, MATERIAL3_EXPRESSIVE_CSS))
    }
}

/// Dedicated Material 3 Expressive managed stylesheet marker.
#[cfg(feature = "theme-material3")]
pub struct Material3Theme;

#[cfg(feature = "theme-material3")]
impl DefaultStylesheet for Material3Theme {
    fn initial() -> Option<(&'static str, &'static str)> {
        Some((SLOT_M3_DEDICATED, MATERIAL3_EXPRESSIVE_CSS))
    }
}

/// Dedicated Tailwind CSS managed stylesheet marker.
#[cfg(feature = "theme-tailwind")]
pub struct TailwindTheme;

#[cfg(feature = "theme-tailwind")]
impl DefaultStylesheet for TailwindTheme {
    fn initial() -> Option<(&'static str, &'static str)> {
        Some((SLOT_TAILWIND_DEDICATED, TAILWIND_CSS))
    }
}

/// Dedicated Liquid Glass managed stylesheet marker.
#[cfg(feature = "theme-liquid-glass")]
pub struct LiquidGlassTheme;

#[cfg(feature = "theme-liquid-glass")]
impl DefaultStylesheet for LiquidGlassTheme {
    fn initial() -> Option<(&'static str, &'static str)> {
        Some((SLOT_LIQUID_GLASS_DEDICATED, LIQUID_GLASS_CSS))
    }
}
