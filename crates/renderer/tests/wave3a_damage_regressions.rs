//! Wave 3A regression tests for partial damage rendering with `box_shadow` and non-64-aligned `wgpu` targets.

#![forbid(unsafe_code)]

use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color, DamageRect};

fn shadow_scene(bg: Color) -> PaintScene {
    let mut scene = PaintScene::new(160, 120, Color::rgba(240, 240, 240, 255));
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 40.0,
            y: 30.0,
            width: 60.0,
            height: 40.0,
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
        border_radius: 4.0,
        corner_radii: [4.0; 4],
        box_shadow: Some(BoxShadow {
            offset_x: 10.0,
            offset_y: 8.0,
            blur_radius: 8.0,
            spread_radius: 2.0,
            color: Color::rgba(0, 0, 0, 160),
            inset: false,
        }),
        backdrop_blur_px: 0.0,
    });
    scene
}

#[test]
fn tiny_skia_damaged_redraw_with_box_shadow_matches_full_render() {
    let initial = shadow_scene(Color::rgb(20, 90, 200));
    let updated = shadow_scene(Color::rgb(220, 60, 40));

    let mut damaged = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
    let _ = damaged.render_scene(&initial);
    let _ = damaged.render_scene_damaged(&updated, &[DamageRect::new(45, 35, 30, 20)]);
    let damaged_px = damaged.framebuffer_rgba().expect("damaged rgba").to_vec();

    let mut full = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
    let _ = full.render_scene(&updated);
    let full_px = full.framebuffer_rgba().expect("full rgba").to_vec();

    assert_eq!(damaged_px, full_px);
}

#[cfg(feature = "gpu")]
#[test]
fn wgpu_non_64_viewport_gaining_backdrop_blur_matches_full_render() {
    let mut damaged = krui_renderer::WgpuRenderer::try_new(200, 150, GpuResourceLimits::default())
        .expect("wgpu adapter required for GPU regression test");
    let mut base = PaintScene::new(200, 150, Color::rgba(25, 40, 80, 255));
    base.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 180.0,
            height: 130.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::rgb(120, 180, 220),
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
    let mut blurred = base.clone();
    blurred.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 60.0,
            y: 45.0,
            width: 80.0,
            height: 60.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 0.8,
        background_color: Color::rgba(255, 255, 255, 140),
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 6.0,
    });
    let _ = damaged.render_scene(&base);
    let _ = damaged.render_scene_damaged(&blurred, &[DamageRect::new(60, 45, 80, 60)], &[]);
    let damaged_px = damaged
        .framebuffer_rgba()
        .expect("wgpu damaged rgba")
        .to_vec();

    let mut full = krui_renderer::WgpuRenderer::try_new(200, 150, GpuResourceLimits::default())
        .expect("wgpu adapter required for GPU regression test");
    let _ = full.render_scene(&blurred);
    let full_px = full.framebuffer_rgba().expect("wgpu full rgba").to_vec();
    assert_eq!(damaged_px, full_px);
}
