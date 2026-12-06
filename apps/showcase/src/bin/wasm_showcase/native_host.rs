//! Native-engine CPU-rendered showcase session for `krui-showcase-wasm`.

use super::frame_driver::ShowcaseFrameDriver;
use super::state::app_state::{
    ChartDemoTab, ColorSchemeMode, ComponentCategory, EngineMode3d, ShowcasePage, ThemePack,
};
use super::state::enums::*;
use super::state::ShowcaseState;
use krui::*;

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
    state: ShowcaseState,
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
        let (clock, tree, state, frame_driver, applied_scheme_mode, applied_anim_paused) =
            reactive_session.enter(|| {
                let clock = FrameClock::new();
                let mut tree = ViewTree::new();
                let state = ShowcaseState::new();
                let frame_driver = ShowcaseFrameDriver::new(state.clone());
                let state_for_view = state.clone();
                tree.mount_with(move || {
                    let state = state_for_view;
                    include_krui!("views/component_gallery.krui")
                });
                tree.set_color_scheme_preference(state.theme.current_color_scheme_pref());
                let scheme_mode = state.theme.color_scheme_mode.get_untracked();
                let anim_paused = state.theme.animations_paused.get_untracked();
                (clock, tree, state, frame_driver, scheme_mode, anim_paused)
            });
        let renderer =
            TinySkiaRenderer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, GpuResourceLimits::default());
        Self {
            reactive_session,
            clock,
            tree,
            renderer,
            state,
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

    /// Returns a reference to the shared gallery state holder (`ShowcaseState`).
    pub fn state(&self) -> &ShowcaseState {
        &self.state
    }

    /// Returns `true` when reactive state, transitions, animations, or initial paint require a frame.
    pub fn needs_frame(&mut self) -> bool {
        let state = &self.state;
        let clock = &self.clock;
        let frame_driver = &self.frame_driver;
        let applied_scheme_mode = self.applied_scheme_mode;
        let applied_anim_paused = self.applied_anim_paused;
        let (scheme_dirty, anim_dirty, active_clock) = self.reactive_session.enter(|| {
            (
                applied_scheme_mode != state.theme.color_scheme_mode.get_untracked(),
                applied_anim_paused != state.theme.animations_paused.get_untracked(),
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
        self.reactive_session
            .enter(|| tree.dispatch_pointer_move_with_mods(x, y, mods))
    }

    /// Dispatches a mouse button transition in logical CSS pixels.
    pub fn dispatch_pointer_button(
        &mut self,
        x: f32,
        y: f32,
        button: PointerButton,
        pressed: bool,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        let tree = &mut self.tree;
        self.reactive_session
            .enter(|| tree.dispatch_pointer_button(x, y, button, pressed, mods, timestamp_ms))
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
        self.reactive_session
            .enter(|| tree.dispatch_wheel(x, y, delta_x, delta_y, mods))
    }

    /// Dispatches a DOM `KeyboardEvent.key` string with modifiers into the showcase and `ViewTree`.
    pub fn dispatch_key(&mut self, key: &str, mods: Mods) -> bool {
        let tree = &mut self.tree;
        let state = &self.state;
        self.reactive_session.enter(|| {
            if key == "Escape" {
                if tree.active_select_popup().is_some() {
                    return tree.dispatch_key_escape();
                }
                return state.dismiss_top_overlay() || tree.dispatch_key_escape();
            }
            if key == "F5" {
                state.theme.select_material();
                return true;
            }
            if key == "F6" {
                state.theme.select_tailwind();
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
        let state = &self.state;
        let frame_driver = &self.frame_driver;
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        let renderer = &mut self.renderer;
        let (width, height) = (self.width, self.height);
        let applied_scheme = &mut self.applied_scheme_mode;
        let applied_paused = &mut self.applied_anim_paused;
        let first = &mut self.rendered_first_frame;

        self.reactive_session.enter(|| {
            let target_scheme = state.theme.color_scheme_mode.get_untracked();
            if target_scheme != *applied_scheme {
                *applied_scheme = target_scheme;
                tree.set_color_scheme_preference(state.theme.current_color_scheme_pref());
            }
            let paused = state.theme.animations_paused.get_untracked();
            if paused != *applied_paused {
                *applied_paused = paused;
                tree.set_animations_paused(paused);
            }
            let _ = clock.tick(dt_seconds);
            let _ = frame_driver.tick(dt_seconds);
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
