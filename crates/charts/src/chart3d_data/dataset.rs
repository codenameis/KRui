//! 3D camera projector, dataset containers (`Surface`, `Bar3d`, `Scatter3d`), spec, and wave updates.

use super::{Camera3d, Chart3dKind, ColorMap3d};
use crate::ids::VisibilityMode;
use krui_ui_types::Size;

/// Precomputed per-frame camera constants for tight multi-point projections in picking/guides.
#[derive(Clone, Copy)]
pub(crate) struct CameraProjector {
    yaw_sin: f32,
    yaw_cos: f32,
    pitch_sin: f32,
    pitch_cos: f32,
    distance: f32,
    span_scale: f32,
    horiz_boost: f32,
    cx: f32,
    cy: f32,
}

impl CameraProjector {
    pub(crate) fn new(cam: &Camera3d, size: Size) -> Self {
        let (yaw_sin, yaw_cos) = cam.yaw_deg.to_radians().sin_cos();
        let (pitch_sin, pitch_cos) = cam.pitch_deg.clamp(5.0, 86.0).to_radians().sin_cos();
        let ref_span = (size.width * 0.64).min(size.height * 1.08).max(120.0);
        let horiz_boost = (size.width / (size.height.max(1.0) * 1.45)).clamp(1.0, 1.34);
        Self {
            yaw_sin,
            yaw_cos,
            pitch_sin,
            pitch_cos,
            distance: cam.distance,
            span_scale: ref_span * 1.24,
            horiz_boost,
            cx: size.width * 0.46,
            cy: size.height * 0.455,
        }
    }

    #[inline]
    pub(crate) fn project(&self, p: [f32; 3]) -> Option<([f32; 2], f32)> {
        let yc = p[1] - 0.42;
        let rx = p[0] * self.yaw_cos - p[2] * self.yaw_sin;
        let rz = p[0] * self.yaw_sin + p[2] * self.yaw_cos;
        let wy = yc * self.pitch_cos + rz * self.pitch_sin;
        let wz = -yc * self.pitch_sin + rz * self.pitch_cos;
        let depth = self.distance + wz;
        if !(depth.is_finite() && depth > 0.25) {
            return None;
        }
        let scale = self.span_scale / depth;
        Some((
            [
                self.cx + rx * scale * self.horiz_boost,
                self.cy - wy * scale,
            ],
            depth,
        ))
    }
}

/// 2D grid elevation data `(nx × nz)` rendered as a shaded 3D surface mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface3dData {
    /// Columns along X (`>= 2`).
    pub nx: usize,
    /// Rows along Z (`>= 2`).
    pub nz: usize,
    /// Optional X axis labels.
    pub x_labels: Vec<String>,
    /// Optional Z axis labels.
    pub z_labels: Vec<String>,
    /// Row-major heights (`z * nx + x`).
    pub y_values: Vec<f64>,
}

/// Row × Column 3D categorical extruded prism dataset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar3dData {
    /// Row count along Z.
    pub rows: usize,
    /// Column count along X.
    pub cols: usize,
    /// Row category labels.
    pub row_labels: Vec<String>,
    /// Column category labels.
    pub col_labels: Vec<String>,
    /// Row-major scalar heights (`r * cols + c`).
    pub values: Vec<f64>,
}

/// 3D scatter point cloud with normalized coordinates & optional labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scatter3dData {
    /// X coordinates.
    pub xs: Vec<f64>,
    /// Y (elevation) coordinates.
    pub ys: Vec<f64>,
    /// Z (depth) coordinates.
    pub zs: Vec<f64>,
    /// Per-point labels.
    pub labels: Vec<String>,
}

/// Closed 3D dataset container (zero trait objects).
#[derive(Clone, Debug, PartialEq)]
pub enum Chart3dDataset {
    /// Continuous 3D surface mesh.
    Surface(Surface3dData),
    /// Categorical 3D extruded matrix bars.
    Bar3d(Bar3dData),
    /// 3D scatter point cloud.
    Scatter3d(Scatter3dData),
}

