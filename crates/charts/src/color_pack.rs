//! Semantic chart color packs synchronized 1:1 with `pkg://krui-ui/themes/colors.css`.

use crate::theme::{rgba, AxisTokens, InteractionTokens, SurfaceTokens};
use krui_style::Color;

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

const LIGHT_GRID_ALPHA: u8 = 0xd0;
const DARK_GRID_ALPHA: u8 = 0xe8;
const CROSSHAIR_ALPHA: u8 = 0xc4;
const BADGE_ALPHA_LIGHT: u8 = 0xf2;
const BADGE_ALPHA_DARK: u8 = 0xf5;
const HALO_ALPHA_LIGHT: f32 = 0.25;
const HALO_ALPHA_DARK: f32 = 0.28;
const OPAQUE_ALPHA: u8 = u8::MAX;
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

/// Built-in semantic color packs aligned 1:1 with `pkg://krui-ui/themes/colors.css`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ChartColorPack {
    /// Theme baseline colors without overrides (`data-color="default"`).
    #[default]
    Default,
    /// Ocean Blue (`data-color="ocean"`).
    Ocean,
    /// Emerald (`data-color="emerald"`).
    Emerald,
    /// Rose (`data-color="rose"`).
    Rose,
    /// Amber (`data-color="amber"`).
    Amber,
    /// Violet (`data-color="violet"`).
    Violet,
    /// Cyan (`data-color="cyan"`).
    Cyan,
    /// Slate Monochrome (`data-color="slate"`).
    Slate,
    /// Dynamic OKLCH seed hue in degrees (`0.0..360.0`), matching `data-color="custom"`.
    CustomHue(f32),
}

struct PackColorSpec {
    light_accent: Color,
    dark_accent: Color,
    light_surface: SurfaceTokens,
    dark_surface: SurfaceTokens,
    light_axis_label: Color,
    dark_axis_label: Color,
    light_axis_line: Color,
    dark_axis_line: Color,
    light_grid: Color,
    dark_grid: Color,
    light_badge_fg: Color,
    dark_badge_fg: Color,
    light_palette_tail: [Color; 9],
    dark_palette_tail: [Color; 9],
}

const PACK_TAIL_LIGHT_DEFAULT: [Color; 9] = [
    rgba(0xe1, 0x1d, 0x48, OPAQUE_ALPHA),
    rgba(0x0d, 0x94, 0x88, OPAQUE_ALPHA),
    rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
    rgba(0x7c, 0x3a, 0xed, OPAQUE_ALPHA),
    rgba(0x02, 0x84, 0xc7, OPAQUE_ALPHA),
    rgba(0xc0, 0x26, 0xd3, OPAQUE_ALPHA),
    rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
    rgba(0xea, 0x58, 0x0c, OPAQUE_ALPHA),
    rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
];

const PACK_TAIL_DARK_DEFAULT: [Color; 9] = [
    rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
    rgba(0x2d, 0xd4, 0xbf, OPAQUE_ALPHA),
    rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
    rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
    rgba(0x38, 0xbd, 0xf8, OPAQUE_ALPHA),
    rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
    rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
    rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
    rgba(0xcb, 0xd5, 0xe1, OPAQUE_ALPHA),
];

