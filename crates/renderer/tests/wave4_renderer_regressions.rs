//! Wave 4A regression tests for `krui-renderer` (CPU `TinySkia` + GPU tessellation/cache/atlas).

#![forbid(unsafe_code)]

use krui_renderer::{GlyphAtlasPacker, RendererBackend, TinySkiaRenderer};
use krui_scene::{
    DrawPrimitive, GpuResourceLimits, PaintScene, ResolvedRadialGradient, ScrollShiftHint,
};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DamageRect};

fn solid_box(x: f32, y: f32, w: f32, h: f32, bg: Color) -> DrawPrimitive {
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
        background_color: bg,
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

#[test]
fn tiny_skia_nan_scale_factor_sanitizes_to_one() {
    let mut nan_scene = PaintScene::new(100, 80, Color::rgb(12, 24, 36));
    nan_scene.scale_factor = f32::NAN;
    nan_scene
        .primitives
        .push(solid_box(10.0, 10.0, 40.0, 30.0, Color::rgb(220, 80, 40)));

    let mut ref_scene = nan_scene.clone();
    ref_scene.scale_factor = 1.0;

    let mut nan_renderer = TinySkiaRenderer::new(100, 80, GpuResourceLimits::default());
    let _ = nan_renderer.render_scene(&nan_scene);
    assert_eq!(nan_renderer.framebuffer_dimensions(), Some((100, 80)));

    let mut ref_renderer = TinySkiaRenderer::new(100, 80, GpuResourceLimits::default());
    let _ = ref_renderer.render_scene(&ref_scene);
    assert_eq!(
        nan_renderer.framebuffer_rgba().expect("nan rgba"),
        ref_renderer.framebuffer_rgba().expect("ref rgba")
    );
}

#[test]
fn tiny_skia_damaged_enforces_frame_wide_vertex_budget_across_rects() {
    let limits = GpuResourceLimits {
        max_viewport_dimension: 512,
        max_draw_commands_per_frame: 100,
        max_vertices_per_frame: 4,
        max_indices_per_frame: 6,
    };
    let mut base = PaintScene::new(200, 150, Color::rgb(20, 20, 20));
    base.primitives
        .push(solid_box(10.0, 10.0, 20.0, 20.0, Color::rgb(40, 120, 200)));
    base.primitives
        .push(solid_box(120.0, 80.0, 20.0, 20.0, Color::rgb(200, 120, 40)));

    let mut updated = base.clone();
    updated.primitives[0] = solid_box(10.0, 10.0, 20.0, 20.0, Color::rgb(255, 0, 0));
    updated.primitives[1] = solid_box(120.0, 80.0, 20.0, 20.0, Color::rgb(0, 255, 0));

    let mut renderer = TinySkiaRenderer::new(200, 150, limits);
    let _ = renderer.render_scene(&base);
    let stats = renderer.render_scene_damaged(
        &updated,
        &[
            DamageRect::new(10, 10, 20, 20),
            DamageRect::new(120, 80, 20, 20),
        ],
    );
    assert_eq!(stats.vertices_generated, 4);
    assert_eq!(stats.indices_generated, 6);
    assert_eq!(stats.draw_primitives_submitted, 1);
    assert_eq!(stats.draw_primitives_clamped, 1);
}

#[test]
fn tiny_skia_empty_dirty_with_scroll_shift_and_large_jump_match_full_render() {
    let mut base = PaintScene::new(160, 120, Color::rgb(15, 18, 24));
    base.primitives
        .push(solid_box(20.0, 20.0, 40.0, 40.0, Color::rgb(30, 180, 90)));

    let mut scrolled = PaintScene::new(160, 120, Color::rgb(15, 18, 24));
    scrolled
        .primitives
        .push(solid_box(80.0, 20.0, 40.0, 40.0, Color::rgb(210, 60, 90)));

    let mut full = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
    let _ = full.render_scene(&scrolled);
    let full_px = full.framebuffer_rgba().expect("full rgba").to_vec();

    // Case 1: empty dirty_rects + valid ScrollShiftHint must fall back to full render.
    let mut empty_dirty = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
    let _ = empty_dirty.render_scene(&base);
    let _ = empty_dirty.render_scene_damaged_with_shifts(
        &scrolled,
        &[],
        &[ScrollShiftHint {
            clip_rect_px: DamageRect::new(0, 0, 120, 100),
            dx_px: -10,
            dy_px: 0,
        }],
    );
    assert_eq!(
        empty_dirty.framebuffer_rgba().expect("empty dirty rgba"),
        full_px.as_slice()
    );

    // Case 2: scroll jump >= clip.width must fall back to full render.
    let mut large_jump = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
    let _ = large_jump.render_scene(&base);
    let _ = large_jump.render_scene_damaged_with_shifts(
        &scrolled,
        &[DamageRect::new(80, 20, 10, 10)],
        &[ScrollShiftHint {
            clip_rect_px: DamageRect::new(0, 0, 60, 100),
            dx_px: -80,
            dy_px: 0,
        }],
    );
    assert_eq!(
        large_jump.framebuffer_rgba().expect("large jump rgba"),
        full_px.as_slice()
    );
}

#[test]
fn tiny_skia_radial_gradient_nan_inner_stop_renders_without_panic() {
    let clear = Color::rgb(10, 10, 10);
    let mut scene = PaintScene::new(80, 80, clear);
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 60.0,
            height: 60.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::TRANSPARENT,
        background_gradient: None,
        radial_gradient: Some(ResolvedRadialGradient {
            center_dx: 0.0,
            center_dy: 0.0,
            radius_x: 30.0,
            radius_y: 30.0,
            inner_color: Color::rgb(255, 80, 0),
            outer_color: Color::rgb(0, 80, 255),
            inner_stop: f32::NAN,
            outer_stop: 1.0,
            extra_stops: Default::default(),
            repeating: false,
        }),
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });

    let mut renderer = TinySkiaRenderer::new(80, 80, GpuResourceLimits::default());
    let _ = renderer.render_scene(&scene);
    let px = renderer.framebuffer_rgba().expect("radial rgba");
    let center = (40 * 80 + 40) * 4;
    assert_ne!(&px[center..center + 3], &[clear.r, clear.g, clear.b]);
}

