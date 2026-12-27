//! Wave 1 parity tests: single-submit fused damage rendering and geometry-only deferred glyphs.

#![forbid(unsafe_code)]

use krui_renderer::{
    DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GpuContext, GpuResourceLimits,
    InlineGlyphSource, MemoryBudgetProfile, PaintScene, PositionedGlyph, RendererBackend,
    TinySkiaRenderer, WgpuRenderer,
};
use krui_scene::ScrollShiftHint;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DamageRect, TextStyle};
use krui_text::{RasterizedGlyph, TextEngine};
use std::sync::Arc;

#[derive(Debug)]
struct TestShapedGlyphSource(Arc<[RasterizedGlyph]>);

impl DeferredGlyphSource for TestShapedGlyphSource {
    fn resolve_glyph(&self, glyph_index: usize, cache_key: u64) -> Option<DecodedGlyphBitmap> {
        let g = self
            .0
            .get(glyph_index)
            .filter(|g| g.cache_key == cache_key)
            .or_else(|| self.0.iter().find(|g| g.cache_key == cache_key))?;
        let d = krui_text::rasterize_deferred_glyph(g)?;
        Some(DecodedGlyphBitmap {
            alpha_mask: d.alpha_mask,
            color_rgba: d.color_rgba,
            is_color: d.is_color,
        })
    }
}

fn to_positioned(glyphs: &[RasterizedGlyph]) -> Arc<[PositionedGlyph]> {
    glyphs
        .iter()
        .map(|g| PositionedGlyph {
            x: g.x,
            y: g.y,
            width: g.width,
            height: g.height,
            cache_key: g.cache_key,
            is_notdef: g.is_notdef,
            is_color: g.is_color,
            span_index: g.span_index,
            char_start: g.char_start,
            char_end: g.char_end,
            glyph_color: g.glyph_color,
        })
        .collect()
}

fn make_box(x: f32, y: f32, w: f32, h: f32, color: Color) -> DrawPrimitive {
    DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x,
            y,
            width: w,
            height: h,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    }
}

fn max_channel_diff(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

fn build_damage_pair() -> (PaintScene, PaintScene) {
    let mut base = PaintScene::new(320, 200, Color::rgba(16, 20, 28, 255));
    for row in 0..8 {
        let color = if row % 2 == 0 {
            Color::rgba(40, 80, 140, 255)
        } else {
            Color::rgba(55, 105, 165, 255)
        };
        base.primitives
            .push(make_box(16.0, 16.0 + row as f32 * 20.0, 120.0, 16.0, color));
    }
    base.primitives.push(make_box(
        200.0,
        20.0,
        40.0,
        24.0,
        Color::rgba(200, 60, 60, 255),
    ));
    base.primitives.push(make_box(
        200.0,
        80.0,
        40.0,
        24.0,
        Color::rgba(60, 200, 90, 255),
    ));
    base.primitives.push(make_box(
        200.0,
        140.0,
        40.0,
        24.0,
        Color::rgba(240, 190, 40, 255),
    ));

    let mut next = PaintScene::new(320, 200, Color::rgba(16, 20, 28, 255));
    for row in 1..8 {
        let color = if row % 2 == 0 {
            Color::rgba(40, 80, 140, 255)
        } else {
            Color::rgba(55, 105, 165, 255)
        };
        next.primitives.push(make_box(
            16.0,
            16.0 + (row - 1) as f32 * 20.0,
            120.0,
            16.0,
            color,
        ));
    }
    next.primitives.push(make_box(
        16.0,
        156.0,
        120.0,
        16.0,
        Color::rgba(180, 70, 210, 255),
    ));
    next.primitives.push(make_box(
        200.0,
        20.0,
        40.0,
        24.0,
        Color::rgba(90, 190, 250, 255),
    ));
    next.primitives.push(make_box(
        200.0,
        80.0,
        40.0,
        24.0,
        Color::rgba(240, 80, 180, 255),
    ));
    next.primitives.push(make_box(
        200.0,
        140.0,
        40.0,
        24.0,
        Color::rgba(80, 240, 140, 255),
    ));
    (base, next)
}

#[test]
fn damaged_partial_render_uses_single_submit_and_matches_full_frame() {
    let mut gpu = WgpuRenderer::try_new(320, 200, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    let mut reference =
        WgpuRenderer::try_new(320, 200, GpuResourceLimits::default()).expect("reference renderer");
    let (base, next) = build_damage_pair();
    let _ = gpu.render_scene(&base);

    let shifts = [ScrollShiftHint {
        clip_rect_px: DamageRect::new(16, 16, 120, 156),
        dx_px: 0,
        dy_px: -20,
    }];
    let dirty = [
        DamageRect::new(16, 152, 120, 20),
        DamageRect::new(200, 20, 40, 24),
        DamageRect::new(200, 80, 40, 24),
        DamageRect::new(200, 140, 40, 24),
    ];
    let _ = gpu.render_scene_damaged(&next, &dirty, &shifts);
    assert_eq!(
        gpu.last_frame_submit_count(),
        1,
        "multi-rect damage + scroll shift must submit exactly once"
    );

    let _ = reference.render_scene(&next);
    let damaged_px = gpu.framebuffer_rgba().expect("damaged readback");
    let ref_px = reference.framebuffer_rgba().expect("ref readback");
    assert_eq!(max_channel_diff(damaged_px, ref_px), 0);
}

fn build_atlas_eviction_scene(glyph_count: usize) -> PaintScene {
    let mut scene = PaintScene::new(256, 128, Color::BLACK);
    let mut glyphs = Vec::with_capacity(glyph_count);
    let mut entries = Vec::with_capacity(glyph_count);
    for idx in 0..glyph_count {
        let mut mask = vec![0_u8; 64 * 64];
        mask[0] = ((idx % 200) + 20) as u8;
        mask[64 * 32 + 32] = 255;
        let key = 900_000 + idx as u64;
        glyphs.push(PositionedGlyph {
            x: (idx % 16) as f32,
            y: (idx / 16) as f32,
            width: 64,
            height: 64,
            cache_key: key,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        });
        entries.push((
            key,
            DecodedGlyphBitmap {
                alpha_mask: Arc::from(mask),
                color_rgba: None,
                is_color: false,
            },
        ));
    }
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 0.0,
        origin_y: 0.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: Arc::from(glyphs),
        glyph_source: Some(Arc::new(InlineGlyphSource::from_entries(entries))),
    });
    scene
}

