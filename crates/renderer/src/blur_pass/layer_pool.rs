use crate::wgpu_pipeline::create_sampleable_target;

/// Pooled offscreen color attachment used for `PushLayer`/`PopLayer` group opacity and swapchain blur.
pub(crate) struct OffscreenLayerTarget {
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

/// Pool of reusable offscreen layer textures for nested `PushLayer`/`PopLayer` scopes.
#[derive(Default)]
pub(crate) struct LayerTargetPool {
    pub layers: Vec<OffscreenLayerTarget>,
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
        if let Some(first_mismatch) = self
            .layers
            .iter()
            .take(count)
            .position(|slot| slot.size != size || slot.format != format)
        {
            for old in self.layers.drain(first_mismatch..) {
                old.destroy();
            }
            let _ = device.poll(wgpu::PollType::Poll);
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
                size,
                format,
                _tex: tex,
                view,
                aux_bg,
                blur_src_bg: None,
            });
        }
    }

    pub fn trim_idle(&mut self, max_idle_count: usize) {
        if self.layers.len() > max_idle_count {
            for old in self.layers.drain(max_idle_count..) {
                old.destroy();
            }
        }
    }
}
