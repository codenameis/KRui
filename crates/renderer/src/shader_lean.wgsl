// Compact 64B lean core SDF shader for axis-aligned solid/bordered rounded boxes and glyphs.
// All color outputs are premultiplied RGBA (`BlendState::PREMULTIPLIED_ALPHA_BLENDING`).

@group(0) @binding(0)
var t_mask_atlas: texture_2d_array<f32>;
@group(0) @binding(1)
var t_color_atlas: texture_2d_array<f32>;
@group(0) @binding(2)
var s_linear: sampler;

struct FrameUniform {
    vp_and_inv: vec4<f32>,
    atlas_and_inv: vec4<f32>,
};

@group(1) @binding(0)
var<uniform> u_frame: FrameUniform;

const KIND_STYLED_BOX: u32 = 0u;
const KIND_MASK_GLYPH: u32 = 3u;
const KIND_COLOR_GLYPH: u32 = 4u;

struct LeanInstanceInput {
    @builtin(vertex_index) vertex_idx: u32,
    @location(0) box_rect: vec4<f32>,
    @location(1) clip_rect: vec4<f32>,
    @location(2) packed_colors: vec2<u32>,
    @location(3) packed_uv: vec2<u32>,
    @location(4) packed_radii: vec2<u32>,
    @location(5) border_opacity_flags: vec2<u32>,
};

struct LeanVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pos_and_local: vec4<f32>,
    @location(1) @interpolate(flat) half_size: vec2<f32>,
    @location(2) @interpolate(flat) clip_rect: vec4<f32>,
    @location(3) @interpolate(flat) color_a_pm: vec4<f32>,
    @location(4) @interpolate(flat) color_b_pm: vec4<f32>,
    @location(5) @interpolate(flat) uv_bounds: vec4<f32>,
    @location(6) @interpolate(flat) corner_radii: vec4<f32>,
    @location(7) @interpolate(flat) bw_opacity_gamma: vec4<f32>,
    @location(8) @interpolate(flat) kind_layer: vec2<u32>,
    @location(9) @interpolate(flat) inner_r_or_uv_clamp: vec4<f32>,
};

fn quad_corner(vid: u32) -> vec2<f32> {
    switch vid {
        case 0u: { return vec2<f32>(0.0, 0.0); }
        case 1u: { return vec2<f32>(1.0, 0.0); }
        case 2u: { return vec2<f32>(1.0, 1.0); }
        case 3u: { return vec2<f32>(0.0, 0.0); }
        case 4u: { return vec2<f32>(1.0, 1.0); }
        default: { return vec2<f32>(0.0, 1.0); }
    }
}

fn unpack_u16_pair(v: u32) -> vec2<f32> {
    return vec2<f32>(f32(v & 0xFFFFu), f32((v >> 16u) & 0xFFFFu));
}

