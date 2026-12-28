//! Pure-Rust interactive 3D chart controller with zero-relayout orbit, reactive data binding, and 3-layer drawing.

use crate::chart3d_interaction::{
    RasterGuard, Refs3d, build_3d_handlers, build_3d_pinch_handler, format_cam_badge,
    format_idle_3d, refresh_hovered_readout,
};
use crate::chart3d_model::{
    Camera3d, CameraPreset3d, Chart3dDataset, Chart3dSpec, ColorMap3d, advance_live_wave,
};
use crate::raster3d::RasterBuffer3d;
use crate::render_3d::{Chart3dView, render_3d_chrome_with_meta, render_3d_data_layer_with_buffer};
use crate::render_3d_chrome::compute_axis_3d_meta;
use crate::theme::ChartTheme;
use crate::tooltip::TooltipItem;
use krui_signals::{Effect, Signal, batch};
use krui_ui_types::{CanvasDraw, PinchHandler, PointerHandler, Size, WheelHandler};
use std::cell::Cell;

/// Reactive controller for SciChart-grade 3D `Surface`, `Bar3d`, and `Scatter3d` (`0` `Rc<RefCell>`).
#[derive(Clone)]
pub struct Chart3dController {
    /// Active 3D chart layout & style configuration.
    pub spec: Signal<Chart3dSpec>,
    /// Active 3D dataset (`Surface`, `Bar3d`, or `Scatter3d`).
    pub dataset: Signal<Chart3dDataset>,
    /// Interactive orbit camera pose.
    pub camera: Signal<Camera3d>,
    /// Chart theme tokens.
    pub theme: Signal<ChartTheme>,
    /// Continuous gentle turntable orbit flag.
    pub auto_orbit: Signal<bool>,
    /// Continuous real-time 3D wave streaming animation flag.
    pub live_wave: Signal<bool>,
    /// Data Layer canvas draw closure (SW/test path).
    pub data_draw: CanvasDraw,
    /// Overlay Layer canvas draw closure (3-wall XYZ projection + axes + halo).
    pub overlay_draw: CanvasDraw,
    /// Pointer press handler (orbit drag anchor + instant pick).
    pub on_pointer_down: PointerHandler,
    /// Pointer move handler (orbit rotation or pixel-exact 3D picking).
    pub on_pointer_move: PointerHandler,
    /// Pointer release handler.
    pub on_pointer_up: PointerHandler,
    /// Wheel camera distance zoom handler.
    pub on_wheel: WheelHandler,
    /// Two-finger pinch zoom and centroid pan/orbit handler.
    pub on_pinch: PinchHandler,
    /// Floating tooltip visibility.
    pub tooltip_visible: Signal<bool>,
    /// Floating tooltip CSS opacity (`0.0` or `1.0`).
    pub tooltip_opacity: Signal<f32>,
    /// Floating tooltip X offset in pixels.
    pub tooltip_x: Signal<f32>,
    /// Floating tooltip Y offset in pixels.
    pub tooltip_y: Signal<f32>,
    /// Tooltip header label.
    pub tooltip_title: Signal<String>,
    /// Tooltip value rows.
    pub tooltip_items: Signal<Vec<TooltipItem>>,
    /// Docked summary status bar text.
    pub docked_summary: Signal<String>,
    /// Compact camera pose badge updated on discrete camera changes (`Auto Orbit · Live` when spinning).
    pub camera_status: Signal<String>,
    /// Monotonic revision bumped when 3D geometry/colormap/floor changes (never on orbit drag).
    pub scene_revision: Signal<u64>,
    refs: Refs3d,
    wave_phase: Signal<f32>,
}