#[test]
fn deferred_glyph_layout_retains_zero_cpu_bitmap_bytes_and_survives_atlas_eviction() {
    let mut text_engine = TextEngine::new();
    text_engine.set_deferred_glyph_bitmaps(true);
    let style = TextStyle {
        font_size: 20.0,
        ..TextStyle::default()
    };
    let shaped = text_engine.shape_styled_text("Hello KRui Wave1!", &style, None, 1.0);
    assert!(!shaped.glyphs.is_empty());
    for g in shaped.glyphs.iter().filter(|g| !g.is_notdef) {
        assert!(g.alpha_mask.is_empty());
        assert!(g.color_rgba.is_none());
        assert!(g.raster_desc.is_some());
    }

    let mut scene = PaintScene::new(260, 48, Color::BLACK);
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 8.0,
        origin_y: 8.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: to_positioned(&shaped.glyphs),
        glyph_source: Some(Arc::new(TestShapedGlyphSource(Arc::clone(&shaped.glyphs)))),
    });

    let mut cpu = TinySkiaRenderer::new(260, 48, GpuResourceLimits::default());
    cpu.render_scene(&scene);
    let cpu_px = cpu.framebuffer_rgba().expect("cpu fb");
    let cpu_ink: u64 = cpu_px
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u64::from(p[0]))
        .sum();
    assert!(cpu_ink > 1_000, "TinySkia must rasterize deferred glyphs");

    let ctx = GpuContext::try_new_with_memory_budget(
        wgpu::PowerPreference::HighPerformance,
        MemoryBudgetProfile::LvglClass,
    )
    .expect("wgpu adapter required");
    assert_eq!(ctx.memory_budget().initial_mask_atlas_dim, 512);
    let mut gpu = WgpuRenderer::from_context(
        Arc::clone(&ctx),
        wgpu::TextureFormat::Rgba8Unorm,
        260,
        48,
        GpuResourceLimits::default(),
    );
    let _ = gpu.render_scene(&scene);
    let before = gpu.framebuffer_rgba().expect("before eviction").to_vec();
    let gpu_ink: u64 = before
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u64::from(p[0]))
        .sum();
    assert!(gpu_ink > 1_000, "Wgpu must rasterize deferred glyphs");

    // 2 layers of 512x512 hold < 100 glyphs of 64x64 each; 128 forces real LRU page eviction.
    let evict_scene = build_atlas_eviction_scene(128);
    let (_, evictions_before) = ctx.atlas_stats();
    let _ = gpu.render_scene(&evict_scene);
    let (_, evictions_after) = ctx.atlas_stats();
    assert!(
        evictions_after > evictions_before,
        "expected LvglClass 512x512 atlas eviction"
    );

    let _ = gpu.render_scene(&scene);
    let after = gpu.framebuffer_rgba().expect("after eviction");
    assert_eq!(max_channel_diff(&before, after), 0);
}
