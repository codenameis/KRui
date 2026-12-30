use crate::wgpu_pipeline::create_sampleable_target;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TARGET_KEY: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_offscreen_target_key() -> u64 {
    NEXT_TARGET_KEY.fetch_add(1, Ordering::Relaxed)
}

/// Pooled offscreen color attachment used for `PushLayer`/`PopLayer` group opacity and swapchain blur.
pub(crate) struct OffscreenLayerTarget {
    pub cache_key: u64,
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
    pub _tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub aux_bg: wgpu::BindGroup,
    pub blur_src_bg: Option<(u64, wgpu::BindGroup)>,
}

impl OffscreenLayerTarget {
    pub(crate) fn destroy(self) {
        let Self {
            _tex,
            view,
            aux_bg,
            blur_src_bg,
            ..
        } = self;
        drop(blur_src_bg);
        drop(aux_bg);
        drop(view);
        _tex.destroy();
    }
}

const IDLE_LAYER_EVICT_FRAMES: u8 = 16;

/// Pool of reusable offscreen layer textures for nested `PushLayer`/`PopLayer` scopes.
#[derive(Default)]
pub(crate) struct LayerTargetPool {
    pub layers: Vec<OffscreenLayerTarget>,
    idle_frames: Vec<u8>,
    used_this_frame: usize,
}

impl LayerTargetPool {
    pub fn ensure_count(
        &mut self,
        device: &wgpu::Device,
        aux_bgl: &wgpu::BindGroupLayout,
        count: usize,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) {
        self.used_this_frame = self.used_this_frame.max(count);
        if let Some(first_mismatch) = self
            .layers
            .iter()
            .take(count)
            .position(|slot| slot.size != size || slot.format != format)
        {
            for old in self.layers.drain(first_mismatch..) {
                old.destroy();
            }
            self.idle_frames.drain(first_mismatch..);
            drop(device.poll(wgpu::PollType::Poll));
        }
        while self.layers.len() < count {
            let (tex, view, aux_bg) = create_sampleable_target(
                device,
                aux_bgl,
                size.0,
                size.1,
                format,
                wgpu::TextureUsages::empty(),
            );
            self.layers.push(OffscreenLayerTarget {
                cache_key: next_offscreen_target_key(),
                size,
                format,
                _tex: tex,
                view,
                aux_bg,
                blur_src_bg: None,
            });
            self.idle_frames.push(0);
        }
    }

    pub fn trim_idle(&mut self, max_idle_count: usize) {
        self.idle_frames.resize(self.layers.len(), 0);
        for (idx, age) in self.idle_frames.iter_mut().enumerate() {
            *age = if idx < self.used_this_frame {
                0
            } else {
                age.saturating_add(1)
            };
        }
        self.used_this_frame = 0;
        while self.layers.len() > max_idle_count
            && self.idle_frames.last().copied().unwrap_or(0) >= IDLE_LAYER_EVICT_FRAMES
        {
            self.idle_frames.pop();
            if let Some(old) = self.layers.pop() {
                old.destroy();
            }
        }
    }

    pub fn clear(&mut self) {
        for old in self.layers.drain(..) {
            old.destroy();
        }
        self.idle_frames.clear();
        self.used_this_frame = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_context::GpuContext;

    #[test]
    fn trim_idle_preserves_recently_used_layers_until_hysteresis_elapses() {
        let gpu = GpuContext::try_new().expect("wgpu adapter required");
        let mut pool = LayerTargetPool::default();
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        pool.ensure_count(gpu.device(), &gpu.aux_bgl, 2, (64, 64), fmt);
        pool.trim_idle(1);
        assert_eq!(pool.layers.len(), 2);
        for _ in 0..(IDLE_LAYER_EVICT_FRAMES - 1) {
            pool.trim_idle(1);
            assert_eq!(pool.layers.len(), 2);
        }
        pool.trim_idle(1);
        assert_eq!(pool.layers.len(), 1);
        pool.clear();
        assert!(pool.layers.is_empty());
    }
}
