//! CSS `conic-gradient(...)` rasterization parity for `TinySkiaRenderer`.

use super::tiny_skia_prim::SkiaPaintCtx;
use krui_scene::ResolvedConicGradient;
use krui_style::LayoutRect;
use krui_style::sample_premul_rgba;
use std::f32::consts::TAU;

const MAX_CONIC_RASTER_DIM: u32 = 2048;

fn is_valid_conic_inputs(rect: LayoutRect, cg: ResolvedConicGradient, opacity: f32) -> bool {
    rect.width.is_finite()
        && rect.height.is_finite()
        && cg.from_angle_deg.is_finite()
        && cg.center_dx.is_finite()
        && cg.center_dy.is_finite()
        && opacity.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0
        && opacity > 0.0
}

fn conic_scale_pair(skia_tx: tiny_skia::Transform) -> (f32, f32) {
    let sx_raw = skia_tx.sx.hypot(skia_tx.ky);
    let sy_raw = skia_tx.kx.hypot(skia_tx.sy);
    (
        if sx_raw.is_finite() {
            sx_raw.max(1.0)
        } else {
            1.0
        },
        if sy_raw.is_finite() {
            sy_raw.max(1.0)
        } else {
            1.0
        },
    )
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn rasterize_conic_ramp(
    rect: LayoutRect,
    cg: ResolvedConicGradient,
    opacity: f32,
    (pw, ph): (u32, u32),
) -> Option<tiny_skia::Pixmap> {
    let mut is_empty = false;
    cg.stops.with_stops(|stops| is_empty = stops.is_empty());
    if is_empty {
        return None;
    }
    let mut ramp_px = tiny_skia::Pixmap::new(pw, ph)?;
    let start_rad = cg.from_angle_deg.to_radians();
    let op = crate::radii::clamp01_finite(opacity);
    cg.stops.with_stops(|stops| {
        let first_p = stops.first().map_or(0.0, |s| finite_or(s.position, 0.0));
        let raw_p = stops.last().map_or(1.0, |s| finite_or(s.position, 1.0));
        let period = if cg.repeating {
            (raw_p - first_p).clamp(1e-4, 1.0)
        } else {
            1.0
        };
        let mut lut = [[0_u8; 4]; 256];
        for (i, entry) in lut.iter_mut().enumerate() {
            let pm = sample_premul_rgba(stops, i as f32 / 255.0);
            entry[0] = (pm[0] * op * 255.0).round().clamp(0.0, 255.0) as u8;
            entry[1] = (pm[1] * op * 255.0).round().clamp(0.0, 255.0) as u8;
            entry[2] = (pm[2] * op * 255.0).round().clamp(0.0, 255.0) as u8;
            entry[3] = (pm[3] * op * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        let data = ramp_px.data_mut();
        for iy in 0..ph {
            let ly = ((iy as f32 + 0.5) / ph as f32 - 0.5) * rect.height - cg.center_dy;
            for ix in 0..pw {
                let lx = ((ix as f32 + 0.5) / pw as f32 - 0.5) * rect.width - cg.center_dx;
                let norm = (lx.atan2(-ly) - start_rad).rem_euclid(TAU) / TAU;
                let t = if cg.repeating {
                    first_p + (norm - first_p).rem_euclid(period)
                } else {
                    norm
                };
                let lut_idx = ((t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize).min(255);
                let off = ((iy * pw + ix) * 4) as usize;
                data[off..off + 4].copy_from_slice(&lut[lut_idx]);
            }
        }
    });
    Some(ramp_px)
}

/// Fills `outer_path` with a CSS `conic-gradient(...)` matching the WGSL SDF shader.
pub(super) fn fill_conic_gradient_skia(
    pixmap: &mut tiny_skia::Pixmap,
    outer_path: &tiny_skia::Path,
    rect: LayoutRect,
    cg: ResolvedConicGradient,
    ctx: SkiaPaintCtx<'_>,
) {
    let SkiaPaintCtx {
        opacity,
        tx: skia_tx,
        mask,
    } = ctx;
    if !is_valid_conic_inputs(rect, cg, opacity) {
        return;
    }
    let (scale_x, scale_y) = conic_scale_pair(skia_tx);
    let pw = ((rect.width * scale_x).ceil() as u32).clamp(2, MAX_CONIC_RASTER_DIM);
    let ph = ((rect.height * scale_y).ceil() as u32).clamp(2, MAX_CONIC_RASTER_DIM);
    let Some(ramp_px) = rasterize_conic_ramp(rect, cg, opacity, (pw, ph)) else {
        return;
    };
    let pat_tx = tiny_skia::Transform::from_scale(rect.width / pw as f32, rect.height / ph as f32)
        .post_translate(rect.x, rect.y);
    let paint = tiny_skia::Paint {
        shader: tiny_skia::Pattern::new(
            ramp_px.as_ref(),
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            1.0,
            pat_tx,
        ),
        anti_alias: true,
        ..Default::default()
    };
    pixmap.fill_path(
        outer_path,
        &paint,
        tiny_skia::FillRule::Winding,
        skia_tx,
        mask,
    );
}
