//! Runtime external 3D city model loader (`.glb` and `.obj`/`.mtl`), orbit camera, and CPU fallback rasterizer.

use crate::city_glb::{RawCityGeometry, RawCityVert, face_normal, parse_glb_bytes};
use krui::Size;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CITY_REV: AtomicU64 = AtomicU64::new(1);

/// Lighting environment presets for the external 3D city viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CityLightingPreset {
    #[default]
    ThemeSync,
    Daylight,
    Sunset,
    Night,
}

impl CityLightingPreset {
    /// Converts a UI selector index (`0..=3`) into a preset.
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Daylight,
            2 => Self::Sunset,
            3 => Self::Night,
            _ => Self::ThemeSync,
        }
    }

    /// Human-readable label shown in the toolbar status.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ThemeSync => "Theme Sync",
            Self::Daylight => "Daylight",
            Self::Sunset => "Sunset",
            Self::Night => "Night",
        }
    }
}

/// Camera viewpoint presets for city inspection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CityCameraPreset {
    #[default]
    Aerial,
    Street,
    TopDown,
}

/// Orbiting perspective camera matching `GpuMesh3dViewport` `[0, 1]` NDC clip depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CityCamera {
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub distance: f32,
    pub target: [f32; 3],
}

impl Default for CityCamera {
    fn default() -> Self {
        Self::from_preset(CityCameraPreset::Aerial)
    }
}

impl CityCamera {
    /// Returns a standard city viewing angle.
    #[must_use]
    pub const fn from_preset(preset: CityCameraPreset) -> Self {
        match preset {
            CityCameraPreset::Aerial => Self {
                yaw_deg: 38.0,
                pitch_deg: 29.0,
                distance: 1.95,
                target: [0.0, 0.12, 0.0],
            },
            CityCameraPreset::Street => Self {
                yaw_deg: 22.0,
                pitch_deg: 11.0,
                distance: 1.25,
                target: [0.0, 0.08, 0.0],
            },
            CityCameraPreset::TopDown => Self {
                yaw_deg: 0.0,
                pitch_deg: 78.0,
                distance: 2.05,
                target: [0.0, 0.0, 0.0],
            },
        }
    }

    /// Formats a compact status badge describing the active orbit angle.
    #[must_use]
    pub fn format_badge(&self, auto_orbit: bool) -> String {
        if auto_orbit {
            "Auto Orbit · Live".to_string()
        } else {
            format!(
                "Yaw {:.0}° · Pitch {:.0}° · Dist {:.2}",
                self.yaw_deg, self.pitch_deg, self.distance
            )
        }
    }

    /// Computes world-space eye coordinates from spherical orbit parameters.
    #[must_use]
    pub fn camera_world_pos(&self) -> [f32; 3] {
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.clamp(4.0, 86.0).to_radians();
        let d = self.distance.clamp(0.45, 6.0);
        let horiz = d * pitch.cos();
        [
            self.target[0] + horiz * yaw.sin(),
            self.target[1] + d * pitch.sin(),
            self.target[2] + horiz * yaw.cos(),
        ]
    }

    /// Column-major 4×4 view-projection matrix targeting `wgpu` clip depth `[0, 1]`.
    #[must_use]
    pub fn clip_matrix(&self, size: Size) -> [f32; 16] {
        let eye = self.camera_world_pos();
        let fwd = norm3([
            self.target[0] - eye[0],
            self.target[1] - eye[1],
            self.target[2] - eye[2],
        ]);
        let right = norm3(cross3(fwd, [0.0, 1.0, 0.0]));
        let up = cross3(right, fwd);
        let aspect = (size.width.max(1.0) / size.height.max(1.0)).clamp(0.25, 4.0);
        let fov_rad = 42.0_f32.to_radians();
        let f = 1.0 / (fov_rad * 0.5).tan();
        let (near, far) = (0.05_f32, 16.0_f32);
        let z_scale = far / (near - far);
        let z_bias = (near * far) / (near - far);
        let view = [
            right[0],
            up[0],
            -fwd[0],
            0.0,
            right[1],
            up[1],
            -fwd[1],
            0.0,
            right[2],
            up[2],
            -fwd[2],
            0.0,
            -dot3(right, eye),
            -dot3(up, eye),
            dot3(fwd, eye),
            1.0,
        ];
        let proj = [
            f / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            f,
            0.0,
            0.0,
            0.0,
            0.0,
            z_scale,
            -1.0,
            0.0,
            0.0,
            z_bias,
            0.0,
        ];
        mul_mat4(proj, view)
    }
}

