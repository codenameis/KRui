//! Leaf side-payload value types backing compact `<= 96 B` `DrawPrimitive` variants.

use krui_style::{Affine2, BoxShadow, Color, CssFilterEffect, LayoutRect, LinearGradient, Mat4};
use krui_ui_types::{ImageSource, PathSegment};
use std::sync::Arc;

/// Shared ancestor clip rectangle and four independent corner radii (`[tl, tr, br, bl]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipEntry {
    pub rect: LayoutRect,
    pub radii: [f32; 4],
}

impl ClipEntry {
    #[inline]
    #[must_use]
    pub const fn new(rect: LayoutRect, radii: [f32; 4]) -> Self {
        Self { rect, radii }
    }

    #[inline]
    #[must_use]
    pub fn max_radius(&self) -> f32 {
        self.radii.into_iter().fold(0.0_f32, f32::max)
    }

    #[inline]
    #[must_use]
    pub fn into_arc(self) -> Arc<Self> {
        Arc::new(self)
    }
}

/// Optional rare effects payload for `DrawPrimitive::StyledBox` (keeps common boxes 0-alloc).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxEffects {
    pub background_gradient: Option<LinearGradient>,
    pub radial_gradient: Option<ResolvedRadialGradient>,
    pub conic_gradient: Option<ResolvedConicGradient>,
    pub box_shadow: Option<BoxShadow>,
    pub backdrop_blur_px: f32,
}

impl BoxEffects {
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.background_gradient.is_none()
            && self.radial_gradient.is_none()
            && self.conic_gradient.is_none()
            && self.box_shadow.is_none()
            && self.backdrop_blur_px <= 0.0
    }
}

/// Rare side payload for `DrawPrimitive::Image`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImagePayload {
    pub source: ImageSource,
    pub uv_rect: [f32; 4],
    pub border_radius: f32,
}

/// Rare side payload for `DrawPrimitive::PushLayer` (`None` for pure group-opacity layers).
#[derive(Clone, Debug, PartialEq)]
pub struct LayerExtras {
    pub local_clip: Option<(LayoutRect, [f32; 4], Affine2)>,
    pub clip_path: Option<ResolvedClipPath>,
    pub perspective: Option<(LayoutRect, Mat4)>,
    pub filter: CssFilterEffect,
}

impl Default for LayerExtras {
    fn default() -> Self {
        Self {
            local_clip: None,
            clip_path: None,
            perspective: None,
            filter: CssFilterEffect::IDENTITY,
        }
    }
}

/// Box-relative resolved CSS `radial-gradient(...)` geometry and stop endpoints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedRadialGradient {
    pub center_dx: f32,
    pub center_dy: f32,
    pub radius_x: f32,
    pub radius_y: f32,
    pub inner_color: Color,
    pub outer_color: Color,
    pub inner_stop: f32,
    pub outer_stop: f32,
    pub extra_stops: krui_style::GradientStopsRef,
    pub repeating: bool,
}

/// Resolved vector `clip-path` geometry in world coordinates relative to box transform.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedClipPath {
    pub fill_rule: krui_style::ClipFillRule,
    pub segments: Arc<[PathSegment]>,
    pub transform: Affine2,
}

/// Box-relative resolved CSS `conic-gradient(...)` geometry and stop ramp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedConicGradient {
    pub center_dx: f32,
    pub center_dy: f32,
    pub from_angle_deg: f32,
    pub stops: krui_style::GradientStopsRef,
    pub repeating: bool,
}
