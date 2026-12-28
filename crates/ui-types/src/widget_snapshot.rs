//! Platform-neutral mobile home-screen widget snapshot & interactive hotspot value types.

use crate::NodeId;
use krui_style::ColorScheme;

/// Minimum allowed widget display scale factor.
pub const MIN_WIDGET_SCALE: f32 = 1.0;
/// Maximum allowed widget display scale factor.
pub const MAX_WIDGET_SCALE: f32 = 4.0;
/// Maximum pixel dimension allowed on any widget snapshot edge.
pub const MAX_WIDGET_EDGE_PX: u32 = 2048;

/// Coarse OS home-screen widget size category mapped to default logical dp dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetSizeClass {
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
    Custom {
        width_dp: u16,
        height_dp: u16,
    },
}

impl WidgetSizeClass {
    #[must_use]
    pub const fn default_dp(self) -> (u32, u32) {
        match self {
            Self::Small => (160, 160),
            Self::Medium => (320, 160),
            Self::Large => (320, 320),
            Self::ExtraLarge => (420, 360),
            Self::Custom {
                width_dp,
                height_dp,
            } => (
                if width_dp == 0 { 1 } else { width_dp as u32 },
                if height_dp == 0 { 1 } else { height_dp as u32 },
            ),
        }
    }
}

/// Host rendering parameters describing a widget surface size, scale, and OS color scheme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetRenderConfig {
    pub size_class: WidgetSizeClass,
    pub scale_factor: f32,
    pub color_scheme: ColorScheme,
}

impl Default for WidgetRenderConfig {
    fn default() -> Self {
        Self {
            size_class: WidgetSizeClass::Medium,
            scale_factor: 1.0,
            color_scheme: ColorScheme::Light,
        }
    }
}

impl WidgetRenderConfig {
    #[must_use]
    pub const fn new(
        size_class: WidgetSizeClass,
        scale_factor: f32,
        color_scheme: ColorScheme,
    ) -> Self {
        Self {
            size_class,
            scale_factor: sanitize_widget_scale(scale_factor),
            color_scheme,
        }
    }

    #[must_use]
    pub fn from_physical_px(
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        color_scheme: ColorScheme,
    ) -> Self {
        let scale = sanitize_widget_scale(scale_factor);
        let cw = width_px.clamp(1, MAX_WIDGET_EDGE_PX);
        let ch = height_px.clamp(1, MAX_WIDGET_EDGE_PX);
        let lw = ((cw as f32) / scale).round().clamp(1.0, u16::MAX as f32) as u16;
        let lh = ((ch as f32) / scale).round().clamp(1.0, u16::MAX as f32) as u16;
        Self {
            size_class: WidgetSizeClass::Custom {
                width_dp: lw,
                height_dp: lh,
            },
            scale_factor: scale,
            color_scheme,
        }
    }

    #[must_use]
    pub const fn sanitized_scale(&self) -> f32 {
        sanitize_widget_scale(self.scale_factor)
    }

    #[must_use]
    pub const fn logical_size(&self) -> (u32, u32) {
        self.size_class.default_dp()
    }

    #[must_use]
    pub fn physical_size(&self) -> (u32, u32) {
        let (lw, lh) = self.logical_size();
        let scale = self.sanitized_scale();
        let pw = ((lw as f32) * scale).round() as u32;
        let ph = ((lh as f32) * scale).round() as u32;
        (
            pw.clamp(1, MAX_WIDGET_EDGE_PX),
            ph.clamp(1, MAX_WIDGET_EDGE_PX),
        )
    }
}

const fn sanitize_widget_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale >= MIN_WIDGET_SCALE {
        if scale > MAX_WIDGET_SCALE {
            MAX_WIDGET_SCALE
        } else {
            scale
        }
    } else {
        MIN_WIDGET_SCALE
    }
}

/// Interactive tap target exported alongside a rendered widget bitmap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetHotspot {
    pub action_id: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl WidgetHotspot {
    #[must_use]
    pub fn contains_point(&self, lx: f32, ly: f32) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && lx >= self.x
            && lx < (self.x + self.width)
            && ly >= self.y
            && ly < (self.y + self.height)
    }

    #[must_use]
    pub fn to_physical_i32_tuple(&self, scale_factor: f32) -> [i32; 5] {
        let s = sanitize_widget_scale(scale_factor);
        [
            self.action_id as i32,
            (self.x * s).round().max(0.0) as i32,
            (self.y * s).round().max(0.0) as i32,
            (self.width * s).round().max(0.0) as i32,
            (self.height * s).round().max(0.0) as i32,
        ]
    }
}

/// Associates a mounted [`NodeId`] with a stable numeric `action_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetActionBinding {
    pub node_id: NodeId,
    pub action_id: u32,
}

/// Rendered offscreen RGBA8 widget frame together with layout-derived clickable hotspots.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetSnapshot {
    pub width_px: u32,
    pub height_px: u32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub scale_factor: f32,
    pub revision: u64,
    pub rgba8: Vec<u8>,
    pub hotspots: Vec<WidgetHotspot>,
}

impl WidgetSnapshot {
    /// Converts `rgba8` into Android `ARGB_8888` signed 32-bit pixels `(A<<24 | R<<16 | G<<8 | B)`.
    pub fn to_argb8888(&self, out: &mut Vec<i32>) {
        let pixel_count = (self.width_px as usize)
            .saturating_mul(self.height_px as usize)
            .min(self.rgba8.len() / 4);
        out.clear();
        out.reserve(pixel_count);
        for &[r, g, b, a] in self.rgba8[..pixel_count * 4].as_chunks::<4>().0 {
            let argb =
                (u32::from(a) << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
            out.push(argb as i32);
        }
    }

    /// Hit-tests `hotspots` from front to back in logical dp coordinates and returns matching `action_id`.
    #[must_use]
    pub fn hit_test_action(&self, logical_x: f32, logical_y: f32) -> Option<u32> {
        self.hotspots
            .iter()
            .rev()
            .find(|spot| spot.contains_point(logical_x, logical_y))
            .map(|spot| spot.action_id)
    }
}
