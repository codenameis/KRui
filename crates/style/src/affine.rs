//! 2D transform parameters (`Transform2D`) and unified `2x3` affine transformation matrix (`Affine2`).

use std::ops::Mul;

/// Compositor-only 2D affine transform parameters.
///
/// Updates to `Transform2D` bypass Taffy layout completely and go straight to paint/compositing (Section 3.1).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct Transform2D {
    /// Horizontal translation in logical pixels.
    pub translate_x: f32,
    /// Vertical translation in logical pixels.
    pub translate_y: f32,
    /// Depth translation (`translate3d(..., z)`) in logical pixels.
    pub translate_z: f32,
    /// Horizontal scale factor (`1.0` = identity).
    pub scale_x: f32,
    /// Vertical scale factor (`1.0` = identity).
    pub scale_y: f32,
    /// Clockwise rotation angle in degrees.
    pub rotate_deg: f32,
    /// Horizontal skew angle in degrees (`skewX`).
    pub skew_x_deg: f32,
    /// Vertical skew angle in degrees (`skewY`).
    pub skew_y_deg: f32,
    /// Optional explicit 2D affine matrix `[a, b, c, d, tx, ty]` from CSS `matrix(...)`.
    pub matrix_override: Option<[f32; 6]>,
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform2D {
    /// Identity transform (no translation, scale `(1, 1)`, no rotation or skew).
    pub const IDENTITY: Self = Self {
        translate_x: 0.0,
        translate_y: 0.0,
        translate_z: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotate_deg: 0.0,
        skew_x_deg: 0.0,
        skew_y_deg: 0.0,
        matrix_override: None,
    };

    /// Pure 2D translation transform.
    pub const fn translate(x: f32, y: f32) -> Self {
        Self {
            translate_x: x,
            translate_y: y,
            translate_z: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotate_deg: 0.0,
            skew_x_deg: 0.0,
            skew_y_deg: 0.0,
            matrix_override: None,
        }
    }

    /// Pure 2D scale transform.
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            translate_z: 0.0,
            scale_x: sx,
            scale_y: sy,
            rotate_deg: 0.0,
            skew_x_deg: 0.0,
            skew_y_deg: 0.0,
            matrix_override: None,
        }
    }
    /// Builds a [`Transform2D`] from compositor fast-path transform scalars.
    pub const fn from_fast_path(
        translate_x: f32,
        translate_y: f32,
        scale_x: f32,
        scale_y: f32,
        rotate_deg: f32,
    ) -> Self {
        Self {
            translate_x,
            translate_y,
            translate_z: 0.0,
            scale_x,
            scale_y,
            rotate_deg,
            skew_x_deg: 0.0,
            skew_y_deg: 0.0,
            matrix_override: None,
        }
    }
}

/// Quadrant-reduced minimax polynomial `(sin(deg), cos(deg))` with exact 90° multiples.
#[inline]
pub fn fast_sin_cos_deg(deg: f32) -> (f32, f32) {
    if !deg.is_finite() || deg.abs() > 1.0e9 {
        return deg.to_radians().sin_cos();
    }
    let q_f = (deg * (1.0 / 90.0)).round();
    let rem_deg = deg - q_f * 90.0;
    let (s, c) = if rem_deg.abs() <= 1e-6 {
        (0.0_f32, 1.0_f32)
    } else {
        sincos_reduced_rad(rem_deg.to_radians())
    };
    apply_quadrant_sign(s, c, (q_f as i64).rem_euclid(4))
}

/// Quadrant-reduced minimax polynomial `(sin(rad), cos(rad))`.
#[inline]
pub fn fast_sin_cos_rad(rad: f32) -> (f32, f32) {
    if !rad.is_finite() || rad.abs() > 1.0e7 {
        return rad.sin_cos();
    }
    let q_f = (rad * std::f32::consts::FRAC_2_PI).round();
    let rem_rad = rad - q_f * std::f32::consts::FRAC_PI_2;
    let (s, c) = if rem_rad.abs() <= 1e-6 {
        (0.0_f32, 1.0_f32)
    } else {
        sincos_reduced_rad(rem_rad)
    };
    apply_quadrant_sign(s, c, (q_f as i64).rem_euclid(4))
}