/// Normalized GPU-ready + CPU-rasterizable external city model loaded at runtime from disk.
#[derive(Clone, Debug)]
pub struct CityMesh {
    pub vertex_bytes: Arc<[u8]>,
    pub indices: Arc<[u32]>,
    pub backdrop_bytes: Arc<[u8]>,
    pub backdrop_indices: Arc<[u32]>,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub mesh_count: usize,
    pub material_count: usize,
    pub bounds_size: [f32; 3],
    pub file_size_kb: usize,
    pub source_name: String,
    pub source_path: String,
    pub revision: u64,
}

/// Parameters controlling CPU software city rasterization.
#[derive(Clone, Copy, Debug)]
pub struct CityCpuRenderOpts {
    pub lighting: CityLightingPreset,
    pub wireframe: bool,
    pub theme_idx: u8,
    pub is_dark: bool,
}

/// Mutable state shared between `Viewer3dPage` and the native `winit` GPU hook.
pub struct CityBridgeState {
    pub mesh: Option<Arc<CityMesh>>,
    pub camera: CityCamera,
    pub lighting: CityLightingPreset,
    pub wireframe: bool,
    pub auto_orbit: bool,
    pub theme_idx: u8,
    pub scheme: krui::ColorScheme,
    pub stage_size: Size,
}

impl Default for CityBridgeState {
    fn default() -> Self {
        Self {
            mesh: None,
            camera: CityCamera::default(),
            lighting: CityLightingPreset::ThemeSync,
            wireframe: false,
            auto_orbit: false,
            theme_idx: 0,
            scheme: krui::ColorScheme::Light,
            stage_size: Size::new(800.0, 500.0),
        }
    }
}

/// Resolves the runtime path of an external city asset relative to executable and workspace roots.
#[must_use]
pub fn resolve_default_city_path(override_path: Option<&str>, preset_filename: &str) -> PathBuf {
    if let Some(p) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    let mut candidates = Vec::with_capacity(6);
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("assets").join("city").join(preset_filename));
        candidates.push(
            dir.join("..")
                .join("..")
                .join("apps")
                .join("showcase")
                .join("assets")
                .join("city")
                .join(preset_filename),
        );
        candidates.push(
            dir.join("..")
                .join("..")
                .join("..")
                .join("apps")
                .join("showcase")
                .join("assets")
                .join("city")
                .join(preset_filename),
        );
    }
    candidates.push(
        PathBuf::from("apps")
            .join("showcase")
            .join("assets")
            .join("city")
            .join(preset_filename),
    );
    candidates.push(PathBuf::from("assets").join("city").join(preset_filename));
    candidates
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .unwrap_or_else(|| {
            PathBuf::from("apps")
                .join("showcase")
                .join("assets")
                .join("city")
                .join(preset_filename)
        })
}

const MAX_CITY_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Loads an external `.glb` or `.obj` (+ sibling `.mtl`) 3D city model from disk.
pub fn load_city_file(path: &Path) -> Result<CityMesh, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("failed to stat `{}`: {e}", path.display()))?;
    if meta.len() > MAX_CITY_FILE_BYTES {
        return Err(format!(
            "3D city file `{}` exceeds {} MiB limit",
            path.display(),
            MAX_CITY_FILE_BYTES / (1024 * 1024)
        ));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
    let file_size_kb = bytes.len().div_ceil(1024);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let raw = match ext.as_str() {
        "glb" => parse_glb_bytes(&bytes)?,
        "obj" => {
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| format!("OBJ file `{}` is not valid UTF-8", path.display()))?;
            let mtl = load_sibling_mtl(path, text);
            parse_obj_text(text, &mtl)?
        }
        _ => {
            return Err(format!(
                "unsupported 3D city format `.{ext}` (expected `.glb` or `.obj`)"
            ));
        }
    };
    Ok(normalize_and_pack_city(raw, path, file_size_kb))
}

