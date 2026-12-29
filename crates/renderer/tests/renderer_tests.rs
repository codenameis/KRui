#![cfg(test)]
#![forbid(unsafe_code)]

use krui_renderer::{
    ATLAS_SIZE, AdaptiveRenderer, GlyphAtlasPacker, RendererBackend, TinySkiaRenderer,
    WgpuRenderer, tessellate_scene_for_surface_with_scale_batched, tessellate_scene_to_mesh,
};
use krui_scene::{
    ActiveBackendKind, DrawPrimitive, GpuResourceLimits, PaintScene, RenderBackendPreference,
};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};
use krui_ui_types::CanvasContext2D;

#[test]
fn tiny_skia_fallback_initializes_without_theme_coupling() {
    let mut renderer = AdaptiveRenderer::new(
        320,
        240,
        RenderBackendPreference::ForceTinySkia,
        GpuResourceLimits::default(),
    );
    assert_eq!(
        renderer.backend_kind(),
        ActiveBackendKind::TinySkiaCpuFallback
    );
    let scene = PaintScene::new(320, 240, Color::WHITE);
    let _ = renderer.render_scene(&scene);
    assert_eq!(renderer.framebuffer_dimensions(), Some((320, 240)));
}

#[test]
fn canvas_2d_tessellates_and_rasterizes_identically_within_resource_bounds() {
    let mut ctx = CanvasContext2D::new();
    let blue = Color::parse_css("#3b82f6").expect("valid color");
    let yellow = Color::parse_css("#facc15").expect("valid color");
    let dark_bg = Color::parse_css("#0a0c10").expect("valid color");
    ctx.fill_round_rect(
        LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 60.0,
        },
        8.0,
        blue,
    );
    ctx.fill_circle(60.0, 40.0, 20.0, yellow);
    ctx.begin_path();
    ctx.move_to(15.0, 15.0);
    ctx.line_to(95.0, 55.0);
    ctx.stroke_path(3.0, Color::WHITE);

    let mut scene = PaintScene::new(200, 120, dark_bg);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 120.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: std::sync::Arc::from(ctx.commands().to_vec()),
    });

    let mut cpu = TinySkiaRenderer::new(200, 120, GpuResourceLimits::default());
    let stats = cpu.render_scene(&scene);
    assert_eq!(stats.draw_primitives_submitted, 1);
    assert_eq!(stats.draw_primitives_clamped, 0);
    assert!(stats.vertices_generated > 0);
    assert!(stats.indices_generated > 0);
    let rgba = cpu.framebuffer_rgba().expect("cpu framebuffer");
    assert_eq!(rgba.len(), 200 * 120 * 4);
    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 200 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let bg = px(4, 4);
    assert!(
        bg[0] < 20 && bg[1] < 25 && bg[2] < 30,
        "expected dark bg, got {bg:?}"
    );
    let card = px(20, 20);
    assert!(
        card[2] > 180 && card[0] < 100,
        "expected blue card, got {card:?}"
    );
    let circle = px(60, 40);
    assert!(
        circle[0] > 200 && circle[1] > 160 && circle[2] < 80,
        "expected yellow circle, got {circle:?}"
    );
}

#[test]
fn enforces_bounded_gpu_resource_clamping() {
    let strict_limits = GpuResourceLimits {
        max_viewport_dimension: 1024,
        max_draw_commands_per_frame: 2,
        max_vertices_per_frame: 1024,
        max_indices_per_frame: 3072,
    };
    let mut scene = PaintScene::new(256, 256, Color::BLACK);
    for _ in 0..5 {
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 40.0,
                height: 40.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
            box_shadow: None,
            backdrop_blur_px: 0.0,
        });
    }

    let (_, _, clamped) = tessellate_scene_to_mesh(&scene, strict_limits);
    assert_eq!(clamped, 3);
}