impl Chart3dController {
    /// Creates a new [`Chart3dController`] with Z-buffer picking, orbit/zoom, and live wave wired.
    pub fn new(spec: Chart3dSpec, dataset: Chart3dDataset, theme: ChartTheme) -> Self {
        let camera = Camera3d::default();
        let initial_docked = format_idle_3d(&spec);
        let initial_cam = format_cam_badge(&camera);
        let initial_meta = compute_axis_3d_meta(&spec, &dataset);

        let refs = Refs3d {
            spec: Signal::new(spec),
            dataset: Signal::new(dataset),
            camera: Signal::new(camera),
            theme: Signal::new(theme),
            axis_meta: Signal::new(initial_meta),
            scene_rev: Signal::new(1),
            active_hit: Signal::new(None),
            last_hit_key: Signal::new(Cell::new(0)),
            measured: Signal::new(Cell::new(Size::new(640.0, 400.0))),
            drag_state: Signal::new(None),
            raster: Signal::new(Cell::new(RasterBuffer3d::default())),
            tt_vis: Signal::new(false),
            tt_op: Signal::new(0.0),
            tt_x: Signal::new(0.0),
            tt_y: Signal::new(0.0),
            tt_title: Signal::new(String::new()),
            tt_items: Signal::new(Vec::new()),
            docked: Signal::new(initial_docked),
            cam_status: Signal::new(initial_cam),
        };
        let (data_draw, overlay_draw) = build_3d_draws(refs);
        let (on_pointer_down, on_pointer_move, on_pointer_up, on_wheel) = build_3d_handlers(refs);
        let on_pinch = build_3d_pinch_handler(refs);

        Self {
            spec: refs.spec,
            dataset: refs.dataset,
            camera: refs.camera,
            theme: refs.theme,
            auto_orbit: Signal::new(false),
            live_wave: Signal::new(false),
            data_draw,
            overlay_draw,
            on_pointer_down,
            on_pointer_move,
            on_pointer_up,
            on_wheel,
            on_pinch,
            tooltip_visible: refs.tt_vis,
            tooltip_opacity: refs.tt_op,
            tooltip_x: refs.tt_x,
            tooltip_y: refs.tt_y,
            tooltip_title: refs.tt_title,
            tooltip_items: refs.tt_items,
            docked_summary: refs.docked,
            camera_status: refs.cam_status,
            scene_revision: refs.scene_rev,
            refs,
            wave_phase: Signal::new(0.0),
        }
    }

    /// Returns the resolved `(y_min, y_max)` axis domain currently active for rendering and picking.
    pub fn y_bounds(&self) -> (f64, f64) {
        self.refs.axis_meta.with_untracked(|m| m.y_bounds)
    }

    /// Replaces the 3D spec and dataset while preserving current camera orbit.
    pub fn set_model(&self, spec: Chart3dSpec, dataset: Chart3dDataset) {
        let idle = format_idle_3d(&spec);
        let next_meta = compute_axis_3d_meta(&spec, &dataset);
        let r = self.refs;
        batch(move || {
            r.spec.set(spec);
            r.dataset.set(dataset);
            if r.axis_meta.with_untracked(|prev| *prev != next_meta) {
                r.axis_meta.set(next_meta);
            }
            r.scene_rev.update(|v| *v = v.wrapping_add(1));
            r.docked.set(idle);
            r.active_hit.set(None);
            r.tt_vis.set(false);
            r.tt_op.set(0.0);
        });
        self.clear_hit_key_cache();
    }

    /// Mutates the active 3D dataset in-place, updating Y/tick metadata only when bounds or labels change.
    pub fn update_dataset(&self, f: impl FnOnce(&mut Chart3dDataset)) {
        let r = self.refs;
        batch(move || {
            r.dataset.update(f);
            let next_meta = r
                .spec
                .with_untracked(|sp| r.dataset.with_untracked(|ds| compute_axis_3d_meta(sp, ds)));
            if r.axis_meta.with_untracked(|prev| *prev != next_meta) {
                r.axis_meta.set(next_meta.clone());
            }
            r.scene_rev.update(|v| *v = v.wrapping_add(1));
            refresh_hovered_readout(r, next_meta.y_bounds);
        });
    }