impl Default for Chart3dDataset {
    fn default() -> Self {
        Self::Surface(Surface3dData::default())
    }
}

/// Visual configuration for [`crate::Chart3dController`].
#[derive(Clone, Debug, PartialEq)]
pub struct Chart3dSpec {
    /// Display title.
    pub title: String,
    /// Active 3D visualization mode.
    pub kind: Chart3dKind,
    /// Scalar colormap.
    pub color_map: ColorMap3d,
    /// Whether wireframe/edge outlines are drawn over surface cells or bar borders.
    pub wireframe: VisibilityMode,
    /// Whether anti-aliased scalar iso-contour lines are shaded onto surfaces.
    pub contours: VisibilityMode,
    /// Whether translucent heightmap + contour projection is drawn on the XZ floor plane.
    pub floor_projection: VisibilityMode,
    /// Optional explicit Y axis bounds locking scale across live streaming updates.
    pub y_domain: Option<(f64, f64)>,
    /// X axis title.
    pub x_title: String,
    /// Y (vertical) axis title.
    pub y_title: String,
    /// Z (depth) axis title.
    pub z_title: String,
}

impl Default for Chart3dSpec {
    fn default() -> Self {
        Self {
            title: "3D Analytics".to_string(),
            kind: Chart3dKind::Surface,
            color_map: ColorMap3d::SciChart,
            wireframe: VisibilityMode::Hidden,
            contours: VisibilityMode::Visible,
            floor_projection: VisibilityMode::Visible,
            y_domain: None,
            x_title: "X".to_string(),
            y_title: "Value".to_string(),
            z_title: "Z".to_string(),
        }
    }
}

/// Picked 3D sample shown by overlay XYZ wall projections, halo ring & structured tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit3d {
    /// Unique 1-based sample identifier for hover signal deduplication.
    pub hit_key: u32,
    /// Sample label / coordinates summary.
    pub label: String,
    /// Formatted Y scalar readout.
    pub value_text: String,
    /// Formatted X coordinate label.
    pub x_text: String,
    /// Formatted Z coordinate label.
    pub z_text: String,
    /// Normalized 3D plot coordinates (`x in [-0.5, 0.5], y in [0, 0.85], z in [-0.5, 0.5]`).
    pub world_pos: [f32; 3],
    /// Projected 2D stage pixels `[x, y]`.
    pub screen_px: [f32; 2],
    /// Camera depth used for front-most tie-breaking.
    pub depth: f32,
}

pub(crate) fn advance_live_wave(ds: &mut Chart3dDataset, phase: f64) {
    match ds {
        Chart3dDataset::Surface(s) => update_surface_wave(s, phase),
        Chart3dDataset::Bar3d(b) => update_bars_wave(b, phase),
        Chart3dDataset::Scatter3d(sc) => update_scatter_wave(sc, phase),
    }
}

fn update_surface_wave(s: &mut Surface3dData, phase: f64) {
    if s.nx < 2 || s.nz < 2 || s.y_values.len() != s.nx * s.nz {
        return;
    }
    let nx = s.nx;
    let nx_step = 2.0_f32 / (nx - 1) as f32;
    let nz_step = 2.0_f32 / (s.nz - 1) as f32;
    let ph = phase as f32;
    let px = ph * 0.45;
    let pz = ph * 0.35;
    for (iz, row) in s.y_values.chunks_exact_mut(nx).enumerate() {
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
    for r in 0..b.rows {
        for c in 0..b.cols {
            let idx = r * b.cols + c;
            if let Some(slot) = b.values.get_mut(idx) {
                let wave = ((r as f64 * 0.9 + c as f64 * 0.65 + phase).sin() + 1.0) * 0.5;
                *slot = 10.0 + wave * 32.0 + (c as f64) * 2.5;
            }
        }
    }
}

fn update_scatter_wave(sc: &mut Scatter3dData, phase: f64) {
    for (i, y) in sc.ys.iter_mut().enumerate() {
        let ang = (i as f64) * 0.37 + phase;
        *y = (52.0 + ang.sin() * 28.0 + (ang * 0.5).cos() * 14.0).clamp(6.0, 98.0);
    }
}
