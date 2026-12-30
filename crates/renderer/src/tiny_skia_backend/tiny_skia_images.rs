//! Raster `<img>` drawing for `TinySkiaRenderer`.

use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_prim::{
    build_skia_path, build_skia_round_rect, build_skia_round_rect_4, to_skia_transform,
};
use krui_scene::ResolvedClipPath;
use krui_style::LayoutRect;
use krui_style::{Affine2, ClipFillRule, Mat4};
use krui_ui_types::{DecodedImage, ImageId, ImageSource};

const MAX_SKIA_IMAGE_CACHE_ENTRIES: usize = 64;
const MAX_SKIA_IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;

struct CachedSkiaImage {
    id: ImageId,
    pm_pixmap: Option<tiny_skia::Pixmap>,
    byte_size: usize,
    last_tick: u64,
}

/// Bounded LRU cache of premultiplied `tiny_skia::Pixmap`s for translucent `DecodedImage`s.
#[derive(Default)]
pub(super) struct SkiaImageCache {
    entries: Vec<CachedSkiaImage>,
    total_bytes: usize,
    tick: u64,
}

enum ResolvedSkiaImage<'a> {
    Opaque,
    Cached(&'a tiny_skia::Pixmap),
    Owned(tiny_skia::Pixmap),
}

impl SkiaImageCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn resolve_or_premultiply(&mut self, img: &DecodedImage) -> Option<ResolvedSkiaImage<'_>> {
        self.tick = self.tick.wrapping_add(1);
        if let Some(pos) = self.entries.iter().position(|e| e.id == img.id) {
            self.entries[pos].last_tick = self.tick;
            let entry = &self.entries[pos];
            return Some(match entry.pm_pixmap.as_ref() {
                None => ResolvedSkiaImage::Opaque,
                Some(pm) => ResolvedSkiaImage::Cached(pm),
            });
        }
        let is_opaque = img.rgba8.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
        let (pm_pixmap, byte_size) = if is_opaque {
            (None, 0)
        } else {
            let size = tiny_skia::IntSize::from_wh(img.width, img.height)?;
            let pm_bytes = premultiply_rgba8(&img.rgba8);
            let b_len = pm_bytes.len();
            let px = tiny_skia::Pixmap::from_vec(pm_bytes, size)?;
            (Some(px), b_len)
        };
        if byte_size > MAX_SKIA_IMAGE_CACHE_BYTES {
            return pm_pixmap.map(ResolvedSkiaImage::Owned);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_SKIA_IMAGE_CACHE_ENTRIES
                || self.total_bytes.saturating_add(byte_size) > MAX_SKIA_IMAGE_CACHE_BYTES)
        {
            if let Some((victim, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_tick)
            {
                let evicted = self.entries.swap_remove(victim);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.byte_size);
            } else {
                break;
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(byte_size);
        self.entries.push(CachedSkiaImage {
            id: img.id,
            pm_pixmap,
            byte_size,
            last_tick: self.tick,
        });
        let last = self.entries.last()?;
        Some(match last.pm_pixmap.as_ref() {
            None => ResolvedSkiaImage::Opaque,
            Some(pm) => ResolvedSkiaImage::Cached(pm),
        })
    }
}

/// Input parameters for rendering a `DrawPrimitive::Image` into a `tiny-skia` pixmap.
pub(super) struct ImageSkiaArgs<'a> {
    pub rect: LayoutRect,
    pub uv_rect: [f32; 4],
    pub clip: Option<LayoutRect>,
    pub clip_radius: f32,
    pub clip_radii: [f32; 4],
    pub transform: Affine2,
    pub opacity: f32,
    pub border_radius: f32,
    pub scale: f32,
    pub scale_tx: Affine2,
    pub tile_origin: (i32, i32),
    pub source: &'a ImageSource,
}

