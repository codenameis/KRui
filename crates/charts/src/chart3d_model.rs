//! Data structures, scientific colormaps, and 3D perspective camera for commercial 3D charts.

use krui_style::Color;
use krui_ui_types::Size;

/// Supported commercial 3D chart visualizations rendered identically on GPU/SW/WASM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Chart3dKind {
    /// Continuous 2D heightfield mesh (`Surface`) with lighting and optional wireframe.
    #[default]
    Surface,
    /// Categorical 3D extruded matrix bars (`Bar3d`) with shaded top/side faces.
    Bar3d,
    /// Volumetric 3D point cloud (`Scatter3d`) with floor drop-lines and size/value colors.
    Scatter3d,
}

impl Chart3dKind {
    /// Converts selector index (`0..=2`).
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Bar3d,
            2 => Self::Scatter3d,
            _ => Self::Surface,
        }
    }

    /// Human-readable name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Surface => "3D Surface",
            Self::Bar3d => "3D Bars",
            Self::Scatter3d => "3D Scatter",
        }
    }
}

/// Built-in perceptual colormaps for scalar elevation `t in [0, 1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorMap3d {
    /// SciChart signature spectrum: deep navy -> blue -> cyan -> emerald -> gold -> coral.
    #[default]
    SciChart,
    /// Warm purple -> magenta -> amber-yellow gradient.
    Plasma,
    /// Indigo -> teal -> emerald -> bright yellow gradient.
    Viridis,
    /// Deep navy -> cyan -> seafoam gradient.
    Ocean,
    /// Slate -> crimson -> gold-white thermal gradient.
    Thermal,
}

impl ColorMap3d {
    /// Converts selector index (`0..=4`).
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Plasma,
            2 => Self::Viridis,
            3 => Self::Ocean,
            4 => Self::Thermal,
            _ => Self::SciChart,
        }
    }

    /// Samples an interpolated RGBA color for `t in [0.0, 1.0]`.
    pub fn sample(self, t: f32) -> Color {
        let clamped = t.clamp(0.0, 1.0);
        let [r, g, b] = self.sample_rgb(clamped);
        Color { r, g, b, a: 255 }
    }

    /// Generates a 256-entry RGB lookup table for fast per-pixel raster shading.
    pub fn lut_256(self) -> [[u8; 3]; 256] {
        let mut lut = [[0_u8; 3]; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = self.sample_rgb(i as f32 / 255.0);
        }
        lut
    }

    fn palette_stops(self) -> &'static [(u8, u8, u8)] {
        match self {
            Self::SciChart => &[
                (0x16, 0x1e, 0x48),
                (0x1d, 0x4e, 0xd8),
                (0x06, 0xb6, 0xd4),
                (0x22, 0xc5, 0x5e),
                (0xfa, 0xcc, 0x15),
                (0xef, 0x44, 0x44),
            ],
            Self::Plasma => &[
                (0x1e, 0x1b, 0x6e),
                (0x8b, 0x22, 0x99),
                (0xef, 0x5c, 0x43),
                (0xfb, 0xdf, 0x3b),
            ],
            Self::Viridis => &[
                (0x28, 0x1a, 0x57),
                (0x21, 0x71, 0x8b),
                (0x3a, 0xb8, 0x72),
                (0xf4, 0xe6, 0x30),
            ],
            Self::Ocean => &[
                (0x0b, 0x25, 0x45),
                (0x19, 0x64, 0x99),
                (0x0e, 0xa5, 0xc9),
                (0x9b, 0xf6, 0xe8),
            ],
            Self::Thermal => &[
                (0x1f, 0x29, 0x37),
                (0xb9, 0x1c, 0x1c),
                (0xf5, 0x9e, 0x0b),
                (0xfe, 0xf0, 0x8a),
            ],
        }
    }

    fn sample_rgb(self, t: f32) -> [u8; 3] {
        sample_palette_stops(self.palette_stops(), t.clamp(0.0, 1.0))
    }

    /// Returns 5 linear-light RGBA stops and active segment count (`3.0` or `4.0`) for GPU UBO sampling.
    pub fn linear_stops(self) -> ([[f32; 4]; 5], f32) {
        let palette = self.palette_stops();
        let to_lin4 = |rgb: [u8; 3]| -> [f32; 4] {
            [
                crate::shading3d::srgb_to_linear(rgb[0]),
                crate::shading3d::srgb_to_linear(rgb[1]),
                crate::shading3d::srgb_to_linear(rgb[2]),
                1.0,
            ]
        };
        let mut out = [[0.0_f32; 4]; 5];
        if palette.len() <= 5 {
            let last = palette[palette.len() - 1];
            for (i, slot) in out.iter_mut().enumerate() {
                let (r, g, b) = palette.get(i).copied().unwrap_or(last);
                *slot = to_lin4([r, g, b]);
            }
            (out, (palette.len().saturating_sub(1).max(1)) as f32)
        } else {
            for (i, slot) in out.iter_mut().enumerate() {
                let rgb = sample_palette_stops(palette, i as f32 / 4.0);
                *slot = to_lin4(rgb);
            }
            (out, 4.0)
        }
    }
}

