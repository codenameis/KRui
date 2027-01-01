//! Ordered CSS `transform` operation list, `Mat4` 4x4 matrix math, and W3C matrix/op interpolation.

mod algebra;
mod polar;
mod store;

pub use algebra::TransformListRef;
pub use polar::lerp_transform_list;

use crate::affine::{Affine2, fast_sin_cos_deg};
use crate::calc_len::{CalcLenRef, f32_eq_canonical};
use crate::layout_rect::LayoutRect;
use crate::origin_axis::OriginAxis;
use std::ops::Mul;

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Single axis length supporting fixed pixels, percentage, or non-linear `calc()` expressions.
#[derive(Clone, Copy, Debug, Default)]
pub struct TransformLength {
    pub px: f32,
    /// Percentage (`0.0..=100.0`, where `50.0` = `50%`).
    pub pct: f32,
    /// Non-zero when backed by an interned non-linear `calc()`/`min()`/`max()`/`clamp()` expression.
    pub calc: CalcLenRef,
}

impl PartialEq for TransformLength {
    fn eq(&self, other: &Self) -> bool {
        f32_eq_canonical(self.px, other.px)
            && f32_eq_canonical(self.pct, other.pct)
            && self.calc == other.calc
    }
}
impl Eq for TransformLength {}

impl TransformLength {
    pub const ZERO: Self = Self {
        px: 0.0,
        pct: 0.0,
        calc: CalcLenRef::EMPTY,
    };

    #[inline]
    pub const fn px(px: f32) -> Self {
        Self {
            px,
            pct: 0.0,
            calc: CalcLenRef::EMPTY,
        }
    }

    #[inline]
    pub const fn percent(pct: f32) -> Self {
        Self {
            px: 0.0,
            pct,
            calc: CalcLenRef::EMPTY,
        }
    }

    #[inline]
    pub const fn calc_expr(expr: CalcLenRef) -> Self {
        Self {
            px: 0.0,
            pct: 0.0,
            calc: expr,
        }
    }

    #[inline]
    pub fn resolve(self, box_span: f32) -> f32 {
        let v = if !self.calc.is_empty() {
            self.calc.eval(box_span)
        } else {
            self.px + box_span * (self.pct * 0.01)
        };
        if v.is_finite() { v } else { 0.0 }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        if !self.calc.is_empty() || !other.calc.is_empty() {
            return if t < 0.5 { self } else { other };
        }
        Self {
            px: lerp_f32(self.px, other.px, t),
            pct: lerp_f32(self.pct, other.pct, t),
            calc: CalcLenRef::EMPTY,
        }
    }
}

/// Ordered CSS Transform function atom evaluated sequentially around `transform-origin`.
#[derive(Clone, Copy, Debug)]
pub enum TransformOp {
    Translate3d(TransformLength, TransformLength, f32),
    Scale3d(f32, f32, f32),
    RotateZ(f32),
    RotateX(f32),
    RotateY(f32),
    Rotate3d(f32, f32, f32, f32),
    Skew(f32, f32),
    Perspective(f32),
    Matrix2d([f32; 6]),
    Matrix3d([f32; 16]),
}

impl PartialEq for TransformOp {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Translate3d(ax, ay, az), Self::Translate3d(bx, by, bz)) => {
                ax == bx && ay == by && f32_eq_canonical(az, bz)
            }
            (Self::Scale3d(ax, ay, az), Self::Scale3d(bx, by, bz)) => {
                f32_eq_canonical(ax, bx) && f32_eq_canonical(ay, by) && f32_eq_canonical(az, bz)
            }
            (Self::RotateZ(a), Self::RotateZ(b))
            | (Self::RotateX(a), Self::RotateX(b))
            | (Self::RotateY(a), Self::RotateY(b))
            | (Self::Perspective(a), Self::Perspective(b)) => f32_eq_canonical(a, b),
            (Self::Rotate3d(ax, ay, az, aa), Self::Rotate3d(bx, by, bz, ba)) => {
                f32_eq_canonical(ax, bx)
                    && f32_eq_canonical(ay, by)
                    && f32_eq_canonical(az, bz)
                    && f32_eq_canonical(aa, ba)
            }
            (Self::Skew(ax, ay), Self::Skew(bx, by)) => {
                f32_eq_canonical(ax, bx) && f32_eq_canonical(ay, by)
            }
            (Self::Matrix2d(a), Self::Matrix2d(b)) => a
                .iter()
                .zip(b.iter())
                .all(|(&x, &y)| f32_eq_canonical(x, y)),
            (Self::Matrix3d(a), Self::Matrix3d(b)) => a
                .iter()
                .zip(b.iter())
                .all(|(&x, &y)| f32_eq_canonical(x, y)),
            _ => false,
        }
    }
}
impl Eq for TransformOp {}

