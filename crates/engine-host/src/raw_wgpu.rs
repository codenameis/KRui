//! Raw `wgpu` original-mode viewport helper (`RawWgpuViewport`) supporting custom
//! `wgpu::RenderPass` / command encoders, MSAA resolve, depth buffer, and automatic
//! zero-copy registration to [`ExternalTextureId`] on KRui's shared [`GpuContext`].

use krui_host_api::EngineHudExt;
use krui_renderer::GpuContext;
use krui_ui_types::{ExternalTextureId, NodeId};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LIVE_RESIZE_REALLOC_INTERVAL: Duration = Duration::from_millis(120);

/// Configuration for [`RawWgpuViewport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawWgpuViewportConfig {
    /// Physical pixel width (`>= 1`).
    pub width: u32,
    /// Physical pixel height (`>= 1`).
    pub height: u32,
    /// Resolved color texture format registered with [`ExternalTextureId`] (default `Rgba8Unorm`).
    pub color_format: wgpu::TextureFormat,
    /// MSAA sample count (`1` for single-sampled or `4` for 4x MSAA with resolve).
    pub sample_count: u32,
    /// Optional depth/stencil attachment format (default `Some(TextureFormat::Depth32Float)`).
    pub depth_format: Option<wgpu::TextureFormat>,
}

impl Default for RawWgpuViewportConfig {
    fn default() -> Self {
        Self {
            width: 800,
            height: 600,
            color_format: wgpu::TextureFormat::Rgba8Unorm,
            sample_count: 1,
            depth_format: Some(wgpu::TextureFormat::Depth32Float),
        }
    }
}

/// Borrowed attachment views passed to custom raw `wgpu` render closures.
pub struct RawWgpuTargets<'a> {
    /// Active render attachment view (4x MSAA view when `sample_count > 1`, else resolved view).
    pub color_view: &'a wgpu::TextureView,
    /// MSAA resolve target (`Some(&resolved_color_view)` when `sample_count > 1`).
    pub resolve_target: Option<&'a wgpu::TextureView>,
    /// Depth attachment view when `depth_format` is configured.
    pub depth_view: Option<&'a wgpu::TextureView>,
    /// Physical pixel dimensions `(width, height)`.
    pub size: (u32, u32),
    /// Resolved color format.
    pub color_format: wgpu::TextureFormat,
    /// Depth attachment format, if enabled.
    pub depth_format: Option<wgpu::TextureFormat>,
    /// MSAA sample count (`1` or `4`).
    pub sample_count: u32,
}

/// Manages offscreen raw `wgpu` color/MSAA/depth render targets registered as a KRui
/// [`ExternalTextureId`] on a shared [`GpuContext`].
pub struct RawWgpuViewport {
    gpu: Arc<GpuContext>,
    texture_id: ExternalTextureId,
    config: RawWgpuViewportConfig,
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
    depth_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
    last_resize_at: Option<Instant>,
    pending_size: Option<(u32, u32)>,
    steady_syncs_since_resize: u8,
}

impl RawWgpuViewport {
    /// Allocates offscreen `wgpu` textures and registers `texture_id` on `gpu`.
    pub fn new(
        gpu: Arc<GpuContext>,
        texture_id: ExternalTextureId,
        mut config: RawWgpuViewportConfig,
    ) -> Self {
        let max_dim = gpu.device().limits().max_texture_dimension_2d.max(1);
        config.width = config.width.clamp(1, max_dim);
        config.height = config.height.clamp(1, max_dim);
        let requested_samples = if gpu.memory_budget().is_low_memory {
            1
        } else {
            config.sample_count
        };
        config.sample_count = normalize_sample_count(requested_samples);
        let targets = allocate_viewport_targets(gpu.device(), &config);
        gpu.register_external_texture(texture_id, &targets.color_view);
        Self {
            gpu,
            texture_id,
            config,
            color_tex: targets.color_tex,
            color_view: targets.color_view,
            msaa_tex: targets.msaa_tex,
            depth_tex: targets.depth_tex,
            last_resize_at: None,
            pending_size: None,
            steady_syncs_since_resize: 0,
        }
    }