#[test]
fn glyph_atlas_persists_cached_glyphs_and_defers_overflow_to_between_frames() {
    let mut packer = GlyphAtlasPacker::new();
    let mask = [255_u8; 64];
    let uv1 = packer
        .pack_glyph_by_key(101, 8, 8, &mask)
        .expect("pack first");
    let rows_after_first = packer.dirty_rows;
    assert_eq!(packer.cached_glyph_count(), 1);
    assert_eq!(packer.pixels.len(), (ATLAS_SIZE * ATLAS_SIZE) as usize);

    let uv2 = packer
        .pack_glyph_by_key(101, 8, 8, &mask)
        .expect("pack cached");
    assert_eq!(uv1, uv2);
    assert_eq!(packer.dirty_rows, rows_after_first);
    assert_eq!(packer.cached_glyph_count(), 1);

    let big_mask = vec![200_u8; (512 * 512) as usize];
    let mut key_id = 1000_u64;
    while !packer.overflow_pending {
        key_id += 1;
        let _ = packer.pack_glyph_by_key(key_id, 512, 512, &big_mask);
    }
    assert!(
        packer.cached_glyph_count() > 1,
        "Atlas must not wipe cached glyphs mid-frame when overflow occurs"
    );
    let epoch_before = packer.epoch;
    packer.begin_frame();
    assert_eq!(packer.epoch, epoch_before + 1);
    assert_eq!(packer.cached_glyph_count(), 0);
    assert!(!packer.overflow_pending);
}

fn sample_glyph(cache_key: u64, x: f32) -> krui_scene::PositionedGlyph {
    krui_scene::PositionedGlyph {
        cache_key,
        x,
        y: 0.0,
        width: 8,
        height: 8,
        is_notdef: false,
        is_color: false,
        span_index: 0,
        char_start: 0,
        char_end: 1,
        glyph_color: None,
    }
}

fn solid_glyph_bitmap(len: usize) -> krui_scene::DecodedGlyphBitmap {
    krui_scene::DecodedGlyphBitmap {
        alpha_mask: std::sync::Arc::from(vec![255_u8; len]),
        color_rgba: None,
        is_color: false,
    }
}

fn build_resource_test_scene() -> PaintScene {
    let mut scene = PaintScene::new(200, 200, Color::BLACK);
    let mut ctx = CanvasContext2D::new();
    ctx.fill_circle(50.0, 50.0, 30.0, Color::WHITE);
    ctx.begin_path();
    ctx.move_to(10.0, 10.0);
    ctx.line_to(80.0, 80.0);
    ctx.stroke_path(4.0, Color::WHITE);

    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 40.0,
            height: 40.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::WHITE,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::parse_css("#ff0000").expect("valid color"),
        border_width: 2.0,
        border_radius: 6.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: std::sync::Arc::from(ctx.commands().to_vec()),
    });
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 10.0,
        origin_y: 10.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: std::sync::Arc::from(vec![sample_glyph(1, 0.0), sample_glyph(2, 10.0)]),
        glyph_source: Some(std::sync::Arc::new(
            krui_scene::InlineGlyphSource::from_entries([
                (1, solid_glyph_bitmap(64)),
                (2, solid_glyph_bitmap(64)),
            ]),
        )),
    });
    scene
}

