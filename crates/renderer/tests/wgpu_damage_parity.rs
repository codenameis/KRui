#![cfg(test)]
#![forbid(unsafe_code)]

use krui_renderer::{RendererBackend, WgpuRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene, ScrollShiftHint};
use krui_style::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color, DamageRect};
use krui_ui_types::{ExternalTextureId, ImageSource};
use std::sync::Mutex;

static GPU_TEST_LOCK: Mutex<()> = Mutex::new(());

fn styled_rect(rect: LayoutRect, clip: Option<LayoutRect>, color: Color) -> DrawPrimitive {
    DrawPrimitive::StyledBox {
        rect,
        clip,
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
    assert_eq!(a.len(), b.len(), "framebuffer sizes must match");
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

fn render_full_reference(scene: &PaintScene) -> Option<Vec<u8>> {
    let mut reference =
        WgpuRenderer::try_new(scene.width, scene.height, GpuResourceLimits::default())?;
    reference.render_scene(scene);
    Some(reference.framebuffer_rgba().expect("ref fb").to_vec())
}

fn make_shadow_and_backdrop_scene(button_color: Color, overlay_tint: Color) -> PaintScene {
    let mut scene = PaintScene::new(320, 240, Color::rgb(18, 22, 30));
    scene.primitives.push(styled_rect(
        LayoutRect {
            x: 12.0,
            y: 20.0,
            width: 60.0,
            height: 200.0,
        },
        None,
        Color::rgb(64, 128, 210),
    ));
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 90.0,
            y: 44.0,
            width: 80.0,
            height: 44.0,
        },
        clip: None,
        clip_radius: 8.0,
        clip_radii: [8.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: button_color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 8.0,
        corner_radii: [8.0; 4],
        box_shadow: Some(BoxShadow {
            offset_x: 2.0,
            offset_y: 4.0,
            blur_radius: 10.0,
            spread_radius: 4.0,
            color: Color::rgba(0, 0, 0, 180),
            inset: false,
        }),
        backdrop_blur_px: 0.0,
    });
    scene.primitives.push(styled_rect(
        LayoutRect {
            x: 190.0,
            y: 90.0,
            width: 96.0,
            height: 96.0,
        },
        None,
        Color::rgb(220, 72, 64),
    ));
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: 210.0,
            y: 110.0,
            width: 88.0,
            height: 72.0,
        },
        clip: None,
        clip_radius: 6.0,
        clip_radii: [6.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: overlay_tint,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::rgba(255, 255, 255, 160),
        border_width: 1.0,
        border_radius: 6.0,
        corner_radii: [6.0; 4],
        box_shadow: None,
        backdrop_blur_px: 12.0,
    });
    scene
}

fn make_scrolled_strip_scene(scroll_y: i32) -> PaintScene {
    let mut scene = PaintScene::new(200, 200, Color::rgb(12, 16, 22));
    let clip = LayoutRect {
        x: 20.0,
        y: 20.0,
        width: 140.0,
        height: 144.0,
    };
    scene
        .primitives
        .push(styled_rect(clip, None, Color::rgb(28, 34, 44)));
    let palette = [
        Color::rgb(220, 70, 70),
        Color::rgb(70, 200, 90),
        Color::rgb(70, 140, 230),
        Color::rgb(220, 190, 60),
    ];
    for idx in 0..12 {
        let y = 20.0 + idx as f32 * 24.0 - scroll_y as f32;
        scene.primitives.push(styled_rect(
            LayoutRect {
                x: 24.0,
                y,
                width: 132.0,
                height: 20.0,
            },
            Some(clip),
            palette[idx % palette.len()],
        ));
    }
    scene
}

