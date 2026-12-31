//! 4× MSAA architectural PBR WGSL shader and 192-byte uniform packer for the 3D city viewer.

use crate::city_mesh::{CityCamera, CityCpuRenderOpts, CityLightingPreset, CityMesh, dot3, norm3};
use krui::{DecodedImage, Size};

/// Vertex stride in bytes (`pos3 + normal3 + params4 = 40`).
pub const CITY_3D_VERTEX_STRIDE: u64 = 40;

/// Uniform buffer size in bytes (`mvp(64) + 8×vec4(128) = 192`).
pub const CITY_3D_UNIFORM_BYTES: u64 = 192;

/// Uniform parameters packed for one city render frame.
#[derive(Clone, Copy, Debug)]
pub struct CityUniformInput {
    pub size: Size,
    pub lighting: CityLightingPreset,
    pub theme_idx: u8,
    pub is_dark: bool,
    pub wireframe: bool,
}

#[derive(Clone, Copy)]
struct LightingColors {
    sun_dir: [f32; 4],
    sky_top: [f32; 3],
    sky_horizon: [f32; 3],
    ground_tint: [f32; 3],
    ambient_scale: f32,
    sun_color: [f32; 3],
}

/// Returns linear-light sky/sun/ground colors synced to lighting preset, main theme, and dark mode.
fn resolve_city_lighting(
    lighting: CityLightingPreset,
    theme_idx: u8,
    is_dark: bool,
) -> (LightingColors, [f32; 3]) {
    let accent = match (theme_idx, is_dark) {
        (1, true) => [0.126, 0.133, 0.875],  // Tailwind indigo-500 linear
        (1, false) => [0.078, 0.061, 0.784], // Tailwind indigo-600 linear
        (2, _) => [0.205, 0.651, 0.974],     // Liquid Glass cyan sky linear
        (_, true) => [0.631, 0.503, 1.0],    // M3 primary dark linear
        (_, false) => [0.136, 0.080, 0.371], // M3 primary light linear
    };
    let effective = match lighting {
        CityLightingPreset::ThemeSync => {
            if is_dark || theme_idx == 2 {
                CityLightingPreset::Night
            } else {
                CityLightingPreset::Daylight
            }
        }
        other => other,
    };
    let colors = match effective {
        CityLightingPreset::Sunset => LightingColors {
            sun_dir: normalize4([0.65, 0.28, 0.55], 2.15),
            sky_top: [0.065, 0.085, 0.24],
            sky_horizon: [0.85, 0.34, 0.18],
            ground_tint: [0.14, 0.10, 0.09],
            ambient_scale: 0.72,
            sun_color: [1.0, 0.68, 0.42],
        },
        CityLightingPreset::Night => {
            let top: [f32; 3] = if theme_idx == 2 {
                [0.004, 0.011, 0.036]
            } else if theme_idx == 1 {
                [0.004, 0.004, 0.009]
            } else {
                [0.009, 0.007, 0.017]
            };
            let horizon = [
                (top[0] + accent[0] * 0.06).min(0.18),
                (top[1] + accent[1] * 0.06).min(0.18),
                (top[2] + accent[2] * 0.09).min(0.24),
            ];
            LightingColors {
                sun_dir: normalize4([-0.38, 0.72, 0.58], 1.15),
                sky_top: top,
                sky_horizon: horizon,
                ground_tint: [0.025, 0.030, 0.048],
                ambient_scale: 0.58,
                sun_color: [0.76, 0.86, 1.0],
            }
        }
        CityLightingPreset::Daylight | CityLightingPreset::ThemeSync => {
            let (top, horizon) = match theme_idx {
                1 => ([0.26, 0.46, 0.78], [0.84, 0.88, 0.94]),
                2 => ([0.14, 0.36, 0.68], [0.68, 0.84, 0.95]),
                _ => ([0.34, 0.44, 0.76], [0.90, 0.86, 0.94]),
            };
            LightingColors {
                sun_dir: normalize4([0.48, 0.78, 0.40], 1.65),
                sky_top: top,
                sky_horizon: horizon,
                ground_tint: [0.36, 0.38, 0.42],
                ambient_scale: 0.88,
                sun_color: [1.0, 0.97, 0.92],
            }
        }
    };
    (colors, accent)
}

