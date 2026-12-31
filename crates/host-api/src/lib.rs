//! Platform-neutral host contract separating KRui app logic from OS shells.
//!
//! All 4 native shells (`krui-winit`, `krui-kms`, `krui-engine-host`, `krui-android-ffi`)
//! consume [`HostedApp`] (and optional [`EngineHudExt`] / [`WidgetSnapshotApp`]) without
//! depending on `krui-core`, `krui-signals`, or `ui`.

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

use krui_a11y::{A11yActionRequest, AccessTree};
use krui_scene::{
    CompositorAnimBatch, DynamicSlotOverride, FrameDamageOutput, LayerPropsTable, PaintScene,
};
use krui_style::{ColorScheme, CursorStyle, LayoutRect};
use krui_ui_types::{DamageTrackingMode, DynamicSlotId, RootProfileAttrs};
use krui_ui_types::{
    EditingState, EditorActionKind, ExternalTextureId, ImeEvent, InputKind, KeyInfo, Mods, NodeId,
    PointerButton, Size, Timestamp, TouchPhaseKind, UiWaker, ViewportInsets, WidgetHotspot,
    WidgetRenderConfig,
};
use std::sync::Arc;

/// Scheduling hint returned by [`HostedApp::poll`] and [`HostedApp::commit`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NextFrame {
    #[default]
    Idle,
    Active,
    WakeAt(Timestamp),
}

/// Active state of the IME session on the currently focused editable control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImeSessionState {
    #[default]
    Inactive,
    ActiveIdle,
    Composing,
}

impl ImeSessionState {
    #[inline]
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Inactive)
    }

    #[inline]
    #[must_use]
    pub const fn has_preedit(self) -> bool {
        matches!(self, Self::Composing)
    }
}

/// Snapshot of IME state exported from the app to platform text-input hosts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImeOutput {
    pub state: ImeSessionState,
    pub show_keyboard: bool,
    pub input_kind: InputKind,
    pub cursor_area: Option<LayoutRect>,
    pub focused_node_identity: Option<u64>,
    pub editing_state: Option<EditingState>,
}

/// Pointer capture / lock state reported to OS window shells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerInteractionState {
    #[default]
    Normal,
    Captured,
    Locked,
}

impl PointerInteractionState {
    #[inline]
    #[must_use]
    pub const fn is_captured(self) -> bool {
        matches!(self, Self::Captured)
    }

    #[inline]
    #[must_use]
    pub const fn is_locked(self) -> bool {
        matches!(self, Self::Locked)
    }
}

/// One-shot clipboard operation requested by the app during input handling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardRequest {
    #[default]
    None,
    Write(String),
    Read,
}

/// Side-effect and continuous state snapshot emitted by [`HostedApp`] calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlatformOutput {
    pub cursor: CursorStyle,
    pub pointer_state: PointerInteractionState,
    pub focused_input_present: bool,
    pub ime: ImeOutput,
    pub clipboard: ClipboardRequest,
    pub a11y_dirty: bool,
    pub window_title: Option<String>,
}

impl PlatformOutput {
    /// Merges `newer` into `self`, preserving one-shot side effects (`clipboard`, `window_title`,
    /// `a11y_dirty`) while adopting newer continuous state (`cursor`, `pointer_state`, `ime`).
    pub fn merge_from(&mut self, newer: Self) {
        self.cursor = newer.cursor;
        self.pointer_state = newer.pointer_state;
        self.focused_input_present = newer.focused_input_present;
        self.ime = newer.ime;
        if !matches!(newer.clipboard, ClipboardRequest::None) {
            self.clipboard = newer.clipboard;
        }
        if newer.window_title.is_some() {
            self.window_title = newer.window_title;
        }
        self.a11y_dirty |= newer.a11y_dirty;
    }
}

/// Platform-neutral IME command routed through [`HostInputEvent::Ime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostImeCommand {
    Event(ImeEvent),
    SetComposingUtf16 { text: String, new_cursor_pos: i32 },
    CommitUtf16 { text: String, new_cursor_pos: i32 },
    DeleteSurroundingUtf16 { before_u16: i32, after_u16: i32 },
    SetSelectionUtf16 { start_u16: i32, end_u16: i32 },
    FinishComposing,
    EditorAction(EditorActionKind),
}

/// Normalized input event delivered from any host shell into [`HostedApp::input`].
#[derive(Clone, Debug, PartialEq)]
pub enum HostInputEvent {
    PointerMove {
        x: f32,
        y: f32,
        mods: Mods,
    },
    PointerDrag {
        x: f32,
        y: f32,
        mods: Mods,
    },
    PointerButton {
        x: f32,
        y: f32,
        button: PointerButton,
        pressed: bool,
        mods: Mods,
        now: Timestamp,
    },
    PointerLeave,
    RelativePointerMotion {
        dx: f32,
        dy: f32,
        mods: Mods,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        mods: Mods,
    },
    Touch {
        id: u64,
        phase: TouchPhaseKind,
        x: f32,
        y: f32,
        dt_secs: f32,
    },
    Key {
        info: KeyInfo,
        mods: Mods,
        repeat: bool,
    },
    KeyUp {
        info: KeyInfo,
        mods: Mods,
    },
    ClipboardPaste(String),
    TextInput(String),
    KeyActivate,
    Ime(HostImeCommand),
    FocusNode(NodeId),
    A11yAction(A11yActionRequest),
    WindowFocusChanged(bool),
    SetCaretVisible(bool),
}

