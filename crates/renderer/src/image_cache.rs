//! Bounded GPU LRU cache for decoded `<img>` RGBA8 textures (`ImageGpuCache`) and host
//! `ExternalTextureRegistry` mapping [`ExternalTextureId`] -> external `wgpu::TextureView`s.

use krui_style::Affine2;
use krui_style::LayoutRect;
use krui_ui_types::{DecodedImage, ExternalTextureId, ImageId};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

const MAX_IMAGE_CACHE_ENTRIES: usize = 128;
const MAX_IMAGE_CACHE_BYTES: usize = 128 * 1024 * 1024;
pub(crate) const MIN_LAYOUT_UPLOAD_DIM: u32 = 128;

/// Computes a 2x-supersampled, power-of-two texture upload cap from rendered physical size.
pub(crate) fn compute_desired_image_upload_dim(
    rect: LayoutRect,
    uv_rect: [f32; 4],
    transform: Affine2,
    surface_scale: f32,
) -> u32 {
    let sx = transform.a.hypot(transform.b).max(1e-3);
    let sy = transform.c.hypot(transform.d).max(1e-3);
    let uv_w = (uv_rect[2] - uv_rect[0]).abs().clamp(0.05, 1.0);
    let uv_h = (uv_rect[3] - uv_rect[1]).abs().clamp(0.05, 1.0);
    let needed_w = (rect.width.abs() * sx * surface_scale) / uv_w;
    let needed_h = (rect.height.abs() * sy * surface_scale) / uv_h;
    let raw = (needed_w.max(needed_h) * 2.0).ceil();
    if !raw.is_finite() || raw <= MIN_LAYOUT_UPLOAD_DIM as f32 {
        return MIN_LAYOUT_UPLOAD_DIM;
    }
    let clamped = raw.min((u32::MAX / 2) as f32) as u32;
    clamped
        .checked_next_power_of_two()
        .unwrap_or(u32::MAX)
        .max(MIN_LAYOUT_UPLOAD_DIM)
}

mod upload_prep;
use self::upload_prep::upload_premultiplied_rgba8_texture;

fn retire_texture(
    deferred: &mut Vec<(wgpu::Texture, Weak<wgpu::BindGroup>)>,
    tex: wgpu::Texture,
    aux_bg: Arc<wgpu::BindGroup>,
) {
    let weak = Arc::downgrade(&aux_bg);
    drop(aux_bg);
    if weak.strong_count() == 0 {
        tex.destroy();
    } else {
        deferred.push((tex, weak));
    }
}

fn sweep_deferred_destroys(deferred: &mut Vec<(wgpu::Texture, Weak<wgpu::BindGroup>)>) {
    let mut idx = 0;
    while idx < deferred.len() {
        if deferred[idx].1.strong_count() == 0 {
            let (tex, _) = deferred.swap_remove(idx);
            tex.destroy();
        } else {
            idx += 1;
        }
    }
}

struct CachedGpuImage {
    id: ImageId,
    tex: wgpu::Texture,
    aux_bg: Arc<wgpu::BindGroup>,
    byte_size: usize,
    uploaded_max_dim: u32,
    last_used_tick: u64,
    last_frame_epoch: u64,
}

/// Bounded LRU GPU texture cache for raster `<img>` [`DecodedImage`] payloads.
pub(crate) struct ImageGpuCache {
    entries: Vec<CachedGpuImage>,
    deferred_destroy: Vec<(wgpu::Texture, Weak<wgpu::BindGroup>)>,
    total_bytes: usize,
    max_bytes: usize,
    tick: u64,
    frame_epoch: u64,
}

impl Drop for ImageGpuCache {
    fn drop(&mut self) {
        for entry in self.entries.drain(..) {
            entry.tex.destroy();
        }
        for (tex, _) in self.deferred_destroy.drain(..) {
            tex.destroy();
        }
    }
}

impl Default for ImageGpuCache {
    fn default() -> Self {
        Self::with_max_bytes(MAX_IMAGE_CACHE_BYTES)
    }
}

