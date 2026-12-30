//! Single-glyph Swash rasterization, deferred descriptor creation, and glyph bitmap decoding.

use crate::fallback::{NotdefGlyphGeom, NotdefGlyphMeta, build_cosmic_notdef_glyph};
use crate::font_stacks::FontContext;
use crate::font_var_raster::{
    DecodedGlyphBitmap, compute_glyph_atlas_cache_key, decode_swash_image,
    rasterize_variable_glyph, resolve_active_fvar_settings,
};
use crate::{DeferredGlyphDesc, RasterizedGlyph, empty_alpha_mask, record_notdef_glyph_warning};
use krui_style::{Color, FontFamilyStack, FontVariationList};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) struct CosmicGlyphRange {
    pub(crate) adj_x: f32,
    pub(crate) adj_w: f32,
    pub(crate) start_b: usize,
    pub(crate) end_b: usize,
    pub(crate) cs: u32,
    pub(crate) ce: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct CosmicGlyphStyle {
    pub(crate) safe_font_size: f32,
    pub(crate) baseline_y: f32,
    pub(crate) scale: f32,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) req_w: u16,
    pub(crate) span_vars: FontVariationList,
}

#[derive(Clone, Copy)]
struct DeferredGlyphPlacement {
    adj_x: f32,
    baseline_y: f32,
    scale: f32,
    glyph_key: u64,
    physical_x: i32,
    physical_y: i32,
    use_subpixel_x: bool,
}

fn compute_glyph_logical_origin(
    adj_x: f32,
    baseline_y: f32,
    scale: f32,
    physical_xy: (i32, i32),
    placement: swash::zeno::Placement,
    use_subpixel_x: bool,
) -> (f32, f32) {
    let gx_phys = if use_subpixel_x {
        (physical_xy.0 + placement.left) as f32
    } else {
        (adj_x * scale).round() + (physical_xy.0 + placement.left) as f32
    };
    let gy_phys = (baseline_y * scale).round() + (physical_xy.1 - placement.top) as f32;
    (gx_phys / scale, gy_phys / scale)
}

pub(crate) fn rasterize_single_cosmic_glyph(
    ctx: &mut FontContext,
    sanitized_text: &str,
    layout_glyph: &cosmic_text::LayoutGlyph,
    range: CosmicGlyphRange,
    style: CosmicGlyphStyle,
    deferred: bool,
) -> Option<RasterizedGlyph> {
    let use_subpixel_x = style.scale.is_finite() && style.scale < 2.0;
    let mut positioned_glyph = layout_glyph.clone();
    positioned_glyph.x = if use_subpixel_x { range.adj_x } else { 0.0 };
    positioned_glyph.y = 0.0;
    let physical = positioned_glyph.physical((0.0, 0.0), style.scale);
    let face_meta = ctx.ensure_face_meta(physical.cache_key.font_id);
    let active_vars = resolve_active_fvar_settings(
        &face_meta,
        layout_glyph.font_size,
        style.req_w,
        style.span_vars,
    );
    let glyph_key = compute_glyph_atlas_cache_key(physical.cache_key, &active_vars);
    let meta = NotdefGlyphMeta {
        span_index: layout_glyph.metadata.min(u16::MAX as usize) as u16,
        char_start: range.cs,
        char_end: range.ce,
        glyph_color: layout_glyph
            .color_opt
            .map(|c| Color::rgba(c.r(), c.g(), c.b(), c.a())),
    };
    if physical.cache_key.glyph_id == 0 {
        if let Some(ch) = sanitized_text
            .get(range.start_b..range.end_b)
            .and_then(|slice| slice.chars().next())
        {
            record_notdef_glyph_warning(style.font_family, ch);
        }
        let geom = NotdefGlyphGeom {
            x: range.adj_x,
            width: range.adj_w,
            font_size: style.safe_font_size,
            baseline_y: style.baseline_y,
            scale: style.scale,
        };
        return Some(build_cosmic_notdef_glyph(geom, glyph_key, meta));
    }
    if deferred {
        let place = DeferredGlyphPlacement {
            adj_x: range.adj_x,
            baseline_y: style.baseline_y,
            scale: style.scale,
            glyph_key,
            physical_x: physical.x,
            physical_y: physical.y,
            use_subpixel_x,
        };
        return build_deferred_cosmic_glyph(ctx, physical.cache_key, &active_vars, place, meta);
    }
    let (decoded, placement) = decode_cached_cosmic_glyph(ctx, physical.cache_key, &active_vars)?;
    let (w, h) = (placement.width, placement.height);
    if w == 0 || h == 0 {
        return None;
    }
    let (gx, gy) = compute_glyph_logical_origin(
        range.adj_x,
        style.baseline_y,
        style.scale,
        (physical.x, physical.y),
        placement,
        use_subpixel_x,
    );
    Some(RasterizedGlyph {
        x: gx,
        y: gy,
        width: w,
        height: h,
        cache_key: glyph_key,
        is_notdef: false,
        is_color: decoded.is_color,
        span_index: meta.span_index,
        char_start: meta.char_start,
        char_end: meta.char_end,
        glyph_color: meta.glyph_color,
        alpha_mask: decoded.alpha_mask,
        color_rgba: decoded.color_rgba,
        raster_desc: None,
    })
}

