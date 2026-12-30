//! Multiscale separable box-blur, fixed-point bilinear upsampling, and CPU `backdrop-filter: blur()` compositing.

use super::tiny_skia_prim::{
    SkiaBoxEffectCtx, project_aabb, row_linear_inner_skip, sd_round_rect_prenorm, smoothstep,
};
use krui_style::Affine2;

struct BlurBounds {
    inv: Affine2,
    px_scale: f32,
    aabb: (i32, i32, i32, i32),
}

fn compute_blur_bounds(ctx: &SkiaBoxEffectCtx<'_>, pw: i32, ph: i32) -> Option<BlurBounds> {
    let inv = ctx.scaled_transform.inverse()?;
    let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
    let (lcx, lcy) = (ctx.rect.x + hw, ctx.rect.y + hh);
    let px_scale = 0.5 * (inv.a.hypot(inv.b) + inv.c.hypot(inv.d)).max(1e-4);
    let aabb = project_aabb(
        ctx.scaled_transform,
        (lcx, lcy),
        (hw + 2.0 * px_scale, hh + 2.0 * px_scale),
        (pw, ph),
    )?;
    Some(BlurBounds {
        inv,
        px_scale,
        aabb,
    })
}

pub(super) fn render_backdrop_blur_skia(
    pixmap: &mut tiny_skia::Pixmap,
    ctx: &SkiaBoxEffectCtx<'_>,
    blur_px: f32,
    scale: f32,
) {
    if !blur_px.is_finite() {
        return;
    }
    let radius = ((blur_px.clamp(0.0, 64.0) * scale * 0.5).round() as i32).clamp(1, 48);
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let Some(BlurBounds {
        inv,
        px_scale,
        aabb: (x0, y0, x1, y1),
    }) = compute_blur_bounds(ctx, pw, ph)
    else {
        return;
    };
    let halo = radius * 2;
    let (sx0, sy0) = ((x0 - halo).max(0), (y0 - halo).max(0));
    let (sx1, sy1) = ((x1 + halo).min(pw), (y1 + halo).min(ph));
    let (sw, sh) = ((sx1 - sx0) as usize, (sy1 - sy0) as usize);
    let origin = (sx0 as usize, sy0 as usize);
    if sw == 0 || sh == 0 || is_sub_pixmap_uniform(pixmap.data(), pw as usize, origin, (sw, sh)) {
        return;
    }
    let ds = if radius >= 4 && sw >= 16 && sh >= 16 {
        4
    } else {
        1
    };
    let (bw, bh, blurred) = blur_sub_pixmap_multiscale(
        pixmap.data(),
        pw as usize,
        origin,
        (sw, sh),
        radius as usize,
        ds,
    );
    blend_blurred_backdrop_aabb(
        pixmap,
        ctx,
        BlurredSubPixmap {
            data: &blurred,
            origin: (sx0, sy0),
            width: bw,
            height: bh,
            ds,
        },
        inv,
        (x0, y0, x1, y1),
        0.5 * px_scale,
    );
}

fn is_sub_pixmap_uniform(
    src: &[u8],
    full_w: usize,
    (sx0, sy0): (usize, usize),
    (sw, sh): (usize, usize),
) -> bool {
    let first_off = (sy0 * full_w + sx0) * 4;
    let first = [
        src[first_off],
        src[first_off + 1],
        src[first_off + 2],
        src[first_off + 3],
    ];
    let first_u32 = u32::from_ne_bytes(first);
    let row_bytes = sw * 4;
    let mut pattern = [0_u8; 64];
    for chunk in pattern.as_chunks_mut::<4>().0 {
        chunk.copy_from_slice(&first_u32.to_ne_bytes());
    }
    for row in 0..sh {
        let s_off = ((sy0 + row) * full_w + sx0) * 4;
        let slice = &src[s_off..s_off + row_bytes];
        let mut idx = 0;
        while idx + 64 <= row_bytes {
            if slice[idx..idx + 64] != pattern {
                return false;
            }
            idx += 64;
        }
        while idx < row_bytes {
            if slice[idx..idx + 4] != first {
                return false;
            }
            idx += 4;
        }
    }
    true
}

#[derive(Clone, Copy)]
struct BlurredSubPixmap<'a> {
    data: &'a [u8],
    origin: (i32, i32),
    width: usize,
    height: usize,
    ds: usize,
}

