//! Non-`Clone` host session wrapper (`CoreApp`) implementing [`HostedApp`] and [`EngineHudExt`].

mod input;

use crate::view_tree::{NodeId, ViewTree};
use krui_a11y::AccessTree;
use krui_host_api::{
    ClipboardRequest, EngineHudExt, Frame, HostEnvPatch, HostInputEvent, HostedApp, ImeOutput,
    ImeSessionState, InputOutcome, NextFrame, PlatformOutput, PointerInteractionState, PollOutcome,
};
use krui_scene::{
    DynamicSlotBuffer, DynamicSlotOverride, FrameDamageOutput, PaintScene, PaintScenePool,
};
use krui_signals::{FrameClock, ReactiveSession, poll_async_tasks};
use krui_style::{Color, DamageTrackingMode, DynamicSlotId, LayoutRect};
use krui_ui_reactive::set_ui_waker;
use krui_ui_types::{ExternalTextureId, Size, Timestamp, UiWaker};
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_VIEWPORT_WIDTH: u32 = 1280;
const DEFAULT_VIEWPORT_HEIGHT: u32 = 720;
const DEFAULT_PRIMITIVE_CAPACITY: usize = 256;
const MAX_FRAME_DT_SECS: f32 = 0.1;

/// Holds the reactive session and resets it strictly after `tree` and `clock` are dropped.
pub(crate) struct ReactiveSessionGuard {
    pub(crate) session: ReactiveSession,
    isolated: bool,
    has_waker: bool,
}

impl ReactiveSessionGuard {
    pub(crate) const fn new(session: ReactiveSession, isolated: bool) -> Self {
        Self {
            session,
            isolated,
            has_waker: false,
        }
    }
}

impl Drop for ReactiveSessionGuard {
    fn drop(&mut self) {
        if self.isolated {
            if self.has_waker {
                self.session.enter(|| set_ui_waker(None));
            }
            self.session.reset();
        }
    }
}

#[derive(Default)]
struct PendingOutputs {
    clipboard: ClipboardRequest,
    window_title: Option<String>,
    a11y_dirty: bool,
    damage_invalidated: bool,
}

/// Non-`Clone` host session owning a [`ViewTree`], [`FrameClock`], ping-pong [`PaintScenePool`],
/// [`DynamicSlotBuffer`], and accumulated one-shot [`PlatformOutput`] side effects.
///
/// Field declaration order guarantees `tree` and `clock` drop before `lifecycle` resets an
/// isolated [`ReactiveSession`].
pub struct CoreApp {
    tree: ViewTree,
    clock: FrameClock,
    scene_pool: PaintScenePool,
    last_damage: FrameDamageOutput,
    dynamic_slots: DynamicSlotBuffer,
    viewport_px: (u32, u32),
    scale_factor: f32,
    clear_color: Color,
    last_frame_ts: Option<Timestamp>,
    left_mouse_down: bool,
    pending: PendingOutputs,
    lifecycle: ReactiveSessionGuard,
}

impl CoreApp {
    /// Creates a `CoreApp` bound to the current thread's [`ReactiveSession`].
    #[must_use]
    pub fn new() -> Self {
        let session = ReactiveSession::current();
        let tree = session.enter(ViewTree::new);
        Self::build(session, false, tree)
    }

    /// Creates a `CoreApp` with a fresh isolated [`ReactiveSession`] reset automatically on drop.
    #[must_use]
    pub fn new_isolated() -> Self {
        let session = ReactiveSession::new();
        let tree = session.enter(ViewTree::new);
        Self::build(session, true, tree)
    }

    /// Wraps an existing `ViewTree` using the current thread's [`ReactiveSession`].
    #[must_use]
    pub fn from_tree(tree: ViewTree) -> Self {
        Self::build(ReactiveSession::current(), false, tree)
    }

    /// Wraps an existing `ViewTree` paired with an owned isolated [`ReactiveSession`].
    #[must_use]
    pub fn from_isolated_tree(session: ReactiveSession, tree: ViewTree) -> Self {
        Self::build(session, true, tree)
    }