fn normalize_and_pack_city(raw: RawCityGeometry, path: &Path, file_size_kb: usize) -> CityMesh {
    let (mut mn, mut mx) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for v in &raw.vertices {
        if v.pos.iter().all(|c| c.is_finite()) {
            for k in 0..3 {
                mn[k] = mn[k].min(v.pos[k]);
                mx[k] = mx[k].max(v.pos[k]);
            }
        }
    }
    if !mn[0].is_finite() {
        mn = [0.0; 3];
        mx = [1.0; 3];
    }
    let dx = (mx[0] - mn[0]).max(1e-4);
    let dy = (mx[1] - mn[1]).max(1e-4);
    let dz = (mx[2] - mn[2]).max(1e-4);
    let scale = 1.38 / dx.max(dz);
    let cx = (mn[0] + mx[0]) * 0.5;
    let cz = (mn[2] + mx[2]) * 0.5;
    let base_y = mn[1];

    let mut vbytes = Vec::with_capacity(raw.vertices.len().saturating_mul(40));
    for v in &raw.vertices {
        let safe = |val: f32, lo: f32, hi: f32| {
            if val.is_finite() {
                val.clamp(lo, hi)
            } else {
                0.0
            }
        };
        let px = safe((v.pos[0] - cx) * scale, -2.0, 2.0);
        let py = safe((v.pos[1] - base_y) * scale, -0.5, 4.0);
        let pz = safe((v.pos[2] - cz) * scale, -2.0, 2.0);
        let n = norm3(v.normal);
        push_gpu_vertex(
            &mut vbytes,
            [px, py, pz],
            n,
            [
                safe(v.color_lin[0], 0.0, 1.0),
                safe(v.color_lin[1], 0.0, 1.0),
                safe(v.color_lin[2], 0.0, 1.0),
                safe(v.roughness, 0.08, 1.0),
            ],
        );
    }
    let (backdrop_bytes, backdrop_indices) = build_sky_and_ground_geometry();
    let source_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("city.glb")
        .to_string();
    let triangle_count = raw.indices.len() / 3;
    CityMesh {
        vertex_bytes: Arc::from(vbytes),
        indices: Arc::from(raw.indices),
        backdrop_bytes: Arc::from(backdrop_bytes),
        backdrop_indices: Arc::from(backdrop_indices),
        vertex_count: raw.vertices.len(),
        triangle_count,
        mesh_count: raw.mesh_count,
        material_count: raw.material_count,
        bounds_size: [dx, dy, dz],
        file_size_kb,
        source_name,
        source_path: path.display().to_string(),
        revision: NEXT_CITY_REV.fetch_add(1, Ordering::Relaxed),
    }
}

fn push_gpu_vertex(out: &mut Vec<u8>, pos: [f32; 3], normal: [f32; 3], params: [f32; 4]) {
    for val in [
        pos[0], pos[1], pos[2], normal[0], normal[1], normal[2], params[0], params[1], params[2],
        params[3],
    ] {
        out.extend_from_slice(&val.to_le_bytes());
    }
}

fn build_sky_and_ground_geometry() -> (Vec<u8>, Vec<u32>) {
    let mut vb = Vec::with_capacity(8 * 40);
    // Fullscreen sky quad in clip space (`params.w = -4.0`).
    for p in [
        [-1.0, -1.0, 0.9999],
        [1.0, -1.0, 0.9999],
        [1.0, 1.0, 0.9999],
        [-1.0, 1.0, 0.9999],
    ] {
        push_gpu_vertex(&mut vb, p, [0.0, 0.0, 1.0], [0.0, 0.0, 0.0, -4.0]);
    }
    // Architectural ground plinth (`params.w = -1.0`).
    for p in [
        [-1.15, -0.002, -1.15],
        [1.15, -0.002, -1.15],
        [1.15, -0.002, 1.15],
        [-1.15, -0.002, 1.15],
    ] {
        push_gpu_vertex(&mut vb, p, [0.0, 1.0, 0.0], [0.0, 0.0, 0.0, -1.0]);
    }
    let idx = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
    (vb, idx)
}

fn load_sibling_mtl(obj_path: &Path, obj_text: &str) -> HashMap<String, [f32; 3]> {
    let mut map = HashMap::new();
    let Some(dir) = obj_path.parent() else {
        return map;
    };
    for line in obj_text.lines() {
        let trimmed = line.trim();
        if let Some(mtl_name) = trimmed.strip_prefix("mtllib ") {
            let candidate = Path::new(mtl_name.trim());
            let mut comps = candidate.components();
            let Some(std::path::Component::Normal(file_name)) = comps.next() else {
                continue;
            };
            if comps.next().is_some() {
                continue;
            }
            let mtl_path = dir.join(file_name);
            if std::fs::metadata(&mtl_path).is_ok_and(|m| m.len() <= MAX_CITY_FILE_BYTES)
                && let Ok(content) = std::fs::read_to_string(mtl_path)
            {
                parse_mtl_colors(&content, &mut map);
            }
        }
    }
    map
}

