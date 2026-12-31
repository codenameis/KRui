//! Desktop `winit` event hook driving Page 5's 3D chart viewport (`CHART_3D_WGSL`) OR Page 6's
//! external 3D city viewport (`CITY_3D_WGSL`) with eager GPU buffer release on unmount.

use crate::ShowcaseApp;
use crate::chart_bridge;
use crate::city_mesh::CityLightingPreset;
use crate::city_shader::{
    CITY_3D_UNIFORM_BYTES, CITY_3D_VERTEX_STRIDE, CITY_3D_WGSL, CityUniformInput,
    pack_city3d_uniforms,
};
use crate::ui::pages::main_page::MainPage;
use krui::charts::{
    CHART_3D_UNIFORM_BYTES, CHART_3D_VERTEX_STRIDE, CHART_3D_WGSL, Chart3dKind, Chart3dMeshScratch,
    Chart3dPassKind, Chart3dThemeTone, ColorMap3d, VisibilityMode, chart3d_vertices_as_bytes,
    pack_chart3d_uniforms, rebuild_chart3d_data_into, rebuild_chart3d_walls_into,
};
use krui::{
    DrawPrimitive, EngineSession, GpuMesh3dConfig, GpuMesh3dFrame, GpuMesh3dViewport,
    GpuMeshBufferSlice, HostedApp, LayoutRect, NativeApp, Size, Timestamp, WindowEventHooks,
};
use std::time::Instant;

const DEFAULT_VP_WIDTH: f32 = 640.0;
const DEFAULT_VP_HEIGHT: f32 = 440.0;
const MSAA_SAMPLES: u32 = 4;

enum ActiveGpuPipeline {
    None,
    Chart3d(GpuMesh3dViewport),
    City3d(GpuMesh3dViewport),
}

#[derive(Clone, Copy, Debug)]
struct AlphaDirtyFlags {
    verts: bool,
    indices: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChartRenderKey {
    scene_rev: u64,
    yaw_bits: u32,
    pitch_bits: u32,
    dist_bits: u32,
    kind: Chart3dKind,
    cmap: ColorMap3d,
    wireframe: VisibilityMode,
    contours: VisibilityMode,
    floor: VisibilityMode,
    tone: Chart3dThemeTone,
    size: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CityRenderKey {
    mesh_rev: u64,
    yaw_bits: u32,
    pitch_bits: u32,
    dist_bits: u32,
    lighting: CityLightingPreset,
    wireframe: bool,
    theme_idx: u8,
    is_dark: bool,
    size: (u32, u32),
}

/// Host hook attaching `GpuMesh3dViewport` to Page 5's 3D chart or Page 6's 3D city viewer.
pub struct ShowcaseGpu3dHooks {
    pipeline: ActiveGpuPipeline,
    scratch: Chart3dMeshScratch,
    alpha_vbytes: Vec<u8>,
    alpha_indices: Vec<u32>,
    last_back_signs_bits: Option<[u32; 2]>,
    last_chart_scene_rev: u64,
    last_chart_key: Option<ChartRenderKey>,
    last_city_mesh_rev: u64,
    last_city_key: Option<CityRenderKey>,
    epoch: Instant,
    gpu_init_failed: bool,
}

impl Default for ShowcaseGpu3dHooks {
    fn default() -> Self {
        Self::new()
    }
}

impl ShowcaseGpu3dHooks {
    /// Creates a new hook starting with no GPU resources allocated until a 3D view mounts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pipeline: ActiveGpuPipeline::None,
            scratch: Chart3dMeshScratch::default(),
            alpha_vbytes: Vec::new(),
            alpha_indices: Vec::new(),
            last_back_signs_bits: None,
            last_chart_scene_rev: 0,
            last_chart_key: None,
            last_city_mesh_rev: 0,
            last_city_key: None,
            epoch: Instant::now(),
            gpu_init_failed: false,
        }
    }

