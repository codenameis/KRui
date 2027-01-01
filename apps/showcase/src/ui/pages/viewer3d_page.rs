//! Page 6: External CC0-1.0 3D City Viewer loaded at runtime from disk (`.glb` / `.obj` + `.mtl`).

use crate::chart_bridge::{self, CITY3D_TEX_ID};
use crate::city_mesh::{
    CityBridgeState, CityCamera, CityCameraPreset, CityCpuRenderOpts, CityLightingPreset, CityMesh,
    load_city_file, resolve_default_city_path,
};
use crate::city_shader::rasterize_city_cpu;
use crate::{ActiveShowcaseTheme, ShowcaseRuntimeFlags, showcase_theme_to_index};
use krui::charts::ChartCanvasWidget;
use krui::controls::themes::{BuiltInTheme, SLOT_COMMON_THEME};
use krui::{
    CanvasDraw, CanvasRedrawMode, ColorScheme, DecodedImage, ExternalTextureId, PointerEvent,
    Scope, Signal, WheelEvent,
};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use ui::{StylesheetSlot, Use, View};

const DEFAULT_VP_SIZE: (u32, u32) = (800, 500);
const CITY_PRESET_DISTRICT: &str = "lowpoly_city.glb";
const CITY_PRESET_PARK: &str = "parque.glb";
const CITY_PRESET_HOTEL: &str = "hotel.glb";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CpuRenderCacheKey {
    mesh_rev: u64,
    yaw_bits: u32,
    pitch_bits: u32,
    dist_bits: u32,
    lighting: CityLightingPreset,
    wireframe: bool,
    theme_idx: u8,
    is_dark: bool,
    size_px: (u32, u32),
}

#[derive(Clone, Copy, Debug, Default)]
struct CityViewerOptions {
    wireframe: bool,
    auto_orbit: bool,
}

fn format_city_meta(mesh: &CityMesh) -> String {
    format!(
        "{} · {} tris · {} verts · {} meshes · {} mats · {} KB",
        mesh.source_name,
        mesh.triangle_count,
        mesh.vertex_count,
        mesh.mesh_count,
        mesh.material_count,
        mesh.file_size_kb
    )
}

#[derive(Clone, Copy, Debug)]
struct ThemeSelection {
    idx: u8,
}

impl Default for ThemeSelection {
    fn default() -> Self {
        Self {
            idx: showcase_theme_to_index(chart_bridge::current_theme()),
        }
    }
}

struct ScopedViewer3dState {
    scope: Option<Scope>,
    reg_id: u64,
    bridge: Rc<RefCell<CityBridgeState>>,
    dirty_rev: Signal<u64>,
    data_draw: CanvasDraw,
    redraw_mode: CanvasRedrawMode,
    drag_last: Option<(f32, f32)>,
    file_path: String,
    has_error: bool,
    error_msg: String,
    meta_summary: String,
    camera_status: String,
    use_gpu: bool,
    gpu_tex_id: ExternalTextureId,
    gpu_vp_size: (u32, u32),
}

impl Default for ScopedViewer3dState {
    fn default() -> Self {
        let theme = chart_bridge::current_theme();
        let scheme = chart_bridge::current_scheme();
        let (_, _, eff_scheme) = chart_bridge::chart_theme_for(theme, scheme);
        let initial_path = resolve_default_city_path(
            chart_bridge::city_file_override().as_deref(),
            CITY_PRESET_DISTRICT,
        );
        let file_path = initial_path.display().to_string();
        let (mesh_opt, has_error, error_msg, meta_summary) = match load_city_file(&initial_path) {
            Ok(mesh) => {
                let meta_summary = format_city_meta(&mesh);
                (Some(Arc::new(mesh)), false, String::new(), meta_summary)
            }
            Err(err) => (None, true, err, "No model loaded".to_string()),
        };
        let initial_cam = CityCamera::default();
        let bridge = Rc::new(RefCell::new(CityBridgeState {
            mesh: mesh_opt,
            camera: initial_cam,
            lighting: CityLightingPreset::ThemeSync,
            wireframe: false,
            auto_orbit: false,
            theme_idx: showcase_theme_to_index(theme),
            scheme: eff_scheme,
            stage_size: krui::Size::new(DEFAULT_VP_SIZE.0 as f32, DEFAULT_VP_SIZE.1 as f32),
        }));
        let scope = Scope::new();
        let dirty_rev = scope.run(|| Signal::new(0_u64));
        let use_gpu = chart_bridge::gpu_3d_enabled();
        let reg_id = chart_bridge::next_registration_id();
        chart_bridge::register_city3d(
            reg_id,
            Rc::clone(&bridge),
            dirty_rev,
            CITY3D_TEX_ID,
            chart_bridge::shared_runtime(use_gpu),
        );
        let data_draw = build_city_cpu_draw(Rc::clone(&bridge), dirty_rev);
        Self {
            scope: Some(scope),
            reg_id,
            bridge,
            dirty_rev,
            data_draw,
            redraw_mode: CanvasRedrawMode::Reactive,
            drag_last: None,
            file_path,
            has_error,
            error_msg,
            meta_summary,
            camera_status: initial_cam.format_badge(false),
            use_gpu,
            gpu_tex_id: CITY3D_TEX_ID,
            gpu_vp_size: DEFAULT_VP_SIZE,
        }
    }
}