    /// Replaces only the active 3D dataset cleanly, ideal for live telemetry streams.
    pub fn set_dataset(&self, dataset: Chart3dDataset) {
        self.update_dataset(|slot| *slot = dataset);
    }

    /// Binds an external reactive `Signal<Chart3dDataset>` directly to this 3D chart controller.
    pub fn bind_dataset(&self, source: Signal<Chart3dDataset>) -> Effect {
        let this = self.clone();
        Effect::new(move || {
            source.with(|ds| this.update_dataset(|slot| *slot = ds.clone()));
        })
    }

    /// Locks or restores automatic Y-axis bounds without replacing the dataset.
    pub fn set_y_domain(&self, y_domain: Option<(f64, f64)>) {
        let r = self.refs;
        batch(move || {
            r.spec.update(|s| s.y_domain = y_domain);
            let next_meta = r
                .spec
                .with_untracked(|sp| r.dataset.with_untracked(|ds| compute_axis_3d_meta(sp, ds)));
            let y_bounds = next_meta.y_bounds;
            if r.axis_meta.with_untracked(|prev| *prev != next_meta) {
                r.axis_meta.set(next_meta);
            }
            r.scene_rev.update(|v| *v = v.wrapping_add(1));
            refresh_hovered_readout(r, y_bounds);
        });
    }

    /// Switches scalar colormap (uniform-only GPU change; preserves mesh buffers).
    pub fn set_color_map(&self, cmap: ColorMap3d) {
        self.spec.update(|s| s.color_map = cmap);
    }

    /// Toggles surface/bar wireframe edge overlays.
    pub fn toggle_wireframe(&self) {
        self.spec.update(|s| s.wireframe = s.wireframe.toggled());
    }

    /// Toggles anti-aliased surface iso-contour lines.
    pub fn toggle_contours(&self) {
        self.spec.update(|s| s.contours = s.contours.toggled());
    }

    /// Toggles floor heightmap/contour projection.
    pub fn toggle_floor_projection(&self) {
        let r = self.refs;
        batch(move || {
            r.spec
                .update(|s| s.floor_projection = s.floor_projection.toggled());
            r.scene_rev.update(|v| *v = v.wrapping_add(1));
        });
    }

    /// Snaps camera to a standard preset pose.
    pub fn set_camera_preset(&self, preset: CameraPreset3d) {
        let cam = Camera3d::from_preset(preset);
        self.camera.set(cam);
        self.camera_status.set(format_cam_badge(&cam));
        self.clear_hover();
    }

    /// Updates underlying theme tokens.
    pub fn apply_chart_theme(&self, next: ChartTheme) {
        self.theme.set(next);
    }

    /// Clears hover highlight and floating tooltip card.
    pub fn clear_hover(&self) {
        self.clear_hit_key_cache();
        let idle = self.spec.with_untracked(format_idle_3d);
        let r = self.refs;
        batch(move || {
            r.active_hit.set(None);
            r.drag_state.set(None);
            r.tt_vis.set(false);
            r.tt_op.set(0.0);
            r.docked.set(idle);
        });
    }

    fn clear_hit_key_cache(&self) {
        self.refs.last_hit_key.with_untracked(|c| c.set(0));
    }

    /// Toggles continuous gentle turntable rotation without per-frame DOM badge relayouts.
    pub fn toggle_auto_orbit(&self) {
        self.auto_orbit.update(|v| *v = !*v);
        let badge = if self.auto_orbit.get_untracked() {
            "Auto Orbit · Live".to_string()
        } else {
            format_cam_badge(&self.camera.get_untracked())
        };
        self.camera_status.set(badge);
    }

    /// Toggles real-time 3D wave streaming animation.
    pub fn toggle_live_wave(&self) {
        self.live_wave.update(|v| *v = !*v);
    }