@vertex
fn vs_lean(in: LeanInstanceInput) -> LeanVaryings {
    let kind = in.border_opacity_flags.y & 0xFFu;
    let layer = (in.border_opacity_flags.y >> 8u) & 0xFFFFu;
    let skip_gamma = (in.border_opacity_flags.y >> 24u) & 1u;
    let pad = select(1.0, 1.5, kind == KIND_STYLED_BOX);
    var bmin = clamp(floor(in.box_rect.xy - vec2<f32>(pad)), vec2<f32>(0.0), u_frame.vp_and_inv.xy);
    var bmax = clamp(ceil(in.box_rect.zw + vec2<f32>(pad)), vec2<f32>(0.0), u_frame.vp_and_inv.xy);
    if in.clip_rect.z >= in.clip_rect.x {
        bmin = max(bmin, floor(in.clip_rect.xy - vec2<f32>(1.0)));
        bmax = min(bmax, ceil(in.clip_rect.zw + vec2<f32>(1.0)));
        if bmin.x >= bmax.x || bmin.y >= bmax.y {
            bmax = bmin;
        }
    }
    let corner = quad_corner(in.vertex_idx);
    let screen_pos = mix(bmin, bmax, corner);
    let ndc = vec2<f32>(
        screen_pos.x * u_frame.vp_and_inv.z * 2.0 - 1.0,
        1.0 - screen_pos.y * u_frame.vp_and_inv.w * 2.0,
    );
    let center = 0.5 * (in.box_rect.xy + in.box_rect.zw);
    let half_size = 0.5 * (in.box_rect.zw - in.box_rect.xy);
    let local_p = screen_pos - center;

    let inv_atlas = select(u_frame.atlas_and_inv.z, u_frame.atlas_and_inv.w, kind == KIND_COLOR_GLYPH);
    let uv0 = unpack_u16_pair(in.packed_uv.x) * inv_atlas;
    let uv1 = unpack_u16_pair(in.packed_uv.y) * inv_atlas;

    let r01 = unpack_u16_pair(in.packed_radii.x) * (1.0 / 16.0);
    let r23 = unpack_u16_pair(in.packed_radii.y) * (1.0 / 16.0);
    let radii = vec4<f32>(r01, r23);
    let bw = f32(in.border_opacity_flags.x & 0xFFFFu) * (1.0 / 16.0);
    let opacity = f32((in.border_opacity_flags.x >> 16u) & 0xFFFFu) * (1.0 / 65535.0);
    let color_a = unpack4x8unorm(in.packed_colors.x);
    let color_b = unpack4x8unorm(in.packed_colors.y);
    let luma = clamp(dot(color_a.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
    let gamma_exp = mix(1.25, 0.60, luma);

    var inner_r_or_uv_clamp = vec4<f32>(0.0);
    if kind == KIND_STYLED_BOX {
        let inner_half = max(half_size - vec2<f32>(bw, bw), vec2<f32>(0.0));
        let iw = 2.0 * inner_half.x;
        let ih = 2.0 * inner_half.y;
        let ir0 = max(radii - vec4<f32>(bw), vec4<f32>(0.0));
        let inf = min(
            1.0,
            min(
                min(iw / max(ir0.x + ir0.y, 1e-4), iw / max(ir0.w + ir0.z, 1e-4)),
                min(ih / max(ir0.x + ir0.w, 1e-4), ih / max(ir0.y + ir0.z, 1e-4)),
            ),
        );
        inner_r_or_uv_clamp = ir0 * inf;
    } else {
        let half_tex = vec2<f32>(0.5 * inv_atlas, 0.5 * inv_atlas);
        let uv_mid = 0.5 * (uv0 + uv1);
        inner_r_or_uv_clamp = vec4<f32>(min(uv0 + half_tex, uv_mid), max(uv1 - half_tex, uv_mid));
    }

    var out: LeanVaryings;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.pos_and_local = vec4<f32>(screen_pos, local_p);
    out.half_size = half_size;
    out.clip_rect = in.clip_rect;
    out.color_a_pm = to_premul(color_a);
    out.color_b_pm = to_premul(color_b);
    out.uv_bounds = vec4<f32>(uv0, uv1);
    out.corner_radii = radii;
    out.bw_opacity_gamma = vec4<f32>(bw, opacity, gamma_exp, 0.0);
    out.kind_layer = vec2<u32>(kind, layer | (skip_gamma << 16u));
    out.inner_r_or_uv_clamp = inner_r_or_uv_clamp;
    return out;
}

fn sd_round_rect_4(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    var r_sel = radii.x;
    if p.x > 0.0 {
        if p.y > 0.0 {
            r_sel = radii.z;
        } else {
            r_sel = radii.y;
        }
    } else if p.y > 0.0 {
        r_sel = radii.w;
    }
    let r = clamp(r_sel, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r, r));
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn to_premul(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn eval_clip_coverage(screen_pos: vec2<f32>, clip_rect: vec4<f32>) -> f32 {
    if clip_rect.z < clip_rect.x {
        return 1.0;
    }
    let half_clip = 0.5 * (clip_rect.zw - clip_rect.xy);
    let clip_center = 0.5 * (clip_rect.xy + clip_rect.zw);
    let q = abs(screen_pos - clip_center) - half_clip;
    let d_clip = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
    return smoothstep(0.5, -0.5, d_clip);
}

fn srgb_to_linear_ch(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn pm_srgb_to_linear(pm: vec4<f32>) -> vec4<f32> {
    if pm.a <= 1e-5 {
        return vec4<f32>(0.0);
    }
    let srgb = clamp(pm.rgb / pm.a, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin = vec3<f32>(
        srgb_to_linear_ch(srgb.r),
        srgb_to_linear_ch(srgb.g),
        srgb_to_linear_ch(srgb.b),
    );
    return vec4<f32>(lin * pm.a, pm.a);
}

fn adjust_mask_glyph_cov(cov: f32, gamma_exp: f32) -> f32 {
    if cov <= 0.0 || cov >= 1.0 {
        return cov;
    }
    return pow(cov, gamma_exp);
}

fn eval_lean_fragment(in: LeanVaryings, apply_glyph_gamma: bool) -> vec4<f32> {
    let screen_pos = in.pos_and_local.xy;
    let local_p = in.pos_and_local.zw;
    let aa = 0.5;
    let opacity = in.bw_opacity_gamma.y;
    let clip_cov = eval_clip_coverage(screen_pos, in.clip_rect);
    if clip_cov <= 0.0 || opacity <= 0.0 {
        return vec4<f32>(0.0);
    }

    let kind = in.kind_layer.x;
    var pm = vec4<f32>(0.0);
    if kind == KIND_STYLED_BOX {
        let half_size = in.half_size;
        let bw = in.bw_opacity_gamma.x;
        let d_outer = sd_round_rect_4(local_p, half_size, in.corner_radii);
        let outer_cov = smoothstep(aa, -aa, d_outer);
        if outer_cov <= 0.0 {
            return vec4<f32>(0.0);
        }
        let fill_pm = in.color_a_pm;
        var box_pm = fill_pm;
        if bw > 0.0 && in.color_b_pm.a > 0.0 {
            let border_pm = in.color_b_pm;
            if bw >= min(half_size.x, half_size.y) {
                box_pm = border_pm;
            } else {
                let inner_half = half_size - vec2<f32>(bw, bw);
                let d_inner = sd_round_rect_4(local_p, inner_half, in.inner_r_or_uv_clamp);
                let inner_cov = smoothstep(aa, -aa, d_inner);
                let border_layer = border_pm * (1.0 - inner_cov);
                box_pm = border_layer + fill_pm * (1.0 - border_layer.a);
            }
        }
        pm = box_pm * outer_cov;
    } else if kind == KIND_MASK_GLYPH || kind == KIND_COLOR_GLYPH {
        let half_size = in.half_size;
        let q = abs(local_p) - half_size;
        let d_glyph = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
        let edge_cov = smoothstep(aa, -aa, d_glyph);
        if edge_cov > 0.0 {
            let t_uv = clamp(
                (local_p + half_size) / max(2.0 * half_size, vec2<f32>(1e-4, 1e-4)),
                vec2<f32>(0.0),
                vec2<f32>(1.0),
            );
            let guv = clamp(
                mix(in.uv_bounds.xy, in.uv_bounds.zw, t_uv),
                in.inner_r_or_uv_clamp.xy,
                in.inner_r_or_uv_clamp.zw,
            );
            let layer = i32(in.kind_layer.y & 0xFFFFu);
            let do_gamma = apply_glyph_gamma && ((in.kind_layer.y >> 16u) == 0u);
            if kind == KIND_MASK_GLYPH {
                let raw_cov = textureSampleLevel(t_mask_atlas, s_linear, guv, layer, 0.0).r;
                let cov = select(raw_cov, adjust_mask_glyph_cov(raw_cov, in.bw_opacity_gamma.z), do_gamma);
                pm = in.color_a_pm * (cov * edge_cov);
            } else {
                pm = textureSampleLevel(t_color_atlas, s_linear, guv, layer, 0.0) * edge_cov;
            }
        }
    }
    return pm * (clip_cov * opacity);
}

@fragment
fn fs_lean(in: LeanVaryings) -> @location(0) vec4<f32> {
    return eval_lean_fragment(in, true);
}

@fragment
fn fs_lean_srgb(in: LeanVaryings) -> @location(0) vec4<f32> {
    return pm_srgb_to_linear(eval_lean_fragment(in, false));
}
