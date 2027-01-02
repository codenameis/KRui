//! Device bezel presets, theme choices, and debug overlay flags for live preview.

use krui_scene::{DrawPrimitive, ImagePayload, PaintScene};
use krui_style::{Affine2, Color, ColorScheme, LayoutRect};
use krui_ui_types::{DecodedImage, ImageSource};
use krui_widgets::themes::BuiltInTheme;
use std::sync::Arc;

const CHECKER_TILE_PX: u32 = 12;
const MAX_BACKDROP_DIM: u32 = 4096;
const WCAG_DARK_THRESHOLD: f32 = 0.179;

/// Preview canvas backdrop override for standalone component previews.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CanvasBackground {
    #[default]
    Checker,
    Dark,
    Neutral,
    Light,
    Theme,
    Custom(String),
}

impl CanvasBackground {
    /// Parses a preset slug or strict 6-digit `#rrggbb` hex color string.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "checker" | "transparent" => Some(Self::Checker),
            "dark" => Some(Self::Dark),
            "neutral" | "gray" => Some(Self::Neutral),
            "light" => Some(Self::Light),
            "theme" | "auto" => Some(Self::Theme),
            _ if lower.len() == 7
                && lower.starts_with('#')
                && lower.bytes().skip(1).all(|b| b.is_ascii_hexdigit()) =>
            {
                Some(Self::Custom(lower))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn slug(&self) -> String {
        match self {
            Self::Checker => "checker".to_string(),
            Self::Dark => "dark".to_string(),
            Self::Neutral => "neutral".to_string(),
            Self::Light => "light".to_string(),
            Self::Theme => "theme".to_string(),
            Self::Custom(hex) => hex.clone(),
        }
    }

    #[must_use]
    pub const fn css_class(&self) -> Option<&'static str> {
        match self {
            Self::Checker => Some("krui-preview-bg-checker"),
            Self::Dark => Some("krui-preview-bg-dark"),
            Self::Neutral => Some("krui-preview-bg-neutral"),
            Self::Light => Some("krui-preview-bg-light"),
            Self::Theme => None,
            Self::Custom(_) => Some("krui-preview-bg-custom"),
        }
    }