impl TransformOp {
    /// Returns an identity [`TransformOp`] of matching variant for `none <-> op` interpolation.
    pub fn matching_identity(self) -> Self {
        match self {
            Self::Translate3d(..) => {
                Self::Translate3d(TransformLength::ZERO, TransformLength::ZERO, 0.0)
            }
            Self::Scale3d(..) => Self::Scale3d(1.0, 1.0, 1.0),
            Self::RotateZ(_) => Self::RotateZ(0.0),
            Self::RotateX(_) => Self::RotateX(0.0),
            Self::RotateY(_) => Self::RotateY(0.0),
            Self::Rotate3d(x, y, z, _) => Self::Rotate3d(x, y, z, 0.0),
            Self::Skew(..) => Self::Skew(0.0, 0.0),
            Self::Perspective(_) => Self::Perspective(1.0e6),
            Self::Matrix2d(_) => Self::Matrix2d([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            Self::Matrix3d(_) => Self::Matrix3d(Mat4::IDENTITY.0),
        }
    }

    /// Evaluates `self` against box dimensions `(w, h)` into a column-major 4x4 matrix.
    pub fn to_mat4(self, box_w: f32, box_h: f32) -> Mat4 {
        match self {
            Self::Translate3d(tx, ty, tz) => {
                Mat4::translation(tx.resolve(box_w), ty.resolve(box_h), tz)
            }
            Self::Scale3d(sx, sy, sz) => Mat4::scale(sx, sy, sz),
            Self::RotateZ(deg) => Mat4::rotation_z(deg),
            Self::RotateX(deg) => Mat4::rotation_x(deg),
            Self::RotateY(deg) => Mat4::rotation_y(deg),
            Self::Rotate3d(x, y, z, deg) => Mat4::rotation_axis(x, y, z, deg),
            Self::Skew(ax, ay) => Mat4::skew(ax, ay),
            Self::Perspective(d) => Mat4::perspective(d),
            Self::Matrix2d(m) => Mat4::from_matrix2d(m),
            Self::Matrix3d(m) => Mat4(m),
        }
    }
}

/// Column-major 4x4 transformation matrix (`[col0, col1, col2, col3]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mul for Mat4 {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: Self) -> Self {
        let (a, b) = (self.0, rhs.0);
        let mut out = [0.0_f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                out[col * 4 + row] = a[row] * b[col * 4]
                    + a[4 + row] * b[col * 4 + 1]
                    + a[8 + row] * b[col * 4 + 2]
                    + a[12 + row] * b[col * 4 + 3];
            }
        }
        Self(out)
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self([
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, //
    ]);

    pub const fn translation(tx: f32, ty: f32, tz: f32) -> Self {
        Self([
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            tx, ty, tz, 1.0, //
        ])
    }