impl Drop for ScopedViewer3dState {
    fn drop(&mut self) {
        chart_bridge::unregister_city3d(self.reg_id);
        if let Some(scope) = self.scope.take() {
            scope.dispose();
        }
    }
}

fn build_city_cpu_draw(bridge: Rc<RefCell<CityBridgeState>>, dirty_rev: Signal<u64>) -> CanvasDraw {
    let cache: RefCell<Option<(CpuRenderCacheKey, DecodedImage)>> = RefCell::new(None);
    CanvasDraw::new(move |ctx, size| {
        let _rev = dirty_rev.get();
        let (mesh_opt, cam, lighting, wireframe, theme_idx, is_dark) = {
            let mut st = bridge.borrow_mut();
            st.stage_size = size;
            (
                st.mesh.clone(),
                st.camera,
                st.lighting,
                st.wireframe,
                st.theme_idx,
                st.scheme == ColorScheme::Dark,
            )
        };
        let Some(mesh) = mesh_opt else {
            return;
        };
        let w = size.width.round().clamp(16.0, 512.0) as u32;
        let h = size.height.round().clamp(16.0, 320.0) as u32;
        let key = CpuRenderCacheKey {
            mesh_rev: mesh.revision,
            yaw_bits: cam.yaw_deg.to_bits(),
            pitch_bits: cam.pitch_deg.to_bits(),
            dist_bits: cam.distance.to_bits(),
            lighting,
            wireframe,
            theme_idx,
            is_dark,
            size_px: (w, h),
        };
        let mut slot = cache.borrow_mut();
        let hit = slot.as_ref().is_some_and(|(k, _)| *k == key);
        if !hit {
            let opts = CityCpuRenderOpts {
                lighting,
                wireframe,
                theme_idx,
                is_dark,
            };
            let prev = if let Some(img) = rasterize_city_cpu(&mesh, &cam, size, opts) {
                slot.replace((key, img))
            } else {
                None
            };
            let draw_img = slot.as_ref().map(|(_, img)| img.clone());
            drop(slot);
            drop(prev);
            if let Some(img) = draw_img {
                ctx.draw_image(img, 0.0, 0.0, size.width, size.height);
            }
            return;
        }
        let draw_img = slot.as_ref().map(|(_, img)| img.clone());
        drop(slot);
        if let Some(img) = draw_img {
            ctx.draw_image(img, 0.0, 0.0, size.width, size.height);
        }
    })
}

#[derive(View)]
pub struct Viewer3dPage {
    runtime: Use<ShowcaseRuntimeFlags>,
    theme_sheet: StylesheetSlot<ActiveShowcaseTheme>,
    state: ScopedViewer3dState,
    theme_sel: ThemeSelection,
    lighting_idx: u8,
    preset_idx: u8,
    opts: CityViewerOptions,
}

impl Viewer3dPage {
    fn bump_dirty(&self) {
        self.state.dirty_rev.update(|v| *v = v.wrapping_add(1));
    }

