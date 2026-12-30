//! GPU fullscreen-triangle gamma-correct 2x2 mipmap generator (`Rgba8Unorm`, single `CommandEncoder`).

const MIPMAP_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;

@vertex
fn vs_mip(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn tap_weight(dim: i32, dst: i32, i: i32, o: i32) -> f32 {
    if (dim <= 1) { return select(0.0, 1.0, o == 0); }
    if ((dim & 1) == 0) { return select(0.0, 0.5, o < 2); }
    if (o == 0) { return f32(dst - i) / f32(dim); }
    if (o == 1) { return f32(dst) / f32(dim); }
    return f32(i + 1) / f32(dim);
}

@fragment
fn fs_mip(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(src_tex, 0));
    let dst_dim = max(dim / vec2<i32>(2), vec2<i32>(1));
    let max_xy = max(dim - vec2<i32>(1), vec2<i32>(0));
    let idx = vec2<i32>(pos.xy);
    let base = idx * 2;
    var acc = vec4<f32>(0.0);
    for (var oy = 0; oy < 3; oy++) {
        let wy = tap_weight(dim.y, dst_dim.y, idx.y, oy);
        if (wy <= 0.0) { continue; }
        for (var ox = 0; ox < 3; ox++) {
            let wx = tap_weight(dim.x, dst_dim.x, idx.x, ox);
            if (wx <= 0.0) { continue; }
            let px = textureLoad(src_tex, min(base + vec2<i32>(ox, oy), max_xy), 0);
            let a = clamp(px.a, 0.0, 1.0);
            let straight = select(
                vec3<f32>(0.0),
                clamp(px.rgb / max(a, 1e-6), vec3<f32>(0.0), vec3<f32>(1.0)),
                a > 1e-6,
            );
            acc += vec4<f32>(srgb_to_linear(straight) * a, a) * (wx * wy);
        }
    }
    if (acc.a <= 1e-6) {
        return vec4<f32>(0.0);
    }
    let out_srgb = linear_to_srgb(clamp(acc.rgb / acc.a, vec3<f32>(0.0), vec3<f32>(1.0)));
    return vec4<f32>(out_srgb * acc.a, acc.a);
}
"#;

/// Cached device-level GPU mipmap blit pipeline eliminating CPU `powf` mip generation (`G6`).
pub(crate) struct MipmapBlitter {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl MipmapBlitter {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("KRui GPU Mipmap Blit Shader"),
            source: wgpu::ShaderSource::Wgsl(MIPMAP_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("KRui GPU Mipmap BindGroupLayout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("KRui GPU Mipmap PipelineLayout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        crate::hot_path_counters::record_pipeline_created();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("KRui GPU Mipmap Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_mip"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mip"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { bgl, pipeline }
    }

    /// Generates mip levels `1..mip_level_count` on `tex` inside a single `CommandEncoder` submit.
    pub(crate) fn generate_mipmaps(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        mip_level_count: u32,
    ) {
        if mip_level_count <= 1 {
            return;
        }
        let mut views = Vec::with_capacity(mip_level_count as usize);
        for level in 0..mip_level_count {
            views.push(tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("KRui Mipmap Level View"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            }));
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui GPU Mipmap Encoder"),
        });
        for level in 1..mip_level_count as usize {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("KRui GPU Mipmap Source BindGroup"),
                layout: &self.bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[level - 1]),
                }],
            });
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("KRui GPU Mipmap Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &views[level],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &bg, &[]);
            rpass.draw(0..3, 0..1);
            crate::hot_path_counters::record_gpu_mipmap();
        }
        queue.submit(std::iter::once(encoder.finish()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_mip1_rgba(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        blitter: &MipmapBlitter,
        (width, height): (u32, u32),
        pixels: &[u8],
    ) -> [u8; 4] {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mipmap test tex"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 2,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        blitter.generate_mipmaps(device, queue, &tex, 2);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mipmap readback"),
            size: wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 1,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(enc.finish()));
        let slice = readback.slice(..4);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |res| {
            drop(tx.send(res));
        });
        assert!(device.poll(wgpu::PollType::wait_indefinitely()).is_ok());
        assert!(rx.recv().expect("map recv").is_ok());
        let px = slice.get_mapped_range().expect("mapped range");
        [px[0], px[1], px[2], px[3]]
    }

    #[test]
    fn gpu_mipmap_averages_premul_srgb_in_linear_space() {
        let instance = wgpu::Instance::default();
        let Some(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: None,
                ..Default::default()
            }))
            .ok()
        else {
            return;
        };
        let Ok((device, queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let blitter = MipmapBlitter::new(&device);
        let checker: [u8; 16] = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 255, 0, 0, 255,
        ];
        let px = read_mip1_rgba(&device, &queue, &blitter, (2, 2), &checker);
        assert!(
            px[0].abs_diff(188) <= 2 && px[1].abs_diff(188) <= 2 && px[2] <= 2 && px[3] == 255,
            "expected linear-averaged premul sRGB (188,188,0,255), got {px:?}"
        );
        let odd_pixels: [u8; 36] = [
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255,
            255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ];
        let odd_px = read_mip1_rgba(&device, &queue, &blitter, (3, 3), &odd_pixels);
        assert!(
            odd_px[0] > 180
                && odd_px[0].abs_diff(197) <= 3
                && odd_px[1].abs_diff(197) <= 3
                && odd_px[2].abs_diff(197) <= 3
                && odd_px[3] == 255,
            "expected odd 3x3 polyphase mip (~197,197,197,255), got {odd_px:?}"
        );
    }
}