const DEFAULT_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
    dark_accent: rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        plot_background: rgba(0xf8, 0xfa, 0xfc, OPAQUE_ALPHA),
        pane_border: rgba(0xe2, 0xe8, 0xf0, OPAQUE_ALPHA),
        foreground: rgba(0x0f, 0x17, 0x2a, OPAQUE_ALPHA),
        muted_foreground: rgba(0x64, 0x74, 0x8b, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x11, 0x18, 0x27, OPAQUE_ALPHA),
        plot_background: rgba(0x0f, 0x17, 0x2a, OPAQUE_ALPHA),
        pane_border: rgba(0x33, 0x41, 0x55, OPAQUE_ALPHA),
        foreground: rgba(0xf1, 0xf5, 0xf9, OPAQUE_ALPHA),
        muted_foreground: rgba(0x94, 0xa3, 0xb8, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
    dark_axis_label: rgba(0x94, 0xa3, 0xb8, OPAQUE_ALPHA),
    light_axis_line: rgba(0xcb, 0xd5, 0xe1, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
    light_grid: rgba(0xe2, 0xe8, 0xf0, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x1e, 0x29, 0x3b, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x09, 0x15, 0x2b, OPAQUE_ALPHA),
    light_palette_tail: PACK_TAIL_LIGHT_DEFAULT,
    dark_palette_tail: PACK_TAIL_DARK_DEFAULT,
};

const OCEAN_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
    dark_accent: rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xf8, 0xfa, 0xfc, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xcb, 0xd5, 0xe1, OPAQUE_ALPHA),
        foreground: rgba(0x0f, 0x17, 0x2a, OPAQUE_ALPHA),
        muted_foreground: rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x09, 0x0d, 0x16, OPAQUE_ALPHA),
        plot_background: rgba(0x0f, 0x17, 0x2a, OPAQUE_ALPHA),
        pane_border: rgba(0x33, 0x41, 0x55, OPAQUE_ALPHA),
        foreground: rgba(0xf1, 0xf5, 0xf9, OPAQUE_ALPHA),
        muted_foreground: rgba(0x94, 0xa3, 0xb8, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
    dark_axis_label: rgba(0x94, 0xa3, 0xb8, OPAQUE_ALPHA),
    light_axis_line: rgba(0xcb, 0xd5, 0xe1, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x33, 0x41, 0x55, OPAQUE_ALPHA),
    light_grid: rgba(0xe2, 0xe8, 0xf0, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x1e, 0x29, 0x3b, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x09, 0x15, 0x2b, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0x08, 0x91, 0xb2, OPAQUE_ALPHA),
        rgba(0x7c, 0x3a, 0xed, OPAQUE_ALPHA),
        rgba(0x04, 0x78, 0x57, OPAQUE_ALPHA),
        rgba(0xe1, 0x1d, 0x48, OPAQUE_ALPHA),
        rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
        rgba(0x02, 0x84, 0xc7, OPAQUE_ALPHA),
        rgba(0xc0, 0x26, 0xd3, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0x47, 0x55, 0x69, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0x22, 0xd3, 0xee, OPAQUE_ALPHA),
        rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
        rgba(0x34, 0xd3, 0x99, OPAQUE_ALPHA),
        rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
        rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
        rgba(0x38, 0xbd, 0xf8, OPAQUE_ALPHA),
        rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0x94, 0xa3, 0xb8, OPAQUE_ALPHA),
    ],
};

const EMERALD_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x04, 0x78, 0x57, OPAQUE_ALPHA),
    dark_accent: rgba(0x34, 0xd3, 0x99, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xf7, 0xfb, 0xf9, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xc5, 0xdd, 0xd1, OPAQUE_ALPHA),
        foreground: rgba(0x0b, 0x1f, 0x17, OPAQUE_ALPHA),
        muted_foreground: rgba(0x3b, 0x54, 0x49, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x07, 0x13, 0x0e, OPAQUE_ALPHA),
        plot_background: rgba(0x0b, 0x1a, 0x14, OPAQUE_ALPHA),
        pane_border: rgba(0x24, 0x40, 0x34, OPAQUE_ALPHA),
        foreground: rgba(0xec, 0xfd, 0xf5, OPAQUE_ALPHA),
        muted_foreground: rgba(0x9b, 0xc2, 0xb1, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x3b, 0x54, 0x49, OPAQUE_ALPHA),
    dark_axis_label: rgba(0x9b, 0xc2, 0xb1, OPAQUE_ALPHA),
    light_axis_line: rgba(0xc5, 0xdd, 0xd1, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x24, 0x40, 0x34, OPAQUE_ALPHA),
    light_grid: rgba(0xdf, 0xed, 0xe6, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x17, 0x2e, 0x24, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x03, 0x26, 0x1b, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0x02, 0x84, 0xc7, OPAQUE_ALPHA),
        rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
        rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
        rgba(0xe1, 0x1d, 0x48, OPAQUE_ALPHA),
        rgba(0x7c, 0x3a, 0xed, OPAQUE_ALPHA),
        rgba(0x0d, 0x94, 0x88, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0xea, 0x58, 0x0c, OPAQUE_ALPHA),
        rgba(0x3b, 0x54, 0x49, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0x38, 0xbd, 0xf8, OPAQUE_ALPHA),
        rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
        rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
        rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
        rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
        rgba(0x2d, 0xd4, 0xbf, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
        rgba(0x9b, 0xc2, 0xb1, OPAQUE_ALPHA),
    ],
};