    #[must_use]
    pub fn custom_hex(&self) -> Option<&str> {
        match self {
            Self::Custom(hex) => Some(hex.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn clear_color(&self) -> Color {
        match self {
            Self::Checker | Self::Theme => Color::TRANSPARENT,
            Self::Dark => Color::rgb(0x18, 0x1b, 0x22),
            Self::Neutral => Color::rgb(0x47, 0x55, 0x69),
            Self::Light => Color::rgb(0xf8, 0xfa, 0xfc),
            Self::Custom(hex) => parse_hex_rgb(hex).unwrap_or(Color::TRANSPARENT),
        }
    }

    /// Computes WCAG 2.x relative luminance for solid/custom backdrops; `None` for `Checker`/`Theme`.
    #[must_use]
    pub fn relative_luminance(&self) -> Option<f32> {
        let color = match self {
            Self::Checker | Self::Theme => return None,
            Self::Dark => Color::rgb(0x18, 0x1b, 0x22),
            Self::Neutral => Color::rgb(0x47, 0x55, 0x69),
            Self::Light => Color::rgb(0xf8, 0xfa, 0xfc),
            Self::Custom(hex) => parse_hex_rgb(hex)?,
        };
        Some(wcag_relative_luminance(color))
    }

    /// Returns the high-contrast foreground polarity matching a solid/custom backdrop, if any.
    #[must_use]
    pub fn recommended_color_scheme(&self) -> Option<ColorScheme> {
        let lum = self.relative_luminance()?;
        Some(if lum < WCAG_DARK_THRESHOLD {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        })
    }
}

/// Paired tile colors used to synthesize a theme-harmonized checkerboard backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckerPalette {
    pub cell_a: Color,
    pub cell_b: Color,
}

impl CheckerPalette {
    /// Returns theme- and scheme-matched opaque checkerboard tile colors.
    #[must_use]
    pub const fn for_theme(theme: Option<BuiltInTheme>, scheme: ColorScheme) -> Self {
        match (theme, scheme) {
            (Some(BuiltInTheme::Material3Expressive), ColorScheme::Light) => Self {
                cell_a: Color::rgb(0xf3, 0xee, 0xf8),
                cell_b: Color::rgb(0xe6, 0xdf, 0xf0),
            },
            (Some(BuiltInTheme::Material3Expressive), ColorScheme::Dark) => Self {
                cell_a: Color::rgb(0x1c, 0x19, 0x23),
                cell_b: Color::rgb(0x27, 0x23, 0x31),
            },
            (Some(BuiltInTheme::TailwindCss), ColorScheme::Light) => Self {
                cell_a: Color::rgb(0xf4, 0xf4, 0xf5),
                cell_b: Color::rgb(0xe4, 0xe4, 0xe7),
            },
            (Some(BuiltInTheme::TailwindCss), ColorScheme::Dark) => Self {
                cell_a: Color::rgb(0x18, 0x18, 0x1b),
                cell_b: Color::rgb(0x27, 0x27, 0x2a),
            },
            (Some(BuiltInTheme::LiquidGlass), ColorScheme::Light) => Self {
                cell_a: Color::rgb(0xe6, 0xee, 0xfc),
                cell_b: Color::rgb(0xd5, 0xe2, 0xf8),
            },
            (Some(BuiltInTheme::LiquidGlass), ColorScheme::Dark) => Self {
                cell_a: Color::rgb(0x15, 0x20, 0x3a),
                cell_b: Color::rgb(0x21, 0x31, 0x54),
            },
            (None, ColorScheme::Light) => Self {
                cell_a: Color::rgb(0xf1, 0xf5, 0xf9),
                cell_b: Color::rgb(0xe2, 0xe8, 0xf0),
            },
            (None, ColorScheme::Dark) => Self {
                cell_a: Color::rgb(0x1e, 0x24, 0x30),
                cell_b: Color::rgb(0x2a, 0x32, 0x42),
            },
        }
    }
}

/// Cached checkerboard image payload keyed by `(width, height, left_palette, right_palette)`.
#[derive(Clone, Debug, Default)]
pub struct BackdropCache {
    key: Option<(u32, u32, CheckerPalette, Option<CheckerPalette>)>,
    payload: Option<Arc<ImagePayload>>,
}

/// Prepends a cached native checkerboard image to `scene` so `backdrop-filter` blurs visible tiles.
pub(crate) fn prepend_checker_backdrop(
    scene: &mut PaintScene,
    width: u32,
    height: u32,
    left: CheckerPalette,
    split_right: Option<CheckerPalette>,
    cache: &mut BackdropCache,
) {
    let w = width.clamp(1, MAX_BACKDROP_DIM);
    let h = height.clamp(1, MAX_BACKDROP_DIM);
    let next_key = (w, h, left, split_right);
    if cache.key != Some(next_key) || cache.payload.is_none() {
        let rgba = build_checker_rgba(w, h, left, split_right);
        let Ok(img) = DecodedImage::from_rgba8(w, h, rgba) else {
            return;
        };
        cache.key = Some(next_key);
        cache.payload = Some(Arc::new(ImagePayload {
            source: ImageSource::Decoded(img),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            border_radius: 0.0,
        }));
    }
    let Some(payload) = cache.payload.as_ref() else {
        return;
    };
    let mut next = Vec::with_capacity(scene.primitives.len().saturating_add(1));
    next.push(DrawPrimitive::Image {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: w as f32,
            height: h as f32,
        },
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        payload: Arc::clone(payload),
    });
    next.append(&mut scene.primitives);
    scene.primitives = next;
    scene.clear_color = left.cell_a;
}

fn build_checker_rgba(
    width: u32,
    height: u32,
    left: CheckerPalette,
    split_right: Option<CheckerPalette>,
) -> Vec<u8> {
    let row_bytes = (width as usize).saturating_mul(4);
    let total = row_bytes.saturating_mul(height as usize);
    let mut buf = vec![0u8; total];
    let mid_x = width / 2;
    for (y_idx, row) in buf.chunks_exact_mut(row_bytes).enumerate() {
        let ty = (y_idx as u32) / CHECKER_TILE_PX;
        for (x_idx, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = x_idx as u32;
            let pal = match split_right {
                Some(right) if x >= mid_x => right,
                _ => left,
            };
            let tx = x / CHECKER_TILE_PX;
            let c = if (tx + ty).is_multiple_of(2) {
                pal.cell_a
            } else {
                pal.cell_b
            };
            px.copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }
    buf
}

fn wcag_relative_luminance(color: Color) -> f32 {
    let r = srgb_to_linear(color.r);
    let g = srgb_to_linear(color.g);
    let b = srgb_to_linear(color.b);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn srgb_to_linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn parse_hex_rgb(hex: &str) -> Option<Color> {
    let &[b'#', r1, r2, g1, g2, b1, b2] = hex.as_bytes() else {
        return None;
    };
    let pair = |hi: u8, lo: u8| -> Option<u8> {
        let h = (hi as char).to_digit(16)?;
        let l = (lo as char).to_digit(16)?;
        Some(((h << 4) | l) as u8)
    };
    Some(Color::rgb(pair(r1, r2)?, pair(g1, g2)?, pair(b1, b2)?))
}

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

/// Available debug and design overlay toggles rendered on top of the preview scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewOverlayKind {
    Relayout,
    Fps,
    Hit,
    Guides,
}

impl PreviewOverlayKind {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "relayout" => Some(Self::Relayout),
            "fps" => Some(Self::Fps),
            "hit" | "hitboxes" => Some(Self::Hit),
            "guides" | "overlay" => Some(Self::Guides),
            _ => None,
        }
    }
}