fn parse_mtl_colors(text: &str, map: &mut HashMap<String, [f32; 3]>) {
    let mut active: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix("newmtl ") {
            active = Some(name.trim().to_string());
        } else if let (Some(name), Some(kd)) = (active.as_ref(), t.strip_prefix("Kd ")) {
            let mut it = kd.split_whitespace().filter_map(|s| s.parse::<f32>().ok());
            if let (Some(r), Some(g), Some(b)) = (it.next(), it.next(), it.next()) {
                map.insert(
                    name.clone(),
                    [srgb_to_lin(r), srgb_to_lin(g), srgb_to_lin(b)],
                );
            }
        }
    }
}

fn parse_obj_text(text: &str, mtl: &HashMap<String, [f32; 3]>) -> Result<RawCityGeometry, String> {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut active_col = [0.58_f32, 0.62, 0.68];
    let mut out = RawCityGeometry {
        mesh_count: 1,
        material_count: mtl.len().max(1),
        ..RawCityGeometry::default()
    };
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix("v ") {
            if let Some(p) = parse_vec3_ws(rest) {
                positions.push(p);
            }
        } else if let Some(rest) = t.strip_prefix("vn ") {
            if let Some(n) = parse_vec3_ws(rest) {
                normals.push(n);
            }
        } else if let Some(name) = t.strip_prefix("usemtl ") {
            active_col = mtl.get(name.trim()).copied().unwrap_or([0.58, 0.62, 0.68]);
        } else if let Some(rest) = t.strip_prefix("f ") {
            let corners: Vec<(Option<usize>, Option<usize>)> = rest
                .split_whitespace()
                .map(|tok| parse_obj_corner(tok, positions.len(), normals.len()))
                .collect();
            if corners.len() >= 3 {
                emit_obj_fan(&positions, &normals, &corners, active_col, &mut out);
            }
        }
    }
    if out.vertices.is_empty() || out.indices.is_empty() {
        return Err("OBJ file contained no valid triangle faces".to_string());
    }
    Ok(out)
}

fn emit_obj_fan(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    corners: &[(Option<usize>, Option<usize>)],
    color_lin: [f32; 3],
    out: &mut RawCityGeometry,
) {
    let Some(c0) = corners[0].0.and_then(|i| positions.get(i).copied()) else {
        return;
    };
    for pair in corners[1..].windows(2) {
        let (Some(i1), Some(i2)) = (pair[0].0, pair[1].0) else {
            continue;
        };
        let (Some(&p1), Some(&p2)) = (positions.get(i1), positions.get(i2)) else {
            continue;
        };
        let fallback_n = face_normal(c0, p1, p2);
        let Ok(base) = u32::try_from(out.vertices.len()) else {
            return;
        };
        for (pos, ni) in [(c0, corners[0].1), (p1, pair[0].1), (p2, pair[1].1)] {
            let n = ni
                .and_then(|k| normals.get(k).copied())
                .unwrap_or(fallback_n);
            out.vertices.push(RawCityVert {
                pos,
                normal: n,
                color_lin,
                roughness: 0.78,
            });
        }
        out.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
}

fn parse_obj_corner(tok: &str, v_len: usize, vn_len: usize) -> (Option<usize>, Option<usize>) {
    let mut parts = tok.split('/');
    let vi = parts.next().and_then(|s| resolve_obj_idx(s, v_len));
    let _vt = parts.next();
    let vni = parts.next().and_then(|s| resolve_obj_idx(s, vn_len));
    (vi, vni)
}

fn resolve_obj_idx(raw: &str, len: usize) -> Option<usize> {
    let n = raw.parse::<isize>().ok()?;
    if n > 0 {
        usize::try_from(n - 1).ok()
    } else if n < 0 {
        len.checked_sub(n.unsigned_abs())
    } else {
        None
    }
}

fn parse_vec3_ws(rest: &str) -> Option<[f32; 3]> {
    let mut it = rest
        .split_whitespace()
        .filter_map(|s| s.parse::<f32>().ok());
    Some([it.next()?, it.next()?, it.next()?])
}

fn srgb_to_lin(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn norm3(v: [f32; 3]) -> [f32; 3] {
    let len = dot3(v, v).sqrt();
    if len > 1e-8 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn mul_mat4(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0.0_f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = a[r] * b[c * 4]
                + a[4 + r] * b[c * 4 + 1]
                + a[8 + r] * b[c * 4 + 2]
                + a[12 + r] * b[c * 4 + 3];
        }
    }
    out
}
