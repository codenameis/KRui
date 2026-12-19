//! Dual 3D viewport host supporting both direct Raw `wgpu` (`RawWgpuViewport`) and
//! Bevy 0.15 ECS (`krui-bevy` + `BevyEditorViewportHost`) using the same open `.obj` model.

pub use crate::mesh_obj;
pub mod wgpu_scene;

use crate::mesh_obj::{load_shared_open_model, SHARED_OPEN_MODEL_NAME};
use krui::{ExternalTextureId, GpuContext, NodeId, ViewTree};
use krui_bevy::{
    bevy_app::App, BevyEditorConfig, BevyEditorViewportHost, BevyWorldAdapter, EntityHandle,
    InspectorPatch, KruiBevyPlugin, KruiInspectable, TransformSnapshot,
};
use krui_engine_host::{RawWgpuViewport, RawWgpuViewportConfig};
use std::sync::Arc;
use wgpu_scene::{RenderModelParams, SharedModelGpu};

/// External texture ID reserved for Raw `wgpu` direct mode.
pub const RAW_WGPU_TEX_ID: ExternalTextureId = ExternalTextureId(801);
/// External texture ID reserved for Bevy 0.15 ECS viewport mode.
pub const BEVY_TEX_ID: ExternalTextureId = ExternalTextureId(802);

/// Camera and model state passed each frame into [`Gallery3dHost::sync_and_render`].
#[derive(Clone, Copy, Debug)]
pub struct Viewport3dFrameInput {
    pub engine_mode: i32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub distance: f32,
    pub model_scale: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Viewport3dRenderKey {
    mode: i32,
    viewport_node: NodeId,
    has_layout: bool,
    pw: u32,
    ph: u32,
    yaw_bits: u32,
    pitch_bits: u32,
    distance_bits: u32,
    model_scale_bits: u32,
}

struct Bevy3dEngine {
    host: BevyEditorViewportHost,
    app: App,
    entity: EntityHandle,
}

enum Active3dEngine {
    Raw(RawWgpuViewport),
    Bevy(Box<Bevy3dEngine>),
}

fn build_raw_viewport(gpu: &Arc<GpuContext>, sample_count: u32) -> RawWgpuViewport {
    RawWgpuViewport::new(
        gpu.clone(),
        RAW_WGPU_TEX_ID,
        RawWgpuViewportConfig {
            width: 640,
            height: 400,
            color_format: wgpu::TextureFormat::Rgba8Unorm,
            sample_count,
            depth_format: Some(wgpu::TextureFormat::Depth32Float),
        },
    )
}

fn build_bevy_engine(gpu: &Arc<GpuContext>, sample_count: u32) -> Box<Bevy3dEngine> {
    let mut host = BevyEditorViewportHost::new(
        gpu.clone(),
        BevyEditorConfig {
            texture_id: BEVY_TEX_ID,
            width: 640,
            height: 400,
            color_format: wgpu::TextureFormat::Rgba8Unorm,
            sample_count,
            depth_format: Some(wgpu::TextureFormat::Depth32Float),
        },
    );
    let mut app = App::new();
    app.add_plugins(KruiBevyPlugin);
    let ent = app
        .world_mut()
        .spawn(KruiInspectable {
            name: format!("OpenTeapot ({SHARED_OPEN_MODEL_NAME})"),
            parent_id: None,
            visible: true,
            transform: TransformSnapshot::default(),
        })
        .id();
    let entity = EntityHandle(ent.to_bits());
    host.inspector_mut().select(Some(entity));
    Box::new(Bevy3dEngine { host, app, entity })
}

/// Manages the active `Raw wgpu` or `Bevy 0.15 ECS` 3D viewport sharing one uploaded `open_teapot.obj` mesh.
pub struct Gallery3dHost {
    gpu: Arc<GpuContext>,
    sample_count: u32,
    shared_gpu: SharedModelGpu,
    vertex_count: usize,
    tri_count: usize,
    active: Option<Active3dEngine>,
    mounted_binding: Option<(i32, NodeId)>,
    last_render_key: Option<Viewport3dRenderKey>,
}

impl Gallery3dHost {
    /// Initializes GPU mesh buffers and the default Raw `wgpu` viewport (lazy-constructing Bevy ECS only when selected).
    pub fn new(gpu: Arc<GpuContext>) -> Self {
        let sample_count = if gpu.memory_budget().is_low_memory {
            1
        } else {
            4
        };
        let mesh = load_shared_open_model();
        let (vertex_count, tri_count) = (mesh.vertices.len(), mesh.indices.len() / 3);
        let shared_gpu = SharedModelGpu::new(
            gpu.device(),
            gpu.queue(),
            &mesh,
            wgpu::TextureFormat::Rgba8Unorm,
            sample_count,
        );
        let raw_viewport = build_raw_viewport(&gpu, sample_count);
        Self {
            gpu,
            sample_count,
            shared_gpu,
            vertex_count,
            tri_count,
            active: Some(Active3dEngine::Raw(raw_viewport)),
            mounted_binding: None,
            last_render_key: None,
        }
    }

