//! Integration tests for `krui-engine-host` in-pass HUD compositing over a shared `wgpu` device.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_core::{CoreApp, ViewTree};
use krui_engine_host::{EngineHostConfig, EngineUiHost};
use krui_renderer::GpuContext;
use krui_style::{Color, CompiledStyle, Dimension, LayoutStyle, PaintStyle};
use krui_ui_types::{Mods, PointerButton};
use std::sync::mpsc;

fn hud_style(w: f32, h: f32, bg: Color) -> CompiledStyle {
    CompiledStyle {
        layout: LayoutStyle {
            width: Dimension::Px(w),
            height: Dimension::Px(h),
            ..LayoutStyle::default()
        },
        paint: PaintStyle {
            background_color: bg,
            ..PaintStyle::default()
        },
        ..CompiledStyle::default()
    }
}

fn read_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let bpr = (w * 4 + 255) & !255;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("EngineHost Integration Readback"),
        size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(enc.finish()));
    let slice = buf.slice(..);
    let (tx, rx) = mpsc::sync_channel(1);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        drop(tx.try_send(res));
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll");
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = vec![0_u8; (w * h * 4) as usize];
    for row in 0..h as usize {
        let s = row * bpr as usize;
        let d = row * (w as usize * 4);
        out[d..d + (w as usize * 4)].copy_from_slice(&mapped[s..s + (w as usize * 4)]);
    }
    drop(mapped);
    buf.unmap();
    out
}

fn build_hud_tree() -> ViewTree {
    let mut tree = ViewTree::new();
    let root = tree.create_compiled_node(
        None,
        "div",
        krui_core::ElementAttrs::default(),
        hud_style(160.0, 120.0, Color::TRANSPARENT),
        krui_core::ElementRoleFlags::NONE,
    );
    let _bar = tree.create_compiled_node(
        Some(root),
        "div",
        krui_core::ElementAttrs::default(),
        hud_style(
            60.0,
            24.0,
            Color {
                r: 240,
                g: 30,
                b: 30,
                a: 255,
            },
        ),
        krui_core::ElementRoleFlags::NONE,
    );
    tree
}

fn create_cleared_3d_target(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Mock 3D Frame Target"),
        size: wgpu::Extent3d {
            width: 160,
            height: 120,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Mock 3D Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.4,
                        b: 0.9,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    queue.submit(std::iter::once(enc.finish()));
    (tex, view)
}

#[test]
fn bevy_mode_b_in_pass_hud_preserves_3d_pixels_and_zero_relayouts() {
    let gpu = GpuContext::try_new().expect("wgpu adapter required");
    let mut hud = EngineUiHost::new(
        CoreApp::from_tree(build_hud_tree()),
        EngineHostConfig {
            width: 160,
            height: 120,
            scale_factor: 1.0,
            target_format: wgpu::TextureFormat::Rgba8Unorm,
            ..EngineHostConfig::default()
        },
    );
    hud.attach_gpu_context(gpu.clone());
    let _ = hud.inject_pointer_move(20.0, 10.0);
    assert!(!hud.inject_pointer_button(
        (140.0, 100.0),
        PointerButton::Secondary,
        true,
        Mods::default(),
        0
    ));
    let _ = hud.inject_mouse_wheel(20.0, 10.0, 0.0, -10.0, Mods::default());

    let (tex_3d, view_3d) = create_cleared_3d_target(gpu.device(), gpu.queue());
    let _ = hud.tick(1.0 / 60.0);
    let base_relayouts = hud.relayout_passes();
    let _ = hud.render_overlay_to_view(&view_3d).expect("composite HUD");

    let px = read_rgba_texture(gpu.device(), gpu.queue(), &tex_3d, 160, 120);
    let (hud_idx, bg_idx) = ((10 * 160 + 20) * 4, (100 * 160 + 130) * 4);
    assert!(px[hud_idx] > 200 && px[hud_idx + 2] < 50);
    assert!(px[bg_idx + 2] > 200 && px[bg_idx] < 20);
    let (_, relayout_after) = hud.tick(1.0 / 60.0);
    assert!(!relayout_after);
    assert_eq!(hud.relayout_passes(), base_relayouts);
}

#[test]
fn bevy_mode_b_rejects_non_finite_pointer_and_wheel_inputs() {
    let mut hud = EngineUiHost::new(
        CoreApp::from_tree(build_hud_tree()),
        EngineHostConfig {
            width: 160,
            height: 120,
            scale_factor: 1.0,
            target_format: wgpu::TextureFormat::Rgba8Unorm,
            ..EngineHostConfig::default()
        },
    );
    assert!(!hud.inject_pointer_button(
        (f32::NAN, 10.0),
        PointerButton::Primary,
        true,
        Mods::default(),
        0
    ));
    assert!(!hud.inject_pointer_button(
        (10.0, f32::INFINITY),
        PointerButton::Primary,
        true,
        Mods::default(),
        0
    ));
    assert!(!hud.inject_mouse_wheel(f32::NAN, 10.0, 0.0, 1.0, Mods::default()));
    assert!(!hud.inject_mouse_wheel(10.0, 10.0, f32::INFINITY, 1.0, Mods::default()));
}

#[test]
fn bevy_mode_b_render_overlay_applies_dynamic_slot_override() {
    use krui_scene::{DrawPrimitive, DynamicSlotOverride};
    use krui_ui_types::DynamicSlotId;

    let gpu = GpuContext::try_new().expect("wgpu adapter required");
    let mut hud = EngineUiHost::new(
        CoreApp::from_tree(build_hud_tree()),
        EngineHostConfig {
            width: 160,
            height: 120,
            scale_factor: 1.0,
            target_format: wgpu::TextureFormat::Rgba8Unorm,
            ..EngineHostConfig::default()
        },
    );
    hud.attach_gpu_context(gpu.clone());
    let (scene, _) = hud.tick(1.0 / 60.0);
    let red_idx = scene
        .primitives
        .iter()
        .position(|p| {
            matches!(
                p,
                DrawPrimitive::StyledBox { background_color, .. } if background_color.r > 200
            )
        })
        .expect("red bar primitive");
    let slot = DynamicSlotId(0);
    hud.bind_dynamic_slot(slot, red_idx);
    hud.set_dynamic_slot_override(
        slot,
        DynamicSlotOverride {
            transform: None,
            opacity: None,
            background_color: Some(Color::rgb(20, 230, 40)),
        },
    );
    let _ = hud.tick(1.0 / 60.0);
    let (tex_3d, view_3d) = create_cleared_3d_target(gpu.device(), gpu.queue());
    let _ = hud.render_overlay_to_view(&view_3d).expect("composite HUD");
    let px = read_rgba_texture(gpu.device(), gpu.queue(), &tex_3d, 160, 120);
    let hud_idx = (10 * 160 + 20) * 4;
    assert!(
        px[hud_idx + 1] > 200 && px[hud_idx] < 60,
        "expected green dynamic-slot override, got {:?}",
        &px[hud_idx..hud_idx + 4]
    );
}
