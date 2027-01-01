//! 3D game/simulation engine in-pass UI host (`krui-engine-host`) consuming [`EngineHudExt`]
//! with shared `wgpu::Device`, zero-relayout dynamic slots, and sanitized input/render boundaries.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

use krui_host_api::{ColdBudget, EngineHudExt, FrameCommit, HostEnvPatch, HostInputEvent};
use krui_renderer::{GpuContext, WgpuRenderer};
use krui_scene::{DynamicSlotOverride, FrameRenderStats, GpuResourceLimits, PaintScene};
use krui_ui_types::{
    ColorDepthBits, DamageTrackingMode, DisplayShape, DynamicSlotId, RootProfileAttrs, TierProfile,
};
use krui_ui_types::{ExternalTextureId, Mods, PointerButton, Size, Timestamp};
use std::sync::Arc;

const MAX_ENGINE_DT_SECS: f32 = 0.1;

/// Configuration for [`EngineUiHost`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineHostConfig {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub target_format: wgpu::TextureFormat,
    pub initial_primitive_capacity: usize,
}

impl Default for EngineHostConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            scale_factor: 1.0,
            target_format: wgpu::TextureFormat::Rgba8Unorm,
            initial_primitive_capacity: 256,
        }
    }
}

/// Embedded UI host for 120 FPS 3D engines, reusing the host's GPU device and consuming [`EngineHudExt`].
pub struct EngineUiHost<A: EngineHudExt> {
    app: A,
    renderer: Option<WgpuRenderer>,
    config: EngineHostConfig,
    commit_slot: FrameCommit,
    elapsed_us: u64,
}

fn sanitize_scale_factor(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor.clamp(1.0, 4.0)
    } else {
        1.0
    }
}

fn sanitize_dt_secs(dt_secs: f32) -> f32 {
    if dt_secs.is_finite() && dt_secs >= 0.0 {
        dt_secs.min(MAX_ENGINE_DT_SECS)
    } else {
        0.0
    }
}

fn sanitize_dynamic_slot_override(mut ovr: DynamicSlotOverride) -> DynamicSlotOverride {
    if let Some(t) = ovr.transform
        && ![t.a, t.b, t.c, t.d, t.tx, t.ty]
            .iter()
            .all(|v| v.is_finite())
    {
        ovr.transform = None;
    }
    if let Some(op) = ovr.opacity {
        ovr.opacity = op.is_finite().then(|| op.clamp(0.0, 1.0));
    }
    ovr
}

impl<A: EngineHudExt> EngineUiHost<A> {
    /// Initializes an engine UI host wrapping any [`EngineHudExt`] implementation.
    pub fn new(mut app: A, mut config: EngineHostConfig) -> Self {
        config.width = config.width.max(1);
        config.height = config.height.max(1);
        config.scale_factor = sanitize_scale_factor(config.scale_factor);
        app.resize(
            Size {
                width: config.width as f32,
                height: config.height as f32,
            },
            config.scale_factor,
        );
        app.configure(HostEnvPatch {
            damage_mode: Some(DamageTrackingMode::DirtyFlagOnly),
            root_profile: Some(RootProfileAttrs {
                tier: TierProfile::FullGpu,
                shape: DisplayShape::Rectangular,
                color_depth: ColorDepthBits::Bpp24OrMore,
                reduced_motion: false,
            }),
            ..HostEnvPatch::default()
        });
        app.reserve_scene_capacity(config.initial_primitive_capacity);
        Self {
            app,
            renderer: None,
            config,
            commit_slot: FrameCommit::with_capacity(
                config.width,
                config.height,
                krui_style::Color::TRANSPARENT,
                config.initial_primitive_capacity,
            ),
            elapsed_us: 0,
        }
    }

    /// Attaches an external engine `wgpu::Device` + `wgpu::Queue` without opening another adapter.
    pub fn attach_wgpu_device(&mut self, device: wgpu::Device, queue: wgpu::Queue) {
        self.renderer = Some(WgpuRenderer::from_device_with_size(
            device,
            queue,
            self.config.target_format,
            self.config.width,
            self.config.height,
            GpuResourceLimits::default(),
        ));
    }

