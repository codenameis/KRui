//! Round 7 regression tests for `krui-renderer`.

#![forbid(unsafe_code)]

use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color, DamageRect};
use krui_ui_types::{CanvasCommand, PathSegment};

fn styled_box(
    rect: LayoutRect,
    transform: Affine2,
    opacity: f32,
    box_shadow: Option<BoxShadow>,
) -> DrawPrimitive {
    DrawPrimitive::StyledBox {
        rect,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform,
        opacity,
        background_color: Color::rgb(20, 120, 220),
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow,
        backdrop_blur_px: 0.0,
    }
}

#[test]
fn tiny_skia_nan_opacity_renders_transparent_without_black_fallback() {
    let bg = Color::rgb(240, 240, 240);
    let mut scene = PaintScene::new(64, 64, bg);
    scene.primitives.push(styled_box(
        LayoutRect {
            x: 8.0,
            y: 8.0,
            width: 32.0,
            height: 32.0,
        },
        Affine2::IDENTITY,
        f32::NAN,
        None,
    ));
    let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let _ = r.render_scene(&scene);
    let fb = r.framebuffer_rgba().expect("framebuffer");
    let center = ((24 * 64 + 24) * 4) as usize;
    assert_eq!(&fb[center..center + 4], &[bg.r, bg.g, bg.b, bg.a]);
}

#[test]
fn tiny_skia_scaled_box_shadow_partial_damage_matches_full_render() {
    let bg = Color::rgb(245, 245, 245);
    let mut scene = PaintScene::new(520, 420, bg);
    scene.primitives.push(styled_box(
        LayoutRect {
            x: 100.0,
            y: 100.0,
            width: 20.0,
            height: 20.0,
        },
        Affine2::scale(3.0, 3.0),
        1.0,
        Some(BoxShadow {
            offset_x: 20.0,
            offset_y: 0.0,
            blur_radius: 10.0,
            spread_radius: 0.0,
            color: Color::rgba(0, 0, 0, 180),
            inset: false,
        }),
    ));
    let mut full = TinySkiaRenderer::new(520, 420, GpuResourceLimits::default());
    let _ = full.render_scene(&scene);
    let full_fb = full.framebuffer_rgba().expect("full fb").to_vec();

    let mut partial = TinySkiaRenderer::new(520, 420, GpuResourceLimits::default());
    let _ = partial.render_scene(&scene);
    // Dirty far-shadow region well past unscaled shadow bound (x = 414) but inside scaled bound (x <= 486).
    let _ = partial.render_scene_damaged(&scene, &[DamageRect::new(425, 310, 40, 40)]);
    let part_fb = partial.framebuffer_rgba().expect("partial fb");
    assert_eq!(part_fb, full_fb.as_slice());
}

#[test]
fn tiny_skia_extreme_coords_and_non_finite_canvas_path_do_not_panic() {
    let mut scene = PaintScene::new(64, 64, Color::rgb(255, 255, 255));
    scene.primitives.push(styled_box(
        LayoutRect {
            x: 1e20,
            y: -1e20,
            width: 1e10,
            height: 1e10,
        },
        Affine2::IDENTITY,
        1.0,
        Some(BoxShadow {
            offset_x: 1e12,
            offset_y: -1e12,
            blur_radius: 1e10,
            spread_radius: 0.0,
            color: Color::BLACK,
            inset: false,
        }),
    ));
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: vec![CanvasCommand::FillPath {
            segments: vec![
                PathSegment::MoveTo(f32::NAN, 0.0),
                PathSegment::LineTo(f32::INFINITY, 10.0),
                PathSegment::Close,
            ],
            fill_rule: krui_ui_types::CanvasFillRule::NonZero,
            color: Color::rgb(255, 0, 0),
        }]
        .into(),
    });
    let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let stats = r.render_scene(&scene);
    assert!(stats.draw_primitives_submitted >= 1);
}

