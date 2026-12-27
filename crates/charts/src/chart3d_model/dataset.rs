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

fn sanitize_grid_3d(
    mut rows: usize,
    mut cols: usize,
    mut values: Vec<f64>,
) -> (usize, usize, Vec<f64>) {
    match rows.checked_mul(cols) {
        Some(expected) if values.len() >= expected => {
            values.truncate(expected);
        }
        _ if cols == 0 => {
            rows = 0;
            cols = 0;
            values.clear();
        }
        _ => {
            rows = values.len() / cols;
            values.truncate(rows.saturating_mul(cols));
        }
    }
    (rows, cols, values)
}

/// 2D grid elevation data `(nx × nz)` rendered as a shaded 3D surface mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface3dData {
    nx: usize,
    nz: usize,
    x_labels: Vec<String>,
    z_labels: Vec<String>,
    y_values: Vec<f64>,
}

impl Surface3dData {
    /// Creates a validated `Surface3dData`, returning `Err` if `nx * nz != y_values.len()`.
    pub fn try_new(
        nx: usize,
        nz: usize,
        x_labels: Vec<String>,
        z_labels: Vec<String>,
        y_values: Vec<f64>,
    ) -> Result<Self, &'static str> {
        let Some(expected) = nx.checked_mul(nz) else {
            return Err("Surface3dData dimensions overflow usize");
        };
        if y_values.len() != expected {
            return Err("Surface3dData y_values length must equal nx * nz");
        }
        Ok(Self {
            nx,
            nz,
            x_labels,
            z_labels,
            y_values,
        })
    }

    /// Creates a `Surface3dData`, clamping rows/values so `nx * nz == y_values.len()`.
    pub fn new(
        nx: usize,
        nz: usize,
        x_labels: Vec<String>,
        z_labels: Vec<String>,
        y_values: Vec<f64>,
    ) -> Self {
        let (nz, nx, y_values) = sanitize_grid_3d(nz, nx, y_values);
        Self {
            nx,
            nz,
            x_labels,
            z_labels,
            y_values,
        }
    }

    #[inline]
    pub const fn nx(&self) -> usize {
        self.nx
    }

    #[inline]
    pub const fn nz(&self) -> usize {
        self.nz
    }

    #[inline]
    pub fn x_labels(&self) -> &[String] {
        &self.x_labels
    }

    #[inline]
    pub fn z_labels(&self) -> &[String] {
        &self.z_labels
    }

    #[inline]
    pub fn y_values(&self) -> &[f64] {
        &self.y_values
    }

    #[inline]
    pub(crate) fn y_values_mut(&mut self) -> &mut [f64] {
        &mut self.y_values
    }
}

/// Row × Column 3D categorical extruded prism dataset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar3dData {
    rows: usize,
    cols: usize,
    row_labels: Vec<String>,
    col_labels: Vec<String>,
    values: Vec<f64>,
}

impl Bar3dData {
    /// Creates a validated `Bar3dData`, returning `Err` if `rows * cols != values.len()`.
    pub fn try_new(
        rows: usize,
        cols: usize,
        row_labels: Vec<String>,
        col_labels: Vec<String>,
        values: Vec<f64>,
    ) -> Result<Self, &'static str> {
        let Some(expected) = rows.checked_mul(cols) else {
            return Err("Bar3dData dimensions overflow usize");
        };
        if values.len() != expected {
            return Err("Bar3dData values length must equal rows * cols");
        }
        Ok(Self {
            rows,
            cols,
            row_labels,
            col_labels,
            values,
        })
    }

    /// Creates a `Bar3dData`, clamping rows/values so `rows * cols == values.len()`.
    pub fn new(
        rows: usize,
        cols: usize,
        row_labels: Vec<String>,
        col_labels: Vec<String>,
        values: Vec<f64>,
    ) -> Self {
        let (rows, cols, values) = sanitize_grid_3d(rows, cols, values);
        Self {
            rows,
            cols,
            row_labels,
            col_labels,
            values,
        }
    }

    #[inline]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    #[inline]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    #[inline]
    pub fn row_labels(&self) -> &[String] {
        &self.row_labels
    }

    #[inline]
    pub fn col_labels(&self) -> &[String] {
        &self.col_labels
    }

    #[inline]
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    #[inline]
    pub(crate) fn values_mut(&mut self) -> &mut [f64] {
        &mut self.values
    }
}

/// 3D scatter point cloud with normalized coordinates & optional labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scatter3dData {
    xs: Vec<f64>,
    ys: Vec<f64>,
    zs: Vec<f64>,
    labels: Vec<String>,
}

impl Scatter3dData {
    /// Creates a validated `Scatter3dData`, requiring equal lengths for `xs`, `ys`, and `zs`.
    pub fn try_new(
        xs: Vec<f64>,
        ys: Vec<f64>,
        zs: Vec<f64>,
        labels: Vec<String>,
    ) -> Result<Self, &'static str> {
        if xs.len() != ys.len() || xs.len() != zs.len() {
            return Err("Scatter3dData xs, ys, and zs must have equal length");
        }
        Ok(Self { xs, ys, zs, labels })
    }

    /// Creates a `Scatter3dData`, truncating `xs`, `ys`, and `zs` to their minimum length.
    pub fn new(mut xs: Vec<f64>, mut ys: Vec<f64>, mut zs: Vec<f64>, labels: Vec<String>) -> Self {
        let len = xs.len().min(ys.len()).min(zs.len());
        xs.truncate(len);
        ys.truncate(len);
        zs.truncate(len);
        Self { xs, ys, zs, labels }
    }

    #[inline]
    pub fn xs(&self) -> &[f64] {
        &self.xs
    }

    #[inline]
    pub fn ys(&self) -> &[f64] {
        &self.ys
    }

    #[inline]
    pub fn zs(&self) -> &[f64] {
        &self.zs
    }

    #[inline]
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.xs.len().min(self.ys.len()).min(self.zs.len())
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub(crate) fn ys_mut(&mut self) -> &mut [f64] {
        &mut self.ys
    }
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