impl ImageGpuCache {
    pub(crate) fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            entries: Vec::new(),
            deferred_destroy: Vec::new(),
            total_bytes: 0,
            max_bytes: max_bytes.max(1),
            tick: 0,
            frame_epoch: 0,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame_epoch = self.frame_epoch.wrapping_add(1);
        sweep_deferred_destroys(&mut self.deferred_destroy);
    }

    pub(crate) fn stats(&self) -> (usize, usize) {
        (self.entries.len(), self.total_bytes)
    }

    pub(crate) fn trim_stale_idle(&mut self) -> usize {
        let epoch = self.frame_epoch;
        let mut evicted = 0_usize;
        let mut freed_bytes = 0_usize;
        let mut idx = 0;
        while idx < self.entries.len() {
            if self.entries[idx].last_frame_epoch == epoch {
                idx += 1;
            } else {
                let entry = self.entries.swap_remove(idx);
                evicted += 1;
                freed_bytes = freed_bytes.saturating_add(entry.byte_size);
                retire_texture(&mut self.deferred_destroy, entry.tex, entry.aux_bg);
            }
        }
        sweep_deferred_destroys(&mut self.deferred_destroy);
        self.total_bytes = self.total_bytes.saturating_sub(freed_bytes);
        if self.entries.is_empty() || self.entries.len() * 4 < self.entries.capacity() {
            self.entries.shrink_to_fit();
        }
        evicted
    }

    fn evict_to_budget(&mut self, incoming_bytes: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_IMAGE_CACHE_ENTRIES
                || self.total_bytes.saturating_add(incoming_bytes) > self.max_bytes)
        {
            if let Some((victim, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_used_tick)
            {
                let evicted = self.entries.swap_remove(victim);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.byte_size);
                retire_texture(&mut self.deferred_destroy, evicted.tex, evicted.aux_bg);
            } else {
                break;
            }
        }
    }

    /// Uploads or returns a cached `BindGroup` (matching `aux_bgl`) capped to `desired_max_dim`,
    /// lazily re-uploading at higher resolution if the image is later drawn larger.
    pub(crate) fn get_or_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        aux_bgl: &wgpu::BindGroupLayout,
        img: &DecodedImage,
        desired_max_dim: u32,
    ) -> Arc<wgpu::BindGroup> {
        self.tick = self.tick.wrapping_add(1);
        sweep_deferred_destroys(&mut self.deferred_destroy);
        let hw_max = device.limits().max_texture_dimension_2d.max(1);
        let effective_cap = desired_max_dim.max(MIN_LAYOUT_UPLOAD_DIM).min(hw_max);
        let src_max = img.width.max(img.height).max(1);
        let target_dim = src_max.min(effective_cap);
        if let Some(pos) = self.entries.iter().position(|e| e.id == img.id) {
            if self.entries[pos].uploaded_max_dim >= target_dim {
                let entry = &mut self.entries[pos];
                entry.last_used_tick = self.tick;
                entry.last_frame_epoch = self.frame_epoch;
                return Arc::clone(&entry.aux_bg);
            }
            let old = self.entries.swap_remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(old.byte_size);
            retire_texture(&mut self.deferred_destroy, old.tex, old.aux_bg);
        }
        let (tex, byte_size, uploaded_max_dim) =
            upload_premultiplied_rgba8_texture(device, queue, img, effective_cap);
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let aux_bg = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("KRui Image Aux BindGroup"),
            layout: aux_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        }));
        self.evict_to_budget(byte_size);
        self.total_bytes = self.total_bytes.saturating_add(byte_size);
        self.entries.push(CachedGpuImage {
            id: img.id,
            tex,
            aux_bg: Arc::clone(&aux_bg),
            byte_size,
            uploaded_max_dim,
            last_used_tick: self.tick,
            last_frame_epoch: self.frame_epoch,
        });
        aux_bg
    }
}

const MAX_EXTERNAL_TEXTURES: usize = 512;

/// Host registry mapping [`ExternalTextureId`] slots to `wgpu::BindGroup`s bound to `aux_bgl`.
#[derive(Default)]
pub(crate) struct ExternalTextureRegistry {
    slots: HashMap<ExternalTextureId, Arc<wgpu::BindGroup>>,
    rejected_count: u64,
}

impl ExternalTextureRegistry {
    pub(crate) fn register(
        &mut self,
        device: &wgpu::Device,
        aux_bgl: &wgpu::BindGroupLayout,
        id: ExternalTextureId,
        view: &wgpu::TextureView,
    ) -> bool {
        if !self.slots.contains_key(&id) && self.slots.len() >= MAX_EXTERNAL_TEXTURES {
            self.rejected_count = self.rejected_count.saturating_add(1);
            return false;
        }
        let bg = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("KRui ExternalTexture BindGroup"),
            layout: aux_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            }],
        }));
        self.slots.insert(id, bg);
        true
    }

    pub(crate) fn unregister(&mut self, id: ExternalTextureId) {
        self.slots.remove(&id);
    }

    pub(crate) fn get(&self, id: ExternalTextureId) -> Option<Arc<wgpu::BindGroup>> {
        self.slots.get(&id).cloned()
    }

    pub(crate) fn stats(&self) -> (usize, u64) {
        (self.slots.len(), self.rejected_count)
    }
}
