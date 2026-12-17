//! Native-engine CPU-rendered showcase session for `krui-showcase-wasm`.

use super::features::{showcase_root_element, ShowcaseRuntimeBridge};
use super::frame_driver::ShowcaseFrameDriver;
use super::services::{ColorSchemeMode, ShowcaseServices, ThemePack};
use krui::{
    poll_async_tasks, FrameClock, FrameRenderStats, GpuResourceLimits, Mods, PointerButton,
    ReactiveSession, RendererBackend, TinySkiaRenderer, ViewTree,
};

/// Default showcase viewport width in logical pixels.
pub const DEFAULT_WIDTH: u32 = 1280;
/// Default showcase viewport height in logical pixels.
pub const DEFAULT_HEIGHT: u32 = 840;
/// Fixed step delta time in seconds (`1 / 60`).
pub const FRAME_DT_SECONDS: f32 = 1.0 / 60.0;

/// Self-contained CPU-rendered showcase session suitable for `wasm32-unknown-unknown` and native hosts.
pub struct WasmShowcaseHost {
    pub(super) reactive_session: ReactiveSession,
    clock: FrameClock,
    pub(super) tree: ViewTree,
    renderer: TinySkiaRenderer,
    services: ShowcaseServices,
    bridge: ShowcaseRuntimeBridge,
    frame_driver: ShowcaseFrameDriver,
    width: u32,
    height: u32,
    applied_scheme_mode: ColorSchemeMode,
    applied_anim_paused: bool,
    rendered_first_frame: bool,
}