    fn build(session: ReactiveSession, isolated: bool, tree: ViewTree) -> Self {
        let scene_pool = PaintScenePool::new(
            DEFAULT_VIEWPORT_WIDTH,
            DEFAULT_VIEWPORT_HEIGHT,
            Color::TRANSPARENT,
            DEFAULT_PRIMITIVE_CAPACITY,
        );
        Self {
            tree,
            clock: FrameClock::new(),
            scene_pool,
            last_damage: FrameDamageOutput::default(),
            dynamic_slots: DynamicSlotBuffer::default(),
            viewport_px: (DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT),
            scale_factor: 1.0,
            clear_color: Color::TRANSPARENT,
            last_frame_ts: None,
            left_mouse_down: false,
            pending: PendingOutputs::default(),
            lifecycle: ReactiveSessionGuard::new(session, isolated),
        }
    }

    /// Sets the scene clear background color used when assembling frames.
    #[must_use]
    pub const fn with_clear_color(mut self, color: Color) -> Self {
        self.clear_color = color;
        self
    }

    /// Reallocates the ping-pong scene pool with a custom initial primitive capacity.
    #[must_use]
    pub fn with_initial_primitive_capacity(mut self, capacity: usize) -> Self {
        self.scene_pool = PaintScenePool::new(
            self.viewport_px.0,
            self.viewport_px.1,
            self.clear_color,
            capacity,
        );
        self
    }

    /// Configures initial [`DamageTrackingMode`] on the owned [`ViewTree`].
    #[must_use]
    pub fn with_damage_mode(mut self, mode: DamageTrackingMode) -> Self {
        self.tree.set_damage_tracking_mode(mode);
        self
    }

    /// Returns a shared reference to the underlying [`ViewTree`].
    #[must_use]
    pub const fn tree(&self) -> &ViewTree {
        &self.tree
    }

    /// Returns a mutable reference to the underlying [`ViewTree`].
    pub fn tree_mut(&mut self) -> &mut ViewTree {
        &mut self.tree
    }

    /// Returns a shared reference to the session [`FrameClock`].
    #[must_use]
    pub const fn clock(&self) -> &FrameClock {
        &self.clock
    }

    /// Returns a mutable reference to the session [`FrameClock`].
    pub fn clock_mut(&mut self) -> &mut FrameClock {
        &mut self.clock
    }

    /// Returns disjoint mutable references to the underlying [`ViewTree`] and [`FrameClock`].
    pub fn tree_and_clock_mut(&mut self) -> (&mut ViewTree, &mut FrameClock) {
        (&mut self.tree, &mut self.clock)
    }

    /// Returns the owned [`ReactiveSession`] handle.
    #[must_use]
    pub const fn reactive_session(&self) -> &ReactiveSession {
        &self.lifecycle.session
    }

    /// Executes `f` inside this app's [`ReactiveSession`].
    pub fn enter_reactive<R>(&self, f: impl FnOnce() -> R) -> R {
        self.lifecycle.session.enter(f)
    }

    /// Executes `f` with mutable [`ViewTree`] access inside this app's [`ReactiveSession`].
    pub fn with_tree_reactive<R>(&mut self, f: impl FnOnce(&mut ViewTree) -> R) -> R {
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| f(tree))
    }

    /// Queues a one-shot window title update returned with the next [`PlatformOutput`].
    pub fn set_window_title(&mut self, title: String) {
        self.pending.window_title = Some(title);
    }

    /// Collects current continuous state and drains accumulated one-shot outputs via `take()`.
    pub fn take_platform_output(&mut self) -> PlatformOutput {
        let tree = &self.tree;
        let (cursor, pointer_state, focused_input_present, ime, a11y_needs_update) =
            self.lifecycle.session.enter(|| {
                let cursor = tree.hovered_cursor_kind().into_cursor_style();
                let pointer_state = if tree.pointer_lock_node().is_some() {
                    PointerInteractionState::Locked
                } else if tree.captured_pointer_node().is_some() {
                    PointerInteractionState::Captured
                } else {
                    PointerInteractionState::Normal
                };
                let focused_input_present = tree.focused_input_rect().is_some();
                let ime = collect_ime_output(tree);
                let a11y_needs_update = tree.needs_a11y_update();
                (
                    cursor,
                    pointer_state,
                    focused_input_present,
                    ime,
                    a11y_needs_update,
                )
            });
        let clipboard = std::mem::take(&mut self.pending.clipboard);
        let window_title = self.pending.window_title.take();
        let a11y_dirty = std::mem::take(&mut self.pending.a11y_dirty) || a11y_needs_update;
        PlatformOutput {
            cursor,
            pointer_state,
            focused_input_present,
            ime,
            clipboard,
            a11y_dirty,
            window_title,
        }
    }

    fn logical_size_and_scale(&self) -> (u32, u32, f32) {
        let scale = sanitize_scale(self.scale_factor);
        let lw = ((self.viewport_px.0 as f32) / scale).round().max(1.0) as u32;
        let lh = ((self.viewport_px.1 as f32) / scale).round().max(1.0) as u32;
        (lw, lh, scale)
    }
}

