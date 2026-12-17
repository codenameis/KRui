//! Built-in semantic chart color packs and static WCAG-contrast palette specifications.

use crate::theme::{rgba, SurfaceTokens};
use krui_style::Color;

pub(super) const LIGHT_GRID_ALPHA: u8 = 0xd0;
pub(super) const DARK_GRID_ALPHA: u8 = 0xe8;
pub(super) const OPAQUE_ALPHA: u8 = u8::MAX;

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

pub(super) struct PackColorSpec {
    pub(super) light_accent: Color,
    pub(super) dark_accent: Color,
    pub(super) light_surface: SurfaceTokens,
    pub(super) dark_surface: SurfaceTokens,
    pub(super) light_axis_label: Color,
    pub(super) dark_axis_label: Color,
    pub(super) light_axis_line: Color,
    pub(super) dark_axis_line: Color,
    pub(super) light_grid: Color,
    pub(super) dark_grid: Color,
    pub(super) light_badge_fg: Color,
    pub(super) dark_badge_fg: Color,
    pub(super) light_palette_tail: [Color; 9],
    pub(super) dark_palette_tail: [Color; 9],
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

pub(super) const fn static_spec_for_pack(pack: ChartColorPack) -> Option<&'static PackColorSpec> {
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
