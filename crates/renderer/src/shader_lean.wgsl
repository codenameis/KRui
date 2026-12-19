// Lean core SDF shader for solid/bordered rounded boxes and glyphs.
// All color outputs are premultiplied RGBA (`BlendState::PREMULTIPLIED_ALPHA_BLENDING`).

@group(0) @binding(0)
var t_mask_atlas: texture_2d_array<f32>;
@group(0) @binding(1)
var t_color_atlas: texture_2d_array<f32>;
@group(0) @binding(2)
var s_linear: sampler;

const KIND_STYLED_BOX: u32 = 0u;
const KIND_MASK_GLYPH: u32 = 3u;
const KIND_COLOR_GLYPH: u32 = 4u;

struct LeanInstanceInput {
    @builtin(vertex_index) vertex_idx: u32,
    @location(0) screen_bounds: vec4<f32>,
    @location(1) center_and_vp: vec4<f32>,
    @location(2) inv_linear: vec4<f32>,
    @location(3) box_geom: vec4<f32>,
    @location(4) clip_geom: vec4<f32>,
    @location(5) color_a: vec4<f32>,
    @location(6) color_b: vec4<f32>,
    @location(9) uv_rect: vec4<f32>,
    @location(11) extra_params: vec4<f32>,
    @location(12) flags: vec4<u32>,
    @location(13) corner_radii: vec4<f32>,
    @location(14) clip_radii: vec4<f32>,
};

struct LeanVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pos_and_local: vec4<f32>,
    @location(1) scale_and_opacity: vec2<f32>,
    @location(2) box_geom: vec4<f32>,
    @location(3) clip_geom: vec4<f32>,
    @location(4) color_a: vec4<f32>,
    @location(5) color_b: vec4<f32>,
    @location(6) uv_bounds: vec4<f32>,
    @location(7) @interpolate(flat) flags: vec4<u32>,
    @location(8) corner_radii: vec4<f32>,
    @location(9) clip_radii: vec4<f32>,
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

@vertex
fn vs_lean(in: LeanInstanceInput) -> LeanVaryings {
    let corner = quad_corner(in.vertex_idx);
    let screen_pos = mix(in.screen_bounds.xy, in.screen_bounds.zw, corner);
    let ndc = vec2<f32>(
        screen_pos.x * in.center_and_vp.z * 2.0 - 1.0,
        1.0 - screen_pos.y * in.center_and_vp.w * 2.0,
    );
    let d_screen = screen_pos - in.center_and_vp.xy;
    let local_p = vec2<f32>(
        in.inv_linear.x * d_screen.x + in.inv_linear.z * d_screen.y,
        in.inv_linear.y * d_screen.x + in.inv_linear.w * d_screen.y,
    );
    let px_scale = 0.5 * (
        length(vec2<f32>(in.inv_linear.x, in.inv_linear.y)) +
        length(vec2<f32>(in.inv_linear.z, in.inv_linear.w))
    );

    var out: LeanVaryings;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.pos_and_local = vec4<f32>(screen_pos, local_p);
    out.scale_and_opacity = vec2<f32>(max(px_scale, 1e-4), in.extra_params.x);
    out.box_geom = in.box_geom;
    out.clip_geom = in.clip_geom;
    out.color_a = in.color_a;
    out.color_b = in.color_b;
    out.uv_bounds = in.uv_rect;
    out.flags = in.flags;
    out.corner_radii = in.corner_radii;
    out.clip_radii = in.clip_radii;
    return out;
}

