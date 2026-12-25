//! Multi-layer CSS `box-shadow` storage (up to 5 active layers).

use crate::box_shadow::BoxShadow;
use crate::color::Color;

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let v = (a as f32) + ((b as f32) - (a as f32)) * t;
    v.round().clamp(0.0, 255.0) as u8
}

fn lerp_shadow_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    if a.a == 0 && b.a == 0 {
        return Color::TRANSPARENT;
    }
    if a.a == 0 {
        return Color::rgba(b.r, b.g, b.b, lerp_u8(0, b.a, t));
    }
    if b.a == 0 {
        return Color::rgba(a.r, a.g, a.b, lerp_u8(a.a, 0, t));
    }
    let aa = f32::from(a.a) / 255.0;
    let ab = f32::from(b.a) / 255.0;
    let out_a = lerp_f32(aa, ab, t).clamp(0.0, 1.0);
    if out_a <= 1e-6 {
        return Color::TRANSPARENT;
    }
    let ch = |ca: u8, cb: u8| {
        (lerp_f32(f32::from(ca) * aa, f32::from(cb) * ab, t) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgba(
        ch(a.r, b.r),
        ch(a.g, b.g),
        ch(a.b, b.b),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn scale_shadow(s: BoxShadow, geom_scale: f32, alpha_scale: f32) -> BoxShadow {
    BoxShadow {
        offset_x: s.offset_x * geom_scale,
        offset_y: s.offset_y * geom_scale,
        blur_radius: (s.blur_radius * geom_scale).max(0.0),
        spread_radius: s.spread_radius * geom_scale,
        color: Color::rgba(
            s.color.r,
            s.color.g,
            s.color.b,
            ((s.color.a as f32) * alpha_scale).round() as u8,
        ),
        inset: s.inset,
    }
}

/// Interpolates optional `BoxShadow` smoothly (`None <-> Some` fades radius & alpha cleanly).
pub fn lerp_opt_shadow(a: Option<BoxShadow>, b: Option<BoxShadow>, t: f32) -> Option<BoxShadow> {
    match (a, b) {
        (None, None) => None,
        (Some(sa), None) => (t < 0.995)
            .then(|| scale_shadow(sa, (1.0 - t).clamp(0.0, 1.0), (1.0 - t).clamp(0.0, 1.0))),
        (None, Some(sb)) => {
            (t > 0.005).then(|| scale_shadow(sb, t.clamp(0.0, 1.5), t.clamp(0.0, 1.0)))
        }
        (Some(sa), Some(sb)) => Some(BoxShadow {
            offset_x: lerp_f32(sa.offset_x, sb.offset_x, t),
            offset_y: lerp_f32(sa.offset_y, sb.offset_y, t),
            blur_radius: lerp_f32(sa.blur_radius, sb.blur_radius, t).max(0.0),
            spread_radius: lerp_f32(sa.spread_radius, sb.spread_radius, t),
            color: lerp_shadow_color(sa.color, sb.color, t),
            inset: if t < 0.5 { sa.inset } else { sb.inset },
        }),
    }
}

/// Maximum number of active CSS `box-shadow` layers stored per element (matches Tailwind v4 stacks).
pub const MAX_BOX_SHADOW_LAYERS: usize = 5;

const ZERO_SHADOW: BoxShadow = BoxShadow {
    offset_x: 0.0,
    offset_y: 0.0,
    blur_radius: 0.0,
    spread_radius: 0.0,
    color: Color::TRANSPARENT,
    inset: false,
};

/// Ordered stack of up to [`MAX_BOX_SHADOW_LAYERS`] active CSS `box-shadow` layers.
///
/// CSS paint order renders layer `0` closest to the box (on top of layers `1..len`).
#[derive(Clone, Copy, Debug)]
pub struct ShadowStack {
    /// Fixed-capacity array of shadow layers (`0..len` are valid).
    pub layers: [BoxShadow; MAX_BOX_SHADOW_LAYERS],
    /// Number of active layers (`0..=MAX_BOX_SHADOW_LAYERS`).
    pub len: u8,
}

impl PartialEq for ShadowStack {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Default for ShadowStack {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl ShadowStack {
    /// Empty shadow stack (equivalent to `box-shadow: none`).
    pub const EMPTY: Self = Self {
        layers: [ZERO_SHADOW; MAX_BOX_SHADOW_LAYERS],
        len: 0,
    };

    /// Returns `true` when no shadow layers are active.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Returns active layers in CSS declaration order (`layers[0]` = frontmost).
    #[inline]
    pub fn as_slice(&self) -> &[BoxShadow] {
        let count = (self.len as usize).min(MAX_BOX_SHADOW_LAYERS);
        &self.layers[..count]
    }

    /// Returns `true` when any layer has non-zero alpha.
    #[inline]
    pub fn has_visible(self) -> bool {
        self.as_slice().iter().any(|s| s.color.a > 0)
    }

    /// Builds a [`ShadowStack`] from parsed CSS layers (up to [`MAX_BOX_SHADOW_LAYERS`]), preserving
    /// transparent `alpha == 0` placeholder layers so multi-layer shadow interpolation stays 1:1.
    pub fn from_layers(items: &[BoxShadow]) -> Self {
        let mut out = Self::EMPTY;
        for &item in items {
            let idx = out.len as usize;
            if idx >= MAX_BOX_SHADOW_LAYERS {
                break;
            }
            out.layers[idx] = item;
            out.len += 1;
        }
        out
    }

    /// Returns the first active layer (`layers[0]`), if present.
    #[inline]
    pub const fn first(self) -> Option<BoxShadow> {
        if self.len >= 1 {
            Some(self.layers[0])
        } else {
            None
        }
    }

    /// Returns the second active layer (`layers[1]`), if present.
    #[inline]
    pub const fn second(self) -> Option<BoxShadow> {
        if self.len >= 2 {
            Some(self.layers[1])
        } else {
            None
        }
    }

    /// Interpolates two [`ShadowStack`] values layer-by-layer at factor `t`.
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let count = (a.len.max(b.len) as usize).min(MAX_BOX_SHADOW_LAYERS);
        let mut out = Self::EMPTY;
        for i in 0..count {
            let sa = (i < a.len as usize).then_some(a.layers[i]);
            let sb = (i < b.len as usize).then_some(b.layers[i]);
            if let Some(sh) = lerp_opt_shadow(sa, sb, t) {
                let idx = out.len as usize;
                if idx < MAX_BOX_SHADOW_LAYERS {
                    out.layers[idx] = sh;
                    out.len += 1;
                }
            }
        }
        out
    }
}