#[derive(Clone, Copy)]
enum DamageState {
    Clean,
    Invalidated,
}

fn compute_next_frame(
    tree: &mut ViewTree,
    clock: &FrameClock,
    left_mouse_down: bool,
    damage_state: DamageState,
    now: Timestamp,
) -> (bool, NextFrame) {
    let drag_autoscroll = left_mouse_down && tree.is_text_drag_selecting();
    let animating =
        clock.has_active_animations() || tree.has_active_transitions() || drag_autoscroll;
    let dirty = matches!(damage_state, DamageState::Invalidated) || tree.is_paint_dirty();
    if animating || dirty {
        (true, NextFrame::Immediate)
    } else if let Some(delay) = tree.take_deferred_redraw_delay() {
        let wake_us = now.as_micros().saturating_add(delay.as_micros() as u64);
        (false, NextFrame::WakeAt(Timestamp::from_micros(wake_us)))
    } else {
        (false, NextFrame::Idle)
    }
}

impl Default for CoreApp {
    fn default() -> Self {
        Self::new()
    }
}

impl HostedApp for CoreApp {
    fn set_waker(&mut self, waker: Arc<dyn UiWaker>) {
        self.lifecycle.has_waker = true;
        self.lifecycle.session.enter(|| set_ui_waker(Some(waker)));
    }

    fn resize(&mut self, size: Size, scale: f32) {
        let w = if size.width.is_finite() {
            size.width.round().max(1.0) as u32
        } else {
            1
        };
        let h = if size.height.is_finite() {
            size.height.round().max(1.0) as u32
        } else {
            1
        };
        self.viewport_px = (w, h);
        self.scale_factor = sanitize_scale(scale);
        let (lw, lh, scale_sanitized) = self.logical_size_and_scale();
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| {
            tree.set_scale_factor(scale_sanitized);
            let _ = tree.sync_viewport_and_media(lw as f32, lh as f32);
        });
    }

    fn configure(&mut self, patch: HostEnvPatch) {
        let (_, lh, _) = self.logical_size_and_scale();
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| {
            if let Some(scheme) = patch.color_scheme {
                tree.set_system_color_scheme(scheme);
            }
            if let Some(insets) = patch.viewport_insets {
                tree.set_viewport_insets(insets, lh as f32);
            }
            if let Some(profile) = patch.root_profile {
                tree.apply_root_profile_attrs(profile);
            }
            if let Some(mode) = patch.damage_mode {
                tree.set_damage_tracking_mode(mode);
            }
            if let Some(paused) = patch.animations_paused {
                tree.set_animations_paused(paused);
            }
        });
    }

    fn invalidate_damage(&mut self) {
        self.pending.damage_invalidated = true;
    }

    fn trim_idle_memory(&mut self) {
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| tree.trim_idle_memory());
    }

    fn poll(&mut self, now: Timestamp) -> PollOutcome {
        let tree = &mut self.tree;
        let clock = &self.clock;
        let left_mouse_down = self.left_mouse_down;
        let damage_state = if self.pending.damage_invalidated {
            DamageState::Invalidated
        } else {
            DamageState::Clean
        };
        let (needs_frame, next_frame) = self.lifecycle.session.enter(|| {
            let _ = poll_async_tasks();
            tree.flush_pending_restyle_if_dirty();
            compute_next_frame(tree, clock, left_mouse_down, damage_state, now)
        });
        let platform = self.take_platform_output();
        PollOutcome {
            needs_frame,
            next_frame,
            platform,
        }
    }

    fn input(&mut self, event: HostInputEvent) -> InputOutcome {
        let handled = input::dispatch_host_input(self, event);
        self.pending.a11y_dirty |= self.tree.needs_a11y_update();
        let needs_frame = handled || self.pending.damage_invalidated || self.tree.is_paint_dirty();
        let platform = self.take_platform_output();
        InputOutcome {
            handled,
            needs_frame,
            platform,
        }
    }

    fn frame(&mut self, now: Timestamp) -> Frame<'_> {
        let dt_secs = compute_dt_secs(self.last_frame_ts, now);
        self.last_frame_ts = Some(now);
        let (lw, lh, scale) = self.logical_size_and_scale();
        let clear = self.clear_color;
        let force_full = std::mem::take(&mut self.pending.damage_invalidated);
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        let scene_pool = &mut self.scene_pool;
        let dynamic_slots = &self.dynamic_slots;
        let last_damage = &mut self.last_damage;
        let left_mouse_down = self.left_mouse_down;

        let (did_relayout, next_frame) = self.lifecycle.session.enter(|| {
            let _ = poll_async_tasks();
            if clock.has_active_animations() && dt_secs > 0.0 {
                clock.tick(dt_secs);
            }
            let _ = tree.sync_viewport_and_media(lw as f32, lh as f32);
            tree.flush_pending_restyle_if_dirty();
            if tree.has_active_transitions() && dt_secs > 0.0 {
                let _ = tree.tick_transitions(dt_secs);
            }
            if left_mouse_down && tree.is_text_drag_selecting() && dt_secs > 0.0 {
                let _ = tree.tick_pointer_drag_autoscroll(dt_secs);
            }
            let back = scene_pool.acquire_back(lw, lh, clear, scale);
            let (relayout, mut damage) = tree.build_paint_scene_with_damage_into(lw, lh, back);
            if force_full {
                damage.full_repaint = true;
            }
            dynamic_slots.apply_to_scene(back);
            *last_damage = damage;
            let _ = scene_pool.publish_back();
            let (_, next) =
                compute_next_frame(tree, clock, left_mouse_down, DamageState::Clean, now);
            (relayout, next)
        });
        let platform = self.take_platform_output();
        Frame {
            scene: self.scene_pool.front(),
            damage: &self.last_damage,
            did_relayout,
            next_frame,
            platform,
        }
    }

    fn semantics(&mut self) -> AccessTree {
        self.lifecycle
            .session
            .enter(|| self.tree.build_current_access_tree())
    }

    fn ime_output(&self) -> ImeOutput {
        self.lifecycle
            .session
            .enter(|| collect_ime_output(&self.tree))
    }
}