#[test]
fn zero_and_small_gpu_resource_limits_never_panic_or_exceed_bounds() {
    let zero_limits = GpuResourceLimits {
        max_viewport_dimension: 0,
        max_draw_commands_per_frame: 0,
        max_vertices_per_frame: 0,
        max_indices_per_frame: 0,
    };
    assert_eq!(zero_limits.normalized().max_viewport_dimension, 1);

    let mut cpu = TinySkiaRenderer::new(200, 200, zero_limits);
    assert!(cpu.framebuffer_rgba().is_none());
    assert_eq!(cpu.physical_width(), 1);
    assert_eq!(cpu.physical_height(), 1);

    let empty_scene = PaintScene::new(200, 200, Color::BLACK);
    let stats0 = cpu.render_scene(&empty_scene);
    assert_eq!(stats0.vertices_generated, 0);
    assert_eq!(stats0.indices_generated, 0);
    assert_eq!(cpu.framebuffer_rgba().expect("rendered").len(), 4);

    let scene = build_resource_test_scene();
    for &(max_v, max_i) in &[(0, 0), (4, 6), (6, 4), (10, 12), (24, 36)] {
        let small_limits = GpuResourceLimits {
            max_viewport_dimension: 0,
            max_draw_commands_per_frame: 16,
            max_vertices_per_frame: max_v,
            max_indices_per_frame: max_i,
        };
        let (verts, indices, clamped) = tessellate_scene_to_mesh(&scene, small_limits);
        assert!(verts.len() <= max_v);
        assert!(indices.len() <= max_i);
        assert!(clamped >= 1);
    }
}

#[test]
fn hidpi_2x_physical_framebuffer_and_wgpu_staging_buffer_reuse() {
    let mut scene = PaintScene::new(200, 200, Color::BLACK);
    scene.scale_factor = 2.0;
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 100.0,
            y: 100.0,
            width: 80.0,
            height: 80.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::parse_css("#ff0000").expect("valid color"),
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });

    let mut cpu = TinySkiaRenderer::new(200, 200, GpuResourceLimits::default());
    cpu.render_scene(&scene);
    assert_eq!(cpu.physical_width(), 400);
    assert_eq!(cpu.physical_height(), 400);
    let fb = cpu.framebuffer_rgba().expect("rendered 2x framebuffer");
    assert_eq!(fb.len(), 400 * 400 * 4);
    let phys_idx = (300 * 400 + 300) * 4;
    assert_eq!(&fb[phys_idx..phys_idx + 3], &[255, 0, 0]);

    check_external_view_glyph_scale_invariance();
    check_wgpu_readback_staging_reuse(&scene);
}

fn check_external_view_glyph_scale_invariance() {
    let mut text_scene = PaintScene::new(200, 200, Color::BLACK);
    text_scene.scale_factor = 1.0;
    text_scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 20.0,
        origin_y: 20.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: std::sync::Arc::from([sample_glyph(77, 0.0)]),
        glyph_source: Some(std::sync::Arc::new(krui_scene::InlineGlyphSource::single(
            77,
            solid_glyph_bitmap(64),
        ))),
    });
    let mut atlas = GlyphAtlasPacker::new();
    let (verts_1x, _, _, _) = tessellate_scene_for_surface_with_scale_batched(
        &text_scene,
        GpuResourceLimits::default(),
        &mut atlas,
        200,
        200,
        1.0,
    );
    let (verts_2x, _, _, _) = tessellate_scene_for_surface_with_scale_batched(
        &text_scene,
        GpuResourceLimits::default(),
        &mut atlas,
        400,
        400,
        2.0,
    );
    let ndc_w_1x = (verts_1x[1].position[0] - verts_1x[0].position[0]).abs();
    let ndc_w_2x = (verts_2x[1].position[0] - verts_2x[0].position[0]).abs();
    assert!((ndc_w_1x - ndc_w_2x).abs() < 1e-4);
}

fn check_wgpu_readback_staging_reuse(scene: &PaintScene) {
    let mut gpu = WgpuRenderer::try_new(
        64,
        64,
        GpuResourceLimits {
            max_viewport_dimension: 0,
            ..GpuResourceLimits::default()
        },
    )
    .expect("wgpu adapter required");
    assert!(gpu.framebuffer_rgba().is_none());
    assert_eq!(gpu.readback_staging_allocations(), 0);
    gpu.render_scene(scene);
    assert_eq!(gpu.target_size(), (1, 1));
    let _ = gpu.framebuffer_rgba().expect("first readback");
    assert_eq!(gpu.readback_staging_allocations(), 1);
    gpu.render_scene(scene);
    let _ = gpu.framebuffer_rgba().expect("second readback");
    assert_eq!(gpu.readback_staging_allocations(), 1);
}

