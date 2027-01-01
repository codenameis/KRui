//! Verifies `FillRectsBatch`, `StrokeSegmentsBatch`, `StrokePolyline`, and `DrawMarkersBatch`
//! produce visible output on both `TinySkiaRenderer` and `wgpu` vector tessellation.

#![forbid(unsafe_code)]

use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};
use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasContext2D, CanvasGradient, CanvasLineCap,
    CanvasMarkerShape, CanvasStrokePaint,
};
use std::sync::Arc;

const WHITE: Color = Color {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
const RED: Color = Color {
    r: 225,
    g: 29,
    b: 72,
    a: 255,
};
const BLUE: Color = Color {
    r: 37,
    g: 99,
    b: 235,
    a: 255,
};
const GREEN: Color = Color {
    r: 22,
    g: 163,
    b: 74,
    a: 255,
};

fn push_marker_shapes_row(ctx: &mut CanvasContext2D) {
    for (i, shape) in [
        CanvasMarkerShape::Circle,
        CanvasMarkerShape::Square,
        CanvasMarkerShape::Diamond,
        CanvasMarkerShape::TriangleUp,
        CanvasMarkerShape::TriangleDown,
        CanvasMarkerShape::Cross,
        CanvasMarkerShape::Plus,
        CanvasMarkerShape::Ring,
    ]
    .into_iter()
    .enumerate()
    {
        let stroke = if matches!(
            shape,
            CanvasMarkerShape::Cross | CanvasMarkerShape::Plus | CanvasMarkerShape::Ring
        ) {
            BLUE
        } else {
            WHITE
        };
        ctx.draw_markers_batch(
            shape,
            vec![BatchMarker {
                x: 20.0 + i as f32 * 26.0,
                y: 138.0,
                radius: 5.0,
                fill: BLUE,
                stroke,
                stroke_width: 1.5,
            }],
        );
    }
}

fn build_batch_scene() -> PaintScene {
    let mut ctx = CanvasContext2D::with_size(240.0, 160.0);
    ctx.fill_rects_batch(vec![
        BatchRect {
            x: 10.0,
            y: 12.0,
            w: 30.0,
            h: 40.0,
            color: RED,
        },
        BatchRect {
            x: 50.0,
            y: 18.0,
            w: 28.0,
            h: 55.0,
            color: BLUE,
        },
    ]);
    ctx.set_line_cap(CanvasLineCap::Round);
    ctx.stroke_segments_batch(
        vec![BatchSegment {
            x1: 12.0,
            y1: 90.0,
            x2: 220.0,
            y2: 90.0,
            color: BLUE,
        }],
        2.0,
    );
    ctx.set_line_dash(&[6.0, 3.0]);
    let grad = CanvasGradient::linear(0.0, 40.0, 0.0, 120.0)
        .with_stop(0.0, GREEN)
        .with_stop(0.5, GREEN)
        .with_stop(0.5005, RED)
        .with_stop(1.0, RED);
    ctx.stroke_polyline(
        vec![[10.0, 110.0], [80.0, 50.0], [160.0, 105.0], [220.0, 45.0]],
        2.5,
        CanvasStrokePaint::Gradient(grad),
    );
    ctx.set_line_dash(&[]);
    push_marker_shapes_row(&mut ctx);

    let mut scene = PaintScene::new(240, 160, WHITE);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 160.0,
        },
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        commands: Arc::from(ctx.into_commands()),
    });
    scene
}

#[test]
fn tiny_skia_renders_all_batch_commands() {
    let scene = build_batch_scene();
    let mut renderer = TinySkiaRenderer::new(240, 160, GpuResourceLimits::default());
    let stats = renderer.render_scene(&scene);
    assert!(stats.draw_primitives_submitted >= 1);
    let rgba = renderer.framebuffer_rgba().expect("framebuffer");
    let non_white = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] < 245 || px[1] < 245 || px[2] < 245)
        .count();
    assert!(
        non_white > 1_200,
        "expected batched chart primitives drawn, got {non_white} px"
    );
    assert_batch_geometry_pixels(rgba, 240);
}

fn assert_batch_geometry_pixels(rgba: &[u8], w: u32) {
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let red_px = px(22, 35);
    assert!(
        red_px[0] > 180 && red_px[2] < 80,
        "expected red batch rect at (22, 35), got {red_px:?}"
    );
    let blue_px = px(62, 40);
    assert!(
        blue_px[2] > 180 && blue_px[0] < 80,
        "expected blue batch rect at (62, 40), got {blue_px:?}"
    );
    let seg_px = px(100, 90);
    assert!(
        seg_px[2] > 150,
        "expected blue stroke segment at (100, 90), got {seg_px:?}"
    );
    let has_green_poly = (45..=78).any(|y| {
        (40..=120).any(|x| {
            let p = px(x, y);
            p[1] > 110 && p[0] < 90 && p[2] < 110
        })
    });
    assert!(has_green_poly, "expected green gradient polyline pixels");
    for i in 0..8_u32 {
        let cx = 20 + i * 26;
        let hit_marker = (132..=144).any(|y| {
            (cx.saturating_sub(6)..=(cx + 6)).any(|x| {
                let p = px(x, y);
                p[2] > 150 && p[0] < 110
            })
        });
        assert!(hit_marker, "expected marker #{i} pixels near ({cx}, 138)");
    }
}

#[cfg(feature = "gpu")]
#[test]
fn wgpu_tessellation_emits_vertices_for_all_batch_commands() {
    let scene = build_batch_scene();
    let Some(DrawPrimitive::CanvasBatch {
        viewport,
        transform,
        opacity,
        commands,
        ..
    }) = scene.primitives.first()
    else {
        panic!("expected CanvasBatch primitive");
    };
    let mut cache = krui_renderer::CanvasMeshCache::new();
    let mesh = cache.get_or_tessellate(
        commands,
        krui_renderer::CanvasTessellateSpec {
            viewport: *viewport,
            surface_scale: 1.0,
            transform: *transform,
            opacity: *opacity,
            logical_vp: (scene.width as f32, scene.height as f32),
            limits: GpuResourceLimits::default(),
        },
    );
    let (verts, indices, clamped) = &*mesh;
    assert!(!clamped);
    assert!(
        verts.len() > 60,
        "expected vertices for batches + markers, got {}",
        verts.len()
    );
    assert!(
        indices.len() >= 90,
        "expected indices, got {}",
        indices.len()
    );
    assert!(
        verts
            .iter()
            .all(|v| v.position[0].is_finite() && v.position[1].is_finite()),
        "all tessellated vertices must have finite NDC positions"
    );
    assert!(
        indices.iter().all(|&i| (i as usize) < verts.len()),
        "all indices must reference valid vertices"
    );
}

#[cfg(feature = "gpu")]
#[test]
fn wgpu_renders_all_batch_commands_with_expected_pixels() {
    let scene = build_batch_scene();
    let mut gpu = krui_renderer::WgpuRenderer::try_new(240, 160, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    let stats = gpu.render_scene(&scene);
    assert!(stats.draw_primitives_submitted >= 1);
    let (w, _) = gpu.target_size();
    let rgba = gpu.framebuffer_rgba().expect("wgpu framebuffer");
    let non_white = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] < 245 || px[1] < 245 || px[2] < 245)
        .count();
    assert!(
        non_white > 1_200,
        "expected batched chart primitives drawn on wgpu, got {non_white} px"
    );
    assert_batch_geometry_pixels(rgba, w);
}