fn normalize4(v: [f32; 3], w: f32) -> [f32; 4] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len, w]
}

/// Packs the 192-byte uniform buffer consumed by [`CITY_3D_WGSL`].
#[must_use]
pub fn pack_city3d_uniforms(camera: &CityCamera, input: CityUniformInput) -> [u8; 192] {
    let mvp = camera.clip_matrix(input.size);
    let cp = camera.camera_world_pos();
    let (lit, accent) = resolve_city_lighting(input.lighting, input.theme_idx, input.is_dark);
    let aspect = input.size.width.max(1.0) / input.size.height.max(1.0);
    let cam_pos = [cp[0], cp[1], cp[2], if input.is_dark { 1.0 } else { 0.0 }];
    let sky_top = [
        lit.sky_top[0],
        lit.sky_top[1],
        lit.sky_top[2],
        if input.wireframe { 1.0 } else { 0.0 },
    ];
    let sky_horizon = [
        lit.sky_horizon[0],
        lit.sky_horizon[1],
        lit.sky_horizon[2],
        aspect,
    ];
    let ground_tint = [
        lit.ground_tint[0],
        lit.ground_tint[1],
        lit.ground_tint[2],
        lit.ambient_scale,
    ];
    let sun_color = [lit.sun_color[0], lit.sun_color[1], lit.sun_color[2], 0.0];
    let accent_tint = [accent[0], accent[1], accent[2], 0.0];
    let pad = [0.0_f32; 4];

    let mut out = [0_u8; 192];
    let mut offset = 0_usize;
    for slice in [
        &mvp[..],
        &cam_pos[..],
        &lit.sun_dir[..],
        &sky_top[..],
        &sky_horizon[..],
        &ground_tint[..],
        &sun_color[..],
        &accent_tint[..],
        &pad[..],
    ] {
        for &val in slice {
            out[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
            offset += 4;
        }
    }
    out
}

/// CPU Z-buffered software rasterizer used for headless verification and TinySkia fallback.
#[must_use]
pub fn rasterize_city_cpu(
    mesh: &CityMesh,
    camera: &CityCamera,
    size: Size,
    opts: CityCpuRenderOpts,
) -> Option<DecodedImage> {
    let w = size.width.round().clamp(16.0, 512.0) as usize;
    let h = size.height.round().clamp(16.0, 320.0) as usize;
    let (lit, _accent) = resolve_city_lighting(opts.lighting, opts.theme_idx, opts.is_dark);
    let mut rgba = vec![0_u8; w * h * 4];
    for y in 0..h {
        let t = (1.0 - y as f32 / h.max(1) as f32)
            .clamp(0.0, 1.0)
            .powf(0.72);
        let r = lin_to_srgb_u8(lit.sky_horizon[0] + (lit.sky_top[0] - lit.sky_horizon[0]) * t);
        let g = lin_to_srgb_u8(lit.sky_horizon[1] + (lit.sky_top[1] - lit.sky_horizon[1]) * t);
        let b = lin_to_srgb_u8(lit.sky_horizon[2] + (lit.sky_top[2] - lit.sky_horizon[2]) * t);
        for x in 0..w {
            let i = (y * w + x) * 4;
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = 255;
        }
    }
    let mut zbuf = vec![1.0_f32; w * h];
    let mvp = camera.clip_matrix(Size::new(w as f32, h as f32));
    let sun = norm3([lit.sun_dir[0], lit.sun_dir[1], lit.sun_dir[2]]);
    let vbytes = &mesh.vertex_bytes;
    for tri in mesh.indices.as_chunks::<3>().0 {
        let (Some(v0), Some(v1), Some(v2)) = (
            read_cpu_vert(vbytes, tri[0] as usize),
            read_cpu_vert(vbytes, tri[1] as usize),
            read_cpu_vert(vbytes, tri[2] as usize),
        ) else {
            continue;
        };
        let (Some(p0), Some(p1), Some(p2)) = (
            project_clip(mvp, v0.0, w as f32, h as f32),
            project_clip(mvp, v1.0, w as f32, h as f32),
            project_clip(mvp, v2.0, w as f32, h as f32),
        ) else {
            continue;
        };
        let n = norm3([
            v0.1[0] + v1.1[0] + v2.1[0],
            v0.1[1] + v1.1[1] + v2.1[1],
            v0.1[2] + v1.1[2] + v2.1[2],
        ]);
        let ndl = dot3(n, sun).abs();
        let shade = lit.ambient_scale * 0.48 + ndl * lit.sun_dir[3] * 0.62;
        let col = [
            lin_to_srgb_u8(v0.2[0] * shade * lit.sun_color[0]),
            lin_to_srgb_u8(v0.2[1] * shade * lit.sun_color[1]),
            lin_to_srgb_u8(v0.2[2] * shade * lit.sun_color[2]),
        ];
        rasterize_tri_z(
            &mut rgba,
            &mut zbuf,
            (w, h),
            [p0, p1, p2],
            col,
            opts.wireframe,
        );
    }
    DecodedImage::from_rgba8(w as u32, h as u32, rgba).ok()
}

fn read_cpu_vert(bytes: &[u8], idx: usize) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
    let off = idx.checked_mul(40)?;
    let s = bytes.get(off..off + 36)?;
    let f = |o: usize| f32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]);
    Some((
        [f(0), f(4), f(8)],
        [f(12), f(16), f(20)],
        [f(24), f(28), f(32)],
    ))
}