#[test]
fn tiny_skia_overlapping_prim_across_rects_is_charged_once() {
    let limits = GpuResourceLimits {
        max_viewport_dimension: 512,
        max_draw_commands_per_frame: 100,
        max_vertices_per_frame: 4,
        max_indices_per_frame: 6,
    };
    let bg = Color::rgb(15, 20, 25);
    let mut base = PaintScene::new(200, 100, bg);
    base.primitives.push(styled_box(
        LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 140.0,
            height: 40.0,
        },
        Affine2::IDENTITY,
        1.0,
        None,
    ));

    let mut updated = base.clone();
    if let DrawPrimitive::StyledBox {
        background_color, ..
    } = &mut updated.primitives[0]
    {
        *background_color = Color::rgb(220, 40, 60);
    }

    let mut renderer = TinySkiaRenderer::new(200, 100, limits);
    let _ = renderer.render_scene(&base);
    let stats = renderer.render_scene_damaged(
        &updated,
        &[
            DamageRect::new(10, 10, 20, 20),
            DamageRect::new(120, 10, 20, 20),
        ],
    );
    assert_eq!(stats.vertices_generated, 4);
    assert_eq!(stats.indices_generated, 6);
    assert_eq!(stats.draw_primitives_submitted, 1);
    assert_eq!(stats.draw_primitives_clamped, 0);

    let fb = renderer.framebuffer_rgba().expect("framebuffer");
    let left_px = ((20 * 200 + 20) * 4) as usize;
    let right_px = ((20 * 200 + 130) * 4) as usize;
    assert_eq!(&fb[left_px..left_px + 4], &[220, 40, 60, 255]);
    assert_eq!(&fb[right_px..right_px + 4], &[220, 40, 60, 255]);
}

#[test]
fn tiny_skia_stacked_gradients_apply_group_opacity_without_double_blend() {
    let mut scene = PaintScene::new(64, 64, Color::BLACK);
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 0.5,
        background_color: Color::TRANSPARENT,
        background_gradient: Some(krui_style::LinearGradient::two_stop(
            180.0,
            Color::rgb(255, 0, 0),
            Color::rgb(255, 0, 0),
        )),
        radial_gradient: Some(krui_scene::ResolvedRadialGradient {
            center_dx: 0.0,
            center_dy: 0.0,
            radius_x: 32.0,
            radius_y: 32.0,
            inner_color: Color::rgb(0, 0, 255),
            outer_color: Color::rgb(0, 0, 255),
            inner_stop: 0.0,
            outer_stop: 1.0,
            extra_stops: krui_style::GradientStopsRef::Empty,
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
    let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let _ = r.render_scene(&scene);
    let fb = r.framebuffer_rgba().expect("framebuffer");
    let c = ((32 * 64 + 32) * 4) as usize;
    assert_eq!(fb[c], 0, "red bled through opaque blue stacked gradient");
    assert!(
        (fb[c + 2] as i32 - 128).abs() <= 2,
        "expected ~128 blue channel, got {}",
        fb[c + 2]
    );
}

#[test]
fn round10_repeating_two_stop_linear_reversed_radial_and_clamped_damage_dim() {
    let mut scene = PaintScene::new(100, 20, Color::BLACK);
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 20.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::TRANSPARENT,
        background_gradient: Some(krui_style::LinearGradient {
            repeating: true,
            angle_deg: 90.0,
            stop_positions: [0.0, 0.0, 0.25],
            start_color: Color::rgb(255, 0, 0),
            mid_color: None,
            end_color: Color::rgb(0, 0, 255),
            extra_stops: krui_style::GradientStopsRef::Empty,
        }),
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    let mut r = TinySkiaRenderer::new(100, 20, GpuResourceLimits::default());
    let _ = r.render_scene(&scene);
    let fb = r.framebuffer_rgba().expect("framebuffer");
    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 100 + x) * 4;
        [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
    };
    assert!(
        px(27, 10)[0] > px(27, 10)[2],
        "expected repeated red at x=27: {:?}",
        px(27, 10)
    );
    assert!(
        px(22, 10)[2] > px(22, 10)[0],
        "expected blue near end of 25px period: {:?}",
        px(22, 10)
    );
}

#[test]
fn round10_reversed_radial_and_clamped_damage_dim() {
    let mut rad_scene = PaintScene::new(64, 64, Color::BLACK);
    rad_scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: std::sync::Arc::from(vec![CanvasCommand::FillGradient {
            segments: vec![
                PathSegment::MoveTo(0.0, 0.0),
                PathSegment::LineTo(64.0, 0.0),
                PathSegment::LineTo(64.0, 64.0),
                PathSegment::LineTo(0.0, 64.0),
                PathSegment::Close,
            ],
            fill_rule: krui_ui_types::CanvasFillRule::NonZero,
            alpha: 1.0,
            gradient: krui_ui_types::CanvasGradient::Radial {
                x0: 32.0,
                y0: 32.0,
                r0: 30.0,
                x1: 32.0,
                y1: 32.0,
                r1: 0.0,
                stops: vec![
                    krui_ui_types::CanvasGradientStop {
                        offset: 0.0,
                        color: Color::rgb(255, 0, 0),
                    },
                    krui_ui_types::CanvasGradientStop {
                        offset: 1.0,
                        color: Color::rgb(0, 0, 255),
                    },
                ],
            },
        }]),
    });
    let mut rr = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let _ = rr.render_scene(&rad_scene);
    let rfb = rr.framebuffer_rgba().expect("radial fb");
    let center = (32 * 64 + 32) * 4;
    let outer = (32 * 64 + 60) * 4;
    assert!(
        rfb[center + 2] > rfb[center],
        "expected blue center in reversed radial"
    );
    assert!(
        rfb[outer] > rfb[outer + 2],
        "expected red outer ring in reversed radial"
    );

    let small_limits = GpuResourceLimits {
        max_viewport_dimension: 32,
        ..GpuResourceLimits::default()
    };
    let mut clamped_r = TinySkiaRenderer::new(64, 64, small_limits);
    let _ = clamped_r.render_scene(&rad_scene);
    assert_eq!(clamped_r.framebuffer_dimensions(), Some((32, 32)));
    let _ = clamped_r.render_scene_damaged(&rad_scene, &[DamageRect::new(0, 0, 10, 10)]);
    assert_eq!(clamped_r.framebuffer_dimensions(), Some((32, 32)));
}