    fn ensure_active_engine(&mut self, mode: i32) {
        let want_bevy = mode == 1;
        let already_matches = matches!(
            (&self.active, want_bevy),
            (Some(Active3dEngine::Bevy(_)), true) | (Some(Active3dEngine::Raw(_)), false)
        );
        if already_matches {
            return;
        }
        self.active = None;
        self.mounted_binding = None;
        self.last_render_key = None;
        self.active = Some(if want_bevy {
            Active3dEngine::Bevy(build_bevy_engine(&self.gpu, self.sample_count))
        } else {
            Active3dEngine::Raw(build_raw_viewport(&self.gpu, self.sample_count))
        });
    }

    /// Returns `(width, height)` physical size of the active mode's offscreen viewport.
    pub fn active_physical_size(&self, _engine_mode: i32) -> (u32, u32) {
        match &self.active {
            Some(Active3dEngine::Bevy(bevy)) => bevy.host.viewport().size(),
            Some(Active3dEngine::Raw(vp)) => vp.size(),
            None => (640, 400),
        }
    }

    fn active_has_pending_resize(&self) -> bool {
        match &self.active {
            Some(Active3dEngine::Bevy(bevy)) => bevy.host.viewport().has_pending_resize(),
            Some(Active3dEngine::Raw(vp)) => vp.has_pending_resize(),
            None => false,
        }
    }

    /// Returns latest Bevy ECS entity snapshot synchronized from `bevy_app.world()`.
    pub fn bevy_entity_snapshot(&self) -> Option<krui_bevy::EntityNodeSnapshot> {
        match &self.active {
            Some(Active3dEngine::Bevy(bevy)) => bevy.host.inspector().selected_snapshot(),
            _ => None,
        }
    }

    /// Pre-binds the active engine mode's [`ExternalTextureId`] before scene building.
    pub fn ensure_bound(&mut self, tree: &mut ViewTree, viewport_node: NodeId, mode: i32) -> bool {
        let mode = mode.clamp(0, 1);
        self.ensure_active_engine(mode);
        if self.mounted_binding == Some((mode, viewport_node)) {
            return false;
        }
        self.ensure_node_texture_binding(tree, viewport_node, mode);
        true
    }

    fn aa_label(&self) -> &'static str {
        if self.sample_count > 1 {
            "4x MSAA + Depth32Float"
        } else {
            "1x + Depth32Float"
        }
    }

    /// Returns an invariant telemetry label for the active 3D backend and shared open mesh.
    pub fn mode_summary(&self, engine_mode: i32) -> String {
        if engine_mode == 1 {
            let entity_id = match &self.active {
                Some(Active3dEngine::Bevy(bevy)) => bevy.entity.0,
                _ => 0,
            };
            format!(
                "Bevy 0.15 ECS (Entity #{}) · {} ({}v/{}t)",
                entity_id, SHARED_OPEN_MODEL_NAME, self.vertex_count, self.tri_count
            )
        } else {
            format!(
                "Raw wgpu Direct ({}) · {} ({}v/{}t)",
                self.aa_label(),
                SHARED_OPEN_MODEL_NAME,
                self.vertex_count,
                self.tri_count
            )
        }
    }