/// Partial environment configuration patch pushed via [`HostedApp::configure`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostEnvPatch {
    pub color_scheme: Option<ColorScheme>,
    pub viewport_insets: Option<ViewportInsets>,
    pub root_profile: Option<RootProfileAttrs>,
    pub damage_mode: Option<DamageTrackingMode>,
    pub animations_paused: Option<bool>,
    pub memory_budget: Option<krui_scene::MemoryBudgetProfile>,
}

/// Outcome returned by [`HostedApp::input`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputOutcome {
    pub handled: bool,
    pub needs_frame: bool,
    pub platform: PlatformOutput,
}

/// Outcome returned by [`HostedApp::poll`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollOutcome {
    pub needs_frame: bool,
    pub next_frame: NextFrame,
    pub platform: PlatformOutput,
}

/// Owned frame commit swapped into a shell-owned slot via [`HostedApp::commit`] (H6, I3).
#[derive(Clone, Debug)]
pub struct FrameCommit {
    pub scene: PaintScene,
    pub damage: FrameDamageOutput,
    pub layers: LayerPropsTable,
    pub anims: CompositorAnimBatch,
    pub scene_unchanged: bool,
    pub scene_gen: u64,
    pub did_relayout: bool,
    pub next_frame: NextFrame,
    pub platform: PlatformOutput,
}

impl Default for FrameCommit {
    fn default() -> Self {
        Self {
            scene: PaintScene::new(1, 1, krui_style::Color::TRANSPARENT),
            damage: FrameDamageOutput::default(),
            layers: LayerPropsTable::default(),
            anims: CompositorAnimBatch::default(),
            scene_unchanged: false,
            scene_gen: 0,
            did_relayout: false,
            next_frame: NextFrame::Idle,
            platform: PlatformOutput::default(),
        }
    }
}

impl FrameCommit {
    /// Creates a reusable [`FrameCommit`] pre-sized for `prim_cap` primitives.
    #[must_use]
    pub fn with_capacity(
        width: u32,
        height: u32,
        clear_color: krui_style::Color,
        prim_cap: usize,
    ) -> Self {
        let mut scene = PaintScene::new(width.max(1), height.max(1), clear_color);
        scene.primitives.reserve(prim_cap);
        Self {
            scene,
            ..Self::default()
        }
    }

    /// Clears per-frame metadata while preserving heap capacities for zero-alloc reuse.
    pub fn clear_for_reuse(&mut self) {
        self.damage.rects.clear();
        self.damage.scroll_shift = None;
        self.damage.full_repaint = false;
        self.layers.clear();
        self.anims.clear();
        self.scene_unchanged = false;
        self.scene_gen = 0;
        self.did_relayout = false;
        self.next_frame = NextFrame::Idle;
        self.platform = PlatformOutput::default();
    }
}

/// Unit-based cold-lane execution budget (zero wall-clock reads inside Sans-IO core).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColdBudget {
    pub font_loads: u16,
    pub glyph_rasters: u32,
    pub decode_applies: u16,
    pub gpu_upload_bytes: u32,
}

impl ColdBudget {
    /// Small budget executed after every present so continuously animating apps never starve (I6).
    #[must_use]
    pub const fn post_present_small() -> Self {
        Self {
            font_loads: 1,
            glyph_rasters: 32,
            decode_applies: 8,
            gpu_upload_bytes: 256 * 1024,
        }
    }

    /// Full idle budget executed when no UI turn or animation is active.
    #[must_use]
    pub const fn idle() -> Self {
        Self {
            font_loads: 8,
            glyph_rasters: 256,
            decode_applies: 16,
            gpu_upload_bytes: 4 * 1024 * 1024,
        }
    }
}

/// Summary of cold-lane work performed during [`HostedApp::run_cold`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColdOutcome {
    pub fonts_loaded: u16,
    pub decodes_applied: u16,
    pub needs_frame: bool,
    pub has_pending: bool,
}

/// Core contract shared by all KRui host shells (`winit`, `kms`, `engine-host`, `android-ffi`).
pub trait HostedApp {
    fn set_waker(&mut self, waker: Arc<dyn UiWaker>);
    fn resize(&mut self, size: Size, scale: f32);
    fn configure(&mut self, patch: HostEnvPatch);
    fn invalidate_damage(&mut self);
    fn trim_idle_memory(&mut self);
    fn poll(&mut self, now: Timestamp) -> PollOutcome;
    fn input(&mut self, event: HostInputEvent) -> InputOutcome;
    /// HOT: executes a UI turn when needed and writes an owned frame snapshot into `slot`.
    fn commit(&mut self, now: Timestamp, slot: &mut FrameCommit);
    /// Applies bounded cold-lane work (deferred fonts, decoded media) outside the hot frame.
    fn run_cold(&mut self, _budget: ColdBudget) -> ColdOutcome {
        ColdOutcome::default()
    }
    /// Reports the timestamp of the last frame presented to the user (Invariant I2).
    fn note_presented(&mut self, _at: Timestamp) {}
    fn semantics(&mut self) -> AccessTree;
    fn ime_output(&self) -> ImeOutput;
}