fn sd_round_rect_4(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let w = max(2.0 * half_size.x, 0.0);
    let h = max(2.0 * half_size.y, 0.0);
    let r0 = max(radii, vec4<f32>(0.0));
    let f = min(
        1.0,
        min(
            min(w / max(r0.x + r0.y, 1e-4), w / max(r0.w + r0.z, 1e-4)),
            min(h / max(r0.x + r0.w, 1e-4), h / max(r0.y + r0.z, 1e-4)),
        ),
    );
    let nr = r0 * f;
    var r_sel = nr.x;
    if p.x > 0.0 {
        if p.y > 0.0 {
            r_sel = nr.z;
        } else {
            r_sel = nr.y;
        }
    } else if p.y > 0.0 {
        r_sel = nr.w;
    }
    let r = clamp(r_sel, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r, r));
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn to_premul(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn eval_clip_coverage(screen_pos: vec2<f32>, clip_geom: vec4<f32>, clip_radii: vec4<f32>) -> f32 {
    if clip_geom.z < 0.0 {
        return 1.0;
    }
    let d_clip = sd_round_rect_4(screen_pos - clip_geom.xy, clip_geom.zw, clip_radii);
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

fn eval_lean_fragment(in: LeanVaryings) -> vec4<f32> {
    let screen_pos = in.pos_and_local.xy;
    let local_p = in.pos_and_local.zw;
    let aa = 0.5 * in.scale_and_opacity.x;
    let opacity = in.scale_and_opacity.y;
    let clip_cov = eval_clip_coverage(screen_pos, in.clip_geom, in.clip_radii);
    if clip_cov <= 0.0 || opacity <= 0.0 {
        return vec4<f32>(0.0);
    }

    let kind = in.flags.x;
    var pm = vec4<f32>(0.0);
    if kind == KIND_STYLED_BOX {
        let half_size = in.box_geom.xy;
        let bw = in.box_geom.w;
        let d_outer = sd_round_rect_4(local_p, half_size, in.corner_radii);
        let outer_cov = smoothstep(aa, -aa, d_outer);
        if outer_cov <= 0.0 {
            return vec4<f32>(0.0);
        }
        let fill_pm = to_premul(in.color_a);
        var box_pm = fill_pm;
        if bw > 0.0 && in.color_b.a > 0.0 {
            let border_pm = to_premul(in.color_b);
            if bw >= min(half_size.x, half_size.y) {
                box_pm = border_pm;
            } else {
                let inner_half = half_size - vec2<f32>(bw, bw);
                let inner_r = max(in.corner_radii - vec4<f32>(bw), vec4<f32>(0.0));
                let d_inner = sd_round_rect_4(local_p, inner_half, inner_r);
                let inner_cov = smoothstep(aa, -aa, d_inner);
                box_pm = mix(border_pm, fill_pm, inner_cov);
            }
        }
        pm = box_pm * outer_cov;
    } else if kind == KIND_MASK_GLYPH || kind == KIND_COLOR_GLYPH {
        let half_size = in.box_geom.xy;
        let d_glyph = sd_round_rect_4(local_p, half_size, vec4<f32>(0.0));
        let edge_cov = smoothstep(aa, -aa, d_glyph);
        if edge_cov > 0.0 {
            let t_uv = clamp(
                (local_p + half_size) / max(2.0 * half_size, vec2<f32>(1e-4, 1e-4)),
                vec2<f32>(0.0),
                vec2<f32>(1.0),
            );
            let half_tex = vec2<f32>(0.5 / 1024.0, 0.5 / 1024.0);
            let uv_mid = 0.5 * (in.uv_bounds.xy + in.uv_bounds.zw);
            let uv_min = min(in.uv_bounds.xy + half_tex, uv_mid);
            let uv_max = max(in.uv_bounds.zw - half_tex, uv_mid);
            let guv = clamp(mix(in.uv_bounds.xy, in.uv_bounds.zw, t_uv), uv_min, uv_max);
            let layer = i32(in.flags.y);
            if kind == KIND_MASK_GLYPH {
                let cov = textureSampleLevel(t_mask_atlas, s_linear, guv, layer, 0.0).r;
                pm = to_premul(in.color_a) * (cov * edge_cov);
            } else {
                pm = textureSampleLevel(t_color_atlas, s_linear, guv, layer, 0.0) * edge_cov;
            }
        }
    }
    return pm * (clip_cov * opacity);
}

@fragment
fn fs_lean(in: LeanVaryings) -> @location(0) vec4<f32> {
    return eval_lean_fragment(in);
}

@fragment
fn fs_lean_srgb(in: LeanVaryings) -> @location(0) vec4<f32> {
    return pm_srgb_to_linear(eval_lean_fragment(in));
}