    fn sync_chrome(&mut self) {
        let theme = self.runtime.active_theme();
        let scheme = if self.runtime.is_dark_mode() {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let (_, _, eff_scheme) = chart_bridge::chart_theme_for(theme, scheme);
        let theme_idx = showcase_theme_to_index(theme);
        self.theme_sel.idx = theme_idx;
        let (cam, auto_orbit, stage_size) = {
            let mut st = self.state.bridge.borrow_mut();
            st.theme_idx = theme_idx;
            st.scheme = eff_scheme;
            (st.camera, st.auto_orbit, st.stage_size)
        };
        self.state.camera_status = cam.format_badge(auto_orbit);
        self.state.use_gpu = self.runtime.is_gpu_3d_available() && chart_bridge::gpu_3d_enabled();
        if stage_size.width >= 1.0 && stage_size.height >= 1.0 {
            self.state.gpu_vp_size = (
                stage_size.width.round().max(1.0) as u32,
                stage_size.height.round().max(1.0) as u32,
            );
        }
    }

    fn apply_theme(&mut self, theme: BuiltInTheme) {
        self.runtime.set_active_theme(theme);
        self.theme_sheet.set(SLOT_COMMON_THEME, theme.css());
        let scheme = if self.runtime.is_dark_mode() {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        chart_bridge::sync_showcase_theme(theme, scheme);
        self.sync_chrome();
    }

    fn select_m3(&mut self) {
        self.apply_theme(BuiltInTheme::Material3Expressive);
    }

    fn select_tailwind(&mut self) {
        self.apply_theme(BuiltInTheme::TailwindCss);
    }

    fn select_glass(&mut self) {
        self.apply_theme(BuiltInTheme::LiquidGlass);
    }

    fn on_path_input(&mut self, next: String) {
        self.state.file_path = next;
    }

    fn load_from_path(&mut self, path: &Path) {
        self.state.file_path = path.display().to_string();
        match load_city_file(path) {
            Ok(mesh) => {
                self.state.meta_summary = format_city_meta(&mesh);
                self.state.has_error = false;
                self.state.error_msg.clear();
                self.state.bridge.borrow_mut().mesh = Some(Arc::new(mesh));
                self.bump_dirty();
            }
            Err(err) => {
                self.state.has_error = true;
                self.state.error_msg = err;
                self.state.bridge.borrow_mut().mesh = None;
                self.bump_dirty();
            }
        }
        self.sync_chrome();
    }

    fn load_custom_file(&mut self) {
        let trimmed = self.state.file_path.trim().to_string();
        if trimmed.is_empty() {
            self.state.has_error = true;
            self.state.error_msg = "enter a `.glb` or `.obj` path before loading".to_string();
            return;
        }
        self.load_from_path(Path::new(&trimmed));
    }

    fn load_preset(&mut self, idx: u8, filename: &str) {
        self.preset_idx = idx;
        let path = resolve_default_city_path(None, filename);
        self.load_from_path(&path);
    }

    fn load_city_district(&mut self) {
        self.load_preset(0, CITY_PRESET_DISTRICT);
    }

    fn load_park_block(&mut self) {
        self.load_preset(1, CITY_PRESET_PARK);
    }

    fn load_hotel_tower(&mut self) {
        self.load_preset(2, CITY_PRESET_HOTEL);
    }

    fn apply_camera_preset(&mut self, preset: CityCameraPreset) {
        let mut st = self.state.bridge.borrow_mut();
        st.camera = CityCamera::from_preset(preset);
        st.auto_orbit = false;
        drop(st);
        self.opts.auto_orbit = false;
        self.bump_dirty();
        self.sync_chrome();
    }

    fn cam_aerial(&mut self) {
        self.apply_camera_preset(CityCameraPreset::Aerial);
    }

    fn cam_street(&mut self) {
        self.apply_camera_preset(CityCameraPreset::Street);
    }

    fn cam_top(&mut self) {
        self.apply_camera_preset(CityCameraPreset::TopDown);
    }

    fn cam_reset(&mut self) {
        self.apply_camera_preset(CityCameraPreset::Aerial);
    }

    fn set_lighting(&mut self, idx: u8) {
        self.lighting_idx = idx;
        self.state.bridge.borrow_mut().lighting = CityLightingPreset::from_code(idx);
        self.bump_dirty();
        self.sync_chrome();
    }

    fn light_theme(&mut self) {
        self.set_lighting(0);
    }

    fn light_day(&mut self) {
        self.set_lighting(1);
    }

    fn light_sunset(&mut self) {
        self.set_lighting(2);
    }

    fn light_night(&mut self) {
        self.set_lighting(3);
    }

    fn toggle_wireframe(&mut self) {
        self.opts.wireframe = !self.opts.wireframe;
        self.state.bridge.borrow_mut().wireframe = self.opts.wireframe;
        self.bump_dirty();
        self.sync_chrome();
    }

    fn toggle_auto_orbit(&mut self) {
        self.opts.auto_orbit = !self.opts.auto_orbit;
        self.state.bridge.borrow_mut().auto_orbit = self.opts.auto_orbit;
        self.bump_dirty();
        self.sync_chrome();
    }

    fn on_stage_down(&mut self, ev: PointerEvent) {
        if ev.click_count >= 2 {
            self.state.drag_last = None;
            self.apply_camera_preset(CityCameraPreset::Aerial);
            return;
        }
        self.state.drag_last = Some((ev.local_x, ev.local_y));
    }

    fn on_stage_move(&mut self, ev: PointerEvent) {
        let Some((px, py)) = self.state.drag_last else {
            return;
        };
        let dx = ev.local_x - px;
        let dy = ev.local_y - py;
        self.state.drag_last = Some((ev.local_x, ev.local_y));
        {
            let mut st = self.state.bridge.borrow_mut();
            st.camera.yaw_deg = (st.camera.yaw_deg - dx * 0.45).rem_euclid(360.0);
            st.camera.pitch_deg = (st.camera.pitch_deg + dy * 0.35).clamp(4.0, 86.0);
            st.auto_orbit = false;
        }
        self.opts.auto_orbit = false;
        self.bump_dirty();
        self.sync_chrome();
    }

    fn on_stage_up(&mut self, _ev: PointerEvent) {
        self.state.drag_last = None;
    }

    fn on_stage_wheel(&mut self, ev: WheelEvent) {
        {
            let mut st = self.state.bridge.borrow_mut();
            st.camera.distance = (st.camera.distance - ev.delta_y * 0.002).clamp(0.6, 4.5);
        }
        self.bump_dirty();
        self.sync_chrome();
    }
}