#[test]
fn round11_offcenter_reversed_radial_inset_group_and_infinite_thresholds() {
    let mut rad_scene = PaintScene::new(64, 64, Color::BLACK);
    rad_scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: std::sync::Arc::from(vec![CanvasCommand::FillGradient {
            segments: vec![
                PathSegment::MoveTo(0.0, 0.0),
                PathSegment::LineTo(64.0, 0.0),
                PathSegment::LineTo(64.0, 64.0),
                PathSegment::LineTo(0.0, 64.0),
                PathSegment::Close,
            ],
            fill_rule: krui_ui_types::CanvasFillRule::NonZero,
            alpha: 1.0,
            gradient: krui_ui_types::CanvasGradient::Radial {
                x0: 10.0,
                y0: 32.0,
                r0: 30.0,
                x1: 25.0,
                y1: 32.0,
                r1: 5.0,
                stops: vec![
                    krui_ui_types::CanvasGradientStop {
                        offset: 0.0,
                        color: Color::rgb(255, 0, 0),
                    },
                    krui_ui_types::CanvasGradientStop {
                        offset: 1.0,
                        color: Color::rgb(0, 0, 255),
                    },
                ],
            },
        }]),
    });
    let mut rr = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let _ = rr.render_scene(&rad_scene);
    let rfb = rr.framebuffer_rgba().expect("radial fb");
    let end_center = (32 * 64 + 25) * 4;
    let far_right = (32 * 64 + 58) * 4;
    assert!(rfb[end_center + 2] > rfb[end_center], "blue at (25, 32)");
    assert!(rfb[far_right] > rfb[far_right + 2], "red outside r0");
}