    fn release_resources(&mut self) {
        self.pipeline = ActiveGpuPipeline::None;
        self.scratch.wall_verts.clear();
        self.scratch.wall_verts.shrink_to_fit();
        self.scratch.wall_indices.clear();
        self.scratch.wall_indices.shrink_to_fit();
        self.scratch.floor_verts.clear();
        self.scratch.floor_verts.shrink_to_fit();
        self.scratch.floor_indices.clear();
        self.scratch.floor_indices.shrink_to_fit();
        self.scratch.opaque_verts.clear();
        self.scratch.opaque_verts.shrink_to_fit();
        self.scratch.opaque_indices.clear();
        self.scratch.opaque_indices.shrink_to_fit();
        self.alpha_vbytes.clear();
        self.alpha_vbytes.shrink_to_fit();
        self.alpha_indices.clear();
        self.alpha_indices.shrink_to_fit();
        self.last_back_signs_bits = None;
        self.last_chart_scene_rev = 0;
        self.last_chart_key = None;
        self.last_city_mesh_rev = 0;
        self.last_city_key = None;
    }

    fn combine_alpha_geometry(&mut self, dirty: AlphaDirtyFlags) {
        if self.scratch.floor_verts.is_empty() || self.scratch.floor_indices.is_empty() {
            return;
        }
        let wall_vbytes = chart3d_vertices_as_bytes(&self.scratch.wall_verts);
        let floor_vbytes = chart3d_vertices_as_bytes(&self.scratch.floor_verts);
        if dirty.verts {
            self.alpha_vbytes.clear();
            self.alpha_vbytes
                .reserve(wall_vbytes.len() + floor_vbytes.len());
            self.alpha_vbytes.extend_from_slice(wall_vbytes);
            self.alpha_vbytes.extend_from_slice(floor_vbytes);
        }
        if dirty.indices {
            let base = self.scratch.wall_verts.len() as u32;
            self.alpha_indices.clear();
            self.alpha_indices
                .reserve(self.scratch.wall_indices.len() + self.scratch.floor_indices.len());
            self.alpha_indices
                .extend_from_slice(&self.scratch.wall_indices);
            self.alpha_indices
                .extend(self.scratch.floor_indices.iter().map(|i| base + *i));
        }
    }

