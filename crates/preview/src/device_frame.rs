//! Device bezel presets, theme choices, and debug overlay flags for live preview.

use krui_controls::themes::BuiltInTheme;

/// Device frame bezel preset for mobile and embedded layout preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFramePreset {
    Iphone15,
    Pixel8,
    Rpi800x480,
}

impl DeviceFramePreset {
    /// Parses a CLI or webview device frame slug (`iphone-15`, `pixel-8`, `rpi-800x480`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "iphone-15" | "iphone15" => Some(Self::Iphone15),
            "pixel-8" | "pixel8" => Some(Self::Pixel8),
            "rpi-800x480" | "rpi" => Some(Self::Rpi800x480),
            _ => None,
        }
    }

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Iphone15 => "iphone-15",
            Self::Pixel8 => "pixel-8",
            Self::Rpi800x480 => "rpi-800x480",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Iphone15 => "iPhone 15 (393x852)",
            Self::Pixel8 => "Pixel 8 (412x915)",
            Self::Rpi800x480 => "RPi 800x480",
        }
    }

    #[must_use]
    pub const fn viewport_size(self) -> (u32, u32) {
        match self {
            Self::Iphone15 => (393, 852),
            Self::Pixel8 => (412, 915),
            Self::Rpi800x480 => (800, 480),
        }
    }
}

/// Built-in theme stylesheet selection for standalone `.htmlx` preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewThemeChoice {
    #[default]
    Auto,
    Material3Expressive,
    Tailwind,
    LiquidGlass,
    None,
}

impl PreviewThemeChoice {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "material3-expressive" | "material3" | "m3" => Some(Self::Material3Expressive),
            "tailwind" | "tailwind-css" => Some(Self::Tailwind),
            "liquid-glass" | "glass" => Some(Self::LiquidGlass),
            "none" | "unstyled" => Some(Self::None),
            _ => None,
        }
    }

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Material3Expressive => "material3-expressive",
            Self::Tailwind => "tailwind",
            Self::LiquidGlass => "liquid-glass",
            Self::None => "none",
        }
    }

    /// Resolves this choice into an optional [`BuiltInTheme`], using `detected` when `Auto`.
    #[must_use]
    pub const fn resolve_theme(self, detected: Option<BuiltInTheme>) -> Option<BuiltInTheme> {
        match self {
            Self::Auto => detected,
            Self::Material3Expressive => Some(BuiltInTheme::Material3Expressive),
            Self::Tailwind => Some(BuiltInTheme::TailwindCss),
            Self::LiquidGlass => Some(BuiltInTheme::LiquidGlass),
            Self::None => None,
        }
    }

    /// Resolves this choice into an optional `BuiltInTheme` stylesheet, using `detected` when `Auto`.
    #[must_use]
    pub fn resolve_css(
        self,
        detected: Option<BuiltInTheme>,
    ) -> Option<(&'static str, &'static str)> {
        let theme = self.resolve_theme(detected)?;
        Some((theme.slug(), theme.css()))
    }
}

/// Available debug overlay toggles rendered on top of the preview scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewOverlayKind {
    Relayout,
    Fps,
    Hit,
}

impl PreviewOverlayKind {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "relayout" => Some(Self::Relayout),
            "fps" => Some(Self::Fps),
            "hit" | "hitboxes" => Some(Self::Hit),
            _ => None,
        }
    }
}

/// Active debug overlay flag bitset (stored as a compact `u8` mask).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewOverlayFlags(u8);

impl PreviewOverlayFlags {
    const RELAYOUT: u8 = 1 << 0;
    const FPS: u8 = 1 << 1;
    const HIT: u8 = 1 << 2;

    #[must_use]
    pub const fn relayout(self) -> bool {
        (self.0 & Self::RELAYOUT) != 0
    }

    #[must_use]
    pub const fn fps(self) -> bool {
        (self.0 & Self::FPS) != 0
    }

    #[must_use]
    pub const fn hit(self) -> bool {
        (self.0 & Self::HIT) != 0
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }

    pub fn set(&mut self, kind: PreviewOverlayKind, enabled: bool) {
        let bit = match kind {
            PreviewOverlayKind::Relayout => Self::RELAYOUT,
            PreviewOverlayKind::Fps => Self::FPS,
            PreviewOverlayKind::Hit => Self::HIT,
        };
        if enabled {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}
