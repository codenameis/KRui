//! Compile-time thread-safety contract for scene snapshots exchanged between UI and Compose lanes.

#![forbid(unsafe_code)]

use krui_scene::{
    DecodedGlyphBitmap, DrawPrimitive, FrameDamageOutput, PaintScene, PaintScenePool,
    PositionedGlyph, ScrollShiftHint,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PaintScene>();
    assert_send_sync::<DrawPrimitive>();
    assert_send_sync::<FrameDamageOutput>();
    assert_send_sync::<ScrollShiftHint>();
    assert_send_sync::<DecodedGlyphBitmap>();
    assert_send_sync::<PositionedGlyph>();
    assert_send_sync::<PaintScenePool>();
};

#[test]
fn scene_commit_types_are_send_and_sync() {
    assert!(
        std::mem::size_of::<DrawPrimitive>() <= 96,
        "DrawPrimitive exceeded 96B budget: {} B",
        std::mem::size_of::<DrawPrimitive>()
    );

    // Confirm a populated PaintScene can actually move across a thread boundary.
    let scene = PaintScene::new(64, 32, krui_style::Color::BLACK);
    let moved_dims = std::thread::spawn(move || (scene.width, scene.height))
        .join()
        .expect("join scene sender thread");
    assert_eq!(moved_dims, (64, 32));
}

#[test]
fn non_finite_blur_is_neither_layer_boundary_nor_gpu_accelerated() {
    use krui_scene::{BoxEffects, LayerExtras};
    use krui_style::{Affine2, Color, CssFilterEffect, LayoutRect};
    use std::sync::Arc;

    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };
    let styled_with_blur = |blur: f32| DrawPrimitive::StyledBox {
        rect,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::WHITE,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        corner_radii: [0.0; 4],
        effects: Some(Arc::new(BoxEffects {
            backdrop_blur_px: blur,
            ..BoxEffects::default()
        })),
    };
    let layer_with_blur = |blur: f32| DrawPrimitive::PushLayer {
        bounds: rect,
        clip: None,
        opacity: 1.0,
        extras: Some(Arc::new(LayerExtras {
            filter: CssFilterEffect {
                blur_px: blur,
                ..CssFilterEffect::IDENTITY
            },
            ..LayerExtras::default()
        })),
    };
    for bad in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let s = styled_with_blur(bad);
        assert!(!s.is_layer_boundary());
        assert!(!s.uses_backdrop_blur());
        assert!(!s.requires_gpu_acceleration());
        let l = layer_with_blur(bad);
        assert!(!l.requires_gpu_acceleration());
    }
    let ok_s = styled_with_blur(8.0);
    assert!(ok_s.is_layer_boundary());
    assert!(ok_s.uses_backdrop_blur());
    assert!(ok_s.requires_gpu_acceleration());
    assert!(layer_with_blur(8.0).requires_gpu_acceleration());
}

#[test]
fn precomputed_compositor_anim_chain_matches_sample_layer_and_scroll_stops() {
    use krui_scene::{
        AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, LayerId, LayerProps,
        LayerPropsTable, apply_compositor_anims_to_scene,
    };
    use krui_style::{Affine2, Color, LayoutRect};
    use krui_ui_types::Timestamp;

    let root = LayerId(1);
    let scroll = LayerId::scroll_content(1);
    let stopper = LayerId(2);
    let mut layers = LayerPropsTable::default();
    layers.upsert(LayerProps::identity(root));
    layers.upsert(LayerProps {
        layer_id: scroll,
        parent_layer_id: Some(root),
        ..LayerProps::identity(scroll)
    });
    layers.upsert(LayerProps {
        layer_id: stopper,
        parent_layer_id: Some(scroll),
        stops_ancestor_scroll: true,
        ..LayerProps::identity(stopper)
    });
    let mut anims = CompositorAnimBatch::default();
    for (target, from, to) in [
        (AnimTarget::TranslateX, 0.0, 40.0),
        (AnimTarget::Opacity, 1.0, 0.5),
        (AnimTarget::ScrollY, 0.0, 100.0),
    ] {
        anims.upsert(CompositorAnimSpec {
            layer_id: root,
            target,
            start_at: Timestamp(0),
            duration_us: 1000,
            from,
            to,
            curve: AnimCurve::Linear,
        });
    }
    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let make_box = || DrawPrimitive::StyledBox {
        rect,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: Color::WHITE,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        corner_radii: [0.0; 4],
        effects: None,
    };
    let mut base = PaintScene::new(100, 100, Color::BLACK);
    base.primitives.extend([make_box(), make_box(), make_box()]);
    base.prim_layer_ids.extend([
        Some(scroll),
        Some(stopper),
        Some(scroll.with_fixed_no_scroll()),
    ]);

    let mut out = PaintScene::new(100, 100, Color::BLACK);
    assert!(apply_compositor_anims_to_scene(
        &base,
        &mut out,
        &layers,
        &anims,
        Timestamp::from_micros(500)
    ));
    if let DrawPrimitive::StyledBox {
        transform, opacity, ..
    } = &out.primitives[0]
    {
        assert!((transform.tx - 20.0).abs() < 1e-3 && (transform.ty - (-50.0)).abs() < 1e-3);
        assert!((*opacity - 0.75).abs() < 1e-3);
    } else {
        panic!("expected StyledBox");
    }
    if let DrawPrimitive::StyledBox {
        transform, opacity, ..
    } = &out.primitives[1]
    {
        assert!((transform.tx - 20.0).abs() < 1e-3 && transform.ty.abs() < 1e-3);
        assert!((*opacity - 0.75).abs() < 1e-3);
    } else {
        panic!("expected StyledBox");
    }
    if let DrawPrimitive::StyledBox {
        transform, opacity, ..
    } = &out.primitives[2]
    {
        assert!((transform.tx - 20.0).abs() < 1e-3 && transform.ty.abs() < 1e-3);
        assert!((*opacity - 0.75).abs() < 1e-3);
    } else {
        panic!("expected StyledBox");
    }
    assert!(!apply_compositor_anims_to_scene(
        &base,
        &mut out,
        &layers,
        &anims,
        Timestamp::from_micros(1000)
    ));
    if let DrawPrimitive::StyledBox {
        transform, opacity, ..
    } = &out.primitives[0]
    {
        assert!((transform.tx - 40.0).abs() < 1e-3 && (transform.ty - (-100.0)).abs() < 1e-3);
        assert!((*opacity - 0.5).abs() < 1e-3);
    } else {
        panic!("expected StyledBox");
    }
}