    fn present_chart3d(
        &mut self,
        session: &mut EngineSession<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>>,
        handle: &chart_bridge::ActiveViewer3dHandle,
        dt_secs: f32,
    ) {
        let anim_changed = handle.ctrl.tick_animation(dt_secs);
        let stage_rect = find_external_stage_rect(session, handle.ctrl.measured_size());
        let scale = session.scale_factor as f32;
        if !matches!(self.pipeline, ActiveGpuPipeline::Chart3d(_)) {
            self.release_resources();
            let created = GpuMesh3dViewport::new_from_session(
                session,
                GpuMesh3dConfig {
                    wgsl_source: CHART_3D_WGSL,
                    texture_id: handle.tex_id,
                    width: (stage_rect.width * scale).round().max(1.0) as u32,
                    height: (stage_rect.height * scale).round().max(1.0) as u32,
                    vertex_stride: CHART_3D_VERTEX_STRIDE,
                    uniform_bytes: CHART_3D_UNIFORM_BYTES,
                    sample_count: MSAA_SAMPLES,
                },
            );
            let Some(vp) = created else {
                self.gpu_init_failed = true;
                handle.runtime.set_gpu_3d_available(false);
                chart_bridge::set_gpu_3d_enabled(false);
                return;
            };
            self.pipeline = ActiveGpuPipeline::Chart3d(vp);
        }
        let ActiveGpuPipeline::Chart3d(vp) = &mut self.pipeline else {
            return;
        };
        let now_ts = Timestamp::from_micros(self.epoch.elapsed().as_micros() as u64);
        let reallocated = vp
            .viewport_mut()
            .sync_layout(stage_rect, scale, now_ts)
            .is_some_and(|r| r.reallocated);
        let vp_size = vp.viewport().size();

        let cam = handle.ctrl.camera.get_untracked();
        let spec = handle.ctrl.spec.get_untracked();
        let scene_rev = handle.ctrl.scene_revision.get_untracked();
        let tone = if handle.is_dark.get() {
            Chart3dThemeTone::Dark
        } else {
            Chart3dThemeTone::Light
        };
        let key = ChartRenderKey {
            scene_rev,
            yaw_bits: cam.yaw_deg.to_bits(),
            pitch_bits: cam.pitch_deg.to_bits(),
            dist_bits: cam.distance.to_bits(),
            kind: spec.kind,
            cmap: spec.color_map,
            wireframe: spec.wireframe,
            contours: spec.contours,
            floor: spec.floor_projection,
            tone,
            size: vp_size,
        };
        if self.last_chart_key == Some(key) && !anim_changed && !reallocated {
            return;
        }
        let back_signs = cam.back_wall_signs();
        let back_bits = [back_signs.0.to_bits(), back_signs.1.to_bits()];
        let walls_dirty = self.last_back_signs_bits != Some(back_bits);
        if walls_dirty {
            rebuild_chart3d_walls_into(&mut self.scratch, back_signs);
            self.last_back_signs_bits = Some(back_bits);
        }
        let data_dirty = self.last_chart_scene_rev != scene_rev;
        let mut opaque_indices_dirty = false;
        if data_dirty {
            let y_bounds = handle.ctrl.y_bounds();
            handle.ctrl.dataset.with_untracked(|ds| {
                rebuild_chart3d_data_into(&mut self.scratch, &spec, ds, y_bounds);
            });
            opaque_indices_dirty = self.scratch.indices_dirty;
            self.last_chart_scene_rev = scene_rev;
        }
        let has_floor =
            !self.scratch.floor_verts.is_empty() && !self.scratch.floor_indices.is_empty();
        let alpha_dirty = walls_dirty || data_dirty;
        let alpha_idx_dirty = walls_dirty || opaque_indices_dirty;
        if has_floor && (alpha_dirty || alpha_idx_dirty) {
            self.combine_alpha_geometry(AlphaDirtyFlags {
                verts: alpha_dirty,
                indices: alpha_idx_dirty,
            });
        }
        let (alpha_verts, alpha_indices): (&[u8], &[u32]) = if has_floor {
            (&self.alpha_vbytes, &self.alpha_indices)
        } else {
            (
                chart3d_vertices_as_bytes(&self.scratch.wall_verts),
                &self.scratch.wall_indices,
            )
        };
        let stage_size = Size::new(stage_rect.width, stage_rect.height);
        let scene_uniform =
            pack_chart3d_uniforms(&cam, stage_size, &spec, tone, Chart3dPassKind::Scene);
        let floor_uniform = (spec.kind == Chart3dKind::Surface
            && spec.floor_projection.is_visible())
        .then(|| pack_chart3d_uniforms(&cam, stage_size, &spec, tone, Chart3dPassKind::Floor));

        if let ActiveGpuPipeline::Chart3d(vp) = &mut self.pipeline {
            vp.render(GpuMesh3dFrame {
                opaque: GpuMeshBufferSlice {
                    verts: chart3d_vertices_as_bytes(&self.scratch.opaque_verts),
                    indices: &self.scratch.opaque_indices,
                    verts_dirty: data_dirty,
                    indices_dirty: opaque_indices_dirty,
                },
                alpha: GpuMeshBufferSlice {
                    verts: alpha_verts,
                    indices: alpha_indices,
                    verts_dirty: alpha_dirty,
                    indices_dirty: alpha_idx_dirty,
                },
                scene_uniform: &scene_uniform,
                floor_uniform: floor_uniform.as_ref().map(|u| &u[..]),
            });
        }
        self.last_chart_key = Some(key);
        session.app_mut().invalidate_damage();
    }

