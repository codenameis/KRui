//! Semantic theme tokens, 6 built-in themes, and KR/US financial color conventions.

use crate::color_pack::ChartColorPack;
use crate::ids::{MarkerShape, MarketConvention, ThemePresetKind};
use krui_style::{Color, ColorScheme};

/// Helper constructing an opaque or translucent RGBA color cleanly at compile time.
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

/// Background, pane, and border tokens for a chart canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceTokens {
    /// Outer chart stage background fill.
    pub background: Color,
    /// Inner plot area surface fill.
    pub plot_background: Color,
    /// Outer border between stacked panes.
    pub pane_border: Color,
    /// Text foreground color for titles and tooltips.
    pub foreground: Color,
    /// Secondary text color for subtitles and captions.
    pub muted_foreground: Color,
}

/// Axis line, gridline, and tick label tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisTokens {
    /// Axis baseline stroke color.
    pub line: Color,
    /// Subtle interior gridline color.
    pub grid: Color,
    /// Numeric / categorical tick text color.
    pub label: Color,
    /// Axis tick font size in logical pixels.
    pub font_size: f32,
}

/// Financial candle, volume, and profit/loss semantic colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinancialTokens {
    /// Selected convention (`KrJp` or `UsEu`).
    pub convention: MarketConvention,
    /// Rising bar/candle body and wick color.
    pub bullish: Color,
    /// Falling bar/candle body and wick color.
    pub bearish: Color,
    /// Neutral/flat candle color (`close == open`).
    pub neutral: Color,
    /// Rising bar volume tint.
    pub volume_bullish: Color,
    /// Falling bar volume tint.
    pub volume_bearish: Color,
    /// Support pivot reference color.
    pub support: Color,
    /// Resistance pivot reference color.
    pub resistance: Color,
    /// Pivot point baseline color.
    pub pivot: Color,
}

impl FinancialTokens {
    /// Builds standard tokens for `convention` against light or dark surface contrast.
    pub const fn for_convention(convention: MarketConvention, dark_surface: bool) -> Self {
        match (convention, dark_surface) {
            (MarketConvention::KrJp, true) => Self {
                convention,
                bullish: rgba(0xf4, 0x3f, 0x5e, 0xff),
                bearish: rgba(0x3b, 0x82, 0xf6, 0xff),
                neutral: rgba(0x94, 0xa3, 0xb8, 0xff),
                volume_bullish: rgba(0xf4, 0x3f, 0x5e, 0x68),
                volume_bearish: rgba(0x3b, 0x82, 0xf6, 0x68),
                support: rgba(0x60, 0xa5, 0xfa, 0xcc),
                resistance: rgba(0xfb, 0x71, 0x85, 0xcc),
                pivot: rgba(0xfb, 0xbf, 0x24, 0xd8),
            },
            (MarketConvention::KrJp, false) => Self {
                convention,
                bullish: rgba(0xe1, 0x1d, 0x48, 0xff),
                bearish: rgba(0x25, 0x63, 0xeb, 0xff),
                neutral: rgba(0x64, 0x74, 0x8b, 0xff),
                volume_bullish: rgba(0xe1, 0x1d, 0x48, 0x55),
                volume_bearish: rgba(0x25, 0x63, 0xeb, 0x55),
                support: rgba(0x25, 0x63, 0xeb, 0xb8),
                resistance: rgba(0xe1, 0x1d, 0x48, 0xb8),
                pivot: rgba(0xd9, 0x77, 0x06, 0xd8),
            },
            (MarketConvention::UsEu, true) => Self {
                convention,
                bullish: rgba(0x22, 0xc5, 0x5e, 0xff),
                bearish: rgba(0xef, 0x44, 0x44, 0xff),
                neutral: rgba(0x94, 0xa3, 0xb8, 0xff),
                volume_bullish: rgba(0x22, 0xc5, 0x5e, 0x68),
                volume_bearish: rgba(0xef, 0x44, 0x44, 0x68),
                support: rgba(0x34, 0xd3, 0x99, 0xcc),
                resistance: rgba(0xf8, 0x71, 0x71, 0xcc),
                pivot: rgba(0xfb, 0xbf, 0x24, 0xd8),
            },
            (MarketConvention::UsEu, false) => Self {
                convention,
                bullish: rgba(0x16, 0xa3, 0x4a, 0xff),
                bearish: rgba(0xdc, 0x26, 0x26, 0xff),
                neutral: rgba(0x64, 0x74, 0x8b, 0xff),
                volume_bullish: rgba(0x16, 0xa3, 0x4a, 0x55),
                volume_bearish: rgba(0xdc, 0x26, 0x26, 0x55),
                support: rgba(0x05, 0x96, 0x69, 0xb8),
                resistance: rgba(0xdc, 0x26, 0x26, 0xb8),
                pivot: rgba(0xd9, 0x77, 0x06, 0xd8),
            },
        }
    }
}