fn project_clip(mvp: [f32; 16], p: [f32; 3], w: f32, h: f32) -> Option<[f32; 3]> {
    let cx = mvp[0] * p[0] + mvp[4] * p[1] + mvp[8] * p[2] + mvp[12];
    let cy = mvp[1] * p[0] + mvp[5] * p[1] + mvp[9] * p[2] + mvp[13];
    let cz = mvp[2] * p[0] + mvp[6] * p[1] + mvp[10] * p[2] + mvp[14];
    let cw = mvp[3] * p[0] + mvp[7] * p[1] + mvp[11] * p[2] + mvp[15];
    if cw <= 0.01 || !cw.is_finite() {
        return None;
    }
    let ndc_x = cx / cw;
    let ndc_y = cy / cw;
    let ndc_z = cz / cw;
    if !(0.0..=1.0).contains(&ndc_z) {
        return None;
    }
    Some([(ndc_x * 0.5 + 0.5) * w, (0.5 - ndc_y * 0.5) * h, ndc_z])
}

fn rasterize_tri_z(
    rgba: &mut [u8],
    zbuf: &mut [f32],
    (w, h): (usize, usize),
    [a, b, c]: [[f32; 3]; 3],
    rgb: [u8; 3],
    wireframe: bool,
) {
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 0.05 || !area.is_finite() {
        return;
    }
    let inv_area = 1.0 / area;
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
    let max_x = a[0]
        .max(b[0])
        .max(c[0])
        .ceil()
        .min((w.saturating_sub(1)) as f32) as usize;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
    let max_y = a[1]
        .max(b[1])
        .max(c[1])
        .ceil()
        .min((h.saturating_sub(1)) as f32) as usize;
    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv_area;
            let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -0.001 || w1 < -0.001 || w2 < -0.001 {
                continue;
            }
            if wireframe && w0 > 0.06 && w1 > 0.06 && w2 > 0.06 {
                continue;
            }
            let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
            let idx = y * w + x;
            if z < zbuf[idx] {
                zbuf[idx] = z;
                let p = idx * 4;
                rgba[p] = rgb[0];
                rgba[p + 1] = rgb[1];
                rgba[p + 2] = rgb[2];
                rgba[p + 3] = 255;
            }
        }
    }
}