    fn present_city3d(
        &mut self,
        session: &mut EngineSession<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>>,
        handle: &chart_bridge::ActiveCity3dHandle,
        dt_secs: f32,
    ) {
        let (mesh_opt, mut cam, lighting, wireframe, theme_idx, is_dark, stage_size) = {
            let mut st = handle.state.borrow_mut();
            if st.auto_orbit && dt_secs.is_finite() && dt_secs > 0.0 {
                st.camera.yaw_deg =
                    (st.camera.yaw_deg + dt_secs.clamp(0.001, 0.05) * 18.0).rem_euclid(360.0);
            }
            (
                st.mesh.clone(),
                st.camera,
                st.lighting,
                st.wireframe,
                st.theme_idx,
                st.scheme == krui::ColorScheme::Dark,
                st.stage_size,
            )
        };
        let Some(mesh) = mesh_opt else {
            return;
        };
        let stage_rect = find_external_stage_rect(session, stage_size);
        let scale = session.scale_factor as f32;
        if !matches!(self.pipeline, ActiveGpuPipeline::City3d(_)) {
            self.release_resources();
            let created = GpuMesh3dViewport::new_from_session(
                session,
                GpuMesh3dConfig {
                    wgsl_source: CITY_3D_WGSL,
                    texture_id: handle.tex_id,
                    width: (stage_rect.width * scale).round().max(1.0) as u32,
                    height: (stage_rect.height * scale).round().max(1.0) as u32,
                    vertex_stride: CITY_3D_VERTEX_STRIDE,
                    uniform_bytes: CITY_3D_UNIFORM_BYTES,
                    sample_count: MSAA_SAMPLES,
                },
            );
            let Some(vp) = created else {
                self.gpu_init_failed = true;
                handle.runtime.set_gpu_3d_available(false);
                chart_bridge::set_gpu_3d_enabled(false);
                return;
            };
            self.pipeline = ActiveGpuPipeline::City3d(vp);
        }
        let ActiveGpuPipeline::City3d(vp) = &mut self.pipeline else {
            return;
        };
        let now_ts = Timestamp::from_micros(self.epoch.elapsed().as_micros() as u64);
        let reallocated = vp
            .viewport_mut()
            .sync_layout(stage_rect, scale, now_ts)
            .is_some_and(|r| r.reallocated);
        let vp_size = vp.viewport().size();
        cam.pitch_deg = cam.pitch_deg.clamp(4.0, 86.0);
        let key = CityRenderKey {
            mesh_rev: mesh.revision,
            yaw_bits: cam.yaw_deg.to_bits(),
            pitch_bits: cam.pitch_deg.to_bits(),
            dist_bits: cam.distance.to_bits(),
            lighting,
            wireframe,
            theme_idx,
            is_dark,
            size: vp_size,
        };
        if self.last_city_key == Some(key) && !reallocated {
            return;
        }
        let mesh_dirty = self.last_city_mesh_rev != mesh.revision;
        let scene_uniform = pack_city3d_uniforms(
            &cam,
            CityUniformInput {
                size: Size::new(stage_rect.width, stage_rect.height),
                lighting,
                theme_idx,
                is_dark,
                wireframe,
            },
        );
        vp.render(GpuMesh3dFrame {
            opaque: GpuMeshBufferSlice {
                verts: &mesh.vertex_bytes,
                indices: &mesh.indices,
                verts_dirty: mesh_dirty,
                indices_dirty: mesh_dirty,
            },
            alpha: GpuMeshBufferSlice {
                verts: &mesh.backdrop_bytes,
                indices: &mesh.backdrop_indices,
                verts_dirty: mesh_dirty,
                indices_dirty: mesh_dirty,
            },
            scene_uniform: &scene_uniform,
            floor_uniform: None,
        });
        self.last_city_mesh_rev = mesh.revision;
        self.last_city_key = Some(key);
        session.app_mut().invalidate_damage();
    }
}

fn find_external_stage_rect(
    session: &EngineSession<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>>,
    fallback: Size,
) -> LayoutRect {
    session
        .app()
        .current_scene()
        .primitives
        .iter()
        .find_map(DrawPrimitive::external_image_rect_and_transform)
        .map(|(rect, _)| rect)
        .unwrap_or(LayoutRect {
            x: 0.0,
            y: 0.0,
            width: fallback.width.max(DEFAULT_VP_WIDTH),
            height: fallback.height.max(DEFAULT_VP_HEIGHT),
        })
}

impl WindowEventHooks<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>> for ShowcaseGpu3dHooks {
    fn has_active_animations(
        &self,
        _session: &EngineSession<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>>,
    ) -> bool {
        chart_bridge::active_viewer3d()
            .is_some_and(|h| h.ctrl.auto_orbit.get_untracked() || h.ctrl.live_wave.get_untracked())
            || chart_bridge::active_city3d().is_some_and(|h| h.state.borrow().auto_orbit)
    }

    fn on_before_present(
        &mut self,
        session: &mut EngineSession<NativeApp<MainPage, ShowcaseApp, ShowcaseApp>>,
        dt_secs: f32,
    ) {
        if !chart_bridge::gpu_3d_enabled() || self.gpu_init_failed {
            if !matches!(self.pipeline, ActiveGpuPipeline::None) {
                self.release_resources();
            }
            return;
        }
        if let Some(chart_handle) = chart_bridge::active_viewer3d() {
            self.present_chart3d(session, &chart_handle, dt_secs);
        } else if let Some(city_handle) = chart_bridge::active_city3d() {
            self.present_city3d(session, &city_handle, dt_secs);
        } else if !matches!(self.pipeline, ActiveGpuPipeline::None) {
            self.release_resources();
        }
    }
}