/// Interactive crosshair, hover badge, and selection halo tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InteractionTokens {
    /// Crosshair stroke color.
    pub crosshair: Color,
    /// Crosshair pill badge fill color.
    pub badge_bg: Color,
    /// Crosshair pill badge text color.
    pub badge_fg: Color,
    /// Translucent halo alpha factor (`0.0..=1.0`) around hovered marker.
    pub halo_alpha: f32,
}

/// Complete semantic theme pack consumed consistently across all backends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartTheme {
    /// Preset identifier.
    pub preset: ThemePresetKind,
    /// `true` on dark backgrounds (controls defaults when switching convention).
    pub is_dark: bool,
    /// Background and foreground surface tokens.
    pub surface: SurfaceTokens,
    /// Grid, axis line, and label tokens.
    pub axis: AxisTokens,
    /// 10-slot distinguishable multi-series color cycle.
    pub palette: [Color; 10],
    /// Okabe-Ito 8-slot colorblind-safe fallback cycle.
    pub colorblind_palette: [Color; 8],
    /// Shape cycle paired with series indices when markers are enabled.
    pub marker_cycle: [MarkerShape; 7],
    /// Financial candle and pivot tokens.
    pub financial: FinancialTokens,
    /// Crosshair and hover halo tokens.
    pub interaction: InteractionTokens,
}

const DEFAULT_LIGHT_PALETTE: [Color; 10] = [
    rgba(0x25, 0x63, 0xeb, 0xff),
    rgba(0xe1, 0x1d, 0x48, 0xff),
    rgba(0x0d, 0x94, 0x88, 0xff),
    rgba(0xd9, 0x77, 0x06, 0xff),
    rgba(0x7c, 0x3a, 0xed, 0xff),
    rgba(0x02, 0x84, 0xc7, 0xff),
    rgba(0xc0, 0x26, 0xd3, 0xff),
    rgba(0x65, 0xa3, 0x0d, 0xff),
    rgba(0xea, 0x58, 0x0c, 0xff),
    rgba(0x47, 0x55, 0x69, 0xff),
];

const DEFAULT_DARK_PALETTE: [Color; 10] = [
    rgba(0x60, 0xa5, 0xfa, 0xff),
    rgba(0xfb, 0x71, 0x85, 0xff),
    rgba(0x2d, 0xd4, 0xbf, 0xff),
    rgba(0xfb, 0xbf, 0x24, 0xff),
    rgba(0xa7, 0x8b, 0xfa, 0xff),
    rgba(0x38, 0xbd, 0xf8, 0xff),
    rgba(0xe8, 0x79, 0xf9, 0xff),
    rgba(0xa3, 0xe6, 0x35, 0xff),
    rgba(0xfb, 0x92, 0x3c, 0xff),
    rgba(0xcb, 0xd5, 0xe1, 0xff),
];

const OKABE_ITO_PALETTE: [Color; 8] = [
    rgba(0xe6, 0x9f, 0x00, 0xff),
    rgba(0x56, 0xb4, 0xe9, 0xff),
    rgba(0x00, 0x9e, 0x73, 0xff),
    rgba(0xf0, 0xe4, 0x42, 0xff),
    rgba(0x00, 0x72, 0xb2, 0xff),
    rgba(0xd5, 0x5e, 0x00, 0xff),
    rgba(0xcc, 0x79, 0xa7, 0xff),
    rgba(0x1f, 0x29, 0x37, 0xff),
];

const HIGH_CONTRAST_PALETTE: [Color; 10] = [
    rgba(0x00, 0xe5, 0xff, 0xff),
    rgba(0xff, 0xe6, 0x00, 0xff),
    rgba(0xff, 0x4d, 0x88, 0xff),
    rgba(0x39, 0xff, 0x14, 0xff),
    rgba(0xff, 0x91, 0x00, 0xff),
    rgba(0xc0, 0x84, 0xfc, 0xff),
    rgba(0xff, 0xff, 0xff, 0xff),
    rgba(0x7d, 0xf9, 0xff, 0xff),
    rgba(0xff, 0x6e, 0xc7, 0xff),
    rgba(0xb2, 0xff, 0x59, 0xff),
];

const DEFAULT_MARKERS: [MarkerShape; 7] = [
    MarkerShape::Circle,
    MarkerShape::Diamond,
    MarkerShape::Square,
    MarkerShape::TriangleUp,
    MarkerShape::TriangleDown,
    MarkerShape::Ring,
    MarkerShape::Cross,
];

