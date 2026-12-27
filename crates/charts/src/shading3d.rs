//! Physically-inspired linear-space Studio PBR shading, ACES tone mapping, and straight-alpha compositing.

use std::sync::LazyLock;

const CONTOUR_LEVELS: f32 = 12.0;
const KEY_DIR: [f32; 3] = [0.4609, 0.8016, 0.3808];
const FILL_DIR: [f32; 3] = [-0.7029, 0.3615, -0.6125];
const RIM_DIR: [f32; 3] = [-0.2494, 0.5486, -0.7980];

static SRGB_TO_LINEAR_LUT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let c = i as f32 / 255.0;
        *slot = if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
    }
    lut
});

static LINEAR_TO_SRGB_LUT: LazyLock<[u8; 2048]> = LazyLock::new(|| {
    let mut lut = [0_u8; 2048];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = i as f32 / 2047.0;
        let srgb = if x <= 0.003_130_8 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        *slot = (srgb * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    lut
});

/// Converts an 8-bit sRGB component into scene-referred linear light (`0.0..=1.0`).
#[inline]
pub(crate) fn srgb_to_linear(v: u8) -> f32 {
    SRGB_TO_LINEAR_LUT[v as usize]
}

/// Converts a scene-referred linear light value (`0.0..=1.0`) back to 8-bit sRGB.
#[inline]
pub(crate) fn linear_to_srgb(x: f32) -> u8 {
    if !x.is_finite() {
        return 0;
    }
    let clamped = x.clamp(0.0, 1.0);
    if clamped <= 0.003_130_8 {
        return (clamped * 3_294.6).round().clamp(0.0, 255.0) as u8;
    }
    let idx = (clamped * 2047.0).round().min(2047.0) as usize;
    LINEAR_TO_SRGB_LUT[idx]
}

/// Bitmask flags controlling fragment post-lighting overlays (replaces boolean fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShadeFlags(u8);

impl ShadeFlags {
    pub(crate) const CONTOURS: u8 = 1 << 0;
    pub(crate) const WIREFRAME: u8 = 1 << 1;
    pub(crate) const BEVEL: u8 = 1 << 2;

    #[inline]
    pub(crate) const fn with(self, flag: u8, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag)
        } else {
            Self(self.0 & !flag)
        }
    }

    #[inline]
    pub(crate) const fn has(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }
}

/// Surface response parameters passed into [`shade_studio_pbr`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct StudioMaterial {
    pub(crate) roughness: f32,
    pub(crate) specular: f32,
    pub(crate) ao: f32,
    pub(crate) normal_var: f32,
}

#[inline]
pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn aces_filmic(x: f32) -> f32 {
    let num = x * (2.51 * x + 0.03);
    let den = x * (2.43 * x + 0.59) + 0.14;
    (num / den.max(1e-6)).clamp(0.0, 1.0)
}

/// Evaluates linear-space 3-point studio + hemisphere IBL with GGX specular AA and ACES tone map.
pub(crate) fn shade_studio_pbr(
    base_srgb: [u8; 3],
    n: [f32; 3],
    view: [f32; 3],
    mat: StudioMaterial,
) -> [u8; 3] {
    let base_lin = [
        srgb_to_linear(base_srgb[0]),
        srgb_to_linear(base_srgb[1]),
        srgb_to_linear(base_srgb[2]),
    ];
    let n_dot_k = dot3(n, KEY_DIR);
    let key = ((n_dot_k + 0.12) / 1.12).clamp(0.0, 1.0) * 0.88 * mat.ao;
    let fill = dot3(n, FILL_DIR).max(0.0) * 0.24 * mat.ao;
    let sky_t = (n[1] * 0.5 + 0.5).clamp(0.0, 1.0);
    let hemi = [
        (0.11 + 0.14 * sky_t) * mat.ao,
        (0.12 + 0.16 * sky_t) * mat.ao,
        (0.15 + 0.19 * sky_t) * mat.ao,
    ];
    let spec_term = ggx_specular_and_rim(n, view, n_dot_k, mat);
    let exposure = 1.16;
    let out = |c_lin: f32, h_amb: f32, spec_tint: f32| -> u8 {
        let diff = c_lin * (h_amb + key + fill);
        let rad = (diff + spec_term * spec_tint) * exposure;
        linear_to_srgb(aces_filmic(rad))
    };
    [
        out(base_lin[0], hemi[0], 1.00),
        out(base_lin[1], hemi[1], 0.99),
        out(base_lin[2], hemi[2], 0.97),
    ]
}