fn sample_palette_stops(stops: &[(u8, u8, u8)], t: f32) -> [u8; 3] {
    let segs = stops.len().saturating_sub(1).max(1);
    let scaled = t * segs as f32;
    let idx = (scaled.floor() as usize).min(segs - 1);
    let local = (scaled - idx as f32).clamp(0.0, 1.0);
    let a = stops[idx];
    let b = stops[idx + 1];
    let lerp = |u: u8, v: u8| -> u8 { (u as f32 + (v as f32 - u as f32) * local).round() as u8 };
    [lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2)]
}

/// Quick camera viewpoint presets for interactive 3D inspection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CameraPreset3d {
    /// Classic 3/4 isometric perspective.
    #[default]
    Isometric,
    /// Steep near-overhead view emphasizing spatial layout.
    TopDown,
    /// Low side profile emphasizing elevation silhouette.
    FrontSide,
}

/// Orbiting perspective camera parameterized by yaw, pitch, and focal distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera3d {
    /// Horizontal orbit angle in degrees.
    pub yaw_deg: f32,
    /// Vertical tilt angle above horizon in degrees (`5..=85`).
    pub pitch_deg: f32,
    /// Camera distance from plot origin (`1.35..=4.2`).
    pub distance: f32,
}

impl Default for Camera3d {
    fn default() -> Self {
        Self::from_preset(CameraPreset3d::Isometric)
    }
}

impl Camera3d {
    /// Returns a standard preset camera pose.
    pub const fn from_preset(preset: CameraPreset3d) -> Self {
        match preset {
            CameraPreset3d::Isometric => Self {
                yaw_deg: 36.0,
                pitch_deg: 26.0,
                distance: 2.38,
            },
            CameraPreset3d::TopDown => Self {
                yaw_deg: 22.0,
                pitch_deg: 68.0,
                distance: 2.42,
            },
            CameraPreset3d::FrontSide => Self {
                yaw_deg: 10.0,
                pitch_deg: 14.0,
                distance: 2.26,
            },
        }
    }

    pub(crate) fn sanitized_pose(&self) -> (f32, f32, f32) {
        let yaw_deg = if self.yaw_deg.is_finite() {
            self.yaw_deg
        } else {
            0.0
        };
        let pitch_deg = if self.pitch_deg.is_finite() {
            self.pitch_deg.clamp(5.0, 86.0)
        } else {
            32.0
        };
        let distance = if self.distance.is_finite() {
            self.distance.clamp(0.5, 50.0)
        } else {
            2.8
        };
        (yaw_deg, pitch_deg, distance)
    }

    /// World-space eye position derived from `(yaw_deg, pitch_deg, distance)`.
    pub fn camera_world_pos(&self) -> [f32; 3] {
        let (yaw_deg, pitch_deg, distance) = self.sanitized_pose();
        let yaw = yaw_deg.to_radians();
        let pitch = pitch_deg.to_radians();
        let dir_x = -pitch.cos() * yaw.sin();
        let dir_y = pitch.sin();
        let dir_z = -pitch.cos() * yaw.cos();
        [dir_x * distance, 0.42 + dir_y * distance, dir_z * distance]
    }

    /// Signs `(back_x, back_z)` in `{-0.5, +0.5}` selecting the two vertical walls furthest from camera.
    pub fn back_wall_signs(&self) -> (f32, f32) {
        let (yaw_deg, pitch_deg, _) = self.sanitized_pose();
        let yaw = yaw_deg.to_radians();
        let pitch = pitch_deg.to_radians();
        let dir_x = -pitch.cos() * yaw.sin();
        let dir_z = -pitch.cos() * yaw.cos();
        let back_x = if dir_x >= 0.0 { -0.5 } else { 0.5 };
        let back_z = if dir_z >= 0.0 { -0.5 } else { 0.5 };
        (back_x, back_z)
    }

    /// Projects normalized 3D coordinates (`x in [-0.5,0.5], y in [0,0.85], z in [-0.5,0.5]`)
    /// to `(screen_xy, view_depth)` where smaller depth is closer to camera.
    pub fn project(&self, p: [f32; 3], size: Size) -> Option<([f32; 2], f32)> {
        if !(self.yaw_deg.is_finite()
            && self.pitch_deg.is_finite()
            && self.distance.is_finite()
            && size.width.is_finite()
            && size.height.is_finite()
            && p.iter().all(|v| v.is_finite()))
        {
            return None;
        }
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.clamp(5.0, 86.0).to_radians();
        let yc = p[1] - 0.42;
        let rx = p[0] * yaw.cos() - p[2] * yaw.sin();
        let rz = p[0] * yaw.sin() + p[2] * yaw.cos();
        let wy = yc * pitch.cos() + rz * pitch.sin();
        let wz = -yc * pitch.sin() + rz * pitch.cos();
        let depth = self.distance + wz;
        if !(depth.is_finite() && depth > 0.25) {
            return None;
        }
        let ref_span = (size.width * 0.64).min(size.height * 1.08).max(120.0);
        let scale = ref_span * 1.24 / depth;
        let horiz_boost = (size.width / (size.height.max(1.0) * 1.45)).clamp(1.0, 1.34);
        let cx = size.width * 0.46;
        let cy = size.height * 0.455;
        Some(([cx + rx * scale * horiz_boost, cy - wy * scale], depth))
    }

