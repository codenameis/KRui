//! Viewport control (`BevyViewportControl`): mounts an offscreen Bevy / custom `wgpu` 3D scene
//! inside an [`ExternalTextureId`] viewport slot with bidirectional ECS inspector sync.

use crate::ecs_sync::{EcsSyncBridge, ReactiveEcsInspector};
use krui_host_api::EngineHudExt;
use krui_renderer::{
    ExternalViewport, ExternalViewportConfig, ExternalViewportTargets, GpuContext,
};
use krui_ui_types::{ExternalTextureId, NodeId, Timestamp};
use std::sync::Arc;

/// Configuration for [`BevyViewportControl`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BevyViewportConfig {
    /// Target [`ExternalTextureId`] slot displayed by the KRui viewport node.
    pub texture_id: ExternalTextureId,
    /// Initial offscreen viewport width in pixels.
    pub width: u32,
    /// Initial offscreen viewport height in pixels.
    pub height: u32,
    /// Offscreen render target format (`Rgba8Unorm` recommended).
    pub color_format: wgpu::TextureFormat,
    /// MSAA sample count (`1` or `4`).
    pub sample_count: u32,
    /// Depth buffer format (`Some(TextureFormat::Depth32Float)` by default).
    pub depth_format: Option<wgpu::TextureFormat>,
}

impl Default for BevyViewportConfig {
    fn default() -> Self {
        Self {
            texture_id: ExternalTextureId(100),
            width: 1280,
            height: 720,
            color_format: wgpu::TextureFormat::Rgba8Unorm,
            sample_count: 1,
            depth_format: Some(wgpu::TextureFormat::Depth32Float),
        }
    }
}

/// Sans-IO control hosting an offscreen 3D viewport slot (`ExternalViewport`) alongside
/// bidirectional ECS inspector synchronization.
pub struct BevyViewportControl {
    viewport: ExternalViewport,
    inspector: ReactiveEcsInspector,
}

impl BevyViewportControl {
    /// Creates a new viewport control bound to KRui's shared [`GpuContext`].
    pub fn new(gpu: Arc<GpuContext>, config: BevyViewportConfig) -> Self {
        let viewport = ExternalViewport::new(
            gpu,
            config.texture_id,
            ExternalViewportConfig {
                width: config.width,
                height: config.height,
                color_format: config.color_format,
                sample_count: config.sample_count,
                depth_format: config.depth_format,
            },
        );
        Self {
            viewport,
            inspector: ReactiveEcsInspector::new(),
        }
    }

    /// Registers an external Bevy `RenderTarget` `wgpu::TextureView` directly on this viewport's
    /// [`ExternalTextureId`] slot without copying pixels.
    pub fn register_bevy_render_target(&self, view: &wgpu::TextureView) {
        self.viewport.register_external_texture(view);
    }

    /// Returns mutable access to the underlying [`ExternalViewport`].
    pub fn viewport_mut(&mut self) -> &mut ExternalViewport {
        &mut self.viewport
    }

    /// Returns shared access to the underlying [`ExternalViewport`].
    pub fn viewport(&self) -> &ExternalViewport {
        &self.viewport
    }

    /// Returns shared access to the reactive ECS inspector.
    pub fn inspector(&self) -> &ReactiveEcsInspector {
        &self.inspector
    }

    /// Returns mutable access to the reactive ECS inspector (to queue UI edits).
    pub fn inspector_mut(&mut self) -> &mut ReactiveEcsInspector {
        &mut self.inspector
    }

    /// Executes custom `wgpu` / Bevy offscreen commands against this viewport's targets.
    pub fn render_viewport<F>(&self, label: &str, record: F)
    where
        F: FnOnce(
            &wgpu::Device,
            &wgpu::Queue,
            &mut wgpu::CommandEncoder,
            ExternalViewportTargets<'_>,
        ),
    {
        self.viewport.render(label, record);
    }

    /// Synchronizes viewport layout size with `viewport_node` using explicit monotonic `now`,
    /// flushes queued UI -> ECS patches, and pulls refreshed ECS snapshots into KRui signals.
    pub fn sync_frame(
        &mut self,
        app: &mut dyn EngineHudExt,
        viewport_node: NodeId,
        scale_factor: f32,
        now: Timestamp,
        ecs: &mut impl EcsSyncBridge,
    ) -> (usize, bool) {
        if let Some(rect) = app.node_layout(viewport_node) {
            if let Some(res) = self.viewport.sync_layout(rect, scale_factor, now) {
                app.mount_external_texture(
                    viewport_node,
                    self.viewport.texture_id(),
                    res.logical_size.0,
                    res.logical_size.1,
                );
                if let Some(ms) = res.deferred_redraw_ms {
                    app.schedule_deferred_redraw(ms);
                }
            }
        }
        let applied = self.inspector.flush_to_ecs(ecs);
        let pulled = self.inspector.pull_from_ecs(ecs);
        (applied, pulled)
    }
}