    fn ensure_node_texture_binding(
        &mut self,
        tree: &mut ViewTree,
        viewport_node: NodeId,
        mode: i32,
    ) {
        if self.mounted_binding == Some((mode, viewport_node)) {
            return;
        }
        let tex_id = if mode == 1 {
            BEVY_TEX_ID
        } else {
            RAW_WGPU_TEX_ID
        };
        let (pw, ph) = self.active_physical_size(mode);
        tree.mount_external_texture(viewport_node, tex_id, pw.max(1), ph.max(1));
        self.mounted_binding = Some((mode, viewport_node));
    }

    fn compute_render_key(
        &self,
        tree: &ViewTree,
        viewport_node: NodeId,
        scale_factor: f32,
        input: Viewport3dFrameInput,
    ) -> Viewport3dRenderKey {
        let mode = input.engine_mode.clamp(0, 1);
        let scale = scale_factor.clamp(1.0, 4.0);
        let (has_layout, pw, ph) = if let Some(rect) = tree.node_layout(viewport_node) {
            (
                true,
                (rect.width * scale).round().max(1.0) as u32,
                (rect.height * scale).round().max(1.0) as u32,
            )
        } else {
            let (fw, fh) = self.active_physical_size(mode);
            (false, fw, fh)
        };
        Viewport3dRenderKey {
            mode,
            viewport_node,
            has_layout,
            pw,
            ph,
            yaw_bits: input.yaw_deg.to_bits(),
            pitch_bits: input.pitch_deg.to_bits(),
            distance_bits: input.distance.to_bits(),
            model_scale_bits: input.model_scale.to_bits(),
        }
    }

    /// Resizes active offscreen target, runs Raw `wgpu` or Bevy ECS update when camera/viewport state
    /// changed, and draws `open_teapot.obj`. Returns `String::new()` when cached texture is unchanged.
    pub fn sync_and_render(
        &mut self,
        tree: &mut ViewTree,
        viewport_node: NodeId,
        scale_factor: f32,
        input: Viewport3dFrameInput,
    ) -> String {
        let mode = input.engine_mode.clamp(0, 1);
        self.ensure_active_engine(mode);
        self.ensure_node_texture_binding(tree, viewport_node, mode);
        let key = self.compute_render_key(tree, viewport_node, scale_factor, input);
        if !self.active_has_pending_resize() && self.last_render_key == Some(key) {
            return String::new();
        }
        let status = if mode == 1 {
            let (entity_bits, tr) = self.draw_bevy_pass(tree, viewport_node, scale_factor, input);
            format!(
                "Bevy 0.15 ECS (Entity #{}) · rot=({:.0}°, {:.0}°) scale={:.2} · {} ({}v/{}t)",
                entity_bits,
                tr.rotation_deg[0],
                tr.rotation_deg[1],
                tr.scale[0],
                SHARED_OPEN_MODEL_NAME,
                self.vertex_count,
                self.tri_count
            )
        } else {
            self.draw_raw_wgpu_pass(tree, viewport_node, scale_factor, input);
            format!(
                "Raw wgpu Direct ({}) · rot=({:.0}°, {:.0}°) · {} ({}v/{}t)",
                self.aa_label(),
                input.pitch_deg,
                input.yaw_deg,
                SHARED_OPEN_MODEL_NAME,
                self.vertex_count,
                self.tri_count
            )
        };
        self.last_render_key = (!self.active_has_pending_resize()).then_some(key);
        status
    }