fn try_clip_sharp_image(
    rect: LayoutRect,
    uv_rect: [f32; 4],
    clip: LayoutRect,
    transform: Affine2,
) -> Option<(LayoutRect, [f32; 4])> {
    if transform.b.abs() > 1e-5
        || transform.c.abs() > 1e-5
        || transform.a <= 1e-5
        || transform.d <= 1e-5
    {
        return None;
    }
    let cx0 = (clip.x - transform.tx) / transform.a;
    let cy0 = (clip.y - transform.ty) / transform.d;
    let cx1 = (clip.x + clip.width - transform.tx) / transform.a;
    let cy1 = (clip.y + clip.height - transform.ty) / transform.d;
    let nx0 = rect.x.max(cx0);
    let ny0 = rect.y.max(cy0);
    let nx1 = (rect.x + rect.width).min(cx1);
    let ny1 = (rect.y + rect.height).min(cy1);
    if nx1 <= nx0 || ny1 <= ny0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return Some((
            LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            uv_rect,
        ));
    }
    let du = uv_rect[2] - uv_rect[0];
    let dv = uv_rect[3] - uv_rect[1];
    let u0 = uv_rect[0] + du * ((nx0 - rect.x) / rect.width);
    let u1 = uv_rect[0] + du * ((nx1 - rect.x) / rect.width);
    let v0 = uv_rect[1] + dv * ((ny0 - rect.y) / rect.height);
    let v1 = uv_rect[1] + dv * ((ny1 - rect.y) / rect.height);
    Some((
        LayoutRect {
            x: nx0,
            y: ny0,
            width: nx1 - nx0,
            height: ny1 - ny0,
        },
        [u0, v0, u1, v1],
    ))
}

/// Renders a decoded `<img>` into `pixmap` with `uv_rect` cropping and `border_radius` clipping.
pub(super) fn render_image_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    image_cache: &mut SkiaImageCache,
    mut a: ImageSkiaArgs<'_>,
) -> (usize, usize) {
    if a.rect.width <= 0.0 || a.rect.height <= 0.0 || !a.opacity.is_finite() || a.opacity <= 0.0 {
        return (0, 0);
    }
    let img = match a.source {
        ImageSource::Decoded(img) => img,
        ImageSource::External { .. } => return (0, 0),
    };
    if let Some(c) = a.clip
        && a.border_radius <= 0.05
        && super::tiny_skia_clip_cache::is_axis_aligned_rect_clip(
            c,
            a.clip_radius,
            a.clip_radii,
            a.scale,
        )
        && let Some((clipped_rect, clipped_uv)) =
            try_clip_sharp_image(a.rect, a.uv_rect, c, a.transform)
    {
        if clipped_rect.width <= 0.0 || clipped_rect.height <= 0.0 {
            return (0, 0);
        }
        a.rect = clipped_rect;
        a.uv_rect = clipped_uv;
        a.clip = None;
    }
    let Some(path) = build_skia_round_rect(
        a.rect.x,
        a.rect.y,
        a.rect.width,
        a.rect.height,
        a.border_radius,
    ) else {
        return (0, 0);
    };
    let scaled_tx = a.scale_tx * a.transform;
    let needs_mask = if a.clip.is_some() {
        let hw = 0.5 * a.rect.width;
        let hh = 0.5 * a.rect.height;
        let (scx, scy) = scaled_tx.transform_point(a.rect.x + hw, a.rect.y + hh);
        let rx = scaled_tx.a.abs() * (hw + 1.5) + scaled_tx.c.abs() * (hh + 1.5);
        let ry = scaled_tx.b.abs() * (hw + 1.5) + scaled_tx.d.abs() * (hh + 1.5);
        !(scx.is_finite() && scy.is_finite() && rx.is_finite() && ry.is_finite())
            || super::tiny_skia_clip_cache::aabb_needs_clip_mask_offset(
                a.clip,
                a.clip_radius,
                a.clip_radii,
                (scx - rx, scy - ry, scx + rx, scy + ry),
                a.scale,
                a.tile_origin,
            )
    } else {
        false
    };
    let mask = if needs_mask {
        mask_cache.get_or_build_4_offset(
            (pixmap.width(), pixmap.height()),
            a.tile_origin,
            a.clip,
            (a.clip_radius, a.clip_radii),
            a.scale,
        )
    } else {
        None
    };
    let Some(pattern_tx) = compute_uv_pattern_transform(a.rect, a.uv_rect, img) else {
        return (0, 0);
    };
    let path_tx = to_skia_transform(scaled_tx);
    draw_decoded_image_pattern(
        pixmap,
        image_cache,
        img,
        &path,
        (pattern_tx, path_tx),
        (a.opacity, mask),
    );
    (4, 6)
}

