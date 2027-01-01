//! Invariant I3 verification: consecutive partial-damage + `ScrollShiftHint` renders on a
//! single persistent target (`TinySkiaRenderer` pixmap, `WgpuRenderer` offscreen target) match
//! a fresh full redraw of the latest snapshot.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene, ScrollShiftHint};
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::DamageRect;

const VP_W: u32 = 240;
const VP_H: u32 = 160;
const SCROLL_DY: i32 = -16;

fn solid_box(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    clip: Option<LayoutRect>,
    color: Color,
) -> DrawPrimitive {
    DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x,
            y,
            width: w,
            height: h,
        },
        clip: clip.map(|r| std::sync::Arc::new(krui_scene::ClipEntry::new(r, [0.0; 4]))),
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: color,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        corner_radii: [0.0; 4],
        effects: None,
    }
}

fn scroll_scene(scroll_offset_y: f32, badge_color: Color) -> PaintScene {
    let mut scene = PaintScene::new(VP_W, VP_H, Color::rgb(16, 20, 28));
    let clip = LayoutRect {
        x: 16.0,
        y: 16.0,
        width: 140.0,
        height: 128.0,
    };
    scene.primitives.push(solid_box(
        clip.x,
        clip.y,
        clip.width,
        clip.height,
        None,
        Color::rgb(28, 34, 46),
    ));
    let palette = [
        Color::rgb(59, 130, 246),
        Color::rgb(16, 185, 129),
        Color::rgb(245, 158, 11),
        Color::rgb(239, 68, 68),
        Color::rgb(139, 92, 246),
        Color::rgb(236, 72, 153),
    ];
    for (idx, color) in palette.into_iter().enumerate() {
        let y = 24.0 + (idx as f32) * 28.0 + scroll_offset_y;
        scene
            .primitives
            .push(solid_box(24.0, y, 124.0, 20.0, Some(clip), color));
    }
    scene
        .primitives
        .push(solid_box(176.0, 24.0, 44.0, 44.0, None, badge_color));
    scene
}

fn max_channel_diff(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len(), "framebuffer byte sizes must match");
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

#[test]
fn tiny_skia_consecutive_damage_and_scroll_shift_matches_full_redraw() {
    let f0 = scroll_scene(0.0, Color::rgb(100, 120, 240));
    let f1 = scroll_scene(SCROLL_DY as f32, Color::rgb(220, 80, 90));
    let f2 = scroll_scene((SCROLL_DY * 2) as f32, Color::rgb(40, 200, 120));

    let shift = ScrollShiftHint {
        clip_rect_px: DamageRect::new(16, 16, 140, 128),
        dx_px: 0,
        dy_px: SCROLL_DY,
    };
    let strip = DamageRect::new(16, 128, 140, 16);
    let badge = DamageRect::new(176, 24, 44, 44);

    let mut inc = TinySkiaRenderer::new(VP_W, VP_H, GpuResourceLimits::default());
    inc.render_scene(&f0);
    let r1 = inc.render_scene_damaged_with_shifts_report(&f1, &[strip, badge], &[shift]);
    assert!(!r1.did_full_redraw, "frame 1 should take incremental path");
    let r2 = inc.render_scene_damaged_with_shifts_report(&f2, &[strip, badge], &[shift]);
    assert!(!r2.did_full_redraw, "frame 2 should take incremental path");

    let mut full = TinySkiaRenderer::new(VP_W, VP_H, GpuResourceLimits::default());
    full.render_scene(&f2);

    let diff = max_channel_diff(
        inc.framebuffer_rgba().expect("inc fb"),
        full.framebuffer_rgba().expect("full fb"),
    );
    assert!(
        diff <= 1,
        "TinySkia consecutive scroll+damage diverged from full redraw by {diff}/255"
    );
}