const ROSE_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0xbe, 0x12, 0x3c, OPAQUE_ALPHA),
    dark_accent: rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xff, 0xf9, 0xfa, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xe6, 0xcc, 0xd3, OPAQUE_ALPHA),
        foreground: rgba(0x23, 0x10, 0x15, OPAQUE_ALPHA),
        muted_foreground: rgba(0x5e, 0x42, 0x49, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x16, 0x0a, 0x0e, OPAQUE_ALPHA),
        plot_background: rgba(0x1c, 0x0d, 0x12, OPAQUE_ALPHA),
        pane_border: rgba(0x4a, 0x25, 0x31, OPAQUE_ALPHA),
        foreground: rgba(0xff, 0xf1, 0xf2, OPAQUE_ALPHA),
        muted_foreground: rgba(0xd4, 0xab, 0xb5, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x5e, 0x42, 0x49, OPAQUE_ALPHA),
    dark_axis_label: rgba(0xd4, 0xab, 0xb5, OPAQUE_ALPHA),
    light_axis_line: rgba(0xe6, 0xcc, 0xd3, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x4a, 0x25, 0x31, OPAQUE_ALPHA),
    light_grid: rgba(0xf9, 0xe1, 0xe7, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x30, 0x18, 0x20, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x3b, 0x07, 0x14, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0xa2, 0x1c, 0xaf, OPAQUE_ALPHA),
        rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
        rgba(0x0d, 0x94, 0x88, OPAQUE_ALPHA),
        rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
        rgba(0x7c, 0x3a, 0xed, OPAQUE_ALPHA),
        rgba(0x02, 0x84, 0xc7, OPAQUE_ALPHA),
        rgba(0xea, 0x58, 0x0c, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0x5e, 0x42, 0x49, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
        rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
        rgba(0x2d, 0xd4, 0xbf, OPAQUE_ALPHA),
        rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
        rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
        rgba(0x38, 0xbd, 0xf8, OPAQUE_ALPHA),
        rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0xd4, 0xab, 0xb5, OPAQUE_ALPHA),
    ],
};

const AMBER_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0xb4, 0x53, 0x09, OPAQUE_ALPHA),
    dark_accent: rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xff, 0xfc, 0xf7, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xdf, 0xd1, 0xba, OPAQUE_ALPHA),
        foreground: rgba(0x1f, 0x17, 0x09, OPAQUE_ALPHA),
        muted_foreground: rgba(0x57, 0x4a, 0x35, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x14, 0x10, 0x08, OPAQUE_ALPHA),
        plot_background: rgba(0x1a, 0x15, 0x0b, OPAQUE_ALPHA),
        pane_border: rgba(0x45, 0x38, 0x22, OPAQUE_ALPHA),
        foreground: rgba(0xff, 0xfb, 0xeb, OPAQUE_ALPHA),
        muted_foreground: rgba(0xcb, 0xbb, 0xa0, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x57, 0x4a, 0x35, OPAQUE_ALPHA),
    dark_axis_label: rgba(0xcb, 0xbb, 0xa0, OPAQUE_ALPHA),
    light_axis_line: rgba(0xdf, 0xd1, 0xba, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x45, 0x38, 0x22, OPAQUE_ALPHA),
    light_grid: rgba(0xf3, 0xe6, 0xcf, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x2d, 0x24, 0x15, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x27, 0x17, 0x02, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0xc2, 0x41, 0x0c, OPAQUE_ALPHA),
        rgba(0x04, 0x78, 0x57, OPAQUE_ALPHA),
        rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
        rgba(0xbe, 0x12, 0x3c, OPAQUE_ALPHA),
        rgba(0x7c, 0x3a, 0xed, OPAQUE_ALPHA),
        rgba(0x08, 0x91, 0xb2, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0xc0, 0x26, 0xd3, OPAQUE_ALPHA),
        rgba(0x57, 0x4a, 0x35, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
        rgba(0x34, 0xd3, 0x99, OPAQUE_ALPHA),
        rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
        rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
        rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
        rgba(0x22, 0xd3, 0xee, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
        rgba(0xcb, 0xbb, 0xa0, OPAQUE_ALPHA),
    ],
};