fn blend_blurred_backdrop_aabb(
    pixmap: &mut tiny_skia::Pixmap,
    ctx: &SkiaBoxEffectCtx<'_>,
    sub_pix: BlurredSubPixmap<'_>,
    inv: Affine2,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    aa: f32,
) {
    let BlurredSubPixmap {
        data: sub,
        origin: (sx0, sy0),
        width: bw,
        height: bh,
        ds,
    } = sub_pix;
    let pw = pixmap.width() as i32;
    let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
    let (lcx, lcy) = (ctx.rect.x + hw, ctx.rect.y + hh);
    let box_nr = crate::radii::normalize_radii_4(2.0 * hw, 2.0 * hh, ctx.corner_radii);
    let max_r = box_nr.into_iter().fold(0.0_f32, f32::max);
    let (ihw, ihh) = (hw - max_r - aa * 2.0 - 1.0, hh - max_r - aa * 2.0 - 1.0);
    let mask_bytes = ctx.mask.map(|m| m.data());
    let op = ctx.opacity.clamp(0.0, 1.0);
    let pixels = pixmap.data_mut();
    for py in y0..y1 {
        let inner = mask_bytes
            .is_none()
            .then(|| row_linear_inner_skip(inv, py, (lcx, lcy), (ihw, ihh), (x0, x1)))
            .flatten();
        match inner {
            Some((ix0, ix1)) => {
                blend_blur_edge_span(
                    pixels,
                    (pw, py, sx0, sy0),
                    (x0, ix0),
                    (sub, bw, bh, ds),
                    BlurEdgeSpanSpec {
                        inv,
                        box_bounds: (lcx, lcy, hw, hh),
                        box_nr,
                        aa,
                        op,
                        mask_bytes: None,
                    },
                );
                blend_blur_inner_span(
                    pixels,
                    (pw, py, sx0, sy0),
                    (ix0, ix1),
                    (sub, bw, bh, ds),
                    op,
                );
                blend_blur_edge_span(
                    pixels,
                    (pw, py, sx0, sy0),
                    (ix1, x1),
                    (sub, bw, bh, ds),
                    BlurEdgeSpanSpec {
                        inv,
                        box_bounds: (lcx, lcy, hw, hh),
                        box_nr,
                        aa,
                        op,
                        mask_bytes: None,
                    },
                );
            }
            None => blend_blur_edge_span(
                pixels,
                (pw, py, sx0, sy0),
                (x0, x1),
                (sub, bw, bh, ds),
                BlurEdgeSpanSpec {
                    inv,
                    box_bounds: (lcx, lcy, hw, hh),
                    box_nr,
                    aa,
                    op,
                    mask_bytes,
                },
            ),
        }
    }
}

struct BlurEdgeSpanSpec<'a> {
    inv: Affine2,
    box_bounds: (f32, f32, f32, f32),
    box_nr: [f32; 4],
    aa: f32,
    op: f32,
    mask_bytes: Option<&'a [u8]>,
}

fn blend_blur_edge_span(
    pixels: &mut [u8],
    (pw, py, sx0, sy0): (i32, i32, i32, i32),
    (span_x0, span_x1): (i32, i32),
    (sub, bw, bh, ds): (&[u8], usize, usize, usize),
    spec: BlurEdgeSpanSpec<'_>,
) {
    let BlurEdgeSpanSpec {
        inv,
        box_bounds: (lcx, lcy, hw, hh),
        box_nr,
        aa,
        op,
        mask_bytes,
    } = spec;
    if span_x0 >= span_x1 {
        return;
    }
    let (mut ux, mut uy) = inv.transform_point(span_x0 as f32 + 0.5, py as f32 + 0.5);
    let ly_idx = (py - sy0) as usize;
    let row_off = py * pw;
    for px in span_x0..span_x1 {
        let p_idx = (row_off + px) as usize;
        let clip_cov = mask_bytes.map_or(1.0, |m| m[p_idx] as f32 / 255.0);
        if clip_cov > 0.0 {
            let d_box = sd_round_rect_prenorm(ux - lcx, uy - lcy, hw, hh, box_nr);
            let w = smoothstep(aa, -aa, d_box) * clip_cov * op;
            if w > (0.5 / 255.0) {
                let src_pm = sample_blurred_bilinear(sub, bw, bh, ds, (px - sx0) as usize, ly_idx);
                blend_premul_src_over(&mut pixels[p_idx * 4..p_idx * 4 + 4], &src_pm, w);
            }
        }
        ux += inv.a;
        uy += inv.b;
    }
}

fn blend_blur_inner_span(
    pixels: &mut [u8],
    (pw, py, sx0, sy0): (i32, i32, i32, i32),
    (span_x0, span_x1): (i32, i32),
    (sub, bw, bh, ds): (&[u8], usize, usize, usize),
    op: f32,
) {
    if span_x0 >= span_x1 {
        return;
    }
    let ly_idx = (py - sy0) as usize;
    let row_off = py * pw;
    for px in span_x0..span_x1 {
        let p_idx = (row_off + px) as usize;
        let src_pm = sample_blurred_bilinear(sub, bw, bh, ds, (px - sx0) as usize, ly_idx);
        let d = p_idx * 4;
        if op >= 0.999 && src_pm[3] == 255 {
            pixels[d..d + 4].copy_from_slice(&src_pm);
        } else {
            blend_premul_src_over(&mut pixels[d..d + 4], &src_pm, op);
        }
    }
}

#[inline]
fn blend_premul_src_over(dst: &mut [u8], src_pm: &[u8], weight: f32) {
    let w = weight.clamp(0.0, 1.0);
    let sa = (src_pm[3] as f32 / 255.0) * w;
    let inv = 1.0 - sa;
    dst[0] = ((src_pm[0] as f32 * w + dst[0] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[1] = ((src_pm[1] as f32 * w + dst[1] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[2] = ((src_pm[2] as f32 * w + dst[2] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[3] = ((src_pm[3] as f32 * w + dst[3] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
}

mod kernel;
pub(super) use self::kernel::{blur_sub_pixmap_multiscale, sample_blurred_bilinear};
