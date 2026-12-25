//! Offscreen RGBA8 target allocation and synchronous staging readback helpers for `WgpuRenderer`.

use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::WgpuFrameResources;
use krui_style::Color;

pub(super) fn ensure_offscreen_target_ref<'t>(
    offscreen_target: &'t mut Option<(wgpu::Texture, wgpu::TextureView)>,
    backing_size: &mut (u32, u32),
    (target_size, last_composed_clear, readback_dirty): (
        &mut (u32, u32),
        &mut Option<Color>,
        &mut bool,
    ),
    resources: &mut Option<WgpuFrameResources>,
    (context, vw, vh, max_dim, exact_size): (&GpuContext, u32, u32, u32, bool),
) -> &'t (wgpu::Texture, wgpu::TextureView) {
    let (bw, bh) = *backing_size;
    let backing_ok = offscreen_target.is_some()
        && if exact_size {
            bw == vw && bh == vh
        } else {
            vw <= bw
                && vh <= bh
                && bw <= vw.saturating_mul(2).max(256)
                && bh <= vh.saturating_mul(2).max(256)
        };
    if !backing_ok {
        if let Some((old_tex, old_view)) = offscreen_target.take() {
            drop(old_view);
            old_tex.destroy();
            if let Some(res) = resources.as_mut() {
                res.invalidate_root_blur_bg();
            }
            drop(context.device().poll(wgpu::PollType::Poll));
        }
    } else if *target_size != (vw, vh) {
        *target_size = (vw, vh);
        *last_composed_clear = None;
        if let Some(res) = resources.as_mut() {
            res.invalidate_root_blur_bg();
        }
        *readback_dirty = true;
    }
    offscreen_target.get_or_insert_with(|| {
        let alloc_w = if exact_size {
            vw
        } else {
            ((vw + 63) & !63).clamp(vw, max_dim)
        };
        let alloc_h = if exact_size {
            vh
        } else {
            ((vh + 63) & !63).clamp(vh, max_dim)
        };
        let target = create_offscreen_color_target(context.device(), alloc_w, alloc_h);
        *backing_size = (alloc_w, alloc_h);
        *target_size = (vw, vh);
        *last_composed_clear = None;
        if let Some(res) = resources.as_mut() {
            res.invalidate_root_blur_bg();
        }
        *readback_dirty = true;
        target
    })
}

fn create_offscreen_color_target(
    device: &wgpu::Device,
    alloc_w: u32,
    alloc_h: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui Offscreen Color Target"),
        size: wgpu::Extent3d {
            width: alloc_w.max(1),
            height: alloc_h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

pub(super) fn ensure_readback_staging_buf_ref<'t>(
    staging_buf: &'t mut Option<(wgpu::Buffer, u64)>,
    alloc_count: &mut usize,
    device: &wgpu::Device,
    required_bytes: u64,
) -> &'t wgpu::Buffer {
    if staging_buf
        .as_ref()
        .is_some_and(|(_, cap)| *cap < required_bytes)
    {
        if let Some((old_buf, _)) = staging_buf.take() {
            old_buf.destroy();
        }
    }
    &staging_buf
        .get_or_insert_with(|| {
            let new_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("KRui GPU Readback Buffer"),
                size: required_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            *alloc_count += 1;
            (new_buf, required_bytes)
        })
        .0
}

pub(super) fn submit_readback_copy(
    context: &GpuContext,
    target_tex: Option<&wgpu::Texture>,
    readback_buf: &wgpu::Buffer,
    (vw, vh, bytes_per_row): (u32, u32, u32),
) {
    let Some(target_tex) = target_tex else {
        return;
    };
    let mut encoder = context
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui Readback Copy Encoder"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: target_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: readback_buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(vh),
            },
        },
        wgpu::Extent3d {
            width: vw,
            height: vh,
            depth_or_array_layers: 1,
        },
    );
    context.queue().submit(std::iter::once(encoder.finish()));
}

pub(super) fn copy_mapped_staging_to_pixels(
    context: &GpuContext,
    readback_pixels: &mut Vec<u8>,
    readback_buf: &wgpu::Buffer,
    (vw, vh, bytes_per_row, required_bytes): (u32, u32, u32, u64),
) -> bool {
    let slice = readback_buf.slice(0..required_bytes);
    let (map_tx, map_rx) = std::sync::mpsc::sync_channel::<Result<(), wgpu::BufferAsyncError>>(1);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        drop(map_tx.send(res));
    });
    if context
        .device()
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(5)),
        })
        .is_err()
    {
        readback_pixels.clear();
        readback_buf.unmap();
        return false;
    }
    if !matches!(map_rx.try_recv(), Ok(Ok(()))) {
        readback_pixels.clear();
        readback_buf.unmap();
        return false;
    }
    let Ok(mapped) = slice.get_mapped_range() else {
        readback_pixels.clear();
        readback_buf.unmap();
        return false;
    };
    readback_pixels.resize((vw * vh * 4) as usize, 0);
    for row in 0..vh as usize {
        let src_start = row * bytes_per_row as usize;
        let dst_start = row * (vw as usize * 4);
        readback_pixels[dst_start..dst_start + (vw as usize * 4)]
            .copy_from_slice(&mapped[src_start..src_start + (vw as usize * 4)]);
    }
    drop(mapped);
    readback_buf.unmap();
    true
}