    /// Reallocates offscreen targets when `(width, height)` changes and re-registers `texture_id`.
    /// Returns `true` when targets were resized.
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        self.pending_size = None;
        let max_dim = self.gpu.device().limits().max_texture_dimension_2d.max(1);
        let nw = width.clamp(1, max_dim);
        let nh = height.clamp(1, max_dim);
        if self.config.width == nw && self.config.height == nh {
            return false;
        }
        self.config.width = nw;
        self.config.height = nh;
        let targets = allocate_viewport_targets(self.gpu.device(), &self.config);
        self.color_tex = targets.color_tex;
        self.color_view = targets.color_view;
        self.msaa_tex = targets.msaa_tex;
        self.depth_tex = targets.depth_tex;
        self.gpu
            .register_external_texture(self.texture_id, &self.color_view);
        true
    }

    /// Returns `true` when a deferred viewport resize convergence is still pending.
    pub fn has_pending_resize(&self) -> bool {
        self.pending_size.is_some()
    }

    /// Synchronizes this viewport's physical size and `ExternalTexture` binding with `node_id`'s
    /// latest laid-out bounds in `app`. Returns `true` when the GPU targets were reallocated.
    pub fn sync_with_node(
        &mut self,
        app: &mut dyn EngineHudExt,
        node_id: NodeId,
        scale_factor: f32,
    ) -> bool {
        self.sync_with_node_at(app, node_id, scale_factor, Instant::now())
    }

    /// Clock-explicit variant of [`RawWgpuViewport::sync_with_node`] for deterministic resize testing.
    pub fn sync_with_node_at(
        &mut self,
        app: &mut dyn EngineHudExt,
        node_id: NodeId,
        scale_factor: f32,
        now: Instant,
    ) -> bool {
        let Some(rect) = app.node_layout(node_id) else {
            return false;
        };
        if !rect.width.is_finite() || !rect.height.is_finite() {
            return false;
        }
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor.clamp(1.0, 4.0)
        } else {
            1.0
        };
        let max_dim = self.gpu.device().limits().max_texture_dimension_2d.max(1);
        let pw = ((rect.width * scale).round().max(1.0) as u32).clamp(1, max_dim);
        let ph = ((rect.height * scale).round().max(1.0) as u32).clamp(1, max_dim);
        let lw = rect.width.round().max(1.0) as u32;
        let lh = rect.height.round().max(1.0) as u32;
        if pw == self.config.width && ph == self.config.height {
            self.pending_size = None;
            self.steady_syncs_since_resize = self.steady_syncs_since_resize.saturating_add(1);
            app.mount_external_texture(node_id, self.texture_id, lw, lh);
            return false;
        }
        let remaining = (self.steady_syncs_since_resize == 0)
            .then(|| {
                self.last_resize_at.and_then(|prev| {
                    LIVE_RESIZE_REALLOC_INTERVAL.checked_sub(now.saturating_duration_since(prev))
                })
            })
            .flatten()
            .filter(|d| !d.is_zero());
        if let Some(wait) = remaining {
            self.pending_size = Some((pw, ph));
            app.mount_external_texture(node_id, self.texture_id, lw, lh);
            app.schedule_deferred_redraw(
                u64::try_from(wait.as_micros().div_ceil(1_000))
                    .unwrap_or(u64::MAX)
                    .max(1),
            );
            return false;
        }
        let resized = self.resize(pw, ph);
        self.last_resize_at = Some(now);
        self.steady_syncs_since_resize = 0;
        app.mount_external_texture(node_id, self.texture_id, lw, lh);
        resized
    }

    /// Returns the shared [`GpuContext`].
    pub fn gpu_context(&self) -> &Arc<GpuContext> {
        &self.gpu
    }

    /// Returns a reference to the shared `wgpu::Device`.
    pub fn device(&self) -> &wgpu::Device {
        self.gpu.device()
    }

    /// Returns a reference to the shared `wgpu::Queue`.
    pub fn queue(&self) -> &wgpu::Queue {
        self.gpu.queue()
    }

    /// Returns the bound [`ExternalTextureId`].
    pub fn texture_id(&self) -> ExternalTextureId {
        self.texture_id
    }

    /// Returns the physical texture size `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Returns the resolved color texture format.
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.config.color_format
    }

    /// Returns the depth attachment format, if enabled.
    pub fn depth_format(&self) -> Option<wgpu::TextureFormat> {
        self.config.depth_format
    }

    /// Returns the normalized MSAA sample count (`1` or `4`).
    pub fn sample_count(&self) -> u32 {
        self.config.sample_count
    }

    /// Returns the resolved single-sampled `TextureView` registered with KRui.
    pub fn resolved_color_view(&self) -> &wgpu::TextureView {
        &self.color_view
    }

    /// Registers an external `wgpu::TextureView` directly onto this viewport's texture slot.
    pub fn register_external_texture(&self, view: &wgpu::TextureView) {
        self.gpu.register_external_texture(self.texture_id, view);
    }

    /// Records custom `wgpu` commands targeting this viewport and submits them to the shared queue.
    pub fn render<F>(&self, label: &str, record: F)
    where
        F: FnOnce(&wgpu::Device, &wgpu::Queue, &mut wgpu::CommandEncoder, RawWgpuTargets<'_>),
    {
        let mut encoder = self
            .gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        let (color_view, resolve_target) = match &self.msaa_tex {
            Some((_, msaa_view)) => (msaa_view, Some(&self.color_view)),
            None => (&self.color_view, None),
        };
        let depth_view = self.depth_tex.as_ref().map(|(_, dv)| dv);
        let targets = RawWgpuTargets {
            color_view,
            resolve_target,
            depth_view,
            size: (self.config.width, self.config.height),
            color_format: self.config.color_format,
            depth_format: self.config.depth_format,
            sample_count: self.config.sample_count,
        };
        record(self.gpu.device(), self.gpu.queue(), &mut encoder, targets);
        self.gpu.queue().submit(std::iter::once(encoder.finish()));
    }

    /// Opens a configured `wgpu::RenderPass` (handling MSAA resolve & depth attachment) and submits.
    pub fn render_pass<F>(
        &self,
        label: &str,
        clear_color: wgpu::Color,
        clear_depth: Option<f32>,
        draw: F,
    ) where
        F: FnOnce(&mut wgpu::RenderPass<'_>),
    {
        let safe_color = sanitize_clear_color(clear_color);
        let safe_depth = sanitize_clear_depth(clear_depth);
        self.render(label, |_device, _queue, encoder, targets| {
            let depth_att = targets
                .depth_view
                .map(|view| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: match safe_depth {
                            Some(d) => wgpu::LoadOp::Clear(d),
                            None => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                });
            let color_store = if targets.resolve_target.is_some() {
                wgpu::StoreOp::Discard
            } else {
                wgpu::StoreOp::Store
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: targets.color_view,
                    depth_slice: None,
                    resolve_target: targets.resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(safe_color),
                        store: color_store,
                    },
                })],
                depth_stencil_attachment: depth_att,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            draw(&mut pass);
        });
    }
}

