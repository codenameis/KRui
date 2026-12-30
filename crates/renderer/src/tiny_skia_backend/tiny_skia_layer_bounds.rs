//! Conservative physical dirty-region estimation and subrect layer pooling
//! helpers for `TinySkiaRenderer` offscreen compositing.

use crate::damage_expand::{glyph_batch_bounds, local_box_shadow_pad};
use krui_scene::DrawPrimitive;
use krui_style::Affine2;
use krui_style::LayoutRect;

pub(super) fn acquire_pooled_layer_pixmap(
    pool: &mut Vec<(tiny_skia::Pixmap, Option<[u32; 4]>)>,
    w: u32,
    h: u32,
) -> Option<tiny_skia::Pixmap> {
    if let Some((mut px, dirty)) = pool.pop()
        && px.width() == w
        && px.height() == h
    {
        if let Some(bounds) = dirty {
            zero_pixmap_subrect(&mut px, bounds);
        }
        return Some(px);
    }
    tiny_skia::Pixmap::new(w, h)
}

fn zero_pixmap_subrect(pixmap: &mut tiny_skia::Pixmap, bounds: [u32; 4]) {
    let (pw, ph) = (pixmap.width(), pixmap.height());
    let (x0, y0) = (bounds[0].min(pw), bounds[1].min(ph));
    let (x1, y1) = (bounds[2].min(pw), bounds[3].min(ph));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let row_bytes = (pw as usize) * 4;
    let x_start = (x0 as usize) * 4;
    let x_end = (x1 as usize) * 4;
    let data = pixmap.data_mut();
    for y in y0..y1 {
        let base = (y as usize) * row_bytes;
        data[base + x_start..base + x_end].fill(0);
    }
}

pub(super) fn union_bounds(a: Option<[u32; 4]>, b: Option<[u32; 4]>) -> Option<[u32; 4]> {
    match (a, b) {
        (Some(x), Some(y)) => Some([
            x[0].min(y[0]),
            x[1].min(y[1]),
            x[2].max(y[2]),
            x[3].max(y[3]),
        ]),
        (Some(x), None) => Some(x),
        (None, y) => y,
    }
}

pub(super) fn intersect_bounds(a: [u32; 4], b: [u32; 4]) -> Option<[u32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (a[2].min(b[2]), a[3].min(b[3]));
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

pub(super) fn clip_rect_phys(
    c: LayoutRect,
    scale: f32,
    (pw, ph): (u32, u32),
    pad: f32,
    (ox, oy): (i32, i32),
) -> Option<[u32; 4]> {
    let x0 = ((c.x * scale - ox as f32 - pad).floor() as i32).clamp(0, pw as i32) as u32;
    let y0 = ((c.y * scale - oy as f32 - pad).floor() as i32).clamp(0, ph as i32) as u32;
    let x1 = (((c.x + c.width) * scale - ox as f32 + pad).ceil() as i32).clamp(0, pw as i32) as u32;
    let y1 =
        (((c.y + c.height) * scale - oy as f32 + pad).ceil() as i32).clamp(0, ph as i32) as u32;
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

fn transformed_rect_phys(
    r: LayoutRect,
    pad: f32,
    tx: Affine2,
    scale: f32,
    (pw, ph): (u32, u32),
    (ox, oy): (i32, i32),
) -> Option<[u32; 4]> {
    let pts = [
        tx.transform_point(r.x - pad, r.y - pad),
        tx.transform_point(r.x + r.width + pad, r.y - pad),
        tx.transform_point(r.x + r.width + pad, r.y + r.height + pad),
        tx.transform_point(r.x - pad, r.y + r.height + pad),
    ];
    let min_x =
        (pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min) * scale - ox as f32).floor() as i32;
    let min_y =
        (pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min) * scale - oy as f32).floor() as i32;
    let max_x = (pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max) * scale - ox as f32)
        .ceil() as i32;
    let max_y = (pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max) * scale - oy as f32)
        .ceil() as i32;
    let x0 = min_x.saturating_sub(1).clamp(0, pw as i32) as u32;
    let y0 = min_y.saturating_sub(1).clamp(0, ph as i32) as u32;
    let x1 = max_x.saturating_add(1).clamp(0, pw as i32) as u32;
    let y1 = max_y.saturating_add(1).clamp(0, ph as i32) as u32;
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

fn glyph_bounds_phys(
    (ox, oy): (f32, f32),
    glyphs: &[krui_scene::PositionedGlyph],
    tx: Affine2,
    scale: f32,
    vp: (u32, u32),
    origin: (i32, i32),
) -> Option<[u32; 4]> {
    let r = glyph_batch_bounds(ox, oy, glyphs, scale)?;
    transformed_rect_phys(r, 2.0, tx, scale, vp, origin)
}

pub(super) fn estimate_prim_phys_bounds(
    prim: &DrawPrimitive,
    scale: f32,
    vp: (u32, u32),
    origin: (i32, i32),
) -> Option<[u32; 4]> {
    let mut bounds = match prim.bounds_kind() {
        krui_scene::PrimBoundsKind::StyledBox {
            rect,
            transform,
            border_width,
            box_shadow,
            ..
        } => {
            let sh = local_box_shadow_pad(box_shadow);
            let pad = border_width.max(0.0) + sh + 4.0;
            transformed_rect_phys(rect, pad, transform, scale, vp, origin)
        }
        krui_scene::PrimBoundsKind::Image { rect, transform } => {
            transformed_rect_phys(rect, 4.0, transform, scale, vp, origin)
        }
        krui_scene::PrimBoundsKind::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
        } => glyph_bounds_phys((origin_x, origin_y), glyphs, transform, scale, vp, origin),
        krui_scene::PrimBoundsKind::CanvasBatch { .. } => Some([0, 0, vp.0, vp.1]),
        krui_scene::PrimBoundsKind::PushLayer { .. } | krui_scene::PrimBoundsKind::PopLayer => {
            return None;
        }
    };
    if let (Some(b), Some(c)) = (bounds, prim.clip_rect()) {
        let cb = clip_rect_phys(c, scale, vp, 2.0, origin)?;
        bounds = intersect_bounds(b, cb);
    }
    bounds
}