#[inline]
fn sincos_reduced_rad(r: f32) -> (f32, f32) {
    let r2 = r * r;
    let s = r
        * (1.0
            + r2 * (-0.166_666_67
                + r2 * (0.008_333_334 + r2 * (-0.000_198_412_7 + r2 * 2.755_731_9e-6))));
    let c =
        1.0 + r2 * (-0.5 + r2 * (0.041_666_668 + r2 * (-0.001_388_888_9 + r2 * 2.480_158_7e-5)));
    (s, c)
}

#[inline]
fn apply_quadrant_sign(s: f32, c: f32, quad: i64) -> (f32, f32) {
    match quad {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Unified 2D affine transformation matrix (`2x3`):
/// - `x' = a * x + c * y + tx`
/// - `y' = b * x + d * y + ty`
///
/// Used identically across `PaintScene`, `WgpuRenderer`, `TinySkiaRenderer`, and pointer hit-testing.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct Affine2 {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Affine2 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2 {
    /// Identity affine matrix.
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    /// Pure translation matrix `T(tx, ty)`.
    pub const fn translation(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx,
            ty,
        }
    }

    /// Pure scaling matrix `S(sx, sy)` around `(0, 0)`.
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Pure clockwise rotation matrix `R(deg)` around `(0, 0)` in screen coordinates.
    pub fn rotation_deg(deg: f32) -> Self {
        if deg.abs() <= 1e-6 {
            return Self::IDENTITY;
        }
        let (sin, cos) = fast_sin_cos_deg(deg);
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Pure skew matrix `K(skew_x_deg, skew_y_deg)` around `(0, 0)` in screen coordinates.
    pub fn skew_deg(skew_x_deg: f32, skew_y_deg: f32) -> Self {
        if skew_x_deg.abs() <= 1e-6 && skew_y_deg.abs() <= 1e-6 {
            return Self::IDENTITY;
        }
        let (sx, cx) = fast_sin_cos_deg(skew_x_deg);
        let (sy, cy) = fast_sin_cos_deg(skew_y_deg);
        Self {
            a: 1.0,
            b: if cy.abs() > 1e-7 {
                sy / cy
            } else {
                skew_y_deg.to_radians().tan()
            },
            c: if cx.abs() > 1e-7 {
                sx / cx
            } else {
                skew_x_deg.to_radians().tan()
            },
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Returns `true` when `self` equals the exact identity affine matrix.
    #[inline]
    pub const fn is_identity(self) -> bool {
        self.a == 1.0
            && self.b == 0.0
            && self.c == 0.0
            && self.d == 1.0
            && self.tx == 0.0
            && self.ty == 0.0
    }

    /// Evaluates `T(origin_x, origin_y) * M(a, b, c, d, tx, ty) * T(-origin_x, -origin_y)` in closed form.
    #[inline]
    pub fn around_origin(m: [f32; 6], origin_x: f32, origin_y: f32) -> Self {
        let [a, b, c, d, tx, ty] = m;
        Self {
            a,
            b,
            c,
            d,
            tx: tx + origin_x - a * origin_x - c * origin_y,
            ty: ty + origin_y - b * origin_x - d * origin_y,
        }
    }

    /// Builds a node's local affine matrix around `(origin_x, origin_y)`:
    /// `T(origin) * T(translate) * R(rotate_deg) * Skew(skew_x, skew_y) * S(scale_x, scale_y) * T(-origin)`
    /// in closed form without intermediate matrix multiplications.
    pub fn from_transform2d_at_origin(t: Transform2D, origin_x: f32, origin_y: f32) -> Self {
        if let Some(m) = t.matrix_override {
            return Self::around_origin(m, origin_x, origin_y);
        }
        let has_rot = t.rotate_deg.abs() > 1e-6;
        let has_skew = t.skew_x_deg.abs() > 1e-6 || t.skew_y_deg.abs() > 1e-6;
        if !has_rot && !has_skew {
            let a = t.scale_x;
            let d = t.scale_y;
            return Self {
                a,
                b: 0.0,
                c: 0.0,
                d,
                tx: t.translate_x + (1.0 - a) * origin_x,
                ty: t.translate_y + (1.0 - d) * origin_y,
            };
        }
        let (sin_r, cos_r) = if has_rot {
            fast_sin_cos_deg(t.rotate_deg)
        } else {
            (0.0, 1.0)
        };
        let (a, b, c, d) = if !has_skew {
            (
                cos_r * t.scale_x,
                sin_r * t.scale_x,
                -sin_r * t.scale_y,
                cos_r * t.scale_y,
            )
        } else {
            let sk = Self::skew_deg(t.skew_x_deg, t.skew_y_deg);
            (
                (cos_r - sin_r * sk.b) * t.scale_x,
                (sin_r + cos_r * sk.b) * t.scale_x,
                (cos_r * sk.c - sin_r) * t.scale_y,
                (sin_r * sk.c + cos_r) * t.scale_y,
            )
        };
        Self {
            a,
            b,
            c,
            d,
            tx: origin_x + t.translate_x - a * origin_x - c * origin_y,
            ty: origin_y + t.translate_y - b * origin_x - d * origin_y,
        }
    }

    /// Builds a node's local affine matrix with the CSS default transform-origin at the box center
    /// `(x + width * 0.5, y + height * 0.5)`.
    pub fn from_transform2d_for_rect(
        t: Transform2D,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Self {
        Self::from_transform2d_at_origin(t, x + width * 0.5, y + height * 0.5)
    }

    /// Returns `true` if this matrix has no rotation, skew, or scaling (`a == 1, b == 0, c == 0, d == 1`).
    pub fn is_pure_translation(self) -> bool {
        (self.a - 1.0).abs() <= 1e-4
            && self.b.abs() <= 1e-4
            && self.c.abs() <= 1e-4
            && (self.d - 1.0).abs() <= 1e-4
    }

    /// Transforms a 2D point `(x, y)` by this affine matrix.
    #[inline]
    pub fn transform_point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    /// Computes the inverse affine matrix, or returns `None` if singular (`det == 0`).
    pub fn inverse(self) -> Option<Self> {
        if self.is_exact_translation() {
            return Some(Self::translation(-self.tx, -self.ty));
        }
        if self.is_axis_aligned() {
            if self.a.abs() <= 1e-8 || self.d.abs() <= 1e-8 {
                return None;
            }
            let inv_a = 1.0 / self.a;
            let inv_d = 1.0 / self.d;
            return Some(Self {
                a: inv_a,
                b: 0.0,
                c: 0.0,
                d: inv_d,
                tx: -self.tx * inv_a,
                ty: -self.ty * inv_d,
            });
        }
        let det = self.a * self.d - self.b * self.c;
        if det.abs() <= 1e-8 {
            return None;
        }
        let inv_det = 1.0 / det;
        Some(Self {
            a: self.d * inv_det,
            b: -self.b * inv_det,
            c: -self.c * inv_det,
            d: self.a * inv_det,
            tx: (self.c * self.ty - self.d * self.tx) * inv_det,
            ty: (self.b * self.tx - self.a * self.ty) * inv_det,
        })
    }

    /// Returns `true` when `self` is exact translation (`a == 1, b == 0, c == 0, d == 1`).
    #[inline]
    pub const fn is_exact_translation(self) -> bool {
        self.a == 1.0 && self.b == 0.0 && self.c == 0.0 && self.d == 1.0
    }

    /// Returns `true` when `self` has zero shear/rotation off-diagonals (`b == 0, c == 0`).
    #[inline]
    pub const fn is_axis_aligned(self) -> bool {
        self.b == 0.0 && self.c == 0.0
    }
}

impl Mul for Affine2 {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: Self) -> Self::Output {
        if self.is_identity() {
            return rhs;
        }
        if rhs.is_identity() {
            return self;
        }
        if self.is_exact_translation() {
            return Self {
                tx: rhs.tx + self.tx,
                ty: rhs.ty + self.ty,
                ..rhs
            };
        }
        if self.is_axis_aligned() && rhs.is_axis_aligned() {
            return Self {
                a: self.a * rhs.a,
                b: 0.0,
                c: 0.0,
                d: self.d * rhs.d,
                tx: self.a * rhs.tx + self.tx,
                ty: self.d * rhs.ty + self.ty,
            };
        }
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_around_box_center_preserves_center_coordinates() {
        let x = 100.0;
        let y = 80.0;
        let w = 200.0;
        let h = 60.0;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;

        let m = Affine2::from_transform2d_for_rect(Transform2D::scale(1.1, 1.1), x, y, w, h);
        let (tx_cx, tx_cy) = m.transform_point(cx, cy);
        assert!((tx_cx - cx).abs() < 1e-4);
        assert!((tx_cy - cy).abs() < 1e-4);
    }

    #[test]
    fn inverse_matrix_round_trips_rotated_and_scaled_points() {
        let parent = Affine2::from_transform2d_for_rect(
            Transform2D {
                translate_x: 40.0,
                translate_y: -15.0,
                scale_x: 1.5,
                scale_y: 1.5,
                rotate_deg: 30.0,
                ..Transform2D::IDENTITY
            },
            0.0,
            0.0,
            400.0,
            300.0,
        );
        let child = Affine2::from_transform2d_for_rect(
            Transform2D::translate(10.0, 20.0),
            50.0,
            60.0,
            120.0,
            44.0,
        );
        let combined = parent * child;
        let inv = combined.inverse().expect("invertible");

        let (wx, wy) = combined.transform_point(110.0, 82.0);
        let (lx, ly) = inv.transform_point(wx, wy);
        assert!((lx - 110.0).abs() < 1e-3);
        assert!((ly - 82.0).abs() < 1e-3);
    }

    #[test]
    fn fast_sin_cos_exact_quadrants_and_closed_form_trs_match_matrix_chain() {
        for deg in [0.0_f32, 90.0, 180.0, 270.0, 360.0, -90.0] {
            let (s, c) = fast_sin_cos_deg(deg);
            let (rs, rc) = deg.to_radians().sin_cos();
            assert!((s - rs).abs() < 1e-6, "deg={deg} s={s} rs={rs}");
            assert!((c - rc).abs() < 1e-6, "deg={deg} c={c} rc={rc}");
        }
        for deg in [-137.5_f32, -17.3, 12.75, 45.0, 73.25, 222.0] {
            let (s, c) = fast_sin_cos_deg(deg);
            let (rs, rc) = deg.to_radians().sin_cos();
            assert!((s - rs).abs() < 1e-6);
            assert!((c - rc).abs() < 1e-6);
        }
        let tf = Transform2D {
            translate_x: 18.0,
            translate_y: -9.5,
            scale_x: 1.4,
            scale_y: 0.75,
            rotate_deg: 27.5,
            skew_x_deg: 11.0,
            skew_y_deg: -6.0,
            ..Transform2D::IDENTITY
        };
        let (ox, oy) = (120.0, 84.0);
        let closed = Affine2::from_transform2d_at_origin(tf, ox, oy);
        let chain = Affine2::translation(ox + tf.translate_x, oy + tf.translate_y)
            * Affine2::rotation_deg(tf.rotate_deg)
            * Affine2::skew_deg(tf.skew_x_deg, tf.skew_y_deg)
            * Affine2::scale(tf.scale_x, tf.scale_y)
            * Affine2::translation(-ox, -oy);
        assert!((closed.a - chain.a).abs() < 1e-5);
        assert!((closed.b - chain.b).abs() < 1e-5);
        assert!((closed.c - chain.c).abs() < 1e-5);
        assert!((closed.d - chain.d).abs() < 1e-5);
        assert!((closed.tx - chain.tx).abs() < 1e-4);
        assert!((closed.ty - chain.ty).abs() < 1e-4);
    }

    #[test]
    fn exact_translation_and_axis_aligned_mul_and_inverse_match_general_formula() {
        let t = Affine2::translation(18.5, -42.25);
        let rot = Affine2::rotation_deg(33.0);
        let tr = t * rot;
        assert!((tr.tx - (rot.tx + t.tx)).abs() < 1e-6);
        assert!((tr.ty - (rot.ty + t.ty)).abs() < 1e-6);
        assert_eq!(tr.a, rot.a);
        assert_eq!(tr.b, rot.b);

        let inv_t = t.inverse().expect("translation invertible");
        assert_eq!(inv_t, Affine2::translation(-18.5, 42.25));

        let aa = Affine2 {
            a: 2.5,
            b: 0.0,
            c: 0.0,
            d: 0.5,
            tx: 10.0,
            ty: -20.0,
        };
        let aa_inv = aa.inverse().expect("axis-aligned invertible");
        let prod = aa * aa_inv;
        assert!((prod.a - 1.0).abs() < 1e-6);
        assert!((prod.d - 1.0).abs() < 1e-6);
        assert!(prod.tx.abs() < 1e-6);
        assert!(prod.ty.abs() < 1e-6);
    }
}
