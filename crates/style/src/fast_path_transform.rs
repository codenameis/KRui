//! Compositor-only 2D transform output produced by fast-path animation helpers.

/// Compositor-only 2D transform output produced by fast-path animation helpers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FastPathTransform {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotate_deg: f32,
}

impl Default for FastPathTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl FastPathTransform {
    /// Identity 2D transform (`translate = (0, 0)`, `scale = (1, 1)`, `rotate = 0`).
    pub const IDENTITY: Self = Self {
        translate_x: 0.0,
        translate_y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotate_deg: 0.0,
    };
}