    /// Attaches a pre-built shared `Arc<GpuContext>` to avoid duplicate shader compilations.
    pub fn attach_gpu_context(&mut self, context: Arc<GpuContext>) {
        self.renderer = Some(WgpuRenderer::from_context(
            context,
            self.config.target_format,
            self.config.width,
            self.config.height,
            GpuResourceLimits::default(),
        ));
    }

    /// Registers an external engine `wgpu::TextureView` for `<ExternalTexture>` HUD panels.
    pub fn register_external_texture(
        &self,
        id: ExternalTextureId,
        view: &wgpu::TextureView,
    ) -> bool {
        if let Some(renderer) = &self.renderer {
            renderer.register_external_texture(id, view);
            true
        } else {
            false
        }
    }

    /// Unregisters a previously registered external GPU texture slot.
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        if let Some(renderer) = &self.renderer {
            renderer.unregister_external_texture(id);
        }
    }

    /// Updates host viewport size and DPI scale factor.
    pub fn set_viewport(&mut self, width: u32, height: u32, scale_factor: f32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        let scale = sanitize_scale_factor(scale_factor);
        self.config.scale_factor = scale;
        self.app.resize(
            Size {
                width: self.config.width as f32,
                height: self.config.height as f32,
            },
            scale,
        );
    }

    /// Injects pointer press events from the game engine's input system.
    pub fn inject_pointer_down(&mut self, x: f32, y: f32) -> bool {
        self.inject_pointer_button(
            (x, y),
            PointerButton::Primary,
            true,
            Mods::default(),
            self.elapsed_us / 1_000,
        )
    }

    /// Injects pointer move events from the game engine's input system.
    pub fn inject_pointer_move(&mut self, x: f32, y: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        self.app
            .input(HostInputEvent::PointerMove {
                x,
                y,
                mods: Mods::default(),
            })
            .handled
    }

    /// Injects pointer release events from the game engine's input system.
    pub fn inject_pointer_up(&mut self, x: f32, y: f32) -> bool {
        self.inject_pointer_button(
            (x, y),
            PointerButton::Primary,
            false,
            Mods::default(),
            self.elapsed_us / 1_000,
        )
    }

    /// Injects a pointer button press/release event with modifier state from the engine input loop.
    pub fn inject_pointer_button(
        &mut self,
        pos: (f32, f32),
        button: PointerButton,
        pressed: bool,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        if !pos.0.is_finite() || !pos.1.is_finite() {
            return false;
        }
        self.app
            .input(HostInputEvent::PointerButton {
                x: pos.0,
                y: pos.1,
                button,
                pressed,
                mods,
                now: Timestamp::from_millis(timestamp_ms),
            })
            .handled
    }

    /// Injects a mouse wheel scroll event from the engine input loop.
    pub fn inject_mouse_wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, mods: Mods) -> bool {
        if !x.is_finite() || !y.is_finite() || !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        self.app
            .input(HostInputEvent::Wheel { x, y, dx, dy, mods })
            .handled
    }

    /// Maps a [`DynamicSlotId`] to a primitive index in the assembled scene.
    pub fn bind_dynamic_slot(&mut self, id: DynamicSlotId, primitive_idx: usize) {
        self.app.bind_dynamic_slot(id, primitive_idx);
    }

    /// Updates a high-frequency HUD transform/opacity/color override for zero-relayout injection.
    pub fn set_dynamic_slot_override(&mut self, id: DynamicSlotId, ovr: DynamicSlotOverride) {
        let clean = sanitize_dynamic_slot_override(ovr);
        self.app.set_dynamic_slot(id, clean);
    }

    /// Advances host monotonic time by clamped `dt_secs` and builds the next frame snapshot.
    pub fn tick(&mut self, dt_secs: f32) -> (&PaintScene, bool) {
        let dt = sanitize_dt_secs(dt_secs);
        let step_us = (dt * 1_000_000.0).round() as u64;
        self.elapsed_us = self.elapsed_us.saturating_add(step_us);
        self.app.commit(
            Timestamp::from_micros(self.elapsed_us),
            &mut self.commit_slot,
        );
        let _ = self.app.run_cold(ColdBudget::post_present_small());
        (&self.commit_slot.scene, self.commit_slot.did_relayout)
    }

    /// Composites the latest published front [`PaintScene`] onto the engine's `wgpu::TextureView`
    /// using `LoadOp::Load` so 3D scene contents underneath remain intact.
    pub fn render_overlay_to_view(&mut self, view: &wgpu::TextureView) -> Option<FrameRenderStats> {
        let renderer = self.renderer.as_mut()?;
        let scene = if self.commit_slot.scene_gen != 0 {
            &self.commit_slot.scene
        } else {
            self.app.current_scene()
        };
        Some(renderer.render_overlay_to_view(
            scene,
            view,
            (self.config.width, self.config.height),
            self.config.scale_factor,
        ))
    }

    /// Returns shared access to the hosted [`EngineHudExt`] app.
    #[must_use]
    pub const fn app(&self) -> &A {
        &self.app
    }

    /// Returns mutable access to the hosted [`EngineHudExt`] app.
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// Returns backing primitive capacities `[buf0, buf1]` from the app's ping-pong scene pool.
    #[must_use]
    pub fn scene_pool_capacities(&self) -> [usize; 2] {
        self.app.scene_pool_capacities()
    }

    /// Returns cumulative Taffy layout passes performed by the hosted app.
    #[must_use]
    pub fn relayout_passes(&self) -> u64 {
        self.app.relayout_passes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_core::{CoreApp, ElementAttrs, ElementRoleFlags, ViewTree};
    use krui_signals::{AsyncRuntimeMode, Signal, init_async_runtime_mode};
    use krui_style::{Affine2, Color, CompiledStyle, Dimension, LayoutStyle, PaintStyle};

    fn hud_box(w: f32, h: f32, color: Color) -> CompiledStyle {
        CompiledStyle {
            layout: LayoutStyle {
                width: Dimension::Px(w),
                height: Dimension::Px(h),
                ..LayoutStyle::default()
            },
            paint: PaintStyle {
                background_color: color,
                ..PaintStyle::default()
            },
            ..CompiledStyle::default()
        }
    }

    #[test]
    fn sanitizers_clamp_dt_and_reject_non_finite_slot_overrides() {
        assert_eq!(sanitize_dt_secs(f32::NAN), 0.0);
        assert_eq!(sanitize_dt_secs(-1.0), 0.0);
        assert_eq!(sanitize_dt_secs(5.0), MAX_ENGINE_DT_SECS);
        let clean = sanitize_dynamic_slot_override(DynamicSlotOverride {
            transform: Some(Affine2::translation(f32::INFINITY, 1.0)),
            opacity: Some(2.5),
            background_color: None,
        });
        assert_eq!(clean.transform, None);
        assert_eq!(clean.opacity, Some(1.0));
        let nan_opacity = sanitize_dynamic_slot_override(DynamicSlotOverride {
            transform: Some(Affine2::translation(3.0, 4.0)),
            opacity: Some(f32::NAN),
            background_color: None,
        });
        assert_eq!(nan_opacity.transform, Some(Affine2::translation(3.0, 4.0)));
        assert_eq!(nan_opacity.opacity, None);
    }

    #[test]
    fn engine_host_120_frames_steady_state_zero_reallocs_and_zero_relayouts() {
        let mut tree = ViewTree::new();
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            hud_box(1280.0, 720.0, Color::BLACK),
            ElementRoleFlags::NONE,
        );
        for _ in 0..8 {
            tree.create_compiled_node(
                Some(root),
                "div",
                ElementAttrs::default(),
                hud_box(120.0, 32.0, Color::WHITE),
                ElementRoleFlags::NONE,
            );
        }

        let mut host = EngineUiHost::new(CoreApp::from_tree(tree), EngineHostConfig::default());
        host.bind_dynamic_slot(DynamicSlotId(0), 1);

        for _ in 0..2 {
            let _ = host.tick(1.0 / 120.0);
        }
        let baseline_caps = host.scene_pool_capacities();
        let baseline_relayouts = host.relayout_passes();

        for frame in 0..120 {
            host.set_dynamic_slot_override(
                DynamicSlotId(0),
                DynamicSlotOverride {
                    transform: Some(Affine2::translation(frame as f32 * 0.5, 0.0)),
                    opacity: Some(0.9),
                    background_color: None,
                },
            );
            let (scene, did_relayout) = host.tick(1.0 / 120.0);
            assert!(
                !did_relayout,
                "frame {frame} unexpectedly triggered relayout"
            );
            assert!(scene.primitives.len() >= 2);
        }

        assert_eq!(host.scene_pool_capacities(), baseline_caps);
        assert_eq!(host.relayout_passes(), baseline_relayouts);
    }

    #[test]
    fn engine_host_tick_delivers_spawn_async_updates() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        if let Err(err) =
            init_async_runtime_mode(AsyncRuntimeMode::ExternalHandle(rt.handle().clone()))
        {
            eprintln!("async runtime already initialized: {err:?}");
        }
        let mut host = EngineUiHost::new(
            CoreApp::from_tree(ViewTree::new()),
            EngineHostConfig::default(),
        );
        let sig = Signal::new(0_i32);
        let (tx, rx) = std::sync::mpsc::sync_channel::<i32>(1);
        krui_signals::register_async_poller(move || match rx.try_recv() {
            Ok(v) => {
                sig.set(v);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
        rt.spawn(async move {
            let _sent = tx.send(42);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while sig.get() != 42 && std::time::Instant::now() < deadline {
            let _ = host.tick(1.0 / 60.0);
            std::thread::yield_now();
        }
        assert_eq!(sig.get(), 42);
    }

    #[test]
    fn engine_host_sanitizes_non_finite_scale_and_dt() {
        let cfg = EngineHostConfig {
            width: 800,
            height: 600,
            scale_factor: f32::NAN,
            ..EngineHostConfig::default()
        };
        let mut host = EngineUiHost::new(CoreApp::from_tree(ViewTree::new()), cfg);
        assert_eq!(host.config.scale_factor, 1.0);
        host.set_viewport(800, 600, f32::INFINITY);
        assert_eq!(host.config.scale_factor, 1.0);
        let (scene, _) = host.tick(f32::NAN);
        assert_eq!((scene.width, scene.height), (800, 600));
        assert!(scene.scale_factor.is_finite());
        let (scene2, _) = host.tick(f32::INFINITY);
        assert_eq!((scene2.width, scene2.height), (800, 600));
        assert!(!host.inject_pointer_down(f32::NAN, 10.0));
        assert!(!host.inject_pointer_move(10.0, f32::INFINITY));

        let zero_cfg = EngineHostConfig {
            width: 0,
            height: 0,
            ..EngineHostConfig::default()
        };
        let zero_host = EngineUiHost::new(CoreApp::from_tree(ViewTree::new()), zero_cfg);
        assert_eq!((zero_host.config.width, zero_host.config.height), (1, 1));
    }

    #[test]
    fn engine_host_honors_initial_primitive_capacity_before_first_frame() {
        let cfg = EngineHostConfig {
            initial_primitive_capacity: 1024,
            ..EngineHostConfig::default()
        };
        let host = EngineUiHost::new(CoreApp::from_tree(ViewTree::new()), cfg);
        let [cap0, cap1] = host.scene_pool_capacities();
        assert!(cap0 >= 1024, "expected buf0 cap >= 1024, got {cap0}");
        assert!(cap1 >= 1024, "expected buf1 cap >= 1024, got {cap1}");
    }
}