impl EngineHudExt for CoreApp {
    fn bind_dynamic_slot(&mut self, id: DynamicSlotId, primitive_idx: usize) {
        self.dynamic_slots.bind_primitive(id, primitive_idx);
    }

    fn set_dynamic_slot(&mut self, slot: DynamicSlotId, patch: DynamicSlotOverride) {
        self.dynamic_slots
            .set_override(slot, sanitize_slot_override(patch));
    }

    fn node_layout(&self, node: NodeId) -> Option<LayoutRect> {
        self.tree.node_layout(node)
    }

    fn mount_external_texture(&mut self, node: NodeId, id: ExternalTextureId, w: u32, h: u32) {
        self.tree.mount_external_texture(node, id, w, h);
    }

    fn schedule_deferred_redraw(&mut self, delay_ms: u64) {
        self.tree
            .schedule_deferred_redraw(Duration::from_millis(delay_ms));
    }

    fn current_scene(&self) -> &PaintScene {
        self.scene_pool.front()
    }

    fn scene_pool_capacities(&self) -> [usize; 2] {
        self.scene_pool.capacities()
    }

    fn reserve_scene_capacity(&mut self, capacity: usize) {
        self.scene_pool.reserve_primitives(capacity);
    }

    fn relayout_passes(&self) -> u64 {
        self.tree.relayout_passes()
    }
}

fn collect_ime_output(tree: &ViewTree) -> ImeOutput {
    let focused_node_identity = tree.focused_ime_node_key();
    let kind = tree.focused_input_kind();
    let cursor_area = tree.focused_ime_cursor_area();
    let editing_state = tree.focused_editing_state();
    let has_preedit = tree.has_active_ime_preedit();
    match kind {
        Some(input_kind) => ImeOutput {
            state: if has_preedit {
                ImeSessionState::Composing
            } else {
                ImeSessionState::ActiveIdle
            },
            show_keyboard: true,
            input_kind,
            cursor_area,
            focused_node_identity,
            editing_state,
        },
        None => ImeOutput::default(),
    }
}

fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    }
}

