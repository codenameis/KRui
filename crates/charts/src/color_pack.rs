//! Semantic chart color packs synchronized 1:1 with `pkg://krui-ui/themes/colors.css`.

mod palettes;
pub use palettes::ChartColorPack;
use palettes::{static_spec_for_pack, DARK_GRID_ALPHA, LIGHT_GRID_ALPHA, OPAQUE_ALPHA};

use crate::theme::{rgba, AxisTokens, ChartTheme, InteractionTokens, SurfaceTokens};
use krui_style::{Color, ColorScheme};

const FULL_CIRCLE_DEG: f32 = 360.0;
const DEFAULT_SEED_HUE_DEG: f32 = 250.0;
const DEFAULT_AXIS_FONT_SIZE_PX: f32 = 11.0;

const LIGHT_ACCENT_L: f32 = 0.47;
const LIGHT_ACCENT_C: f32 = 0.18;
const DARK_ACCENT_L: f32 = 0.76;
const DARK_ACCENT_C: f32 = 0.148;

const LIGHT_SURFACE_L: f32 = 0.985;
const LIGHT_SURFACE_C: f32 = 0.008;
const LIGHT_PLOT_L: f32 = 0.998;
const LIGHT_PLOT_C: f32 = 0.004;
const LIGHT_BORDER_L: f32 = 0.84;
const LIGHT_BORDER_C: f32 = 0.018;
const LIGHT_FG_L: f32 = 0.18;
const LIGHT_FG_C: f32 = 0.020;
const LIGHT_MUTED_L: f32 = 0.42;
const LIGHT_MUTED_C: f32 = 0.024;
const LIGHT_GRID_L: f32 = 0.90;
const LIGHT_GRID_C: f32 = 0.014;

const DARK_SURFACE_L: f32 = 0.14;
const DARK_SURFACE_C: f32 = 0.016;
const DARK_PLOT_L: f32 = 0.17;
const DARK_PLOT_C: f32 = 0.018;
const DARK_BORDER_L: f32 = 0.32;
const DARK_BORDER_C: f32 = 0.024;
const DARK_FG_L: f32 = 0.95;
const DARK_FG_C: f32 = 0.010;
const DARK_MUTED_L: f32 = 0.75;
const DARK_MUTED_C: f32 = 0.020;
const DARK_GRID_L: f32 = 0.24;
const DARK_GRID_C: f32 = 0.020;

const LIGHT_SERIES_L: f32 = 0.54;
const LIGHT_SERIES_C: f32 = 0.175;
const DARK_SERIES_L: f32 = 0.74;
const DARK_SERIES_C: f32 = 0.155;

const CROSSHAIR_ALPHA: u8 = 0xc4;
const BADGE_ALPHA_LIGHT: u8 = 0xf2;
const BADGE_ALPHA_DARK: u8 = 0xf5;
const HALO_ALPHA_LIGHT: f32 = 0.25;
const HALO_ALPHA_DARK: f32 = 0.28;
const RGB_SCALE_MAX: f32 = u8::MAX as f32;

// OKLab -> LMS matrix coefficients (Bjorn Ottosson's OKLab specification).
const OKLAB_L_TO_A: f32 = 0.396_337_78;
const OKLAB_L_TO_B: f32 = 0.215_803_76;
const OKLAB_M_TO_A: f32 = -0.105_561_35;
const OKLAB_M_TO_B: f32 = -0.063_854_17;
const OKLAB_S_TO_A: f32 = -0.089_484_18;
const OKLAB_S_TO_B: f32 = -1.291_485_5;

// LMS -> linear sRGB matrix coefficients.
const LMS_TO_R_L: f32 = 4.076_741_7;
const LMS_TO_R_M: f32 = -3.307_711_6;
const LMS_TO_R_S: f32 = 0.230_969_93;
const LMS_TO_G_L: f32 = -1.268_438;
const LMS_TO_G_M: f32 = 2.609_757_4;
const LMS_TO_G_S: f32 = -0.341_319_4;
const LMS_TO_B_L: f32 = -0.004_196_086_3;
const LMS_TO_B_M: f32 = -0.703_418_6;
const LMS_TO_B_S: f32 = 1.707_614_7;

// IEC 61966-2-1 sRGB transfer function constants.
const SRGB_LINEAR_KNEE: f32 = 0.003_130_8;
const SRGB_LINEAR_SLOPE: f32 = 12.92;
const SRGB_GAMMA_SCALE: f32 = 1.055;
const SRGB_GAMMA_OFFSET: f32 = 0.055;
const SRGB_GAMMA_EXP_INV: f32 = 1.0 / 2.4;

const SERIES_HUE_OFFSETS_DEG: [f32; 10] = [
    0.0, 148.0, 42.0, 212.0, 96.0, 274.0, 178.0, 318.0, 68.0, 240.0,
];