impl Default for ChartTheme {
    fn default() -> Self {
        Self::light()
    }
}

impl ChartTheme {
    /// Daylight studio theme (KR/JP financial defaults).
    pub const fn light() -> Self {
        Self {
            preset: ThemePresetKind::Light,
            is_dark: false,
            surface: SurfaceTokens {
                background: rgba(0xff, 0xff, 0xff, 0xff),
                plot_background: rgba(0xf8, 0xfa, 0xfc, 0xff),
                pane_border: rgba(0xe2, 0xe8, 0xf0, 0xff),
                foreground: rgba(0x0f, 0x17, 0x2a, 0xff),
                muted_foreground: rgba(0x64, 0x74, 0x8b, 0xff),
            },
            axis: AxisTokens {
                line: rgba(0xcb, 0xd5, 0xe1, 0xff),
                grid: rgba(0xe2, 0xe8, 0xf0, 0xd0),
                label: rgba(0x47, 0x55, 0x69, 0xff),
                font_size: 11.0,
            },
            palette: DEFAULT_LIGHT_PALETTE,
            colorblind_palette: OKABE_ITO_PALETTE,
            marker_cycle: DEFAULT_MARKERS,
            financial: FinancialTokens::for_convention(MarketConvention::KrJp, false),
            interaction: InteractionTokens {
                crosshair: rgba(0x47, 0x55, 0x69, 0xb8),
                badge_bg: rgba(0x0f, 0x17, 0x2a, 0xf2),
                badge_fg: rgba(0xff, 0xff, 0xff, 0xff),
                halo_alpha: 0.25,
            },
        }
    }

    /// Slate dark analytical theme.
    pub const fn dark() -> Self {
        Self {
            preset: ThemePresetKind::Dark,
            is_dark: true,
            surface: SurfaceTokens {
                background: rgba(0x11, 0x18, 0x27, 0xff),
                plot_background: rgba(0x0f, 0x17, 0x2a, 0xff),
                pane_border: rgba(0x33, 0x41, 0x55, 0xff),
                foreground: rgba(0xf1, 0xf5, 0xf9, 0xff),
                muted_foreground: rgba(0x94, 0xa3, 0xb8, 0xff),
            },
            axis: AxisTokens {
                line: rgba(0x47, 0x55, 0x69, 0xff),
                grid: rgba(0x1e, 0x29, 0x3b, 0xe8),
                label: rgba(0x94, 0xa3, 0xb8, 0xff),
                font_size: 11.0,
            },
            palette: DEFAULT_DARK_PALETTE,
            colorblind_palette: OKABE_ITO_PALETTE,
            marker_cycle: DEFAULT_MARKERS,
            financial: FinancialTokens::for_convention(MarketConvention::KrJp, true),
            interaction: InteractionTokens {
                crosshair: rgba(0x94, 0xa3, 0xb8, 0xb8),
                badge_bg: rgba(0x33, 0x41, 0x55, 0xf5),
                badge_fg: rgba(0xf8, 0xfa, 0xfc, 0xff),
                halo_alpha: 0.28,
            },
        }
    }

    /// Dark trading terminal theme tailored for KR/JP (red up / blue down).
    pub const fn trading_dark_kr() -> Self {
        let mut t = Self::dark();
        t.preset = ThemePresetKind::TradingDarkKr;
        t.surface.background = rgba(0x0b, 0x0f, 0x19, 0xff);
        t.surface.plot_background = rgba(0x0d, 0x13, 0x21, 0xff);
        t.financial = FinancialTokens::for_convention(MarketConvention::KrJp, true);
        t
    }

    /// Dark trading terminal theme tailored for US/EU (green up / red down).
    pub const fn trading_dark_us() -> Self {
        let mut t = Self::dark();
        t.preset = ThemePresetKind::TradingDarkUs;
        t.surface.background = rgba(0x0b, 0x0f, 0x19, 0xff);
        t.surface.plot_background = rgba(0x0d, 0x13, 0x21, 0xff);
        t.financial = FinancialTokens::for_convention(MarketConvention::UsEu, true);
        t
    }

    /// Minimalist clean-paper report / print theme.
    pub const fn minimal_print() -> Self {
        let mut t = Self::light();
        t.preset = ThemePresetKind::MinimalPrint;
        t.surface.plot_background = rgba(0xff, 0xff, 0xff, 0xff);
        t.axis.grid = rgba(0xe2, 0xe8, 0xf0, 0x80);
        t
    }

