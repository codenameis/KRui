//! Compositor 2D transform parameters (`Transform2D`) and fast trig helpers.

/// Compositor-only 2D affine transform parameters.
///
/// Updates to `Transform2D` bypass Taffy layout completely and go straight to paint/compositing (Section 3.1).
#[derive(Clone, Copy, Debug, PartialEq)]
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