fn compute_dt_secs(prev: Option<Timestamp>, now: Timestamp) -> f32 {
    let Some(prev) = prev else {
        return 0.0;
    };
    let elapsed_us = now.saturating_duration_since(prev);
    let secs = (elapsed_us as f32) / 1_000_000.0;
    if secs.is_finite() && secs >= 0.0 {
        secs.min(MAX_FRAME_DT_SECS)
    } else {
        0.0
    }
}

fn sanitize_slot_override(mut ovr: DynamicSlotOverride) -> DynamicSlotOverride {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::ElementRoleFlags;
    use krui_style::{Affine2, CompiledStyle, Dimension, LayoutStyle, PaintStyle};

    #[test]
    fn core_app_sanitizes_slot_override_and_preserves_one_shot_title() {
        let mut tree = ViewTree::new();
        let _root = tree.create_compiled_node(
            None,
            "div",
            crate::ElementAttrs::default(),
            CompiledStyle {
                layout: LayoutStyle {
                    width: Dimension::Px(100.0),
                    height: Dimension::Px(40.0),
                    ..LayoutStyle::default()
                },
                paint: PaintStyle {
                    background_color: Color::BLACK,
                    ..PaintStyle::default()
                },
                ..CompiledStyle::default()
            },
            ElementRoleFlags::NONE,
        );
        let mut app = CoreApp::from_tree(tree);
        app.set_window_title("Hello".into());
        let bad_slot = DynamicSlotOverride {
            transform: Some(Affine2::translation(f32::NAN, 0.0)),
            opacity: Some(f32::INFINITY),
            background_color: None,
        };
        app.set_dynamic_slot(DynamicSlotId(0), bad_slot);
        let out = app.take_platform_output();
        assert_eq!(out.window_title.as_deref(), Some("Hello"));
        assert_eq!(app.take_platform_output().window_title, None);
    }

    #[test]
    fn pointer_up_releases_when_move_returns_true_and_preserves_deferred_redraw() {
        let mut tree = ViewTree::new();
        let root = tree.create_compiled_node(
            None,
            "div",
            crate::ElementAttrs::default(),
            CompiledStyle {
                layout: LayoutStyle {
                    width: Dimension::Px(200.0),
                    height: Dimension::Px(100.0),
                    ..LayoutStyle::default()
                },
                paint: PaintStyle {
                    background_color: Color::BLACK,
                    ..PaintStyle::default()
                },
                ..CompiledStyle::default()
            },
            ElementRoleFlags::NONE,
        );
        let btn = tree.create_compiled_node(
            Some(root),
            "button",
            crate::ElementAttrs::default(),
            CompiledStyle {
                layout: LayoutStyle {
                    width: Dimension::Px(120.0),
                    height: Dimension::Px(40.0),
                    ..LayoutStyle::default()
                },
                paint: PaintStyle {
                    background_color: Color::WHITE,
                    ..PaintStyle::default()
                },
                ..CompiledStyle::default()
            },
            ElementRoleFlags::BUTTON,
        );
        let clicked = std::rc::Rc::new(std::cell::Cell::new(0_u32));
        let clicked_c = std::rc::Rc::clone(&clicked);
        tree.set_on_click(btn, move || clicked_c.set(clicked_c.get() + 1));

        let mut app = CoreApp::from_tree(tree);
        app.resize(
            Size {
                width: 200.0,
                height: 100.0,
            },
            1.0,
        );
        assert_eq!(compute_dt_secs(None, Timestamp::from_millis(500)), 0.0);
        drop(app.frame(Timestamp::from_millis(500)));
        drop(app.input(HostInputEvent::PointerDown { x: 20.0, y: 20.0 }));
        drop(app.input(HostInputEvent::PointerUp {
            x: Some(30.0),
            y: Some(20.0),
        }));
        assert_eq!(clicked.get(), 1);

        app.schedule_deferred_redraw(50);
        app.invalidate_damage();
        let dirty_poll = app.poll(Timestamp::from_millis(500));
        assert_eq!(dirty_poll.next_frame, NextFrame::Immediate);
        let rendered = app.frame(Timestamp::from_millis(500));
        assert_eq!(
            rendered.next_frame,
            NextFrame::WakeAt(Timestamp::from_millis(550))
        );
        let wake_poll = app.poll(Timestamp::from_millis(500));
        assert_eq!(wake_poll.next_frame, NextFrame::Idle);
    }
}