    /// WCAG high-contrast dark theme for accessibility.
    pub const fn high_contrast() -> Self {
        let mut t = Self::dark();
        t.preset = ThemePresetKind::HighContrast;
        t.surface = SurfaceTokens {
            background: rgba(0x00, 0x00, 0x00, 0xff),
            plot_background: rgba(0x05, 0x05, 0x05, 0xff),
            pane_border: rgba(0xff, 0xff, 0xff, 0xcc),
            foreground: rgba(0xff, 0xff, 0xff, 0xff),
            muted_foreground: rgba(0xe5, 0xe7, 0xeb, 0xff),
        };
        t.axis = AxisTokens {
            line: rgba(0xff, 0xff, 0xff, 0xff),
            grid: rgba(0x52, 0x52, 0x5b, 0xff),
            label: rgba(0xff, 0xff, 0xff, 0xff),
            font_size: 12.0,
        };
        t.palette = HIGH_CONTRAST_PALETTE;
        t.interaction.crosshair = rgba(0xff, 0xe6, 0x00, 0xf0);
        t
    }

    /// Resolves any built-in [`ThemePresetKind`].
    pub const fn from_preset(kind: ThemePresetKind) -> Self {
        match kind {
            ThemePresetKind::Light => Self::light(),
            ThemePresetKind::Dark => Self::dark(),
            ThemePresetKind::TradingDarkKr => Self::trading_dark_kr(),
            ThemePresetKind::TradingDarkUs => Self::trading_dark_us(),
            ThemePresetKind::MinimalPrint => Self::minimal_print(),
            ThemePresetKind::HighContrast => Self::high_contrast(),
        }
    }

    /// Maps KRui's `ColorScheme` (`Light`/`Dark`) to the matching built-in theme.
    pub const fn from_color_scheme(scheme: ColorScheme) -> Self {
        match scheme {
            ColorScheme::Dark => Self::dark(),
            ColorScheme::Light => Self::light(),
        }
    }

    /// Builds a [`ChartTheme`] matching a [`ChartColorPack`] and [`ColorScheme`].
    pub fn from_color_pack(pack: ChartColorPack, scheme: ColorScheme) -> Self {
        Self::from_color_scheme(scheme).with_color_pack(pack)
    }

    /// Applies [`ChartColorPack`] surface, axis, series palette, and interaction colors while
    /// preserving the active `preset`, `is_dark`, and financial `MarketConvention`.
    pub fn with_color_pack(mut self, pack: ChartColorPack) -> Self {
        if matches!(pack, ChartColorPack::Default) {
            return Self::from_preset(self.preset)
                .with_market_convention(self.financial.convention);
        }
        self.surface = pack.surface_tokens(self.is_dark);
        self.axis = pack.axis_tokens(self.is_dark);
        self.palette = pack.series_palette(self.is_dark);
        self.interaction = pack.interaction_tokens(self.is_dark);
        self
    }

    /// Returns a copy with an overridden 10-color series palette.
    pub const fn with_palette(mut self, palette: [Color; 10]) -> Self {
        self.palette = palette;
        self
    }

    /// Returns a copy switching financial colors to `convention`.
    pub const fn with_market_convention(mut self, convention: MarketConvention) -> Self {
        self.financial = FinancialTokens::for_convention(convention, self.is_dark);
        self
    }

    /// Returns a copy overriding surface tokens.
    pub const fn with_surface(mut self, surface: SurfaceTokens) -> Self {
        self.surface = surface;
        self
    }

    /// Returns a copy overriding axis tokens.
    pub const fn with_axis(mut self, axis: AxisTokens) -> Self {
        self.axis = axis;
        self
    }

    /// Returns a copy overriding interaction tokens.
    pub const fn with_interaction(mut self, interaction: InteractionTokens) -> Self {
        self.interaction = interaction;
        self
    }

    /// Returns the palette color for series `index` (wraps modulo 10).
    pub const fn series_color(&self, index: usize) -> Color {
        self.palette[index % self.palette.len()]
    }

    /// Returns the colorblind-safe Okabe-Ito color for series `index`.
    pub const fn safe_series_color(&self, index: usize) -> Color {
        self.colorblind_palette[index % self.colorblind_palette.len()]
    }

    /// Returns the default marker shape for series `index`.
    pub const fn series_marker(&self, index: usize) -> MarkerShape {
        self.marker_cycle[index % self.marker_cycle.len()]
    }
}

/// Formats an RGBA `Color` into a CSS hex/rgba string (`#RRGGBB` or `rgba(...)`) for `.krui` badges.
pub fn color_to_css(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        let a = c.a as f32 / 255.0;
        format!("rgba({}, {}, {}, {a:.3})", c.r, c.g, c.b)
    }
}