fn ggx_specular_and_rim(n: [f32; 3], view: [f32; 3], n_dot_k: f32, mat: StudioMaterial) -> f32 {
    if mat.specular <= 0.01 {
        return 0.0;
    }
    let nv = dot3(n, view).clamp(0.001, 1.0);
    let fresnel = 0.04 + 0.96 * (1.0 - nv).powi(5);
    let ggx = if n_dot_k > 0.0 {
        let h = norm3([
            KEY_DIR[0] + view[0],
            KEY_DIR[1] + view[1],
            KEY_DIR[2] + view[2],
        ]);
        let nh = dot3(n, h).clamp(0.0, 1.0);
        let alpha_r = (mat.roughness * mat.roughness + mat.normal_var).clamp(0.025, 0.85);
        let a2 = alpha_r * alpha_r;
        let denom = nh * nh * (a2 - 1.0) + 1.0;
        let d_ggx = a2 / (std::f32::consts::PI * denom * denom).max(1e-5);
        d_ggx * fresnel * 0.24 * n_dot_k.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rim_dot = dot3(n, RIM_DIR).max(0.0);
    let rim = fresnel * rim_dot * 0.28;
    (ggx + rim) * mat.specular
}

#[derive(Clone, Copy)]
pub(crate) struct SurfaceOverlayInput {
    pub(crate) t: f32,
    pub(crate) uv: [f32; 2],
    pub(crate) dt_dxy: [f32; 2],
    pub(crate) duv_dxy: [f32; 2],
    pub(crate) grid_cells: [f32; 2],
    pub(crate) flags: ShadeFlags,
}

/// Applies smoothstep-antialiased scalar iso-contours and grid wireframe over shaded RGB.
pub(crate) fn apply_surface_overlays(mut rgb: [u8; 3], input: SurfaceOverlayInput) -> [u8; 3] {
    let SurfaceOverlayInput {
        t,
        uv,
        dt_dxy,
        duv_dxy,
        grid_cells,
        flags,
    } = input;
    if flags.has(ShadeFlags::CONTOURS) {
        let grad = (dt_dxy[0].hypot(dt_dxy[1]) * CONTOUR_LEVELS).max(0.015);
        let scaled = t * CONTOUR_LEVELS;
        let idx = scaled.floor() as i32;
        let phase = scaled.fract();
        let line_px = phase.min(1.0 - phase) / grad;
        let is_major = (phase < 0.5 && idx.rem_euclid(4) == 0)
            || (phase >= 0.5 && (idx + 1).rem_euclid(4) == 0);
        let hw = if is_major { 0.85 } else { 0.55 };
        let ca =
            (1.0 - smoothstep(hw - 0.5, hw + 0.75, line_px)) * if is_major { 0.72 } else { 0.46 };
        rgb = mix_rgb_linear(rgb, [10, 16, 28], ca);
    }
    if flags.has(ShadeFlags::WIREFRAME) {
        let u = uv[0] * grid_cells[0];
        let v = uv[1] * grid_cells[1];
        let du = u.fract().min(1.0 - u.fract()) / duv_dxy[0];
        let dv = v.fract().min(1.0 - v.fract()) / duv_dxy[1];
        let wa = (1.0 - smoothstep(0.0, 1.15, du.min(dv))) * 0.36;
        rgb = mix_rgb_linear(rgb, [238, 246, 255], wa);
    }
    rgb
}

/// Adds crisp 1.6px machined specular edge bevels and corner creases onto 3D bars.
pub(crate) fn apply_bar_bevel(
    mut rgb: [u8; 3],
    n: [f32; 3],
    uv: [f32; 2],
    duv_dxy: [f32; 2],
) -> [u8; 3] {
    let u_px = uv[0].min(1.0 - uv[0]) / duv_dxy[0].max(0.01);
    let v_px = uv[1].min(1.0 - uv[1]) / duv_dxy[1].max(0.01);
    let edge_px = u_px.min(v_px);
    if n[1] > 0.5 {
        let rim = (1.0 - smoothstep(0.25, 1.75, edge_px)) * 0.24;
        rgb = mix_rgb_linear(rgb, [255, 255, 255], rim);
    } else {
        let top_px = (1.0 - uv[1]) / duv_dxy[1].max(0.01);
        let top_rim = (1.0 - smoothstep(0.25, 1.6, top_px)) * 0.16;
        let seam = (1.0 - smoothstep(0.15, 1.35, u_px)) * 0.16;
        rgb = mix_rgb_linear(rgb, [255, 255, 255], top_rim);
        rgb = mix_rgb_linear(rgb, [10, 15, 28], seam);
    }
    rgb
}

/// Shades a normalized unit sphere pixel `(-1..1)` with glossy Studio PBR + ground bounce.
pub(crate) fn shade_sphere_studio(dx: f32, dy: f32, base: [u8; 3]) -> [u8; 3] {
    let nz = (1.0 - (dx * dx + dy * dy).min(1.0)).sqrt();
    let n = norm3([dx, dy, nz]);
    let mat = StudioMaterial {
        roughness: 0.17,
        specular: 0.72,
        ao: 0.96,
        normal_var: 0.01,
    };
    shade_studio_pbr(base, n, [0.0, 0.0, 1.0], mat)
}

/// Exact linear-space Porter-Duff straight-alpha `source-over` (eliminates dark alpha halos).
#[inline]
pub(crate) fn blend_straight_over(dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
    if src[3] == 0 {
        return dst;
    }
    if src[3] == 255 || dst[3] == 0 {
        return src;
    }
    let sa = src[3] as f32 / 255.0;
    let da = dst[3] as f32 / 255.0;
    let inv = 1.0 - sa;
    let out_a = (sa + da * inv).clamp(1e-5, 1.0);
    let mix_ch = |d: u8, s: u8| -> u8 {
        let lin = (srgb_to_linear(s) * sa + srgb_to_linear(d) * da * inv) / out_a;
        linear_to_srgb(lin)
    };
    [
        mix_ch(dst[0], src[0]),
        mix_ch(dst[1], src[1]),
        mix_ch(dst[2], src[2]),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[inline]
pub(crate) fn mix_rgb_linear(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let f = t.clamp(0.0, 1.0);
    if f <= 1e-4 {
        return a;
    }
    let mix = |u: u8, v: u8| -> u8 {
        let lu = srgb_to_linear(u);
        let lv = srgb_to_linear(v);
        linear_to_srgb(lu + (lv - lu) * f)
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

#[inline]
pub(crate) fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(crate) fn norm3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len <= 1e-6 {
        [0.0, 1.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}
