//! `PaintStyle` resolution methods, transform composition, and backdrop visibility queries.

use super::{
    Affine2, Color, CornerRadii, Edges, LayoutRect, LayoutStyle, Mat4, PaintStyle, Transform2D,
};

impl PaintStyle {
    /// Returns effective 4-corner radii (`corner_radii` if non-zero, else uniform `[border_radius; 4]`).
    #[inline]
    pub fn effective_corner_radii(&self) -> CornerRadii {
        if self.corner_radii == CornerRadii::ZERO && self.border_radius > 0.0 {
            CornerRadii::all(self.border_radius)
        } else {
            self.corner_radii
        }
    }

    /// Resolves 4-corner radii against box dimensions `(box_w, box_h)` (converting `%` corners).
    #[inline]
    pub fn resolve_corner_radii(&self, box_w: f32, box_h: f32) -> [f32; 4] {
        let raw = self.effective_corner_radii().to_array();
        if self.corner_radii_pct_mask == 0 {
            return raw.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
        }
        let ref_span = box_w.min(box_h).max(0.0);
        let mut out = [0.0_f32; 4];
        for (i, &val) in raw.iter().enumerate() {
            let safe = if val.is_finite() { val.max(0.0) } else { 0.0 };
            out[i] = if (self.corner_radii_pct_mask & (1_u8 << i)) != 0 {
                safe * 0.01 * ref_span
            } else {
                safe
            };
        }
        out
    }

    /// Resolves `bg_size_scale` into normalized ratios against `(box_w, box_h)`.
    #[inline]
    pub fn resolve_bg_size_scale(&self, box_w: f32, box_h: f32) -> Option<(f32, f32)> {
        let (sx, sy) = self.bg_size_scale?;
        let rx = if (self.bg_size_px_mask & 0x01) != 0 {
            (sx / box_w.max(1.0)).max(0.0)
        } else {
            sx.max(0.0)
        };
        let ry = if (self.bg_size_px_mask & 0x02) != 0 {
            (sy / box_h.max(1.0)).max(0.0)
        } else {
            sy.max(0.0)
        };
        Some((rx, ry))
    }

    /// Synchronizes computed `border_width` from `raw_border_width` and `border_style_mask`.
    #[inline]
    pub fn sync_computed_border_width(&mut self) {
        self.border_width = if (self.border_style_mask & 0x0F) != 0 {
            self.raw_border_width
        } else {
            0.0
        };
    }

    /// Sets `raw_border_width` and updates computed `border_width` under `border_style_mask`.
    #[inline]
    pub fn set_raw_border_width(&mut self, px: f32) -> bool {
        let prev_raw = self.raw_border_width;
        let prev_comp = self.border_width;
        self.raw_border_width = px;
        self.sync_computed_border_width();
        (self.raw_border_width - prev_raw).abs() > f32::EPSILON
            || (self.border_width - prev_comp).abs() > f32::EPSILON
    }

    /// Sets `border_style_mask` and updates computed `border_width`.
    #[inline]
    pub fn set_border_style_mask(&mut self, mask: u8) -> bool {
        let prev_mask = self.border_style_mask;
        let prev_comp = self.border_width;
        self.border_style_mask = mask & 0x0F;
        self.sync_computed_border_width();
        self.border_style_mask != prev_mask || (self.border_width - prev_comp).abs() > f32::EPSILON
    }

    /// Computes effective per-side border widths combining `layout.border_edges` / `self.raw_border_width` and `self.border_style_mask`.
    #[inline]
    pub const fn effective_border_edges(&self, layout: &LayoutStyle) -> Edges {
        let base = if self.raw_border_width > 0.0 || self.border_width > 0.0 {
            if (self.border_style_mask & 0x0F) != 0 && self.raw_border_width > 0.0 {
                self.raw_border_width
            } else {
                self.border_width
            }
        } else {
            layout.border_width
        };
        let mut raw = match layout.border_edges {
            Some(edges) => edges,
            None => Edges::all(base),
        };
        if let Some(ov_b) = self.border_bottom_override {
            raw.bottom = ov_b;
        }
        let m = self.border_style_mask;
        Edges {
            top: if (m & 1) != 0 { raw.top } else { 0.0 },
            right: if (m & 2) != 0 { raw.right } else { 0.0 },
            bottom: if (m & 4) != 0 { raw.bottom } else { 0.0 },
            left: if (m & 8) != 0 { raw.left } else { 0.0 },
        }
    }

    /// Resolves the effective caret color (`caret-color: auto` and `currentColor` both resolve to `resolved_text_color`).
    #[inline]
    pub fn resolve_caret_color(&self, resolved_text_color: Color) -> Color {
        if self.flags.caret_uses_current_color() {
            resolved_text_color
        } else {
            self.caret_color.unwrap_or(resolved_text_color)
        }
    }

    /// Computes the local 2D affine matrix combining `transform`, `transform_list`, and `standalone_transform`.
    #[inline]
    pub fn effective_affine_for_rect(&self, x: f32, y: f32, width: f32, height: f32) -> Affine2 {
        self.standalone_transform.compose_with_list(
            self.transform,
            self.transform_list,
            LayoutRect {
                x,
                y,
                width,
                height,
            },
        )
    }

    /// Computes the full 4x4 transformation matrix combining `transform`, `transform_list`, and `standalone_transform`.
    #[inline]
    pub fn effective_mat4_for_rect(&self, x: f32, y: f32, width: f32, height: f32) -> Mat4 {
        self.standalone_transform.compose_mat4_with_list(
            self.transform,
            self.transform_list,
            LayoutRect {
                x,
                y,
                width,
                height,
            },
        )
    }

    /// Returns `true` when any transform property (`transform`, `transform_list`, or standalone) is non-identity.
    #[inline]
    pub fn has_non_identity_transform(&self) -> bool {
        self.transform != Transform2D::IDENTITY
            || !self.transform_list.is_empty()
            || !self.standalone_transform.is_identity()
    }

    /// Returns `true` when a `::backdrop` pseudo-element has visible fill, gradient, or blur.
    #[inline]
    pub const fn has_visible_backdrop(&self) -> bool {
        self.background_color.a > 0
            || self.background_gradient.is_some()
            || self.radial_gradient.is_some()
            || self.conic_gradient.is_some()
            || self.backdrop_blur_px > 0.5
    }
}
