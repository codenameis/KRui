//! Leaf `OriginAxis` type for CSS `transform-origin` shared by `transform3d` and `standalone_transform`.

use crate::calc_len::CalcLenRef;

const PCT_TO_RATIO: f32 = 0.01;

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn resolve_px_pct(px: f32, pct: f32, box_span: f32) -> f32 {
    let resolved = px + box_span * (pct * PCT_TO_RATIO);
    if resolved.is_finite() {
        resolved
    } else {
        0.0
    }
}

/// Single axis of CSS `transform-origin` relative to the element's border box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OriginAxis {
    /// Offset in logical pixels from the top-left corner of the border box.
    Px(f32),
    /// Percentage of border-box width/height (`50%` = box center).
    Percent(f32),
    /// Linear `px + pct%` expression evaluated against the element's laid-out box dimension.
    Calc { px: f32, pct: f32 },
    /// Interned non-linear `calc()`/`min()`/`max()`/`clamp()` expression.
    CalcExpr(CalcLenRef),
}

impl Default for OriginAxis {
    fn default() -> Self {
        Self::CENTER
    }
}

impl OriginAxis {
    /// Default CSS `transform-origin` axis (`50%`).
    pub const CENTER: Self = Self::Percent(50.0);

    #[inline]
    fn as_px_pct(self) -> Option<(f32, f32)> {
        match self {
            Self::Px(v) => Some((v, 0.0)),
            Self::Percent(p) => Some((0.0, p)),
            Self::Calc { px, pct } => Some((px, pct)),
            Self::CalcExpr(_) => None,
        }
    }

    /// Resolves this axis against `[box_start, box_start + box_span]` in logical pixels.
    #[inline]
    #[must_use]
    pub fn resolve(self, box_start: f32, box_span: f32) -> f32 {
        let offset = match self {
            Self::CalcExpr(expr) => expr.eval(box_span),
            _ => {
                let (px, pct) = self.as_px_pct().unwrap_or((0.0, 0.0));
                resolve_px_pct(px, pct, box_span)
            }
        };
        box_start + offset
    }

    pub(crate) fn lerp(self, other: Self, t: f32) -> Self {
        match (self, other) {
            (Self::Px(a), Self::Px(b)) => Self::Px(lerp_f32(a, b, t)),
            (Self::Percent(a), Self::Percent(b)) => Self::Percent(lerp_f32(a, b, t)),
            (Self::CalcExpr(_), _) | (_, Self::CalcExpr(_)) => {
                if t < 0.5 {
                    self
                } else {
                    other
                }
            }
            _ => {
                let (ax, ap) = self.as_px_pct().unwrap_or((0.0, 0.0));
                let (bx, bp) = other.as_px_pct().unwrap_or((0.0, 0.0));
                Self::Calc {
                    px: lerp_f32(ax, bx, t),
                    pct: lerp_f32(ap, bp, t),
                }
            }
        }
    }
}
