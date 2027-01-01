//! Offscreen raw `wgpu` viewport helper (`ExternalViewport`) supporting custom
//! `wgpu::RenderPass` / command encoders, MSAA resolve, depth buffer, and automatic
//! zero-copy registration to [`ExternalTextureId`] on KRui's shared [`GpuContext`].

use crate::gpu_context::GpuContext;
use krui_style::LayoutRect;
use krui_ui_types::{ExternalTextureId, Timestamp};
use std::sync::Arc;

const LIVE_RESIZE_REALLOC_INTERVAL_US: u64 = 120_000;

/// Configuration for [`ExternalViewport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalViewportConfig {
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

impl Default for ExternalViewportConfig {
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

/// Result emitted by [`ExternalViewport::sync_layout`] so host controllers can mount the slot
/// and schedule a deferred redraw without coupling `krui-renderer` to `krui-host-api`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportSyncResult {
    /// `true` when GPU render targets were reallocated for the new physical dimensions.
    pub reallocated: bool,
    /// Rounded logical dimensions `(width, height)` to pass to `mount_external_texture`.
    pub logical_size: (u32, u32),
    /// Delay in milliseconds before retrying resize when live-resize throttling defers realloc.
    pub deferred_redraw_ms: Option<u64>,
}

/// Borrowed attachment views passed to custom raw `wgpu` render closures.
pub struct ExternalViewportTargets<'a> {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ResizeThrottleState {
    last_resize_at: Option<Timestamp>,
    pending_size: Option<(u32, u32)>,
    steady_syncs_since_resize: u8,
}

impl ResizeThrottleState {
    fn plan(
        &mut self,
        current_size: (u32, u32),
        target_size: (u32, u32),
        now: Timestamp,
    ) -> (bool, Option<u64>) {
        if target_size == current_size {
            self.pending_size = None;
            self.steady_syncs_since_resize = self.steady_syncs_since_resize.saturating_add(1);
            return (false, None);
        }
        let remaining_us = (self.steady_syncs_since_resize == 0)
            .then(|| {
                self.last_resize_at.and_then(|prev| {
                    let elapsed = now.saturating_duration_since(prev);
                    LIVE_RESIZE_REALLOC_INTERVAL_US.checked_sub(elapsed)
                })
            })
            .flatten()
            .filter(|&us| us > 0);
        if let Some(wait_us) = remaining_us {
            self.pending_size = Some(target_size);
            let wait_ms = wait_us.div_ceil(1_000).max(1);
            return (false, Some(wait_ms));
        }
        self.pending_size = None;
        self.last_resize_at = Some(now);
        self.steady_syncs_since_resize = 0;
        (true, None)
    }
}

/// Manages offscreen raw `wgpu` color/MSAA/depth render targets registered as a KRui
/// [`ExternalTextureId`] on a shared [`GpuContext`].
pub struct ExternalViewport {
    gpu: Arc<GpuContext>,
    texture_id: ExternalTextureId,
    config: ExternalViewportConfig,
    active_size: (u32, u32),
    alloc_size: (u32, u32),
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
    depth_tex: Option<(wgpu::Texture, wgpu::TextureView)>,
    throttle: ResizeThrottleState,
}

fn over_alloc_dim(dim: u32, max_dim: u32) -> u32 {
    let min_dim = dim.max(1).min(max_dim.max(1));
    min_dim
        .saturating_mul(5)
        .div_ceil(4)
        .next_multiple_of(64)
        .clamp(min_dim, max_dim.max(1))
}

impl ExternalViewport {
    /// Allocates offscreen `wgpu` textures and registers `texture_id` on `gpu`.
    pub fn new(
        gpu: Arc<GpuContext>,
        texture_id: ExternalTextureId,
        mut config: ExternalViewportConfig,
    ) -> Self {
        let max_dim = gpu.device().limits().max_texture_dimension_2d.max(1);
        let active_size = (
            config.width.max(1).min(max_dim),
            config.height.max(1).min(max_dim),
        );
        let alloc_size = active_size;
        config.width = alloc_size.0;
        config.height = alloc_size.1;
        let requested_samples = if gpu.memory_budget().is_low_memory {
            1
        } else {
            config.sample_count
        };
        config.sample_count = normalize_sample_count(requested_samples);
        let targets = allocate_viewport_targets(gpu.device(), &config);
        gpu.register_external_texture_with_uv(
            texture_id,
            &targets.color_view,
            [0.0, 0.0, 1.0, 1.0],
        );
        Self {
            gpu,
            texture_id,
            config,
            active_size,
            alloc_size,
            color_tex: targets.color_tex,
            color_view: targets.color_view,
            msaa_tex: targets.msaa_tex,
            depth_tex: targets.depth_tex,
            throttle: ResizeThrottleState::default(),
        }
    }