const VIOLET_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x6d, 0x28, 0xd9, OPAQUE_ALPHA),
    dark_accent: rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xfa, 0xf8, 0xff, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xd4, 0xcc, 0xe9, OPAQUE_ALPHA),
        foreground: rgba(0x17, 0x13, 0x26, OPAQUE_ALPHA),
        muted_foreground: rgba(0x4e, 0x46, 0x68, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x0e, 0x0b, 0x1a, OPAQUE_ALPHA),
        plot_background: rgba(0x12, 0x0f, 0x22, OPAQUE_ALPHA),
        pane_border: rgba(0x36, 0x2e, 0x59, OPAQUE_ALPHA),
        foreground: rgba(0xf5, 0xf3, 0xff, OPAQUE_ALPHA),
        muted_foreground: rgba(0xb8, 0xb0, 0xd8, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x4e, 0x46, 0x68, OPAQUE_ALPHA),
    dark_axis_label: rgba(0xb8, 0xb0, 0xd8, OPAQUE_ALPHA),
    light_axis_line: rgba(0xd4, 0xcc, 0xe9, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x36, 0x2e, 0x59, OPAQUE_ALPHA),
    light_grid: rgba(0xe6, 0xdf, 0xfb, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x23, 0x1d, 0x3d, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x1e, 0x0d, 0x42, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0xbe, 0x18, 0x5d, OPAQUE_ALPHA),
        rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
        rgba(0x04, 0x78, 0x57, OPAQUE_ALPHA),
        rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
        rgba(0x0e, 0x74, 0x90, OPAQUE_ALPHA),
        rgba(0xc0, 0x26, 0xd3, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0xea, 0x58, 0x0c, OPAQUE_ALPHA),
        rgba(0x4e, 0x46, 0x68, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0xf4, 0x72, 0xb6, OPAQUE_ALPHA),
        rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
        rgba(0x34, 0xd3, 0x99, OPAQUE_ALPHA),
        rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
        rgba(0x22, 0xd3, 0xee, OPAQUE_ALPHA),
        rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
        rgba(0xb8, 0xb0, 0xd8, OPAQUE_ALPHA),
    ],
};

const CYAN_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x0e, 0x74, 0x90, OPAQUE_ALPHA),
    dark_accent: rgba(0x22, 0xd3, 0xee, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xf7, 0xfc, 0xfd, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xc1, 0xdc, 0xe3, OPAQUE_ALPHA),
        foreground: rgba(0x0a, 0x1d, 0x22, OPAQUE_ALPHA),
        muted_foreground: rgba(0x3a, 0x55, 0x5e, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x06, 0x13, 0x17, OPAQUE_ALPHA),
        plot_background: rgba(0x09, 0x18, 0x1d, OPAQUE_ALPHA),
        pane_border: rgba(0x22, 0x40, 0x4a, OPAQUE_ALPHA),
        foreground: rgba(0xec, 0xfe, 0xff, OPAQUE_ALPHA),
        muted_foreground: rgba(0x9b, 0xc2, 0xcc, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x3a, 0x55, 0x5e, OPAQUE_ALPHA),
    dark_axis_label: rgba(0x9b, 0xc2, 0xcc, OPAQUE_ALPHA),
    light_axis_line: rgba(0xc1, 0xdc, 0xe3, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x22, 0x40, 0x4a, OPAQUE_ALPHA),
    light_grid: rgba(0xd9, 0xee, 0xf3, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x16, 0x2d, 0x35, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x04, 0x24, 0x2d, OPAQUE_ALPHA),
    light_palette_tail: [
        rgba(0x25, 0x63, 0xeb, OPAQUE_ALPHA),
        rgba(0x04, 0x78, 0x57, OPAQUE_ALPHA),
        rgba(0xd9, 0x77, 0x06, OPAQUE_ALPHA),
        rgba(0xbe, 0x12, 0x3c, OPAQUE_ALPHA),
        rgba(0x6d, 0x28, 0xd9, OPAQUE_ALPHA),
        rgba(0x65, 0xa3, 0x0d, OPAQUE_ALPHA),
        rgba(0xc0, 0x26, 0xd3, OPAQUE_ALPHA),
        rgba(0xea, 0x58, 0x0c, OPAQUE_ALPHA),
        rgba(0x3a, 0x55, 0x5e, OPAQUE_ALPHA),
    ],
    dark_palette_tail: [
        rgba(0x60, 0xa5, 0xfa, OPAQUE_ALPHA),
        rgba(0x34, 0xd3, 0x99, OPAQUE_ALPHA),
        rgba(0xfb, 0xbf, 0x24, OPAQUE_ALPHA),
        rgba(0xfb, 0x71, 0x85, OPAQUE_ALPHA),
        rgba(0xa7, 0x8b, 0xfa, OPAQUE_ALPHA),
        rgba(0xa3, 0xe6, 0x35, OPAQUE_ALPHA),
        rgba(0xe8, 0x79, 0xf9, OPAQUE_ALPHA),
        rgba(0xfb, 0x92, 0x3c, OPAQUE_ALPHA),
        rgba(0x9b, 0xc2, 0xcc, OPAQUE_ALPHA),
    ],
};