#[test]
fn glyph_atlas_packer_rejects_overflowing_width() {
    let mut packer = GlyphAtlasPacker::new();
    assert_eq!(packer.pack_glyph_by_key(1, u32::MAX - 2, 16, &[]), None);
}

#[cfg(feature = "gpu")]
mod gpu_tests {
    use krui_renderer::{AtlasPackError, CanvasMeshCache, CanvasTessellateSpec, DualGlyphAtlas};
    use krui_scene::GpuResourceLimits;
    use krui_style::LayoutRect;
    use krui_style::{Affine2, Color};
    use krui_ui_types::{
        CanvasCommand, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
        CanvasStrokePaint,
    };
    use std::sync::Arc;

    fn base_spec(opacity: f32, max_verts: usize) -> CanvasTessellateSpec {
        CanvasTessellateSpec {
            viewport: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 40.0,
            },
            surface_scale: 1.0,
            transform: Affine2::IDENTITY,
            opacity,
            logical_vp: (100.0, 40.0),
            limits: GpuResourceLimits {
                max_vertices_per_frame: max_verts,
                ..GpuResourceLimits::default()
            },
        }
    }

    #[test]
    fn dual_glyph_atlas_rejects_overflowing_width() {
        let mut atlas = DualGlyphAtlas::new();
        assert_eq!(
            atlas.try_pack_glyph(1, u32::MAX - 2, 16, false, &[]),
            Err(AtlasPackError::InvalidOrOversized)
        );
    }

    #[test]
    fn canvas_mesh_cache_distinguishes_limits_and_nan_opacity() {
        let cmds: Arc<[CanvasCommand]> = Arc::from([CanvasCommand::FillRect {
            x: 0.0,
            y: 0.0,
            w: 20.0,
            h: 20.0,
            radius: 0.0,
            color: Color::rgb(255, 0, 0),
        }]);
        let mut cache = CanvasMeshCache::new();
        drop(cache.get_or_tessellate(&cmds, base_spec(1.0, 1024)));
        assert_eq!(cache.stats(), (0, 1));
        drop(cache.get_or_tessellate(&cmds, base_spec(1.0, 1024)));
        assert_eq!(cache.stats(), (1, 1));
        drop(cache.get_or_tessellate(&cmds, base_spec(1.0, 2048)));
        assert_eq!(cache.stats(), (1, 2));
        drop(cache.get_or_tessellate(&cmds, base_spec(0.0, 2048)));
        assert_eq!(cache.stats(), (1, 3));
        drop(cache.get_or_tessellate(&cmds, base_spec(f32::NAN, 2048)));
        assert_eq!(cache.stats(), (1, 4));
    }

    #[test]
    fn canvas_polyline_odd_dash_matches_explicit_doubled_dash() {
        let make_cmds = |dash: Vec<f32>| -> Arc<[CanvasCommand]> {
            Arc::from([CanvasCommand::StrokePolyline {
                points: vec![[0.0, 20.0], [36.0, 20.0]],
                line_width: 4.0,
                line_cap: CanvasLineCap::Butt,
                line_join: CanvasLineJoin::Miter,
                paint: CanvasStrokePaint::Solid(Color::rgb(255, 255, 255)),
                dash,
                dash_offset: 0.0,
            }])
        };
        let mut cache = CanvasMeshCache::new();
        let odd = cache.get_or_tessellate(&make_cmds(vec![6.0]), base_spec(1.0, 16_384));
        let doubled = cache.get_or_tessellate(&make_cmds(vec![6.0, 6.0]), base_spec(1.0, 16_384));
        let solid = cache.get_or_tessellate(&make_cmds(vec![]), base_spec(1.0, 16_384));
        assert_eq!(odd.0, doubled.0);
        assert_eq!(odd.1, doubled.1);
        assert!(odd.0.len() > solid.0.len());
    }

    fn assert_split_color_bounds(verts: &[krui_renderer::GpuVertex]) {
        let (mut saw_red, mut saw_green, mut saw_blue) = (false, false, false);
        let pad = 1e-3_f32;
        for v in verts {
            let x = v.position[0];
            if v.color[0] > 0.9 && v.color[1] < 0.1 && v.color[2] < 0.1 {
                saw_red = true;
                assert!(x <= -0.4 + pad, "red leaked past split at x={x}");
            } else if v.color[1] > 0.9 && v.color[0] < 0.1 && v.color[2] < 0.1 {
                saw_green = true;
                assert!(
                    (-0.4 - pad..=0.4 + pad).contains(&x),
                    "green leaked past splits at x={x}"
                );
            } else if v.color[2] > 0.9 && v.color[0] < 0.1 && v.color[1] < 0.1 {
                saw_blue = true;
                assert!(x >= 0.4 - pad, "blue leaked past split at x={x}");
            }
        }
        assert!(saw_red && saw_green && saw_blue);
    }

    #[test]
    fn canvas_polyline_multi_hard_stop_splits_without_interior_cap_bleed() {
        let make_cmds = |stops: Vec<CanvasGradientStop>| -> Arc<[CanvasCommand]> {
            Arc::from([CanvasCommand::StrokePolyline {
                points: vec![[10.0, 20.0], [90.0, 20.0]],
                line_width: 20.0,
                line_cap: CanvasLineCap::Square,
                line_join: CanvasLineJoin::Miter,
                paint: CanvasStrokePaint::Gradient(CanvasGradient::Linear {
                    x0: 10.0,
                    y0: 20.0,
                    x1: 90.0,
                    y1: 20.0,
                    stops,
                }),
                dash: vec![],
                dash_offset: 0.0,
            }])
        };
        let (red, green, blue) = (
            Color::rgb(255, 0, 0),
            Color::rgb(0, 255, 0),
            Color::rgb(0, 0, 255),
        );
        let stop = |offset, color| CanvasGradientStop { offset, color };
        let two_splits = make_cmds(vec![
            stop(0.0, red),
            stop(0.25, red),
            stop(0.25, green),
            stop(0.75, green),
            stop(0.75, blue),
            stop(1.0, blue),
        ]);
        let no_split = make_cmds(vec![stop(0.0, red), stop(1.0, blue)]);
        let mut cache = CanvasMeshCache::new();
        let split_mesh = cache.get_or_tessellate(&two_splits, base_spec(1.0, 16_384));
        let plain_mesh = cache.get_or_tessellate(&no_split, base_spec(1.0, 16_384));
        assert!(split_mesh.0.len() > plain_mesh.0.len());
        assert_split_color_bounds(&split_mesh.0);
    }

    #[test]
    fn diagonal_hard_stop_nan_rect_and_polyline_budget_precheck() {
        let (red, green) = (Color::rgb(255, 0, 0), Color::rgb(0, 255, 0));
        let stop = |offset, color| CanvasGradientStop { offset, color };
        let diag: Arc<[CanvasCommand]> = Arc::from([CanvasCommand::StrokePolyline {
            points: vec![[10.0, 10.0], [90.0, 90.0]],
            line_width: 12.0,
            line_cap: CanvasLineCap::Square,
            line_join: CanvasLineJoin::Miter,
            paint: CanvasStrokePaint::Gradient(CanvasGradient::Linear {
                x0: 10.0,
                y0: 10.0,
                x1: 90.0,
                y1: 90.0,
                stops: vec![
                    stop(0.0, red),
                    stop(0.5, red),
                    stop(0.5, green),
                    stop(1.0, green),
                ],
            }),
            dash: vec![],
            dash_offset: 0.0,
        }]);
        let mut cache = CanvasMeshCache::new();
        let diag_mesh = cache.get_or_tessellate(&diag, base_spec(1.0, 16_384));
        let (mut saw_red, mut saw_green) = (false, false);
        for v in &diag_mesh.0 {
            let px = (v.position[0] + 1.0) * 50.0;
            let py = (1.0 - v.position[1]) * 20.0;
            let seam_sum = px + py;
            if v.color[0] > 0.9 && v.color[1] < 0.1 {
                saw_red = true;
                assert!(
                    seam_sum <= 100.0 + 1e-2,
                    "diag red leaked past seam: ({px}, {py}), sum={seam_sum}"
                );
            } else if v.color[1] > 0.9 && v.color[0] < 0.1 {
                saw_green = true;
                assert!(
                    seam_sum >= 100.0 - 1e-2,
                    "diag green leaked past seam: ({px}, {py}), sum={seam_sum}"
                );
            }
        }
        assert!(saw_red && saw_green);

        let nan_rects: Arc<[CanvasCommand]> = Arc::from([CanvasCommand::FillRectsBatch {
            rects: vec![krui_ui_types::BatchRect {
                x: f32::NAN,
                y: 0.0,
                w: 10.0,
                h: 10.0,
                color: red,
            }],
        }]);
        assert!(
            cache
                .get_or_tessellate(&nan_rects, base_spec(1.0, 16_384))
                .0
                .is_empty()
        );

        let huge_pts: Vec<[f32; 2]> = (0..200).map(|i| [i as f32, 20.0]).collect();
        let huge_line: Arc<[CanvasCommand]> = Arc::from([CanvasCommand::StrokePolyline {
            points: huge_pts,
            line_width: 2.0,
            line_cap: CanvasLineCap::Butt,
            line_join: CanvasLineJoin::Miter,
            paint: CanvasStrokePaint::Solid(red),
            dash: vec![],
            dash_offset: 0.0,
        }]);
        let capped = cache.get_or_tessellate(&huge_line, base_spec(1.0, 100));
        assert!(capped.0.is_empty());
    }
}