impl HostedApp for Box<dyn HostedApp> {
    fn set_waker(&mut self, waker: Arc<dyn UiWaker>) {
        (**self).set_waker(waker);
    }

    fn resize(&mut self, size: Size, scale: f32) {
        (**self).resize(size, scale);
    }

    fn configure(&mut self, patch: HostEnvPatch) {
        (**self).configure(patch);
    }

    fn invalidate_damage(&mut self) {
        (**self).invalidate_damage();
    }

    fn trim_idle_memory(&mut self) {
        (**self).trim_idle_memory();
    }

    fn poll(&mut self, now: Timestamp) -> PollOutcome {
        (**self).poll(now)
    }

    fn input(&mut self, event: HostInputEvent) -> InputOutcome {
        (**self).input(event)
    }

    fn commit(&mut self, now: Timestamp, slot: &mut FrameCommit) {
        (**self).commit(now, slot);
    }

    fn run_cold(&mut self, budget: ColdBudget) -> ColdOutcome {
        (**self).run_cold(budget)
    }

    fn note_presented(&mut self, at: Timestamp) {
        (**self).note_presented(at);
    }

    fn semantics(&mut self) -> AccessTree {
        (**self).semantics()
    }

    fn ime_output(&self) -> ImeOutput {
        (**self).ime_output()
    }
}

/// Optional extension for 3D in-pass engine hosts (`krui-engine-host`, `krui-bevy`).
pub trait EngineHudExt: HostedApp {
    fn bind_dynamic_slot(&mut self, id: DynamicSlotId, primitive_idx: usize);
    fn set_dynamic_slot(&mut self, slot: DynamicSlotId, patch: DynamicSlotOverride);
    fn node_layout(&self, node: NodeId) -> Option<LayoutRect>;
    fn mount_external_texture(&mut self, node: NodeId, id: ExternalTextureId, w: u32, h: u32);
    fn schedule_deferred_redraw(&mut self, delay_ms: u64);
    fn current_scene(&self) -> &PaintScene;
    fn scene_pool_capacities(&self) -> [usize; 2];
    fn reserve_scene_capacity(&mut self, _capacity: usize) {}
    fn relayout_passes(&self) -> u64;
}

/// Optional contract for offscreen home-screen widget hosts (`krui-android-ffi::widget_host`).
pub trait WidgetSnapshotApp {
    fn resize(&mut self, config: WidgetRenderConfig);
    fn render_scene(&mut self) -> (&PaintScene, Vec<WidgetHotspot>);
    fn dispatch_action(&mut self, action_id: u32) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_from_preserves_one_shot_outputs_and_updates_continuous_state() {
        let mut earlier = PlatformOutput {
            cursor: CursorStyle::Default,
            pointer_state: PointerInteractionState::Normal,
            focused_input_present: false,
            ime: ImeOutput::default(),
            clipboard: ClipboardRequest::Write("copied".into()),
            a11y_dirty: true,
            window_title: Some("Title A".into()),
        };
        let later = PlatformOutput {
            cursor: CursorStyle::Pointer,
            pointer_state: PointerInteractionState::Locked,
            focused_input_present: true,
            ime: ImeOutput {
                state: ImeSessionState::Composing,
                show_keyboard: true,
                input_kind: InputKind::Text,
                cursor_area: Some(LayoutRect {
                    x: 10.0,
                    y: 20.0,
                    width: 2.0,
                    height: 16.0,
                }),
                focused_node_identity: Some(12),
                editing_state: None,
            },
            clipboard: ClipboardRequest::None,
            a11y_dirty: false,
            window_title: None,
        };

        earlier.merge_from(later.clone());
        assert_eq!(earlier.cursor, CursorStyle::Pointer);
        assert_eq!(earlier.pointer_state, PointerInteractionState::Locked);
        assert!(earlier.focused_input_present);
        assert_eq!(earlier.ime, later.ime);
        assert_eq!(earlier.clipboard, ClipboardRequest::Write("copied".into()));
        assert_eq!(earlier.window_title.as_deref(), Some("Title A"));
        assert!(earlier.a11y_dirty);

        let overwrite = PlatformOutput {
            clipboard: ClipboardRequest::Read,
            window_title: Some("Title B".into()),
            ..PlatformOutput::default()
        };
        earlier.merge_from(overwrite);
        assert_eq!(earlier.clipboard, ClipboardRequest::Read);
        assert_eq!(earlier.window_title.as_deref(), Some("Title B"));
        assert!(earlier.a11y_dirty);
    }
}