fn lin_to_srgb_u8(x: f32) -> u8 {
    let c = x.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Shared WGSL architectural PBR shader supporting fullscreen sky, ground grid, and wireframe.
pub const CITY_3D_WGSL: &str = r#"
struct CityUniforms {
    mvp: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    sky_top: vec4<f32>,
    sky_horizon: vec4<f32>,
    ground_tint: vec4<f32>,
    sun_color: vec4<f32>,
    accent_tint: vec4<f32>,
    pad: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: CityUniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) params: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) params: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.world_pos = in.pos;
    out.world_normal = in.normal;
    out.params = in.params;
    if in.params.w <= -3.5 {
        out.clip_pos = vec4<f32>(in.pos.xy, 0.9999, 1.0);
    } else {
        out.clip_pos = u.mvp * vec4<f32>(in.pos, 1.0);
    }
    return out;
}

fn lin_to_srgb_ch(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    if c <= 0.0031308 { return c * 12.92; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn lin_to_srgb3(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(lin_to_srgb_ch(rgb.r), lin_to_srgb_ch(rgb.g), lin_to_srgb_ch(rgb.b));
}

fn aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let num = x * (2.51 * x + vec3<f32>(0.03));
    let den = x * (2.43 * x + vec3<f32>(0.59)) + vec3<f32>(0.14);
    return clamp(num / max(den, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if in.params.w <= -3.5 {
        let t = clamp(in.world_pos.y * 0.5 + 0.5, 0.0, 1.0);
        let grad = mix(u.sky_horizon.rgb, u.sky_top.rgb, pow(t, 0.72));
        return vec4<f32>(lin_to_srgb3(grad), 1.0);
    }
    if in.params.w <= -0.5 {
        let r = length(in.world_pos.xz);
        let fade = 1.0 - smoothstep(0.68, 1.15, r);
        let g = abs(fract(in.world_pos.xz * 4.0 - vec2<f32>(0.5)) - vec2<f32>(0.5));
        let fw = max(fwidth(in.world_pos.xz * 4.0), vec2<f32>(0.015, 0.015));
        let line = 1.0 - smoothstep(0.0, 1.25, min(g.x / fw.x, g.y / fw.y));
        let base = mix(u.ground_tint.rgb, u.accent_tint.rgb, line * 0.28);
        return vec4<f32>(lin_to_srgb3(base), fade * 0.85);
    }

    let albedo = in.params.rgb;
    let rough = clamp(in.params.w, 0.12, 1.0);
    var n = normalize(in.world_normal);
    let view = normalize(u.cam_pos.xyz - in.world_pos);
    if dot(n, view) < 0.0 { n = -n; }

    let l_dir = normalize(u.sun_dir.xyz);
    let n_dot_l = max(dot(n, l_dir), 0.0);
    let wrap = clamp((dot(n, l_dir) + 0.22) / 1.22, 0.0, 1.0);
    let key = u.sun_color.rgb * wrap * u.sun_dir.w * 0.65;

    let sky_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    let hemi = mix(u.ground_tint.rgb, u.sky_horizon.rgb, sky_t) * u.ground_tint.w;

    let nv = clamp(dot(n, view), 0.001, 1.0);
    let fresnel = 0.03 + 0.97 * pow(1.0 - nv, 5.0);
    let h = normalize(l_dir + view);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let a2 = rough * rough * rough * rough;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    let ggx = (a2 / max(3.14159265 * denom * denom, 1e-5)) * fresnel * n_dot_l * 0.35;
    let rim = u.accent_tint.rgb * fresnel * 0.14;

    var lit = aces_filmic((albedo * (hemi + key) + u.sun_color.rgb * ggx + rim) * 1.08);
    if u.sky_top.w > 0.5 {
        let cell = abs(fract(in.world_pos * 12.0 - vec3<f32>(0.5)) - vec3<f32>(0.5));
        let fw = max(fwidth(in.world_pos * 12.0), vec3<f32>(0.02));
        let edge = 1.0 - smoothstep(0.0, 1.1, min(min(cell.x / fw.x, cell.y / fw.y), cell.z / fw.z));
        lit = mix(lit, u.accent_tint.rgb * 1.4, edge * 0.65);
    }
    return vec4<f32>(lin_to_srgb3(lit), 1.0);
}
"#;
