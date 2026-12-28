//! Shared multi-layer GPU glyph atlas upload and array-texture growth helpers.

use crate::dual_atlas::DualGlyphAtlas;
use crate::wgpu_pipeline::{
    AtlasTextureViewSpec, create_color_atlas_texture, create_dual_atlas_bind_group,
    create_mask_atlas_texture,
};
use std::sync::Arc;

pub(crate) struct SharedGpuAtlas {
    pub packer: DualGlyphAtlas,
    pub mask_tex: wgpu::Texture,
    pub mask_gpu_layers: u32,
    pub color_tex: wgpu::Texture,
    pub color_gpu_layers: u32,
    pub sampler: wgpu::Sampler,
    pub bind_group: Arc<wgpu::BindGroup>,
}

impl SharedGpuAtlas {
    pub(crate) fn sync_and_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas_bgl: &wgpu::BindGroupLayout,
    ) -> Arc<wgpu::BindGroup> {
        let need_mask = self.packer.active_mask_layers();
        let need_color = self.packer.active_color_layers();
        let mut rebuilt = false;
        let mask_dim = self.packer.mask_dim();
        let color_dim = self.packer.color_dim();
        if need_mask > self.mask_gpu_layers {
            let new_tex = create_mask_atlas_texture(device, need_mask, mask_dim);
            self.mask_tex = grow_atlas_array_texture(
                device,
                queue,
                &self.mask_tex,
                mask_dim,
                self.mask_gpu_layers,
                new_tex,
            );
            self.mask_gpu_layers = need_mask;
            rebuilt = true;
        }
        if need_color > self.color_gpu_layers {
            let new_tex = create_color_atlas_texture(device, need_color, color_dim);
            self.color_tex = grow_atlas_array_texture(
                device,
                queue,
                &self.color_tex,
                color_dim,
                self.color_gpu_layers,
                new_tex,
            );
            self.color_gpu_layers = need_color;
            rebuilt = true;
        }
        if rebuilt {
            self.bind_group = Arc::new(create_dual_atlas_bind_group(
                device,
                atlas_bgl,
                AtlasTextureViewSpec {
                    texture: &self.mask_tex,
                    layers: self.mask_gpu_layers,
                },
                AtlasTextureViewSpec {
                    texture: &self.color_tex,
                    layers: self.color_gpu_layers,
                },
                &self.sampler,
            ));
        }
        self.packer
            .upload_dirty_pages(queue, &self.mask_tex, &self.color_tex);
        Arc::clone(&self.bind_group)
    }
}

fn grow_atlas_array_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    old_tex: &wgpu::Texture,
    dim: u32,
    old_layers: u32,
    new_tex: wgpu::Texture,
) -> wgpu::Texture {
    if old_layers > 0 {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui DualAtlas GPU Copy"),
        });
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: old_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &new_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: dim,
                height: dim,
                depth_or_array_layers: old_layers,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
    }
    new_tex
}