fn compute_uv_pattern_transform(
    rect: LayoutRect,
    uv_rect: [f32; 4],
    img: &DecodedImage,
) -> Option<tiny_skia::Transform> {
    if ![
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        uv_rect[0],
        uv_rect[1],
        uv_rect[2],
        uv_rect[3],
    ]
    .into_iter()
    .all(f32::is_finite)
    {
        return None;
    }
    let du = uv_rect[2] - uv_rect[0];
    let dv = uv_rect[3] - uv_rect[1];
    if du.abs() < 1e-6 || dv.abs() < 1e-6 {
        return None;
    }
    let w = img.width.max(1) as f32;
    let h = img.height.max(1) as f32;
    let src_x0 = uv_rect[0] * w;
    let src_y0 = uv_rect[1] * h;
    let kx = rect.width / (du * w);
    let ky = rect.height / (dv * h);
    if !kx.is_finite() || !ky.is_finite() {
        return None;
    }
    Some(tiny_skia::Transform::from_row(
        kx,
        0.0,
        0.0,
        ky,
        rect.x - kx * src_x0,
        rect.y - ky * src_y0,
    ))
}

fn draw_decoded_image_pattern(
    dst: &mut tiny_skia::Pixmap,
    image_cache: &mut SkiaImageCache,
    img: &DecodedImage,
    path: &tiny_skia::Path,
    (pattern_tx, path_tx): (tiny_skia::Transform, tiny_skia::Transform),
    (opacity, mask): (f32, Option<&tiny_skia::Mask>),
) {
    let Some(resolved) = image_cache.resolve_or_premultiply(img) else {
        return;
    };
    match resolved {
        ResolvedSkiaImage::Opaque => {
            if let Some(src_ref) =
                tiny_skia::PixmapRef::from_bytes(&img.rgba8, img.width, img.height)
            {
                fill_with_pixmap(dst, src_ref, path, (pattern_tx, path_tx), opacity, mask);
            }
        }
        ResolvedSkiaImage::Cached(src_pm) => {
            fill_with_pixmap(
                dst,
                src_pm.as_ref(),
                path,
                (pattern_tx, path_tx),
                opacity,
                mask,
            );
        }
        ResolvedSkiaImage::Owned(src_pm) => {
            fill_with_pixmap(
                dst,
                src_pm.as_ref(),
                path,
                (pattern_tx, path_tx),
                opacity,
                mask,
            );
        }
    }
}

pub(super) type LayerCompositeClip = (
    Option<LayoutRect>,
    f32,
    [f32; 4],
    Option<(LayoutRect, [f32; 4], Affine2)>,
    Option<ResolvedClipPath>,
);

fn build_clip_path_mask(
    w: u32,
    h: u32,
    cp: &ResolvedClipPath,
    outer: Option<&tiny_skia::Mask>,
    scale: f32,
    origin: (i32, i32),
) -> Option<tiny_skia::Mask> {
    let path = build_skia_path(&cp.segments)?;
    let mut mask = tiny_skia::Mask::new(w, h)?;
    let rule = match cp.fill_rule {
        ClipFillRule::NonZero => tiny_skia::FillRule::Winding,
        ClipFillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    };
    let tx = to_skia_transform(
        Affine2::translation(-(origin.0 as f32), -(origin.1 as f32))
            * Affine2::scale(scale, scale)
            * cp.transform,
    );
    mask.fill_path(&path, rule, true, tx);
    if let Some(om) = outer {
        for (dst_b, &src_b) in mask.data_mut().iter_mut().zip(om.data().iter()) {
            *dst_b = (((*dst_b as u16) * (src_b as u16) + 127) / 255) as u8;
        }
    }
    Some(mask)
}

/// Destination pixel coverage produced by [`composite_layer_skia`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompositeCoverage {
    Empty,
    Unchanged,
    Projected([u32; 4]),
}