#[test]
fn tiny_skia_blits_color_emoji_rgba_and_span_glyph_color() {
    let mut scene = PaintScene::new(64, 64, Color::BLACK);
    let emoji_rgba = vec![20_u8, 180, 240, 255];
    let color_glyph = krui_scene::PositionedGlyph {
        cache_key: 501,
        x: 0.0,
        y: 0.0,
        width: 1,
        height: 1,
        is_notdef: false,
        is_color: true,
        span_index: 0,
        char_start: 0,
        char_end: 1,
        glyph_color: None,
    };
    let span_glyph = krui_scene::PositionedGlyph {
        cache_key: 502,
        x: 10.0,
        y: 0.0,
        width: 1,
        height: 1,
        is_notdef: false,
        is_color: false,
        span_index: 1,
        char_start: 1,
        char_end: 2,
        glyph_color: Some(Color {
            r: 250,
            g: 90,
            b: 40,
            a: 255,
        }),
    };
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 5.0,
        origin_y: 5.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: std::sync::Arc::from([color_glyph, span_glyph]),
        glyph_source: Some(std::sync::Arc::new(
            krui_scene::InlineGlyphSource::from_entries([
                (
                    501,
                    krui_scene::DecodedGlyphBitmap {
                        alpha_mask: std::sync::Arc::from([255_u8]),
                        color_rgba: Some(std::sync::Arc::from(emoji_rgba)),
                        is_color: true,
                    },
                ),
                (502, solid_glyph_bitmap(1)),
            ]),
        )),
    });

    let mut cpu = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    cpu.render_scene(&scene);
    let fb = cpu.framebuffer_rgba().expect("framebuffer");
    let emoji_px = (5 * 64 + 5) * 4;
    assert_eq!(&fb[emoji_px..emoji_px + 4], &[20, 180, 240, 255]);
    let span_px = (5 * 64 + 15) * 4;
    assert_eq!(&fb[span_px..span_px + 4], &[250, 90, 40, 255]);
}

#[test]
fn non_srgb_mask_glyph_applies_luminance_gamma_correction_and_preserves_endpoints() {
    let mask_glyph = |key: u64, x: f32| krui_scene::PositionedGlyph {
        cache_key: key,
        x,
        y: 0.0,
        width: 3,
        height: 1,
        is_notdef: false,
        is_color: false,
        span_index: 0,
        char_start: 0,
        char_end: 1,
        glyph_color: None,
    };
    let ramp = krui_scene::DecodedGlyphBitmap {
        alpha_mask: std::sync::Arc::from([0_u8, 128, 255]),
        color_rgba: None,
        is_color: false,
    };

    let mut light_scene = PaintScene::new(16, 8, Color::BLACK);
    light_scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 2.0,
        origin_y: 2.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: std::sync::Arc::from([mask_glyph(910, 0.0)]),
        glyph_source: Some(std::sync::Arc::new(krui_scene::InlineGlyphSource::single(
            910,
            ramp.clone(),
        ))),
    });
    let mut cpu_light = TinySkiaRenderer::new(16, 8, GpuResourceLimits::default());
    cpu_light.render_scene(&light_scene);
    let fb_light = cpu_light.framebuffer_rgba().expect("cpu light fb");
    let px_l = |x: usize| fb_light[(2 * 16 + x) * 4];
    assert_eq!(px_l(2), 0);
    assert!(
        px_l(3) > 155,
        "expected gamma-boosted white-on-black 50% coverage > 155, got {}",
        px_l(3)
    );
    assert_eq!(px_l(4), 255);

    let mut dark_scene = PaintScene::new(16, 8, Color::WHITE);
    dark_scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 2.0,
        origin_y: 2.0,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::BLACK,
        glyphs: std::sync::Arc::from([mask_glyph(911, 0.0)]),
        glyph_source: Some(std::sync::Arc::new(krui_scene::InlineGlyphSource::single(
            911, ramp,
        ))),
    });
    let mut cpu_dark = TinySkiaRenderer::new(16, 8, GpuResourceLimits::default());
    cpu_dark.render_scene(&dark_scene);
    let fb_dark = cpu_dark.framebuffer_rgba().expect("cpu dark fb");
    let px_d = |x: usize| fb_dark[(2 * 16 + x) * 4];
    assert_eq!(px_d(2), 255);
    assert!(
        px_d(3) > 135,
        "expected gamma-lightened black-on-white 50% coverage > 135, got {}",
        px_d(3)
    );
    assert_eq!(px_d(4), 0);

    let mut gpu =
        WgpuRenderer::try_new(16, 8, GpuResourceLimits::default()).expect("wgpu adapter required");
    let _ = gpu.render_scene(&light_scene);
    let gfb = gpu.framebuffer_rgba().expect("gpu light fb");
    let gpx = |x: usize| gfb[(2 * 16 + x) * 4];
    assert_eq!(gpx(2), 0);
    assert!(
        gpx(3) > 155,
        "expected GPU gamma-boosted white-on-black 50% coverage > 155, got {}",
        gpx(3)
    );
    assert_eq!(gpx(4), 255);

    let _ = gpu.render_scene(&dark_scene);
    let gfb_d = gpu.framebuffer_rgba().expect("gpu dark fb");
    let gpx_d = |x: usize| gfb_d[(2 * 16 + x) * 4];
    assert_eq!(gpx_d(2), 255);
    assert!(
        gpx_d(3) > 135,
        "expected GPU gamma-lightened black-on-white 50% coverage > 135, got {}",
        gpx_d(3)
    );
    assert_eq!(gpx_d(4), 0);
}