impl WasmShowcaseHost {
    /// Initializes the gallery reactive session, `ViewTree`, and `TinySkiaRenderer` at `1280x840`.
    pub fn new() -> Self {
        let reactive_session = ReactiveSession::new();
        let (clock, tree, services, bridge, frame_driver, applied_scheme_mode, applied_anim_paused) =
            reactive_session.enter(|| {
                let clock = FrameClock::new();
                let mut tree = ViewTree::new();
                let services = ShowcaseServices::new_in_memory();
                let bridge = ShowcaseRuntimeBridge::new();
                let frame_driver = ShowcaseFrameDriver::new(services.clone(), bridge.clone());
                let (srv_view, br_view) = (services.clone(), bridge.clone());
                tree.mount_with(move || showcase_root_element(srv_view, br_view));
                let scheme_mode = services.shell.color_scheme_mode();
                let anim_paused = services.shell.animations_paused();
                tree.set_color_scheme_preference(scheme_mode.preference());
                poll_async_tasks();
                (
                    clock,
                    tree,
                    services,
                    bridge,
                    frame_driver,
                    scheme_mode,
                    anim_paused,
                )
            });
        let renderer =
            TinySkiaRenderer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, GpuResourceLimits::default());
        Self {
            reactive_session,
            clock,
            tree,
            renderer,
            services,
            bridge,
            frame_driver,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            applied_scheme_mode,
            applied_anim_paused,
            rendered_first_frame: false,
        }
    }

    /// Updates the logical viewport size in pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    /// Updates the HiDPI display scale factor applied to layout and rasterization.
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        self.tree.set_scale_factor(scale_factor);
    }

    /// Returns a reference to shared [`ShowcaseServices`].
    pub fn services(&self) -> &ShowcaseServices {
        &self.services
    }

    /// Returns a reference to [`ShowcaseRuntimeBridge`].
    pub fn bridge(&self) -> &ShowcaseRuntimeBridge {
        &self.bridge
    }

    /// Returns `true` when reactive state, transitions, animations, or initial paint require a frame.
    pub fn needs_frame(&mut self) -> bool {
        let services = &self.services;
        let clock = &self.clock;
        let frame_driver = &self.frame_driver;
        let applied_scheme_mode = self.applied_scheme_mode;
        let applied_anim_paused = self.applied_anim_paused;
        let (scheme_dirty, anim_dirty, active_clock) = self.reactive_session.enter(|| {
            (
                applied_scheme_mode != services.shell.color_scheme_mode(),
                applied_anim_paused != services.shell.animations_paused(),
                clock.has_active_animations() || frame_driver.has_active_animations(),
            )
        });
        !self.rendered_first_frame
            || scheme_dirty
            || anim_dirty
            || active_clock
            || self.tree.has_active_transitions()
            || self.tree.is_paint_dirty()
    }

    /// Dispatches a pointer move event in logical CSS pixels.
    pub fn dispatch_pointer_move(&mut self, x: f32, y: f32, mods: Mods) -> bool {
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            let hit = tree.dispatch_pointer_move_with_mods(x, y, mods);
            poll_async_tasks();
            hit
        })
    }

    /// Dispatches a mouse button transition in logical CSS pixels.
    pub fn dispatch_pointer_button(
        &mut self,
        pos: (f32, f32),
        button: PointerButton,
        pressed: bool,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            let hit =
                tree.dispatch_pointer_button(pos.0, pos.1, button, pressed, mods, timestamp_ms);
            poll_async_tasks();
            hit
        })
    }

    /// Dispatches pointer leave when the cursor exits the canvas.
    pub fn dispatch_pointer_leave(&mut self) -> bool {
        let tree = &mut self.tree;
        self.reactive_session
            .enter(|| tree.dispatch_pointer_leave())
    }

    /// Dispatches a scroll wheel event at `(x, y)` in logical CSS pixels.
    pub fn dispatch_wheel(
        &mut self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        mods: Mods,
    ) -> bool {
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            let hit = tree.dispatch_wheel(x, y, delta_x, delta_y, mods);
            poll_async_tasks();
            hit
        })
    }

    /// Dispatches a DOM `KeyboardEvent.key` string with modifiers into the showcase and `ViewTree`.
    pub fn dispatch_key(&mut self, key: &str, mods: Mods) -> bool {
        let tree = &mut self.tree;
        let services = &self.services;
        self.reactive_session.enter(|| {
            if key == "Escape" {
                if tree.active_select_popup().is_some() {
                    return tree.dispatch_key_escape();
                }
                let ok = services.shell.dismiss_top_overlay();
                poll_async_tasks();
                return ok || tree.dispatch_key_escape();
            }
            if key == "F5" || key == "F6" {
                let pack = if key == "F5" {
                    ThemePack::Material
                } else {
                    ThemePack::Tailwind
                };
                services.shell.select_theme_pack(pack);
                poll_async_tasks();
                return true;
            }
            match key {
                "Tab" => tree.dispatch_key_tab(mods.shift).is_some(),
                "Enter" => tree.dispatch_key_enter(),
                " " => tree.dispatch_key_space() || tree.dispatch_key_text(" "),
                k if !mods.ctrl && !mods.alt && !mods.super_key && k.chars().count() == 1 => {
                    tree.dispatch_key_text(k)
                }
                k => tree.dispatch_key_down(k),
            }
        })
    }

    /// Advances animations, transitions, layout, and `TinySkiaRenderer` rasterization by `dt_seconds`.
    pub fn step_frame(&mut self, dt_seconds: f32) -> FrameRenderStats {
        let services = &self.services;
        let frame_driver = &self.frame_driver;
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        let renderer = &mut self.renderer;
        let (width, height) = (self.width, self.height);
        let applied_scheme = &mut self.applied_scheme_mode;
        let applied_paused = &mut self.applied_anim_paused;
        let first = &mut self.rendered_first_frame;

        self.reactive_session.enter(|| {
            poll_async_tasks();
            let target_scheme = services.shell.color_scheme_mode();
            if target_scheme != *applied_scheme {
                *applied_scheme = target_scheme;
                tree.set_color_scheme_preference(target_scheme.preference());
            }
            let paused = services.shell.animations_paused();
            if paused != *applied_paused {
                *applied_paused = paused;
                tree.set_animations_paused(paused);
            }
            let _ = clock.tick(dt_seconds);
            let _ = frame_driver.tick(dt_seconds);
            poll_async_tasks();
            let _ = tree.sync_viewport_and_media(width as f32, height as f32);
            let _ = tree.tick_transitions(dt_seconds);
            let (scene, _layout_ran) = tree.build_paint_scene(width, height);
            *first = true;
            renderer.render_scene(&scene)
        })
    }

    /// Returns the latest rasterized premultiplied RGBA8 framebuffer slice and pixel dimensions.
    pub fn framebuffer_rgba_and_size(&mut self) -> Option<(&[u8], u32, u32)> {
        let (pw, ph) = self.renderer.framebuffer_dimensions()?;
        let rgba = self.renderer.framebuffer_rgba()?;
        Some((rgba, pw, ph))
    }

    /// Returns the latest rasterized RGBA8 framebuffer slice when available.
    pub fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        self.renderer.framebuffer_rgba()
    }
}

impl Default for WasmShowcaseHost {
    fn default() -> Self {
        Self::new()
    }
}