fn build_deferred_cosmic_glyph(
    ctx: &mut FontContext,
    cache_key: cosmic_text::CacheKey,
    active_vars: &[crate::font_var_raster::ResolvedAxisSetting],
    place: DeferredGlyphPlacement,
    meta: NotdefGlyphMeta,
) -> Option<RasterizedGlyph> {
    let metrics = decode_cached_cosmic_glyph_metrics(ctx, cache_key, active_vars)?;
    let (w, h) = (metrics.placement.width, metrics.placement.height);
    if w == 0 || h == 0 {
        return None;
    }
    let (gx, gy) = compute_glyph_logical_origin(
        place.adj_x,
        place.baseline_y,
        place.scale,
        (place.physical_x, place.physical_y),
        metrics.placement,
        place.use_subpixel_x,
    );
    let packed_vars = (!active_vars.is_empty()).then(|| {
        Arc::from(
            active_vars
                .iter()
                .map(|v| (v.tag, v.quantized_user_value, v.quantized_norm_bin))
                .collect::<Vec<_>>(),
        )
    });
    Some(RasterizedGlyph {
        x: gx,
        y: gy,
        width: w,
        height: h,
        cache_key: place.glyph_key,
        is_notdef: false,
        is_color: metrics.is_color,
        span_index: meta.span_index,
        char_start: meta.char_start,
        char_end: meta.char_end,
        glyph_color: meta.glyph_color,
        alpha_mask: empty_alpha_mask(),
        color_rgba: None,
        raster_desc: Some(DeferredGlyphDesc {
            cache_key,
            active_vars: packed_vars,
        }),
    })
}

fn decode_cached_cosmic_glyph_metrics(
    ctx: &mut FontContext,
    cache_key: cosmic_text::CacheKey,
    active_vars: &[crate::font_var_raster::ResolvedAxisSetting],
) -> Option<crate::font_stacks::GlyphPlacementMetrics> {
    let bitmap_key = crate::font_stacks::GlyphBitmapKey::from_physical(cache_key, active_vars);
    if let Some(cached) = ctx.glyph_metrics_cache.get_and_touch(&bitmap_key) {
        return Some(cached);
    }
    // [Perf Why]: Retain the rasterized bitmap in glyph_bitmap_cache (I14) so deferred render
    // hits memory instead of invoking Swash a second time for the exact same glyph.
    let (decoded, placement) = decode_cached_cosmic_glyph(ctx, cache_key, active_vars)?;
    let metrics = crate::font_stacks::GlyphPlacementMetrics {
        placement,
        is_color: decoded.is_color,
    };
    ctx.glyph_metrics_cache.insert(bitmap_key, metrics);
    Some(metrics)
}

pub(crate) fn rasterize_deferred_desc(
    ctx: &mut FontContext,
    desc: &DeferredGlyphDesc,
) -> Option<DecodedGlyphBitmap> {
    let settings_vec: Vec<crate::font_var_raster::ResolvedAxisSetting> = desc
        .active_vars
        .as_ref()
        .map(|vars| {
            vars.iter()
                .map(|&(tag, quantized_user_value, quantized_norm_bin)| {
                    crate::font_var_raster::ResolvedAxisSetting {
                        tag,
                        quantized_user_value,
                        quantized_norm_bin,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let bitmap_key =
        crate::font_stacks::GlyphBitmapKey::from_physical(desc.cache_key, &settings_vec);
    if let Some(cached) = ctx.glyph_bitmap_cache.get_and_touch(&bitmap_key) {
        return Some(cached.bitmap);
    }
    if ctx.glyph_metrics_cache.get_and_touch(&bitmap_key).is_some() {
        crate::hot_path_counters::record_shaping_double_raster();
    }
    crate::hot_path_counters::record_glyph_raster();
    let (decoded, placement) = if !settings_vec.is_empty() {
        let font = ctx.font_system.get_font(desc.cache_key.font_id)?;
        let img =
            rasterize_variable_glyph(&mut ctx.scale_ctx, &font, desc.cache_key, &settings_vec)?;
        (decode_swash_image(&img), img.placement)
    } else {
        ctx.swash_rasterize_ops = ctx.swash_rasterize_ops.wrapping_add(1);
        let img = ctx
            .swash_cache
            .get_image(&mut ctx.font_system, desc.cache_key)
            .as_ref()?;
        (decode_swash_image(img), img.placement)
    };
    ctx.glyph_bitmap_cache.insert(
        bitmap_key,
        crate::font_stacks::CachedDecodedGlyph {
            bitmap: decoded.clone(),
            placement,
        },
    );
    Some(decoded)
}

fn decode_cached_cosmic_glyph(
    ctx: &mut FontContext,
    cache_key: cosmic_text::CacheKey,
    active_vars: &[crate::font_var_raster::ResolvedAxisSetting],
) -> Option<(DecodedGlyphBitmap, swash::zeno::Placement)> {
    let bitmap_key = crate::font_stacks::GlyphBitmapKey::from_physical(cache_key, active_vars);
    if let Some(cached) = ctx.glyph_bitmap_cache.get_and_touch(&bitmap_key) {
        return Some((cached.bitmap, cached.placement));
    }
    crate::hot_path_counters::record_glyph_raster();
    let decoded_and_place = if !active_vars.is_empty() {
        let font = ctx.font_system.get_font(cache_key.font_id)?;
        let img = rasterize_variable_glyph(&mut ctx.scale_ctx, &font, cache_key, active_vars)?;
        (decode_swash_image(&img), img.placement)
    } else {
        ctx.swash_rasterize_ops = ctx.swash_rasterize_ops.wrapping_add(1);
        let img = ctx
            .swash_cache
            .get_image(&mut ctx.font_system, cache_key)
            .as_ref()?;
        (decode_swash_image(img), img.placement)
    };
    ctx.glyph_bitmap_cache.insert(
        bitmap_key,
        crate::font_stacks::CachedDecodedGlyph {
            bitmap: decoded_and_place.0.clone(),
            placement: decoded_and_place.1,
        },
    );
    Some(decoded_and_place)
}