#[test]
fn round11_inset_shadow_group_opacity_and_infinite_blur_guard() {
    // Translucent stacked gradient + opaque inset shadow must composite once as a group.
    let mut grp = PaintScene::new(64, 64, Color::rgb(255, 255, 255));
    grp.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 8.0,
            y: 8.0,
            width: 48.0,
            height: 48.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 0.5,
        background_color: Color::rgb(255, 0, 0),
        background_gradient: Some(krui_style::LinearGradient {
            repeating: false,
            angle_deg: 0.0,
            stop_positions: [0.0, 0.5, 1.0],
            start_color: Color::rgb(255, 0, 0),
            mid_color: None,
            end_color: Color::rgb(255, 0, 0),
            extra_stops: krui_style::GradientStopsRef::Empty,
        }),
        radial_gradient: Some(krui_scene::ResolvedRadialGradient {
            center_dx: 0.0,
            center_dy: 0.0,
            radius_x: 32.0,
            radius_y: 32.0,
            inner_color: Color::rgb(255, 0, 0),
            outer_color: Color::rgb(255, 0, 0),
            inner_stop: 0.0,
            outer_stop: 1.0,
            extra_stops: krui_style::GradientStopsRef::Empty,
            repeating: false,
        }),
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 4.0,
        corner_radii: [4.0; 4],
        box_shadow: Some(krui_style::BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: 48.0,
            color: Color::rgb(0, 0, 255),
            inset: true,
        }),
        backdrop_blur_px: f32::INFINITY,
    });
    let mut gr = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
    let _ = gr.render_scene(&grp);
    let gfb = gr.framebuffer_rgba().expect("group fb");
    let px = (32 * 64 + 32) * 4;
    // Expected single 0.5 composite of opaque blue over white -> R ~= 128, B ~= 255 (not R < 90 double-blend).
    assert!(
        gfb[px] >= 115 && gfb[px + 2] >= 245,
        "got {:?}",
        &gfb[px..px + 4]
    );
}

#[test]
fn round12_renderer_gradients_and_canvas_bounds() {
    let mut lin = PaintScene::new(100, 20, Color::BLACK);
    lin.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 20.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::TRANSPARENT,
        background_gradient: Some(krui_style::LinearGradient {
            repeating: true,
            angle_deg: 90.0,
            stop_positions: [0.25, f32::NAN, 0.5],
            start_color: Color::rgb(255, 0, 0),
            mid_color: None,
            end_color: Color::rgb(0, 0, 255),
            extra_stops: krui_style::GradientStopsRef::Empty,
        }),
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    let mut lr = TinySkiaRenderer::new(100, 20, GpuResourceLimits::default());
    let _ = lr.render_scene(&lin);
    let lfb = lr.framebuffer_rgba().expect("lin fb");
    let at_25 = (10 * 100 + 26) * 4;
    let at_48 = (10 * 100 + 48) * 4;
    assert!(lfb[at_25] > lfb[at_25 + 2], "red at repeat start x=26");
    assert!(lfb[at_48 + 2] > lfb[at_48], "blue near repeat end x=48");

    let mut conic = PaintScene::new(32, 32, Color::rgb(10, 20, 30));
    conic.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 32.0,
            height: 32.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::TRANSPARENT,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: Some(krui_scene::ResolvedConicGradient {
            from_angle_deg: 0.0,
            center_dx: 0.0,
            center_dy: 0.0,
            repeating: true,
            stops: krui_style::GradientStopsRef::Empty,
        }),
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    let mut cr = TinySkiaRenderer::new(32, 32, GpuResourceLimits::default());
    let _ = cr.render_scene(&conic);
    let cfb = cr.framebuffer_rgba().expect("conic fb");
    assert_eq!(&cfb[0..4], &[10, 20, 30, 255]);
}

#[test]
fn round14_renderer_wave_c_regressions() {
    let bg = Color::rgb(10, 20, 30);
    let mut scene = PaintScene::new(100, 100, bg);
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
        clip: Some(LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 20.0,
        }),
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::rgb(255, 0, 0),
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: Some(krui_style::BoxShadow {
            offset_x: f32::NAN,
            offset_y: 0.0,
            blur_radius: 4.0,
            spread_radius: f32::NAN,
            color: Color::BLACK,
            inset: false,
        }),
        backdrop_blur_px: 0.0,
    });
    let mut r = TinySkiaRenderer::new(100, 100, GpuResourceLimits::default());
    let _ = r.render_scene(&scene);
    let fb = r.framebuffer_rgba().expect("fb");
    let px = (50 * 100 + 50) * 4;
    assert_eq!(&fb[px..px + 4], &[10, 20, 30, 255]);

    r.trim_idle_resources();
    let _ = r.render_scene(&scene);
    let fb2 = r.framebuffer_rgba().expect("fb2");
    assert_eq!(&fb2[px..px + 4], &[10, 20, 30, 255]);
}