impl Drop for RawWgpuViewport {
    fn drop(&mut self) {
        self.gpu.unregister_external_texture(self.texture_id);
    }
}

fn normalize_sample_count(count: u32) -> u32 {
    if count >= 4 {
        4
    } else {
        1
    }
}

fn sanitize_clear_color(color: wgpu::Color) -> wgpu::Color {
    let ch = |v: f64| if v.is_finite() { v } else { 0.0 };
    wgpu::Color {
        r: ch(color.r),
        g: ch(color.g),
        b: ch(color.b),
        a: ch(color.a),
    }
}

fn sanitize_clear_depth(depth: Option<f32>) -> Option<f32> {
    depth.map(|d| {
        if d.is_finite() {
            d.clamp(0.0, 1.0)
        } else {
            1.0
        }
    })
}

struct AllocatedTargets {
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
    depth_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
}

fn allocate_viewport_targets(
    device: &wgpu::Device,
    cfg: &RawWgpuViewportConfig,
) -> AllocatedTargets {
    let extent = wgpu::Extent3d {
        width: cfg.width.max(1),
        height: cfg.height.max(1),
        depth_or_array_layers: 1,
    };
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui RawWgpu Color Target"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: cfg.color_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let msaa_tex = (cfg.sample_count > 1).then(|| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("KRui RawWgpu MSAA Target"),
            size: extent,
            mip_level_count: 1,
            sample_count: cfg.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: cfg.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    });
    let depth_tex = cfg.depth_format.map(|df| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("KRui RawWgpu Depth Target"),
            size: extent,
            mip_level_count: 1,
            sample_count: cfg.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: df,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    });
    AllocatedTargets {
        color_tex,
        color_view,
        msaa_tex,
        depth_tex,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_color_and_depth_reject_non_finite_values() {
        let color = sanitize_clear_color(wgpu::Color {
            r: f64::NAN,
            g: f64::INFINITY,
            b: f64::NEG_INFINITY,
            a: 0.75,
        });
        assert_eq!(color.r, 0.0);
        assert_eq!(color.g, 0.0);
        assert_eq!(color.b, 0.0);
        assert_eq!(color.a, 0.75);
        assert_eq!(sanitize_clear_depth(Some(f32::NAN)), Some(1.0));
        assert_eq!(sanitize_clear_depth(Some(-0.5)), Some(0.0));
        assert_eq!(sanitize_clear_depth(Some(2.0)), Some(1.0));
        assert_eq!(sanitize_clear_depth(None), None);
    }
}