    /// Advances camera yaw without mutating DOM status text (zero relayouts at 120 FPS).
    pub fn tick_orbit(&self, dt_secs: f32) -> bool {
        if !dt_secs.is_finite()
            || dt_secs <= 0.0
            || !self.auto_orbit.get_untracked()
            || self.refs.drag_state.with_untracked(Option::is_some)
        {
            return false;
        }
        self.camera.update(|cam| {
            cam.yaw_deg = (cam.yaw_deg + dt_secs.clamp(0.001, 0.05) * 22.0).rem_euclid(360.0);
        });
        if self.refs.active_hit.with_untracked(Option::is_some) {
            let r = self.refs;
            r.last_hit_key.with_untracked(|c| c.set(0));
            batch(move || {
                r.active_hit.set(None);
                r.tt_vis.set(false);
                r.tt_op.set(0.0);
            });
        }
        true
    }

    /// Advances active 3D animations (`auto_orbit` and/or `live_wave`) cleanly for one frame.
    pub fn tick_animation(&self, dt_secs: f32) -> bool {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return false;
        }
        let mut changed = self.tick_orbit(dt_secs);
        if self.live_wave.get_untracked() {
            let phase = (self.wave_phase.get_untracked() + dt_secs.clamp(0.001, 0.05) * 2.6)
                .rem_euclid(std::f32::consts::TAU * 4.0);
            self.wave_phase.set(phase);
            self.update_dataset(|ds| advance_live_wave(ds, f64::from(phase)));
            changed = true;
        }
        changed
    }

    /// Returns the latest measured stage logical size.
    pub fn measured_size(&self) -> Size {
        self.refs.measured.with_untracked(|c| c.get())
    }

    /// Directly renders Data Layer in unit tests.
    pub fn render_data_for_test(&self, size: Size) -> krui_ui_types::CanvasContext2D {
        let mut ctx = krui_ui_types::CanvasContext2D::with_size(size.width, size.height);
        self.data_draw.draw(&mut ctx, size);
        ctx
    }

    /// Directly renders Overlay Layer in unit tests.
    pub fn render_overlay_for_test(&self, size: Size) -> krui_ui_types::CanvasContext2D {
        let mut ctx = krui_ui_types::CanvasContext2D::with_size(size.width, size.height);
        self.overlay_draw.draw(&mut ctx, size);
        ctx
    }
}

fn build_3d_draws(r: Refs3d) -> (CanvasDraw, CanvasDraw) {
    let data_draw = CanvasDraw::new(move |ctx, size| {
        run_3d_data_pass(ctx, size, r);
    });
    let overlay_draw = CanvasDraw::new(move |ctx, size| {
        run_3d_chrome_overlay_pass(ctx, size, r);
    });
    (data_draw, overlay_draw)
}

fn run_3d_chrome_overlay_pass(ctx: &mut krui_ui_types::CanvasContext2D, size: Size, r: Refs3d) {
    r.measured.with_untracked(|c| c.set(size));
    let cam = r.camera.get();
    r.spec.with(|spec| {
        r.axis_meta.with(|meta| {
            r.active_hit.with(|hit| {
                r.theme.with(|th| {
                    render_3d_chrome_with_meta(
                        ctx,
                        spec,
                        meta,
                        hit.as_ref(),
                        Chart3dView {
                            cam: &cam,
                            size,
                            theme: th,
                        },
                    );
                });
            });
        });
    });
}

fn run_3d_data_pass(ctx: &mut krui_ui_types::CanvasContext2D, size: Size, r: Refs3d) {
    r.measured.with_untracked(|c| c.set(size));
    let cam = r.camera.get();
    let scene_rev = r.scene_rev.get();
    r.spec.with(|spec| {
        r.dataset.with(|ds| {
            r.theme.with(|th| {
                r.raster.with_untracked(|cell| {
                    let mut guard = RasterGuard {
                        cell,
                        buf: Some(cell.take()),
                    };
                    if let Some(buf) = guard.buf.as_mut() {
                        render_3d_data_layer_with_buffer(
                            ctx,
                            spec,
                            ds,
                            Chart3dView {
                                cam: &cam,
                                size,
                                theme: th,
                            },
                            buf,
                            scene_rev,
                        );
                    }
                });
            });
        });
    });
}