impl ChartColorPack {
    /// Resolves a CSS `data-color` attribute slug into a [`ChartColorPack`].
    pub fn from_slug(slug: &str) -> Self {
        match slug.trim().to_ascii_lowercase().as_str() {
            "ocean" => Self::Ocean,
            "emerald" => Self::Emerald,
            "rose" => Self::Rose,
            "amber" => Self::Amber,
            "violet" => Self::Violet,
            "cyan" => Self::Cyan,
            "slate" => Self::Slate,
            "custom" => Self::CustomHue(DEFAULT_SEED_HUE_DEG),
            _ => Self::Default,
        }
    }

    /// Returns the matching CSS `data-color` attribute slug.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Ocean => "ocean",
            Self::Emerald => "emerald",
            Self::Rose => "rose",
            Self::Amber => "amber",
            Self::Violet => "violet",
            Self::Cyan => "cyan",
            Self::Slate => "slate",
            Self::CustomHue(_) => "custom",
        }
    }

    /// Returns the primary accent color matching `colors.css` `--krui-accent`.
    pub fn accent_color(self, is_dark: bool) -> Color {
        match static_spec_for_pack(self) {
            Some(spec) => {
                if is_dark {
                    spec.dark_accent
                } else {
                    spec.light_accent
                }
            }
            None => {
                let h = custom_hue_or_default(self);
                if is_dark {
                    oklch_to_srgb(DARK_ACCENT_L, DARK_ACCENT_C, h, OPAQUE_ALPHA)
                } else {
                    oklch_to_srgb(LIGHT_ACCENT_L, LIGHT_ACCENT_C, h, OPAQUE_ALPHA)
                }
            }
        }
    }

    /// Returns surface, plot backdrop, border, and foreground tokens for this color pack.
    pub fn surface_tokens(self, is_dark: bool) -> SurfaceTokens {
        match static_spec_for_pack(self) {
            Some(spec) => {
                if is_dark {
                    spec.dark_surface
                } else {
                    spec.light_surface
                }
            }
            None => {
                let h = custom_hue_or_default(self);
                if is_dark {
                    SurfaceTokens {
                        background: oklch_to_srgb(DARK_SURFACE_L, DARK_SURFACE_C, h, OPAQUE_ALPHA),
                        plot_background: oklch_to_srgb(DARK_PLOT_L, DARK_PLOT_C, h, OPAQUE_ALPHA),
                        pane_border: oklch_to_srgb(DARK_BORDER_L, DARK_BORDER_C, h, OPAQUE_ALPHA),
                        foreground: oklch_to_srgb(DARK_FG_L, DARK_FG_C, h, OPAQUE_ALPHA),
                        muted_foreground: oklch_to_srgb(
                            DARK_MUTED_L,
                            DARK_MUTED_C,
                            h,
                            OPAQUE_ALPHA,
                        ),
                    }
                } else {
                    SurfaceTokens {
                        background: oklch_to_srgb(
                            LIGHT_SURFACE_L,
                            LIGHT_SURFACE_C,
                            h,
                            OPAQUE_ALPHA,
                        ),
                        plot_background: oklch_to_srgb(LIGHT_PLOT_L, LIGHT_PLOT_C, h, OPAQUE_ALPHA),
                        pane_border: oklch_to_srgb(LIGHT_BORDER_L, LIGHT_BORDER_C, h, OPAQUE_ALPHA),
                        foreground: oklch_to_srgb(LIGHT_FG_L, LIGHT_FG_C, h, OPAQUE_ALPHA),
                        muted_foreground: oklch_to_srgb(
                            LIGHT_MUTED_L,
                            LIGHT_MUTED_C,
                            h,
                            OPAQUE_ALPHA,
                        ),
                    }
                }
            }
        }
    }

    /// Returns axis baseline, grid, and tick label tokens for this color pack.
    pub fn axis_tokens(self, is_dark: bool) -> AxisTokens {
        match static_spec_for_pack(self) {
            Some(spec) => {
                if is_dark {
                    AxisTokens {
                        line: spec.dark_axis_line,
                        grid: spec.dark_grid,
                        label: spec.dark_axis_label,
                        font_size: DEFAULT_AXIS_FONT_SIZE_PX,
                    }
                } else {
                    AxisTokens {
                        line: spec.light_axis_line,
                        grid: spec.light_grid,
                        label: spec.light_axis_label,
                        font_size: DEFAULT_AXIS_FONT_SIZE_PX,
                    }
                }
            }
            None => {
                let h = custom_hue_or_default(self);
                if is_dark {
                    AxisTokens {
                        line: oklch_to_srgb(DARK_BORDER_L, DARK_BORDER_C, h, OPAQUE_ALPHA),
                        grid: oklch_to_srgb(DARK_GRID_L, DARK_GRID_C, h, DARK_GRID_ALPHA),
                        label: oklch_to_srgb(DARK_MUTED_L, DARK_MUTED_C, h, OPAQUE_ALPHA),
                        font_size: DEFAULT_AXIS_FONT_SIZE_PX,
                    }
                } else {
                    AxisTokens {
                        line: oklch_to_srgb(LIGHT_BORDER_L, LIGHT_BORDER_C, h, OPAQUE_ALPHA),
                        grid: oklch_to_srgb(LIGHT_GRID_L, LIGHT_GRID_C, h, LIGHT_GRID_ALPHA),
                        label: oklch_to_srgb(LIGHT_MUTED_L, LIGHT_MUTED_C, h, OPAQUE_ALPHA),
                        font_size: DEFAULT_AXIS_FONT_SIZE_PX,
                    }
                }
            }
        }
    }

    /// Returns crosshair, tooltip badge, and hover halo tokens for this color pack.
    pub fn interaction_tokens(self, is_dark: bool) -> InteractionTokens {
        let accent = self.accent_color(is_dark);
        let badge_fg = match static_spec_for_pack(self) {
            Some(spec) => {
                if is_dark {
                    spec.dark_badge_fg
                } else {
                    spec.light_badge_fg
                }
            }
            None => {
                let h = custom_hue_or_default(self);
                if is_dark {
                    oklch_to_srgb(LIGHT_FG_L, LIGHT_FG_C, h, OPAQUE_ALPHA)
                } else {
                    rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA)
                }
            }
        };
        let badge_alpha = if is_dark {
            BADGE_ALPHA_DARK
        } else {
            BADGE_ALPHA_LIGHT
        };
        InteractionTokens {
            crosshair: rgba(accent.r, accent.g, accent.b, CROSSHAIR_ALPHA),
            badge_bg: rgba(accent.r, accent.g, accent.b, badge_alpha),
            badge_fg,
            halo_alpha: if is_dark {
                HALO_ALPHA_DARK
            } else {
                HALO_ALPHA_LIGHT
            },
        }
    }

    /// Returns a 10-slot distinguishable multi-series color cycle anchored on the pack accent.
    pub fn series_palette(self, is_dark: bool) -> [Color; 10] {
        let Some(spec) = static_spec_for_pack(self) else {
            let base = custom_hue_or_default(self);
            let (l, c) = if is_dark {
                (DARK_SERIES_L, DARK_SERIES_C)
            } else {
                (LIGHT_SERIES_L, LIGHT_SERIES_C)
            };
            let mut palette = SERIES_HUE_OFFSETS_DEG.map(|offset| {
                oklch_to_srgb(
                    l,
                    c,
                    (base + offset).rem_euclid(FULL_CIRCLE_DEG),
                    OPAQUE_ALPHA,
                )
            });
            palette[0] = self.accent_color(is_dark);
            return palette;
        };
        let first = if is_dark {
            spec.dark_accent
        } else {
            spec.light_accent
        };
        let tail = if is_dark {
            spec.dark_palette_tail
        } else {
            spec.light_palette_tail
        };
        [
            first, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5], tail[6], tail[7], tail[8],
        ]
    }
}

