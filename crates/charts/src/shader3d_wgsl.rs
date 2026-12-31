//! Authoritative WGSL 4× MSAA PBR shader, 40-byte vertex layout, and 192-byte UBO packer for 3D charts.

use crate::chart3d_model::{Camera3d, Chart3dKind, Chart3dSpec};
use krui_ui_types::Size;

/// Vertex stride in bytes (`pos3 + normal3 + params4 = 40`).
pub const CHART_3D_VERTEX_STRIDE: u64 = 40;

/// Uniform buffer size in bytes (`mvp + cam_pos + style_flags + pass_flags + 5×cmap_stops = 192`).
pub const CHART_3D_UNIFORM_BYTES: u64 = 192;

/// Packed 40-byte vertex matching `VsIn` in [`CHART_3D_WGSL`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Chart3dGpuVertex {
    /// Plot-normalized coordinates (`x, z in [-0.5, 0.5]`, `y in [0, 0.85]`).
    pub pos: [f32; 3],
    /// Surface normal in plot space.
    pub normal: [f32; 3],
    /// `[u, v, scalar_t_or_alpha, mode_or_ao]`.
    pub params: [f32; 4],
}

/// Packed indexed GPU geometry buffers returned by convenience builder [`crate::build_chart3d_gpu_mesh`].
#[derive(Clone, Debug, Default)]
pub struct Chart3dGpuMesh {
    /// Interleaved vertices (`CHART_3D_VERTEX_STRIDE`) for opaque PBR geometry.
    pub opaque_verts: Vec<u8>,
    /// Triangle indices into `opaque_verts`.
    pub opaque_indices: Vec<u32>,
    /// Interleaved vertices (`CHART_3D_VERTEX_STRIDE`) for studio backdrop, glass walls, grid, and shadows.
    pub alpha_verts: Vec<u8>,
    /// Triangle indices into `alpha_verts`.
    pub alpha_indices: Vec<u32>,
}

/// Reinterprets a slice of packed [`Chart3dGpuVertex`] values as raw bytes for GPU upload.
#[must_use]
pub fn chart3d_vertices_as_bytes(verts: &[Chart3dGpuVertex]) -> &[u8] {
    bytemuck::cast_slice(verts)
}

/// Theme tone flag for 3D chart shader uniforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chart3dThemeTone {
    Light,
    Dark,
}

/// Render pass selector for 3D chart shader uniforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chart3dPassKind {
    Scene,
    Floor,
}

/// Packs 192-byte uniform buffer (`mvp`, `cam_pos`, `style_flags`, `pass_flags`, `cmap_stops`).
pub fn pack_chart3d_uniforms(
    camera: &Camera3d,
    size: Size,
    spec: &Chart3dSpec,
    tone: Chart3dThemeTone,
    pass: Chart3dPassKind,
) -> [u8; 192] {
    let mvp = camera.clip_matrix(size);
    let cp = camera.camera_world_pos();
    let cam_pos = [
        cp[0],
        cp[1],
        cp[2],
        if tone == Chart3dThemeTone::Dark {
            1.0
        } else {
            0.0
        },
    ];
    let style_flags = [
        if spec.kind == Chart3dKind::Surface && spec.contours.is_visible() {
            1.0
        } else {
            0.0
        },
        if spec.wireframe.is_visible() {
            1.0
        } else {
            0.0
        },
        if spec.kind == Chart3dKind::Bar3d {
            1.0
        } else {
            0.0
        },
        size.width.max(1.0) / size.height.max(1.0),
    ];
    let (stops, seg_count) = spec.color_map.linear_stops();
    let pass_flags = [
        if pass == Chart3dPassKind::Floor {
            1.0
        } else {
            0.0
        },
        seg_count,
        0.0,
        0.0,
    ];

    let mut out = [0_u8; 192];
    let mut offset = 0_usize;
    for slice in [
        &mvp[..],
        &cam_pos[..],
        &style_flags[..],
        &pass_flags[..],
        &stops[0][..],
        &stops[1][..],
        &stops[2][..],
        &stops[3][..],
        &stops[4][..],
    ] {
        for &val in slice {
            out[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
            offset += 4;
        }
    }
    out
}

/// Shared WGSL vertex + fragment shader implementing Linear PBR, UBO colormapping, and `fwidth` AA contours.
pub const CHART_3D_WGSL: &str = r#"
struct Chart3dUniforms {
    mvp: mat4x4<f32>,
    cam_pos: vec4<f32>,
    style_flags: vec4<f32>,
    pass_flags: vec4<f32>,
    cmap_stops: array<vec4<f32>, 5>,
};
@group(0) @binding(0) var<uniform> u: Chart3dUniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) params: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) params: vec4<f32>,
};