    fn draw_bevy_pass(
        &mut self,
        tree: &mut ViewTree,
        viewport_node: NodeId,
        scale_factor: f32,
        input: Viewport3dFrameInput,
    ) -> (u64, TransformSnapshot) {
        let Some(Active3dEngine::Bevy(bevy)) = self.active.as_mut() else {
            return (0, TransformSnapshot::default());
        };
        let entity_bits = bevy.entity.0;
        bevy.host.inspector_mut().queue_patch(
            bevy.entity,
            InspectorPatch::SetTransform(TransformSnapshot {
                translation: [0.0, 0.0, 0.0],
                rotation_deg: [input.pitch_deg, input.yaw_deg, 0.0],
                scale: [input.model_scale; 3],
            }),
        );
        {
            let mut bridge = BevyWorldAdapter(bevy.app.world_mut());
            let _ = bevy
                .host
                .sync_frame(tree, viewport_node, scale_factor, &mut bridge);
        }
        bevy.app.update();
        let tr = bevy
            .host
            .inspector()
            .selected_snapshot()
            .map_or(TransformSnapshot::default(), |s| s.transform);
        self.shared_gpu.render_into(
            bevy.host.viewport(),
            RenderModelParams {
                yaw_deg: tr.rotation_deg[1],
                pitch_deg: tr.rotation_deg[0],
                distance: input.distance,
                model_scale: tr.scale[0],
                clear_rgba: [0.05, 0.12, 0.13, 1.0],
                base_color: [0.92, 0.56, 0.36, 1.0],
            },
        );
        (entity_bits, tr)
    }

    fn draw_raw_wgpu_pass(
        &mut self,
        tree: &mut ViewTree,
        viewport_node: NodeId,
        scale_factor: f32,
        input: Viewport3dFrameInput,
    ) {
        let Some(Active3dEngine::Raw(raw_viewport)) = self.active.as_mut() else {
            return;
        };
        let _ = raw_viewport.sync_with_node(tree, viewport_node, scale_factor);
        self.shared_gpu.render_into(
            raw_viewport,
            RenderModelParams {
                yaw_deg: input.yaw_deg,
                pitch_deg: input.pitch_deg,
                distance: input.distance,
                model_scale: input.model_scale,
                clear_rgba: [0.06, 0.09, 0.16, 1.0],
                base_color: [0.55, 0.49, 0.92, 1.0],
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Gallery3dHost, Viewport3dFrameInput};
    use krui::{krui, GpuContext, ViewTree};

    #[test]
    fn sync_and_render_skips_redundant_pass_until_camera_changes() {
        let Some(gpu) = GpuContext::try_new() else {
            return;
        };
        let mut tree = ViewTree::new();
        krui!(r#"<style>#slot { width: 160px; height: 120px; }</style><div id="slot" />"#)
            .mount(&mut tree, None);
        let vp_node = tree.find_by_id("slot").expect("slot node");
        let _ = tree.build_paint_scene(160, 120);

        let mut host = Gallery3dHost::new(gpu);
        let input = Viewport3dFrameInput {
            engine_mode: 0,
            yaw_deg: 25.0,
            pitch_deg: 18.0,
            distance: 3.0,
            model_scale: 1.0,
        };
        let first = host.sync_and_render(&mut tree, vp_node, 1.0, input);
        assert!(first.contains("Raw wgpu Direct"), "got: {first}");

        let repeat = host.sync_and_render(&mut tree, vp_node, 1.0, input);
        assert!(
            repeat.is_empty(),
            "unchanged camera/viewport must skip redundant GPU pass, got: {repeat}"
        );

        let orbited = host.sync_and_render(
            &mut tree,
            vp_node,
            1.0,
            Viewport3dFrameInput {
                yaw_deg: 45.0,
                ..input
            },
        );
        assert!(orbited.contains("Raw wgpu Direct"), "got: {orbited}");

        let switched_bevy = host.sync_and_render(
            &mut tree,
            vp_node,
            1.0,
            Viewport3dFrameInput {
                engine_mode: 1,
                ..input
            },
        );
        assert!(
            switched_bevy.contains("Bevy 0.15 ECS"),
            "got: {switched_bevy}"
        );

        let switched_back = host.sync_and_render(&mut tree, vp_node, 1.0, input);
        assert!(
            switched_back.contains("Raw wgpu Direct"),
            "got: {switched_back}"
        );
    }
}