fn custom_hue_or_default(pack: ChartColorPack) -> f32 {
    match pack {
        ChartColorPack::CustomHue(hue) => sanitize_hue(hue),
        _ => DEFAULT_SEED_HUE_DEG,
    }
}

fn sanitize_hue(hue_deg: f32) -> f32 {
    if hue_deg.is_finite() {
        hue_deg.rem_euclid(FULL_CIRCLE_DEG)
    } else {
        DEFAULT_SEED_HUE_DEG
    }
}

fn oklch_to_srgb(l: f32, c: f32, hue_deg: f32, alpha: u8) -> Color {
    let h_rad = sanitize_hue(hue_deg).to_radians();
    let a = c * h_rad.cos();
    let b = c * h_rad.sin();

    let l_root = l + OKLAB_L_TO_A * a + OKLAB_L_TO_B * b;
    let m_root = l + OKLAB_M_TO_A * a + OKLAB_M_TO_B * b;
    let s_root = l + OKLAB_S_TO_A * a + OKLAB_S_TO_B * b;

    let l_lin = l_root * l_root * l_root;
    let m_lin = m_root * m_root * m_root;
    let s_lin = s_root * s_root * s_root;

    let r_lin = LMS_TO_R_L * l_lin + LMS_TO_R_M * m_lin + LMS_TO_R_S * s_lin;
    let g_lin = LMS_TO_G_L * l_lin + LMS_TO_G_M * m_lin + LMS_TO_G_S * s_lin;
    let b_lin = LMS_TO_B_L * l_lin + LMS_TO_B_M * m_lin + LMS_TO_B_S * s_lin;

    Color {
        r: linear_channel_to_u8(r_lin),
        g: linear_channel_to_u8(g_lin),
        b: linear_channel_to_u8(b_lin),
        a: alpha,
    }
}

fn linear_channel_to_u8(linear: f32) -> u8 {
    let clamped = linear.clamp(0.0, 1.0);
    let srgb = if clamped <= SRGB_LINEAR_KNEE {
        SRGB_LINEAR_SLOPE * clamped
    } else {
        SRGB_GAMMA_SCALE * clamped.powf(SRGB_GAMMA_EXP_INV) - SRGB_GAMMA_OFFSET
    };
    (srgb.clamp(0.0, 1.0) * RGB_SCALE_MAX)
        .round()
        .clamp(0.0, RGB_SCALE_MAX) as u8
}

impl ChartTheme {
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
}