fn sample_cmap_lin(t_in: f32) -> vec3<f32> {
    let segs = max(u.pass_flags.y, 1.0);
    let scaled = clamp(t_in, 0.0, 1.0) * segs;
    let idx = min(i32(floor(scaled)), i32(segs) - 1);
    let f = clamp(scaled - f32(idx), 0.0, 1.0);
    var c0 = u.cmap_stops[0].rgb;
    var c1 = u.cmap_stops[1].rgb;
    if idx == 1 { c0 = u.cmap_stops[1].rgb; c1 = u.cmap_stops[2].rgb; }
    else if idx == 2 { c0 = u.cmap_stops[2].rgb; c1 = u.cmap_stops[3].rgb; }
    else if idx >= 3 { c0 = u.cmap_stops[3].rgb; c1 = u.cmap_stops[4].rgb; }
    return mix(c0, c1, f);
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    if u.pass_flags.x > 0.5 {
        let wp = vec3<f32>(in.pos.x, 0.002, in.pos.z);
        out.clip_pos = u.mvp * vec4<f32>(wp, 1.0);
        out.world_pos = wp;
        out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
        out.color = vec4<f32>(sample_cmap_lin(in.params.z), 0.38);
        out.params = vec4<f32>(in.params.xy, in.params.z, -3.0);
        return out;
    }
    out.world_pos = in.pos;
    out.world_normal = in.normal;
    out.params = in.params;
    out.clip_pos = select(u.mvp * vec4<f32>(in.pos, 1.0), vec4<f32>(in.pos.xy, 0.9999, 1.0), in.params.w <= -3.5);
    if in.params.w <= -1.5 {
        out.color = vec4<f32>(0.004, 0.007, 0.015, in.params.z);
    } else if in.params.w <= -0.97 {
        let wcol = select(vec3<f32>(0.063, 0.091, 0.138), vec3<f32>(0.296, 0.366, 0.479), u.cam_pos.w > 0.5);
        out.color = vec4<f32>(wcol, in.params.z);
    } else if in.params.w < 0.0 {
        out.color = vec4<f32>(0.22, 0.32, 0.46, 1.0);
        out.params = vec4<f32>(in.params.xy, in.params.z, -in.params.w);
    } else {
        out.color = vec4<f32>(sample_cmap_lin(in.params.z), 1.0);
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

fn studio_bg_color(world_xy: vec2<f32>) -> vec4<f32> {
    let d = (world_xy - vec2<f32>(-0.08, 0.09)) * vec2<f32>(u.style_flags.w, 1.0);
    let r = clamp(length(d) * 0.72, 0.0, 1.0);
    var inner_col = vec3<f32>(1.0, 1.0, 1.0);
    var outer_col = vec3<f32>(0.86, 0.90, 0.94);
    if u.cam_pos.w > 0.5 {
        inner_col = vec3<f32>(0.0085, 0.015, 0.042);
        outer_col = vec3<f32>(0.0030, 0.0048, 0.011);
    }
    return vec4<f32>(lin_to_srgb3(mix(inner_col, outer_col, r)), 1.0);
}

fn floor_contour_color(col: vec4<f32>, val_t: f32, fw_scalar: f32) -> vec4<f32> {
    let phase = fract(val_t * 12.0);
    let line_px = min(phase, 1.0 - phase) / fw_scalar;
    let ca = (1.0 - smoothstep(0.15, 1.35, line_px)) * 0.50;
    let fcol = mix(col.rgb, vec3<f32>(0.004, 0.008, 0.020), ca);
    return vec4<f32>(lin_to_srgb3(fcol), col.a);
}

fn pbr_lit_srgb(world_pos: vec3<f32>, world_normal: vec3<f32>, albedo: vec3<f32>, ao_in: f32) -> vec3<f32> {
    let view = normalize(u.cam_pos.xyz - world_pos);
    var n = normalize(world_normal);
    if dot(n, view) < 0.0 { n = -n; }
    let ao = clamp(ao_in, 0.4, 1.0);
    let key_dir = vec3<f32>(0.4609, 0.8016, 0.3808);
    let fill_dir = vec3<f32>(-0.7029, 0.3615, -0.6125);
    let rim_dir = vec3<f32>(-0.2494, 0.5486, -0.7980);
    let n_dot_k = dot(n, key_dir);
    let key = clamp((n_dot_k + 0.16) / 1.16, 0.0, 1.0) * 0.86 * ao;
    let fill = max(dot(n, fill_dir), 0.0) * 0.34 * ao;
    let sky_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    let hemi = vec3<f32>(0.15 + 0.14 * sky_t, 0.16 + 0.16 * sky_t, 0.19 + 0.18 * sky_t) * ao;
    let nv = clamp(dot(n, view), 0.001, 1.0);
    let fresnel = 0.04 + 0.96 * pow(1.0 - nv, 5.0);
    let nh = clamp(dot(n, normalize(key_dir + view)), 0.0, 1.0);
    let a2 = 0.085 * 0.085;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    let ggx = (a2 / max(3.14159265 * denom * denom, 1e-5)) * fresnel * 0.24 * max(n_dot_k, 0.0);
    let rim = fresnel * max(dot(n, rim_dir), 0.0) * 0.28;
    let spec_tint = vec3<f32>(1.0, 0.99, 0.97) * (ggx + rim) * 0.46;
    return lin_to_srgb3(aces_filmic((albedo * (hemi + vec3<f32>(key + fill)) + spec_tint) * 1.18));
}

fn overlay_contours_wire(srgb_in: vec3<f32>, params: vec4<f32>, fw_scalar: f32, fw_uv: vec2<f32>) -> vec3<f32> {
    var srgb = srgb_in;
    if u.style_flags.x > 0.5 {
        let scaled = params.z * 12.0;
        let idx = floor(scaled);
        let phase = fract(scaled);
        let line_px = min(phase, 1.0 - phase) / fw_scalar;
        var major = 0.0;
        if (phase < 0.5 && (i32(idx) % 4) == 0) || (phase >= 0.5 && (i32(idx + 1.0) % 4) == 0) { major = 1.0; }
        let hw = mix(0.55, 0.85, major);
        let ca = (1.0 - smoothstep(hw - 0.5, hw + 0.75, line_px)) * mix(0.46, 0.72, major);
        srgb = mix(srgb, vec3<f32>(0.04, 0.06, 0.11), ca);
    }
    if u.style_flags.y > 0.5 {
        let fuv = fract(params.xy);
        let d_uv = min(fuv, vec2<f32>(1.0) - fuv) / fw_uv;
        srgb = mix(srgb, vec3<f32>(0.93, 0.96, 1.0), (1.0 - smoothstep(0.0, 1.15, min(d_uv.x, d_uv.y))) * 0.36);
    }
    if u.style_flags.z > 0.5 {
        let u_px = min(params.x, 1.0 - params.x) / fw_uv.x;
        let v_px = min(params.y, 1.0 - params.y) / fw_uv.y;
        srgb = mix(srgb, vec3<f32>(1.0, 1.0, 1.0), (1.0 - smoothstep(0.25, 1.7, min(u_px, v_px))) * 0.14);
    }
    return srgb;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let fw_scalar = max(fwidth(in.params.z * 12.0), 0.015);
    let fw_uv = max(fwidth(in.params.xy), vec2<f32>(0.015, 0.015));
    if in.params.w <= -3.5 { return studio_bg_color(in.world_pos.xy); }
    if in.params.w <= -2.5 { return floor_contour_color(in.color, in.params.z, fw_scalar); }
    if in.params.w <= -1.5 {
        let r = length(in.params.xy * 2.0 - vec2<f32>(1.0));
        return vec4<f32>(lin_to_srgb3(in.color.rgb), in.color.a * (1.0 - smoothstep(0.12, 1.0, r)));
    }
    if in.params.w < 0.0 { return vec4<f32>(lin_to_srgb3(in.color.rgb), in.color.a); }
    let base_srgb = pbr_lit_srgb(in.world_pos, in.world_normal, in.color.rgb, in.params.w);
    return vec4<f32>(overlay_contours_wire(base_srgb, in.params, fw_scalar, fw_uv), 1.0);
}
"#;
