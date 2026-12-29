//! Low-power CPU rasterizer backend built on `tiny-skia` with cached clip `Mask`s,
//! pooled `PushLayer`/`PopLayer` compositing, exact inset borders, gradients, shadows, and blur.

mod png_export;
mod renderer_state;
mod rgb565_dither;
mod scene_dispatch;
mod tiny_skia_batch;
mod tiny_skia_blur;
pub(crate) mod tiny_skia_canvas;
mod tiny_skia_clip_cache;
mod tiny_skia_conic;
mod tiny_skia_damage;
mod tiny_skia_effects;
mod tiny_skia_filter;
mod tiny_skia_glyphs;
mod tiny_skia_images;
mod tiny_skia_layer_bounds;
mod tiny_skia_perspective;
mod tiny_skia_prim;
mod tiny_skia_radial;
mod tiny_skia_shadow_cache;
mod tiny_skia_shapes;

#[cfg(feature = "gpu")]
pub(crate) use png_export::save_premultiplied_rgba_png;
pub use renderer_state::TinySkiaRenderer;
pub use rgb565_dither::convert_rgba8_to_rgb565_le_dithered;
pub use tiny_skia_damage::DamagedRenderReport;

#[cfg(test)]
use crate::RendererBackend;
#[cfg(test)]
use krui_scene::GpuResourceLimits;
#[cfg(test)]
use krui_scene::{DrawPrimitive, PaintScene};
#[cfg(test)]
use krui_style::Affine2;
#[cfg(test)]
use krui_style::Color;
#[cfg(test)]
use krui_style::LayoutRect;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixmap_allocates_lazily_until_first_render() {
        let mut r = TinySkiaRenderer::new(128, 96, GpuResourceLimits::default());
        assert_eq!(r.physical_width(), 128);
        assert_eq!(r.physical_height(), 96);
        assert!(r.framebuffer_dimensions().is_none());
        assert!(r.framebuffer_rgba().is_none());
        assert!(r.save_png("unused_before_render.png").is_err());

        let scene = PaintScene::new(
            128,
            96,
            Color {
                r: 12,
                g: 24,
                b: 36,
                a: 255,
            },
        );
        let _ = r.render_scene(&scene);
        assert_eq!(r.framebuffer_dimensions(), Some((128, 96)));
        let fb = r.framebuffer_rgba().expect("rendered framebuffer");
        assert_eq!(fb.len(), 128 * 96 * 4);
        assert_eq!(&fb[0..4], &[12, 24, 36, 255]);
    }

    #[test]
    fn trim_idle_resources_clears_scratch_caches_and_preserves_framebuffer() {
        let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
        let mut scene = PaintScene::new(64, 64, Color::WHITE);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 4.0,
                y: 4.0,
                width: 40.0,
                height: 40.0,
            },
            clip: Some(LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            }),
            clip_radius: 8.0,
            clip_radii: [8.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::BLACK,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 4.0,
            corner_radii: [4.0; 4],
            box_shadow: None,
            backdrop_blur_px: 0.0,
        });
        let _ = r.render_scene(&scene);
        let (hits_before, allocs_before) = r.clip_mask_stats();
        assert!(allocs_before >= 1);
        r.trim_idle_resources();
        assert!(r.layer_pool.len() <= 1);
        assert!(r.framebuffer_rgba().is_some());
        let _ = r.render_scene(&scene);
        let (hits_after, allocs_after) = r.clip_mask_stats();
        assert_eq!(hits_after, hits_before);
        assert!(allocs_after > allocs_before);
    }
}