    /// Updates active viewport size; over-allocates with bucket padding only when exceeding `alloc_size`.
    /// Returns `true` when GPU targets were reallocated.
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        self.throttle.pending_size = None;
        let max_dim = self.gpu.device().limits().max_texture_dimension_2d.max(1);
        let nw = width.max(1).min(max_dim);
        let nh = height.max(1).min(max_dim);
        self.active_size = (nw, nh);
        if nw <= self.alloc_size.0 && nh <= self.alloc_size.1 {
            self.gpu
                .set_external_texture_uv(self.texture_id, self.uv_rect());
            return false;
        }
        let alloc_w = if nw > self.alloc_size.0 {
            over_alloc_dim(nw, max_dim)
        } else {
            self.alloc_size.0
        };
        let alloc_h = if nh > self.alloc_size.1 {
            over_alloc_dim(nh, max_dim)
        } else {
            self.alloc_size.1
        };
        self.alloc_size = (alloc_w, alloc_h);
        self.config.width = alloc_w;
        self.config.height = alloc_h;
        let targets = allocate_viewport_targets(self.gpu.device(), &self.config);
        let old_color_tex = std::mem::replace(&mut self.color_tex, targets.color_tex);
        self.color_view = targets.color_view;
        let old_msaa = std::mem::replace(&mut self.msaa_tex, targets.msaa_tex);
        let old_depth = std::mem::replace(&mut self.depth_tex, targets.depth_tex);
        if let Some((t, v)) = old_msaa {
            drop(v);
            t.destroy();
        }
        if let Some((t, v)) = old_depth {
            drop(v);
            t.destroy();
        }
        old_color_tex.destroy();
        crate::gpu_context::poll_device_maintenance(self.gpu.device());
        self.gpu.register_external_texture_with_uv(
            self.texture_id,
            &self.color_view,
            self.uv_rect(),
        );
        true
    }

    /// Returns `true` when a deferred viewport resize convergence is still pending.
    pub fn has_pending_resize(&self) -> bool {
        self.throttle.pending_size.is_some()
    }

    /// Plans and applies target reallocation against a laid-out `layout` rectangle and monotonic `now`.
    /// Returns `None` when `layout` contains non-finite dimensions.
    pub fn sync_layout(
        &mut self,
        layout: LayoutRect,
        scale_factor: f32,
        now: Timestamp,
    ) -> Option<ViewportSyncResult> {
        if !layout.width.is_finite() || !layout.height.is_finite() {
            return None;
        }
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor.clamp(1.0, 4.0)
        } else {
            1.0
        };
        let max_dim = self.gpu.device().limits().max_texture_dimension_2d.max(1);
        let pw = ((layout.width * scale).round().max(1.0) as u32)
            .max(1)
            .min(max_dim);
        let ph = ((layout.height * scale).round().max(1.0) as u32)
            .max(1)
            .min(max_dim);
        let logical_size = (
            layout.width.round().max(1.0) as u32,
            layout.height.round().max(1.0) as u32,
        );
        let (should_realloc, mut deferred_redraw_ms) =
            self.throttle.plan(self.active_size, (pw, ph), now);
        let reallocated = if should_realloc {
            self.resize(pw, ph)
        } else if pw <= self.alloc_size.0 && ph <= self.alloc_size.1 {
            self.active_size = (pw, ph);
            self.throttle.pending_size = None;
            deferred_redraw_ms = None;
            self.gpu
                .set_external_texture_uv(self.texture_id, self.uv_rect());
            false
        } else {
            false
        };
        Some(ViewportSyncResult {
            reallocated,
            logical_size,
            deferred_redraw_ms,
        })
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

    /// Returns the active viewport pixel size `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        self.active_size
    }

    /// Returns the backing over-allocated GPU texture size `(width, height)`.
    pub fn alloc_size(&self) -> (u32, u32) {
        self.alloc_size
    }

    /// Returns the cropped UV rectangle sampling `active_size` within `alloc_size`.
    pub fn uv_rect(&self) -> [f32; 4] {
        [
            0.0,
            0.0,
            self.active_size.0 as f32 / self.alloc_size.0.max(1) as f32,
            self.active_size.1 as f32 / self.alloc_size.1.max(1) as f32,
        ]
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
        self.gpu
            .register_external_texture_with_uv(self.texture_id, view, self.uv_rect());
    }

    /// Records custom `wgpu` commands targeting this viewport and submits them to the shared queue.
    pub fn render<F>(&self, label: &str, record: F)
    where
        F: FnOnce(
            &wgpu::Device,
            &wgpu::Queue,
            &mut wgpu::CommandEncoder,
            ExternalViewportTargets<'_>,
        ),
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
        let targets = ExternalViewportTargets {
            color_view,
            resolve_target,
            depth_view,
            size: self.active_size,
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
            let (w, h) = targets.size;
            pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, w, h);
            draw(&mut pass);
        });
    }
}