const SLATE_SPEC: PackColorSpec = PackColorSpec {
    light_accent: rgba(0x18, 0x18, 0x1b, OPAQUE_ALPHA),
    dark_accent: rgba(0xf4, 0xf4, 0xf5, OPAQUE_ALPHA),
    light_surface: SurfaceTokens {
        background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        plot_background: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
        pane_border: rgba(0xd4, 0xd4, 0xd8, OPAQUE_ALPHA),
        foreground: rgba(0x09, 0x09, 0x0b, OPAQUE_ALPHA),
        muted_foreground: rgba(0x52, 0x52, 0x5b, OPAQUE_ALPHA),
    },
    dark_surface: SurfaceTokens {
        background: rgba(0x09, 0x09, 0x0b, OPAQUE_ALPHA),
        plot_background: rgba(0x12, 0x12, 0x15, OPAQUE_ALPHA),
        pane_border: rgba(0x3f, 0x3f, 0x46, OPAQUE_ALPHA),
        foreground: rgba(0xfa, 0xfa, 0xfa, OPAQUE_ALPHA),
        muted_foreground: rgba(0xa1, 0xa1, 0xaa, OPAQUE_ALPHA),
    },
    light_axis_label: rgba(0x52, 0x52, 0x5b, OPAQUE_ALPHA),
    dark_axis_label: rgba(0xa1, 0xa1, 0xaa, OPAQUE_ALPHA),
    light_axis_line: rgba(0xd4, 0xd4, 0xd8, OPAQUE_ALPHA),
    dark_axis_line: rgba(0x3f, 0x3f, 0x46, OPAQUE_ALPHA),
    light_grid: rgba(0xe4, 0xe4, 0xe7, LIGHT_GRID_ALPHA),
    dark_grid: rgba(0x27, 0x27, 0x2a, DARK_GRID_ALPHA),
    light_badge_fg: rgba(0xff, 0xff, 0xff, OPAQUE_ALPHA),
    dark_badge_fg: rgba(0x09, 0x09, 0x0b, OPAQUE_ALPHA),
    light_palette_tail: PACK_TAIL_LIGHT_DEFAULT,
    dark_palette_tail: PACK_TAIL_DARK_DEFAULT,
};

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

const fn static_spec_for_pack(pack: ChartColorPack) -> Option<&'static PackColorSpec> {
    match pack {
        ChartColorPack::Default => Some(&DEFAULT_SPEC),
        ChartColorPack::Ocean => Some(&OCEAN_SPEC),
        ChartColorPack::Emerald => Some(&EMERALD_SPEC),
        ChartColorPack::Rose => Some(&ROSE_SPEC),
        ChartColorPack::Amber => Some(&AMBER_SPEC),
        ChartColorPack::Violet => Some(&VIOLET_SPEC),
        ChartColorPack::Cyan => Some(&CYAN_SPEC),
        ChartColorPack::Slate => Some(&SLATE_SPEC),
        ChartColorPack::CustomHue(_) => None,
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