#[cfg(feature = "gpu")]
#[test]
fn wgpu_consecutive_damage_and_scroll_shift_matches_full_redraw() {
    let mut inc = krui_renderer::WgpuRenderer::try_new(VP_W, VP_H, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    let f0 = scroll_scene(0.0, Color::rgb(100, 120, 240));
    let f1 = scroll_scene(SCROLL_DY as f32, Color::rgb(220, 80, 90));
    let f2 = scroll_scene((SCROLL_DY * 2) as f32, Color::rgb(40, 200, 120));

    let shift = ScrollShiftHint {
        clip_rect_px: DamageRect::new(16, 16, 140, 128),
        dx_px: 0,
        dy_px: SCROLL_DY,
    };
    let strip = DamageRect::new(16, 128, 140, 16);
    let badge = DamageRect::new(176, 24, 44, 44);

    inc.render_scene(&f0);
    inc.render_scene_damaged(&f1, &[strip, badge], &[shift]);
    assert!(
        !inc.last_damage_summary().did_full_redraw,
        "frame 1 must stay on partial damage path"
    );
    inc.render_scene_damaged(&f2, &[strip, badge], &[shift]);
    assert!(
        !inc.last_damage_summary().did_full_redraw,
        "frame 2 must stay on partial damage path"
    );

    let mut full = krui_renderer::WgpuRenderer::try_new(VP_W, VP_H, GpuResourceLimits::default())
        .expect("wgpu adapter");
    full.render_scene(&f2);

    let diff = max_channel_diff(
        inc.framebuffer_rgba().expect("inc fb"),
        full.framebuffer_rgba().expect("full fb"),
    );
    assert!(
        diff <= 1,
        "Wgpu consecutive scroll+damage diverged from full redraw by {diff}/255"
    );
}

#[derive(Debug)]
struct PendingGlyphGridSource(std::sync::Arc<[u8]>);

impl krui_scene::DeferredGlyphSource for PendingGlyphGridSource {
    fn resolve_glyph(&self, _glyph_index: usize, _cache_key: u64) -> krui_scene::GlyphResolve {
        krui_scene::GlyphResolve::Ready(krui_scene::DecodedGlyphBitmap {
            alpha_mask: std::sync::Arc::clone(&self.0),
            color_rgba: None,
            is_color: false,
        })
    }
}

fn build_scrolled_pending_glyph_scene(y_offset: f32) -> PaintScene {
    let mut glyphs = Vec::with_capacity(600);
    for idx in 0..600_usize {
        let col = idx % 30;
        let row = idx / 30;
        glyphs.push(krui_scene::PositionedGlyph {
            x: 12.0 + col as f32 * 6.0,
            y: y_offset + row as f32 * 7.0,
            width: 4,
            height: 4,
            cache_key: 50_000 + idx as u64,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: idx as u32,
            char_end: (idx + 1) as u32,
            glyph_color: None,
        });
    }
    let mut scene = PaintScene::new(400, 400, Color::rgb(12, 16, 24));
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 0.0,
        origin_y: 0.0,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: std::sync::Arc::from(glyphs),
        glyph_source: Some(std::sync::Arc::new(PendingGlyphGridSource(
            std::sync::Arc::from(vec![255_u8; 16]),
        ))),
    });
    scene
}

#[test]
fn tiny_skia_pending_glyphs_under_scroll_shift_matches_full_redraw() {
    let f1 = build_scrolled_pending_glyph_scene(40.0);
    let f2 = build_scrolled_pending_glyph_scene(80.0);
    let shift = ScrollShiftHint {
        clip_rect_px: DamageRect::new(0, 0, 400, 400),
        dx_px: 0,
        dy_px: 40,
    };
    let top_strip = [DamageRect::new(0, 0, 400, 40)];

    let mut inc = TinySkiaRenderer::new(400, 400, GpuResourceLimits::default());
    inc.render_scene(&f1);
    assert!(inc.pending_glyphs(), "frame 1 must leave glyphs pending");
    let r2 = inc.render_scene_damaged_with_shifts_report(&f2, &top_strip, &[shift]);
    assert!(
        r2.did_full_redraw,
        "pending_glyphs + scroll_shift must fall back to full redraw"
    );
    while inc.pending_glyphs() {
        drop(inc.render_scene_damaged_with_shifts_report(&f2, &[], &[]));
    }

    let mut full = TinySkiaRenderer::new(400, 400, GpuResourceLimits::default());
    full.set_glyph_raster_budget(1024);
    full.render_scene(&f2);
    assert_eq!(
        max_channel_diff(
            inc.framebuffer_rgba().expect("inc fb"),
            full.framebuffer_rgba().expect("full fb"),
        ),
        0
    );
}

#[cfg(feature = "gpu")]
#[test]
fn wgpu_pending_glyphs_under_scroll_shift_matches_full_redraw() {
    let f1 = build_scrolled_pending_glyph_scene(40.0);
    let f2 = build_scrolled_pending_glyph_scene(80.0);
    let shift = ScrollShiftHint {
        clip_rect_px: DamageRect::new(0, 0, 400, 400),
        dx_px: 0,
        dy_px: 40,
    };
    let top_strip = [DamageRect::new(0, 0, 400, 40)];

    let mut inc = krui_renderer::WgpuRenderer::try_new(400, 400, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    inc.render_scene(&f1);
    assert!(inc.pending_glyphs(), "frame 1 must leave glyphs pending");
    inc.render_scene_damaged(&f2, &top_strip, &[shift]);
    while inc.pending_glyphs() {
        inc.render_scene_damaged(&f2, &[], &[]);
    }

    let mut full = krui_renderer::WgpuRenderer::try_new(400, 400, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    full.set_glyph_raster_budget(1024);
    full.render_scene(&f2);
    assert_eq!(
        max_channel_diff(
            inc.framebuffer_rgba().expect("inc fb"),
            full.framebuffer_rgba().expect("full fb"),
        ),
        0
    );
}