/// Active overlay flag bitset (stored as a compact `u8` mask).
/// `GUIDES` uses an inverted bit so `Default` keeps design guides ON while `any()` tracks debug overlays only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewOverlayFlags(u8);

impl PreviewOverlayFlags {
    const RELAYOUT: u8 = 1 << 0;
    const FPS: u8 = 1 << 1;
    const HIT: u8 = 1 << 2;
    const HIDE_GUIDES: u8 = 1 << 3;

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
    pub const fn guides(self) -> bool {
        (self.0 & Self::HIDE_GUIDES) == 0
    }

    #[must_use]
    pub const fn any(self) -> bool {
        (self.0 & (Self::RELAYOUT | Self::FPS | Self::HIT)) != 0
    }

    pub fn set(&mut self, kind: PreviewOverlayKind, enabled: bool) {
        if matches!(kind, PreviewOverlayKind::Guides) {
            if enabled {
                self.0 &= !Self::HIDE_GUIDES;
            } else {
                self.0 |= Self::HIDE_GUIDES;
            }
            return;
        }
        let bit = match kind {
            PreviewOverlayKind::Relayout => Self::RELAYOUT,
            PreviewOverlayKind::Fps => Self::FPS,
            PreviewOverlayKind::Hit => Self::HIT,
            PreviewOverlayKind::Guides => return,
        };
        if enabled {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_overlay_defaults_on_without_marking_debug_any() {
        let mut flags = PreviewOverlayFlags::default();
        assert!(flags.guides());
        assert!(!flags.any());
        assert!(!flags.hit() && !flags.fps() && !flags.relayout());

        assert_eq!(
            PreviewOverlayKind::parse("guides"),
            Some(PreviewOverlayKind::Guides)
        );
        assert_eq!(
            PreviewOverlayKind::parse("overlay"),
            Some(PreviewOverlayKind::Guides)
        );

        flags.set(PreviewOverlayKind::Guides, false);
        assert!(!flags.guides());
        assert!(!flags.any());

        flags.set(PreviewOverlayKind::Hit, true);
        assert!(flags.any() && flags.hit() && !flags.guides());

        flags.set(PreviewOverlayKind::Guides, true);
        assert!(flags.guides() && flags.hit());
    }

    #[test]
    fn canvas_background_parses_presets_and_strict_hex() {
        assert_eq!(CanvasBackground::default(), CanvasBackground::Checker);
        assert_eq!(
            CanvasBackground::parse("checker"),
            Some(CanvasBackground::Checker)
        );
        assert_eq!(
            CanvasBackground::parse("transparent"),
            Some(CanvasBackground::Checker)
        );
        assert_eq!(
            CanvasBackground::parse("DARK"),
            Some(CanvasBackground::Dark)
        );
        assert_eq!(
            CanvasBackground::parse("gray"),
            Some(CanvasBackground::Neutral)
        );
        assert_eq!(
            CanvasBackground::parse("light"),
            Some(CanvasBackground::Light)
        );
        assert_eq!(
            CanvasBackground::parse("theme"),
            Some(CanvasBackground::Theme)
        );
        assert_eq!(
            CanvasBackground::parse(" #AbC123 "),
            Some(CanvasBackground::Custom("#abc123".to_string()))
        );
        assert_eq!(
            CanvasBackground::Custom("#abc123".to_string()).clear_color(),
            Color::rgb(0xab, 0xc1, 0x23)
        );
        assert_eq!(CanvasBackground::Checker.clear_color(), Color::TRANSPARENT);
        assert_eq!(CanvasBackground::Theme.clear_color(), Color::TRANSPARENT);
        assert_eq!(
            CanvasBackground::Dark.clear_color(),
            Color::rgb(0x18, 0x1b, 0x22)
        );
        for bad in ["", "#fff", "#12345g", "javascript:alert(1)", "red"] {
            assert_eq!(CanvasBackground::parse(bad), None, "must reject {bad}");
        }
    }
}