    /// Column-major 4×4 clip-space projection matrix matching [`Self::project`] bit-for-bit.
    pub fn clip_matrix(&self, size: Size) -> [f32; 16] {
        let w = if size.width.is_finite() {
            size.width.max(1.0)
        } else {
            1.0
        };
        let h = if size.height.is_finite() {
            size.height.max(1.0)
        } else {
            1.0
        };
        let (yaw_deg, pitch_deg, distance) = self.sanitized_pose();
        let (yaw_sin, yaw_cos) = yaw_deg.to_radians().sin_cos();
        let (pitch_sin, pitch_cos) = pitch_deg.to_radians().sin_cos();
        let ref_span = (w * 0.64).min(h * 1.08).max(120.0);
        let horiz_boost = (w / (h * 1.45)).clamp(1.0, 1.34);
        let kx = 2.0 * ref_span * 1.24 * horiz_boost / w;
        let ky = 2.0 * ref_span * 1.24 / h;
        let off_x = (2.0 * (w * 0.46) / w) - 1.0;
        let off_y = 1.0 - (2.0 * (h * 0.455) / h);
        let (near, far) = (0.25_f32, 9.0_f32);
        let kz = far / (far - near);
        let bz = -near * kz;
        let col = |rx: f32, wy: f32, dp: f32, cz: f32| -> [f32; 4] {
            [kx * rx + off_x * dp, ky * wy + off_y * dp, kz * dp + cz, dp]
        };
        let c0 = col(yaw_cos, yaw_sin * pitch_sin, yaw_sin * pitch_cos, 0.0);
        let c1 = col(0.0, pitch_cos, -pitch_sin, 0.0);
        let c2 = col(-yaw_sin, yaw_cos * pitch_sin, yaw_cos * pitch_cos, 0.0);
        let c3 = col(0.0, -0.42 * pitch_cos, distance + 0.42 * pitch_sin, bz);
        [
            c0[0], c0[1], c0[2], c0[3], c1[0], c1[1], c1[2], c1[3], c2[0], c2[1], c2[2], c2[3],
            c3[0], c3[1], c3[2], c3[3],
        ]
    }
}

mod dataset;
pub(crate) use self::dataset::CameraProjector;
pub use self::dataset::{
    Bar3dData, Chart3dDataset, Chart3dSpec, Hit3d, Scatter3dData, Surface3dData,
};

pub(crate) fn advance_live_wave(ds: &mut Chart3dDataset, phase: f64) {
    match ds {
        Chart3dDataset::Surface(s) => update_surface_wave(s, phase),
        Chart3dDataset::Bar3d(b) => update_bars_wave(b, phase),
        Chart3dDataset::Scatter3d(sc) => update_scatter_wave(sc, phase),
    }
}

fn update_surface_wave(s: &mut Surface3dData, phase: f64) {
    let (nx, nz) = (s.nx(), s.nz());
    if nx < 2 || nz < 2 || s.y_values().len() != nx * nz {
        return;
    }
    let nx_step = 2.0_f32 / (nx - 1) as f32;
    let nz_step = 2.0_f32 / (nz - 1) as f32;
    let ph = phase as f32;
    let px = ph * 0.45;
    let pz = ph * 0.35;
    for (iz, row) in s.y_values_mut().chunks_exact_mut(nx).enumerate() {
        let z = iz as f32 * nz_step - 1.0;
        let z2 = z * z;
        let z_cos = (z * 2.1 - pz).cos();
        let z_smile = (1.0 - (z + 1.0) * 0.32) * 14.0;
        for (ix, slot) in row.iter_mut().enumerate() {
            let x = ix as f32 * nx_step - 1.0;
            let r = (x * x + z2).sqrt();
            let ripple = (r * 6.4 - ph).cos() * (-r * 1.15).exp() * 24.0;
            let ridge = (x * 2.4 + px).sin() * z_cos * 8.5;
            let smile = x * x * 16.0 + z_smile;
            *slot = f64::from((20.0 + smile + ripple + ridge).max(5.0));
        }
    }
}

fn update_bars_wave(b: &mut Bar3dData, phase: f64) {
    let (rows, cols) = (b.rows(), b.cols());
    let vals = b.values_mut();
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if let Some(slot) = vals.get_mut(idx) {
                let wave = ((r as f64 * 0.9 + c as f64 * 0.65 + phase).sin() + 1.0) * 0.5;
                *slot = 10.0 + wave * 32.0 + (c as f64) * 2.5;
            }
        }
    }
}

fn update_scatter_wave(sc: &mut Scatter3dData, phase: f64) {
    for (i, y) in sc.ys_mut().iter_mut().enumerate() {
        let ang = (i as f64) * 0.37 + phase;
        *y = (52.0 + ang.sin() * 28.0 + (ang * 0.5).cos() * 14.0).clamp(6.0, 98.0);
    }
}