#[test]
fn single_snap_glyph_spacing_stays_constant_across_fractional_origins() {
    let spacing_px = 8_i32;
    for scale in [1.25_f32, 1.5_f32] {
        let g1 = krui_scene::PositionedGlyph {
            cache_key: 920,
            x: 0.0,
            y: 0.0,
            width: 1,
            height: 1,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        };
        let g2 = krui_scene::PositionedGlyph {
            cache_key: 921,
            x: spacing_px as f32 / scale,
            y: 0.0,
            ..g1
        };
        for origin_x in [10.0_f32, 10.25, 10.333, 10.4, 10.5] {
            let mut scene = PaintScene::new(48, 16, Color::BLACK);
            scene.scale_factor = scale;
            scene.primitives.push(DrawPrimitive::TextGlyphs {
                origin_x,
                origin_y: 4.0,
                clip: None,
                clip_radius: 0.0,
                clip_radii: [0.0; 4],
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                color: Color::WHITE,
                glyphs: std::sync::Arc::from([g1, g2]),
                glyph_source: Some(std::sync::Arc::new(
                    krui_scene::InlineGlyphSource::from_entries([
                        (920, solid_glyph_bitmap(1)),
                        (921, solid_glyph_bitmap(1)),
                    ]),
                )),
            });
            let mut cpu = TinySkiaRenderer::new(48, 16, GpuResourceLimits::default());
            cpu.render_scene(&scene);
            let pw = cpu.physical_width() as usize;
            let fb = cpu.framebuffer_rgba().expect("fb");
            let py = (4.0 * scale).round() as usize;
            let lit_xs: Vec<usize> = (0..pw).filter(|&x| fb[(py * pw + x) * 4] > 200).collect();
            assert_eq!(
                lit_xs.len(),
                2,
                "scale={scale} origin={origin_x}: expected 2 lit glyph pixels, got {lit_xs:?}"
            );
            assert_eq!(
                (lit_xs[1] - lit_xs[0]) as i32,
                spacing_px,
                "scale={scale} origin={origin_x}: expected constant {spacing_px}px spacing, got {lit_xs:?}"
            );
        }
    }
}