impl Drop for ExternalViewport {
    fn drop(&mut self) {
        self.gpu.unregister_external_texture(self.texture_id);
        if let Some((tex, _)) = &self.msaa_tex {
            tex.destroy();
        }
        if let Some((tex, _)) = &self.depth_tex {
            tex.destroy();
        }
        self.color_tex.destroy();
    }
}

fn normalize_sample_count(count: u32) -> u32 {
    if count >= 4 { 4 } else { 1 }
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
    cfg: &ExternalViewportConfig,
) -> AllocatedTargets {
    let extent = wgpu::Extent3d {
        width: cfg.width.max(1),
        height: cfg.height.max(1),
        depth_or_array_layers: 1,
    };
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui ExternalViewport Color Target"),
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
            label: Some("KRui ExternalViewport MSAA Target"),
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
            label: Some("KRui ExternalViewport Depth Target"),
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

    #[test]
    fn resize_throttle_defers_within_120ms_and_converges_after_window() {
        let mut st = ResizeThrottleState::default();
        assert_eq!(
            st.plan((64, 64), (100, 80), Timestamp::from_millis(10)),
            (true, None)
        );
        assert_eq!(st.pending_size, None);

        let deferred = st.plan((100, 80), (140, 90), Timestamp::from_millis(40));
        assert_eq!(deferred, (false, Some(90)));
        assert_eq!(st.pending_size, Some((140, 90)));

        let ready = st.plan((100, 80), (140, 90), Timestamp::from_millis(130));
        assert_eq!(ready, (true, None));
        assert_eq!(st.pending_size, None);

        assert_eq!(
            st.plan((140, 90), (140, 90), Timestamp::from_millis(140)),
            (false, None)
        );
        assert_eq!(
            st.plan((140, 90), (180, 120), Timestamp::from_millis(145)),
            (true, None)
        );
    }

    #[test]
    fn external_viewport_over_allocates_bucket_and_crops_uv_without_realloc() {
        let gpu = GpuContext::try_new().expect("wgpu adapter required");
        let mut vp = ExternalViewport::new(
            gpu,
            ExternalTextureId(99),
            ExternalViewportConfig {
                width: 200,
                height: 100,
                ..ExternalViewportConfig::default()
            },
        );
        assert_eq!(vp.size(), (200, 100));
        assert_eq!(vp.alloc_size(), (200, 100));
        assert_eq!(vp.uv_rect(), [0.0, 0.0, 1.0, 1.0]);

        assert!(vp.resize(220, 100));
        let bucket_w = over_alloc_dim(220, 8192);
        assert!(bucket_w >= 275 && bucket_w.is_multiple_of(64));
        assert_eq!(vp.alloc_size(), (bucket_w, 100));
        assert_eq!(vp.size(), (220, 100));
        assert!((vp.uv_rect()[2] - (220.0 / bucket_w as f32)).abs() < 1e-6);
        assert_eq!(
            vp.gpu_context()
                .resolve_external_aux_bg(vp.texture_id())
                .map(|(_, uv)| uv),
            Some(vp.uv_rect())
        );

        assert!(!vp.resize(240, 96));
        assert_eq!(
            vp.gpu_context()
                .resolve_external_aux_bg(vp.texture_id())
                .map(|(_, uv)| uv),
            Some(vp.uv_rect())
        );
        assert!(!vp.resize(bucket_w, 100));
        assert_eq!(vp.alloc_size(), (bucket_w, 100));
        assert_eq!(
            vp.gpu_context()
                .resolve_external_aux_bg(vp.texture_id())
                .map(|(_, uv)| uv),
            Some([0.0, 0.0, 1.0, 1.0])
        );

        let r1 = vp
            .sync_layout(
                LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 240.0,
                    height: 96.0,
                },
                1.0,
                Timestamp::from_millis(10),
            )
            .expect("sync 1");
        let _ = r1;
        let r2 = vp
            .sync_layout(
                LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 220.0,
                    height: 96.0,
                },
                1.0,
                Timestamp::from_millis(20),
            )
            .expect("sync 2");
        assert!(!r2.reallocated);
        assert!(!vp.has_pending_resize());
        assert_eq!(r2.deferred_redraw_ms, None);
        assert_eq!(
            vp.gpu_context()
                .resolve_external_aux_bg(vp.texture_id())
                .map(|(_, uv)| uv),
            Some(vp.uv_rect())
        );
    }
}