    pub const fn scale(sx: f32, sy: f32, sz: f32) -> Self {
        Self([
            sx, 0.0, 0.0, 0.0, //
            0.0, sy, 0.0, 0.0, //
            0.0, 0.0, sz, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    pub fn rotation_z(deg: f32) -> Self {
        let (s, c) = fast_sin_cos_deg(deg);
        Self([
            c, s, 0.0, 0.0, //
            -s, c, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    pub fn rotation_x(deg: f32) -> Self {
        let (s, c) = fast_sin_cos_deg(deg);
        Self([
            1.0, 0.0, 0.0, 0.0, //
            0.0, c, s, 0.0, //
            0.0, -s, c, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    pub fn rotation_y(deg: f32) -> Self {
        let (s, c) = fast_sin_cos_deg(deg);
        Self([
            c, 0.0, -s, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            s, 0.0, c, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    pub fn rotation_axis(x: f32, y: f32, z: f32, deg: f32) -> Self {
        let (xd, yd, zd) = (f64::from(x), f64::from(y), f64::from(z));
        let len = (xd * xd + yd * yd + zd * zd).sqrt();
        if !len.is_finite() || len <= 1e-6 || !deg.is_finite() {
            return Self::IDENTITY;
        }
        let (nx, ny, nz) = ((xd / len) as f32, (yd / len) as f32, (zd / len) as f32);
        let (s, c) = fast_sin_cos_deg(deg);
        let oc = 1.0 - c;
        Self([
            nx * nx * oc + c,
            ny * nx * oc + nz * s,
            nz * nx * oc - ny * s,
            0.0,
            nx * ny * oc - nz * s,
            ny * ny * oc + c,
            nz * ny * oc + nx * s,
            0.0,
            nx * nz * oc + ny * s,
            ny * nz * oc - nx * s,
            nz * nz * oc + c,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }

    pub fn skew(ax_deg: f32, ay_deg: f32) -> Self {
        let sk = Affine2::skew_deg(ax_deg, ay_deg);
        Self([
            sk.a, sk.b, 0.0, 0.0, //
            sk.c, sk.d, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    pub const fn perspective(d: f32) -> Self {
        if !(d > 1e-3 && d < f32::INFINITY) {
            return Self::IDENTITY;
        }
        Self([
            1.0,
            0.0,
            0.0,
            0.0, //
            0.0,
            1.0,
            0.0,
            0.0, //
            0.0,
            0.0,
            1.0,
            -1.0 / d, //
            0.0,
            0.0,
            0.0,
            1.0, //
        ])
    }

    pub const fn from_matrix2d([a, b, c, d, tx, ty]: [f32; 6]) -> Self {
        Self([
            a, b, 0.0, 0.0, //
            c, d, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            tx, ty, 0.0, 1.0, //
        ])
    }

    /// Projects this 4x4 matrix onto 2D screen affine `[a, b, c, d, tx, ty]` linearized at `(cx, cy)`.
    #[inline]
    pub fn to_affine2_projected_at(self, cx: f32, cy: f32) -> Affine2 {
        let m = self.0;
        let w = m[3] * cx + m[7] * cy + m[15];
        if !(w.is_finite() && w.abs() > 1e-6) {
            return Affine2::IDENTITY;
        }
        let px = (m[0] * cx + m[4] * cy + m[12]) / w;
        let py = (m[1] * cx + m[5] * cy + m[13]) / w;
        let a = (m[0] - px * m[3]) / w;
        let b = (m[1] - py * m[3]) / w;
        let c = (m[4] - px * m[7]) / w;
        let d = (m[5] - py * m[7]) / w;
        let out = Affine2 {
            a,
            b,
            c,
            d,
            tx: px - a * cx - c * cy,
            ty: py - b * cx - d * cy,
        };
        if out.a.is_finite()
            && out.b.is_finite()
            && out.c.is_finite()
            && out.d.is_finite()
            && out.tx.is_finite()
            && out.ty.is_finite()
        {
            out
        } else {
            Affine2::IDENTITY
        }
    }

    /// Projects this 4x4 matrix onto 2D screen affine `[a, b, c, d, tx, ty]` at `(0, 0)`.
    #[inline]
    pub fn to_affine2_projected(self) -> Affine2 {
        self.to_affine2_projected_at(0.0, 0.0)
    }
}

/// Evaluates an inline 2D operation slice directly into `Affine2` without `Mat4` overhead,
/// returning `None` when any operation leaves the 2D `z = 0` affine plane.
pub(super) fn eval_ops_affine2_at_rect(
    ops: &[TransformOp],
    rect: LayoutRect,
    origin: (OriginAxis, OriginAxis),
) -> Option<Affine2> {
    let ox = origin.0.resolve(rect.x, rect.width);
    let oy = origin.1.resolve(rect.y, rect.height);
    let mut m = Affine2::IDENTITY;
    for &op in ops {
        let local = match op {
            TransformOp::Translate3d(tx, ty, tz) if tz.abs() <= 1e-6 => {
                Affine2::translation(tx.resolve(rect.width), ty.resolve(rect.height))
            }
            TransformOp::Scale3d(sx, sy, sz) if (sz - 1.0).abs() <= 1e-6 => Affine2::scale(sx, sy),
            TransformOp::RotateZ(deg) => Affine2::rotation_deg(deg),
            TransformOp::Skew(ax, ay) => Affine2::skew_deg(ax, ay),
            TransformOp::Matrix2d([a, b, c, d, tx, ty]) => Affine2 { a, b, c, d, tx, ty },
            _ => return None,
        };
        m = m * local;
    }
    Some(Affine2::around_origin(
        [m.a, m.b, m.c, m.d, m.tx, m.ty],
        ox,
        oy,
    ))
}