#[test]
fn wgpu_damage_parity_noop_shadow_and_backdrop() {
    let _guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut gpu = WgpuRenderer::try_new(320, 240, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    assert!(!gpu.has_offscreen_target());

    // Initial full render + Case A no-op
    let s0 =
        make_shadow_and_backdrop_scene(Color::rgb(40, 180, 120), Color::rgba(255, 255, 255, 70));
    gpu.render_scene_damaged(&s0, &[DamageRect::new(0, 0, 320, 240)], &[]);
    let ref0 = render_full_reference(&s0).expect("gpu");
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb0"), &ref0),
        0,
        "initial damaged render must match full render"
    );

    let noop_stats = gpu.render_scene_damaged(&s0, &[], &[]);
    assert_eq!(noop_stats.draw_primitives_submitted, 0);
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb0 noop"), &ref0),
        0,
        "Case A no-op must preserve pixels"
    );

    // Case C: box-shadow button mutation with unexpanded damage rect
    let s1 =
        make_shadow_and_backdrop_scene(Color::rgb(230, 150, 40), Color::rgba(255, 255, 255, 70));
    gpu.render_scene_damaged(&s1, &[DamageRect::new(90, 44, 80, 44)], &[]);
    let ref1 = render_full_reference(&s1).expect("gpu");
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb1"), &ref1),
        0,
        "box-shadow partial damage must be bit-identical"
    );

    // Case C: backdrop-filter popup mutation
    let s2 =
        make_shadow_and_backdrop_scene(Color::rgb(230, 150, 40), Color::rgba(40, 220, 180, 100));
    gpu.render_scene_damaged(&s2, &[DamageRect::new(210, 110, 88, 72)], &[]);
    let ref2 = render_full_reference(&s2).expect("gpu");
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb2"), &ref2),
        0,
        "backdrop-filter partial damage must be bit-identical"
    );
}

#[test]
fn wgpu_damage_parity_scroll_shift_and_fallbacks() {
    let _guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut gpu_scroll = WgpuRenderer::try_new(200, 200, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    let scroll0 = make_scrolled_strip_scene(0);
    gpu_scroll.render_scene_damaged(&scroll0, &[DamageRect::new(0, 0, 200, 200)], &[]);
    let scroll1 = make_scrolled_strip_scene(24);
    gpu_scroll.render_scene_damaged(
        &scroll1,
        &[DamageRect::new(20, 138, 140, 26)],
        &[ScrollShiftHint {
            clip_rect_px: DamageRect::new(20, 20, 140, 144),
            dx_px: 0,
            dy_px: -24,
        }],
    );
    let ref_scroll = render_full_reference(&scroll1).expect("gpu");
    assert_eq!(
        max_channel_diff(
            gpu_scroll.framebuffer_rgba().expect("fb scroll"),
            &ref_scroll
        ),
        0,
        "scroll pixel shift + bottom damage strip must match full render"
    );

    // Case B fallbacks: high coverage (>= 65%), clear_color change, viewport resize
    let mut gpu = WgpuRenderer::try_new(320, 240, GpuResourceLimits::default()).expect("gpu");
    let s0 =
        make_shadow_and_backdrop_scene(Color::rgb(40, 180, 120), Color::rgba(255, 255, 255, 70));
    gpu.render_scene_damaged(&s0, &[DamageRect::new(0, 0, 320, 240)], &[]);
    let mut s3 =
        make_shadow_and_backdrop_scene(Color::rgb(90, 90, 240), Color::rgba(255, 255, 255, 70));
    s3.clear_color = Color::rgb(42, 16, 54);
    gpu.render_scene_damaged(&s3, &[DamageRect::new(0, 0, 300, 200)], &[]);
    let ref3 = render_full_reference(&s3).expect("gpu");
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb3"), &ref3),
        0,
        "clear_color + high-coverage fallback must match full render"
    );

    let mut s4 =
        make_shadow_and_backdrop_scene(Color::rgb(90, 90, 240), Color::rgba(255, 255, 255, 70));
    s4.width = 240;
    s4.height = 180;
    gpu.render_scene_damaged(&s4, &[DamageRect::new(90, 44, 80, 44)], &[]);
    let ref4 = render_full_reference(&s4).expect("gpu");
    assert_eq!(
        max_channel_diff(gpu.framebuffer_rgba().expect("fb4"), &ref4),
        0,
        "viewport resize fallback must match full render"
    );
}