pub(super) fn composite_layer_skia(
    dst: &mut tiny_skia::Pixmap,
    src: &tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    (clip, clip_radius, clip_radii, local_clip, clip_path): LayerCompositeClip,
    perspective: Option<(LayoutRect, Mat4)>,
    (opacity, scale, origin): (f32, f32, (i32, i32)),
) -> CompositeCoverage {
    if !(opacity.is_finite() && opacity > 0.0) {
        return CompositeCoverage::Empty;
    }
    let mask = mask_cache.get_or_build_4_offset(
        (dst.width(), dst.height()),
        origin,
        clip,
        (clip_radius, clip_radii),
        scale,
    );
    let cp_mask = if let Some(cp) = clip_path.as_ref() {
        let Some(built) = build_clip_path_mask(dst.width(), dst.height(), cp, mask, scale, origin)
        else {
            return CompositeCoverage::Empty;
        };
        Some(built)
    } else {
        None
    };
    let eff_mask = cp_mask.as_ref().or(mask);
    if let Some((src_rect, mat4)) = perspective {
        return super::tiny_skia_perspective::composite_perspective_layer_skia(
            dst,
            src,
            eff_mask,
            (src_rect, mat4),
            opacity,
            scale,
        )
        .map_or(CompositeCoverage::Empty, CompositeCoverage::Projected);
    }
    if let Some((lrect, lradii, ltx)) = local_clip {
        let Some(path) =
            build_skia_round_rect_4(lrect.x, lrect.y, lrect.width, lrect.height, lradii)
        else {
            return CompositeCoverage::Empty;
        };
        let full_tx = Affine2::translation(-(origin.0 as f32), -(origin.1 as f32))
            * Affine2::scale(scale, scale)
            * ltx;
        let Some(inv_tx) = full_tx.inverse() else {
            return CompositeCoverage::Empty;
        };
        fill_with_pixmap(
            dst,
            src.as_ref(),
            &path,
            (to_skia_transform(inv_tx), to_skia_transform(full_tx)),
            opacity,
            eff_mask,
        );
        return CompositeCoverage::Unchanged;
    }
    let paint = tiny_skia::PixmapPaint {
        opacity: crate::radii::clamp01_finite(opacity),
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: tiny_skia::FilterQuality::Nearest,
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        tiny_skia::Transform::identity(),
        eff_mask,
    );
    CompositeCoverage::Unchanged
}

fn fill_with_pixmap(
    dst: &mut tiny_skia::Pixmap,
    src: tiny_skia::PixmapRef<'_>,
    path: &tiny_skia::Path,
    (pattern_tx, path_tx): (tiny_skia::Transform, tiny_skia::Transform),
    opacity: f32,
    mask: Option<&tiny_skia::Mask>,
) {
    let paint = tiny_skia::Paint {
        shader: tiny_skia::Pattern::new(
            src,
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            crate::radii::clamp01_finite(opacity),
            pattern_tx,
        ),
        anti_alias: true,
        ..Default::default()
    };
    dst.fill_path(path, &paint, tiny_skia::FillRule::Winding, path_tx, mask);
}

fn premultiply_rgba8(rgba8: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba8.len());
    for px in rgba8.as_chunks::<4>().0 {
        let a = px[3] as u16;
        if a == 255 {
            out.extend_from_slice(px);
        } else if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            out.push(((px[0] as u16 * a + 127) / 255) as u8);
            out.push(((px[1] as u16 * a + 127) / 255) as u8);
            out.push(((px[2] as u16 * a + 127) / 255) as u8);
            out.push(a as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degenerate_clip_path_composites_zero_pixels() {
        let mut dst = tiny_skia::Pixmap::new(16, 16).expect("dst pixmap");
        let mut src = tiny_skia::Pixmap::new(16, 16).expect("src pixmap");
        src.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let mut cache = ClipMaskCache::default();
        let empty_clip = ResolvedClipPath {
            segments: std::sync::Arc::from([]),
            fill_rule: ClipFillRule::NonZero,
            transform: Affine2::IDENTITY,
        };
        let cov = composite_layer_skia(
            &mut dst,
            &src,
            &mut cache,
            (None, 0.0, [0.0; 4], None, Some(empty_clip)),
            None,
            (1.0, 1.0, (0, 0)),
        );
        assert_eq!(cov, CompositeCoverage::Empty);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn perspective_layer_with_degenerate_clip_path_composites_zero_pixels() {
        let mut dst = tiny_skia::Pixmap::new(16, 16).expect("dst pixmap");
        let mut src = tiny_skia::Pixmap::new(16, 16).expect("src pixmap");
        src.fill(tiny_skia::Color::from_rgba8(0, 255, 0, 255));
        let mut cache = ClipMaskCache::default();
        let empty_clip = ResolvedClipPath {
            segments: std::sync::Arc::from([]),
            fill_rule: ClipFillRule::NonZero,
            transform: Affine2::IDENTITY,
        };
        let src_rect = LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 16.0,
            height: 16.0,
        };
        let cov = composite_layer_skia(
            &mut dst,
            &src,
            &mut cache,
            (None, 0.0, [0.0; 4], None, Some(empty_clip)),
            Some((src_rect, Mat4::IDENTITY)),
            (1.0, 1.0, (0, 0)),
        );
        assert_eq!(cov, CompositeCoverage::Empty);
        assert!(dst.data().iter().all(|&b| b == 0));
    }
}