#[test]
fn wgpu_bucketed_resize_parity_matches_fresh_render() {
    let _guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut bucket_gpu = WgpuRenderer::try_new(880, 720, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    for (w, h) in [(880_u32, 720_u32), (916, 720), (860, 680), (1000, 740)] {
        let mut s_plain = PaintScene::new(w, h, Color::rgb(18, 22, 30));
        s_plain.primitives.push(styled_rect(
            LayoutRect {
                x: 24.0,
                y: 28.0,
                width: (w - 48) as f32,
                height: (h - 56) as f32,
            },
            None,
            Color::rgb(56, 189, 248),
        ));
        bucket_gpu.render_scene_damaged(&s_plain, &[DamageRect::new(0, 0, w, h)], &[]);
        let ref_plain = render_full_reference(&s_plain).expect("gpu");
        assert_eq!(
            max_channel_diff(
                bucket_gpu.framebuffer_rgba().expect("fb bucket"),
                &ref_plain
            ),
            0,
            "bucketed resize {w}x{h} must match fresh render"
        );
    }
}

fn write_solid_rgba64(queue: &wgpu::Queue, tex: &wgpu::Texture, rgba: [u8; 4]) {
    let pixels: Vec<u8> = rgba.into_iter().cycle().take(64 * 64 * 4).collect();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(64 * 4),
            rows_per_image: Some(64),
        },
        wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
    );
}

fn make_external_128_scene(ext_id: ExternalTextureId) -> PaintScene {
    let mut scene = PaintScene::new(128, 128, Color::BLACK);
    scene.primitives.push(DrawPrimitive::Image {
        rect: LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 64.0,
            height: 64.0,
        },
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        border_radius: 0.0,
        source: ImageSource::External {
            id: ext_id,
            width: 64,
            height: 64,
        },
    });
    scene
}

#[test]
fn external_texture_repaints_on_empty_and_disjoint_damage() {
    let _guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut gpu = WgpuRenderer::try_new(128, 128, GpuResourceLimits::default())
        .expect("wgpu adapter required");
    let ext_id = ExternalTextureId(901);
    let ext_tex = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("ext_damage_test_tex"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let ext_view = ext_tex.create_view(&wgpu::TextureViewDescriptor::default());
    gpu.register_external_texture(ext_id, &ext_view);
    let scene = make_external_128_scene(ext_id);
    let px_at = |fb: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 128 + x) * 4) as usize;
        [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
    };

    write_solid_rgba64(gpu.queue(), &ext_tex, [255, 0, 0, 255]);
    gpu.render_scene_damaged(&scene, &[DamageRect::new(0, 0, 128, 128)], &[]);
    let p0 = px_at(gpu.framebuffer_rgba().expect("fb red"), 32, 32);
    assert!(
        p0[0] > 220 && p0[1] < 30 && p0[2] < 30,
        "expected red, got {p0:?}"
    );

    write_solid_rgba64(gpu.queue(), &ext_tex, [0, 255, 0, 255]);
    gpu.render_scene_damaged(&scene, &[], &[]);
    let p1 = px_at(gpu.framebuffer_rgba().expect("fb green"), 32, 32);
    assert!(
        p1[0] < 30 && p1[1] > 220 && p1[2] < 30,
        "expected green on empty damage, got {p1:?}"
    );

    write_solid_rgba64(gpu.queue(), &ext_tex, [0, 0, 255, 255]);
    gpu.render_scene_damaged(&scene, &[DamageRect::new(100, 100, 20, 20)], &[]);
    let p2 = px_at(gpu.framebuffer_rgba().expect("fb blue"), 32, 32);
    assert!(
        p2[0] < 30 && p2[1] < 30 && p2[2] > 220,
        "expected blue on disjoint damage, got {p2:?}"
    );

    gpu.unregister_external_texture(ext_id);
}
