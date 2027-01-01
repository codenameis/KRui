//! Safe Android lifecycle session (`AndroidSession`) over [`HostedApp`] (zero `unsafe`).

use crate::ime_bridge::{
    AndroidTextInputHost, editor_action_from_android_code, input_kind_to_android_code,
    touch_phase_from_android_action,
};
use krui_a11y::AccessTree;
use krui_host_api::{
    ColdBudget, FrameCommit, HostEnvPatch, HostImeCommand, HostInputEvent, HostedApp, ImeOutput,
    InputOutcome, NextFrame, PlatformOutput, PollOutcome,
};
use krui_renderer::AdaptiveRenderer;
use krui_scene::{GpuResourceLimits, RenderBackendPreference};
use krui_style::{Color, ColorScheme, LayoutRect};
use krui_ui_types::{DamageRect, EditingState, Size, Timestamp, UiWaker, ViewportInsets};
use std::sync::Arc;

struct EmptyHostedApp;

impl EmptyHostedApp {
    fn new(_w: u32, _h: u32) -> Self {
        Self
    }
}

impl HostedApp for EmptyHostedApp {
    fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}

    fn resize(&mut self, _size: Size, _scale: f32) {}

    fn configure(&mut self, _patch: HostEnvPatch) {}
    fn invalidate_damage(&mut self) {}
    fn trim_idle_memory(&mut self) {}

    fn poll(&mut self, _now: Timestamp) -> PollOutcome {
        PollOutcome::default()
    }

    fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
        InputOutcome::default()
    }

    fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
        slot.clear_for_reuse();
        slot.scene.clear_color = Color::TRANSPARENT;
        slot.scene.primitives.clear();
        slot.next_frame = NextFrame::Idle;
        slot.platform = PlatformOutput::default();
    }

    fn semantics(&mut self) -> AccessTree {
        AccessTree {
            root_id: 0,
            focus_id: 0,
            nodes: Vec::new(),
        }
    }

    fn ime_output(&self) -> ImeOutput {
        ImeOutput::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfacePaintPhase {
    NeedsFullRepaint,
    Clean,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimComposePhase {
    Idle,
    Active,
}

/// Complete Android-hosted KRui session wrapping any [`HostedApp`], recoverable
/// [`AdaptiveRenderer`], and [`AndroidTextInputHost`].
pub struct AndroidSession {
    app: Box<dyn HostedApp>,
    renderer: Option<AdaptiveRenderer>,
    /// Safe state mirror implementing `TextInputHost` for `KruiView.kt`.
    pub ime_host: AndroidTextInputHost,
    prefer_gpu: bool,
    scale_factor: f32,
    logical_width: u32,
    logical_height: u32,
    insets: ViewportInsets,
    surface_alive: bool,
    surface_paint: SurfacePaintPhase,
    anim_phase: AnimComposePhase,
    preview_address: Option<String>,
    argb_scratch: Vec<i32>,
    commit_slot: FrameCommit,
    last_presented_at: Timestamp,
    elapsed_us: u64,
}

impl AndroidSession {
    /// Creates an [`AndroidSession`] using the registered Rust app factory (or an empty fallback).
    pub fn new(width_px: u32, height_px: u32, scale_factor: f32, prefer_gpu: bool) -> Self {
        let scale = sanitize_scale(scale_factor);
        let (lw, lh) = compute_logical_size(width_px, height_px, scale);
        let app = crate::factories::build_default_app(width_px, height_px, scale, prefer_gpu)
            .unwrap_or_else(|| Box::new(EmptyHostedApp::new(lw, lh)));
        Self::with_app(app, width_px, height_px, scale, prefer_gpu)
    }

    /// Creates an [`AndroidSession`] hosting `app` with safe software fallback when `prefer_gpu` is false.
    pub fn with_app(
        mut app: Box<dyn HostedApp>,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        prefer_gpu: bool,
    ) -> Self {
        let scale = sanitize_scale(scale_factor);
        let (logical_width, logical_height) = compute_logical_size(width_px, height_px, scale);
        let pref = backend_preference(prefer_gpu);
        let renderer = AdaptiveRenderer::new(
            logical_width,
            logical_height,
            pref,
            GpuResourceLimits::default(),
        );
        app.resize(
            Size {
                width: width_px.max(1) as f32,
                height: height_px.max(1) as f32,
            },
            scale,
        );
        let initial_poll = app.poll(Timestamp::default());
        let mut session = Self {
            app,
            renderer: Some(renderer),
            ime_host: AndroidTextInputHost::default(),
            prefer_gpu,
            scale_factor: scale,
            logical_width,
            logical_height,
            insets: ViewportInsets::default(),
            surface_alive: true,
            surface_paint: SurfacePaintPhase::NeedsFullRepaint,
            anim_phase: AnimComposePhase::Idle,
            preview_address: None,
            argb_scratch: Vec::new(),
            commit_slot: FrameCommit::with_capacity(
                logical_width,
                logical_height,
                Color::TRANSPARENT,
                256,
            ),
            last_presented_at: Timestamp::default(),
            elapsed_us: 0,
        };
        session.sync_ime_from_output(&initial_poll.platform.ime);
        session
    }

    /// Borrows the hosted [`HostedApp`].
    #[must_use]
    pub fn app(&self) -> &dyn HostedApp {
        self.app.as_ref()
    }

    /// Mutably borrows the hosted [`HostedApp`].
    pub fn app_mut(&mut self) -> &mut dyn HostedApp {
        self.app.as_mut()
    }

    /// Returns the current accessibility semantics tree snapshot from the hosted app.
    pub fn semantics(&mut self) -> AccessTree {
        self.app.semantics()
    }

    /// Returns the current logical viewport dimensions `(width, height)`.
    pub const fn logical_size(&self) -> (u32, u32) {
        (self.logical_width, self.logical_height)
    }

    /// Returns the active DPI scale factor (`>= 1.0`).
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Returns `true` when a surface/renderer backing is currently active.
    pub const fn is_surface_alive(&self) -> bool {
        self.surface_alive && self.renderer.is_some()
    }

    /// Returns a shared reference to the active surface renderer, if attached.
    pub const fn renderer(&self) -> Option<&AdaptiveRenderer> {
        self.renderer.as_ref()
    }

    /// Returns a mutable reference to the active surface renderer, if attached.
    pub fn renderer_mut(&mut self) -> Option<&mut AdaptiveRenderer> {
        self.renderer.as_mut()
    }

    pub(crate) fn now_ts(&self) -> Timestamp {
        Timestamp::from_micros(self.elapsed_us)
    }

    pub(crate) fn sync_ime_from_output(&mut self, ime: &ImeOutput) {
        self.ime_host.sync_from_output(ime);
    }

    /// Creates or restores the backing renderer when Android `SurfaceHolder.surfaceCreated` fires.
    pub fn on_surface_created(&mut self, width_px: u32, height_px: u32, scale_factor: f32) -> bool {
        self.update_dimensions(width_px, height_px, scale_factor);
        let (w, h, pref) = (
            self.logical_width,
            self.logical_height,
            backend_preference(self.prefer_gpu),
        );
        if self.renderer.is_none() {
            self.renderer = Some(AdaptiveRenderer::new(
                w,
                h,
                pref,
                GpuResourceLimits::default(),
            ));
        }
        self.app.invalidate_damage();
        self.surface_paint = SurfacePaintPhase::NeedsFullRepaint;
        self.app.configure(HostEnvPatch {
            viewport_insets: Some(self.insets),
            ..HostEnvPatch::default()
        });
        let poll = self.app.poll(self.now_ts());
        self.sync_ime_from_output(&poll.platform.ime);
        self.surface_alive = true;
        true
    }

    /// Updates logical size when Android `SurfaceHolder.surfaceChanged` fires.
    pub fn on_surface_resized(&mut self, width_px: u32, height_px: u32, scale_factor: f32) -> bool {
        self.update_dimensions(width_px, height_px, scale_factor);
        self.surface_paint = SurfacePaintPhase::NeedsFullRepaint;
        self.app.configure(HostEnvPatch {
            viewport_insets: Some(self.insets),
            ..HostEnvPatch::default()
        });
        let poll = self.app.poll(self.now_ts());
        self.sync_ime_from_output(&poll.platform.ime);
        true
    }

    /// Drops the GPU/SW surface renderer cleanly while preserving app state and IME mirror.
    pub fn on_surface_destroyed(&mut self) -> bool {
        self.renderer = None;
        self.surface_alive = false;
        self.surface_paint = SurfacePaintPhase::NeedsFullRepaint;
        self.anim_phase = AnimComposePhase::Idle;
        true
    }

    /// Applies Android `WindowInsetsCompat` (physical px) scaled into logical viewport insets.
    pub fn on_insets_changed(
        &mut self,
        top_px: f32,
        right_px: f32,
        bottom_px: f32,
        left_px: f32,
        ime_bottom_px: f32,
    ) -> bool {
        let s = self.scale_factor.max(1.0);
        self.insets = ViewportInsets {
            top: sanitize_non_negative_px(top_px) / s,
            right: sanitize_non_negative_px(right_px) / s,
            bottom: sanitize_non_negative_px(bottom_px) / s,
            left: sanitize_non_negative_px(left_px) / s,
            ime_bottom: sanitize_non_negative_px(ime_bottom_px) / s,
        };
        self.app.configure(HostEnvPatch {
            viewport_insets: Some(self.insets),
            ..HostEnvPatch::default()
        });
        let poll = self.app.poll(self.now_ts());
        self.sync_ime_from_output(&poll.platform.ime);
        poll.needs_frame
    }

    /// Routes an Android `MotionEvent` into [`HostedApp::input`] in logical pixels.
    pub fn on_touch(
        &mut self,
        pointer_id: u64,
        action_masked: i32,
        x_px: f32,
        y_px: f32,
        dt_seconds: f32,
    ) -> bool {
        let Some(phase) = touch_phase_from_android_action(action_masked) else {
            return false;
        };
        if !x_px.is_finite() || !y_px.is_finite() {
            return false;
        }
        self.app.note_presented(self.last_presented_at);
        let outcome = self.app.input(crate::input_translate::translate_touch(
            pointer_id,
            phase,
            x_px,
            y_px,
            self.scale_factor,
            dt_seconds,
        ));
        self.sync_ime_from_output(&outcome.platform.ime);
        outcome.handled
    }

    /// Advances async tasks, animations, layout, and rendering for one frame.
    pub fn step_frame(&mut self, dt_seconds: f32) -> bool {
        let dt = if dt_seconds.is_finite() {
            dt_seconds.clamp(0.0001, 0.05)
        } else {
            1.0 / 60.0
        };
        self.elapsed_us = self
            .elapsed_us
            .saturating_add((dt * 1_000_000.0).round() as u64);
        let now_ts = self.now_ts();
        self.app.commit(now_ts, &mut self.commit_slot);
        let mut presented = false;
        if let Some(r) = self.renderer.as_mut() {
            let dmg = &self.commit_slot.damage;
            let pending_glyphs = r.pending_glyphs();
            let has_tagged_anims = !self.commit_slot.anims.is_empty()
                && !self.commit_slot.scene.prim_layer_ids.is_empty();
            let active_anims = has_tagged_anims && self.commit_slot.anims.has_active(now_ts);
            let use_anim_compose =
                has_tagged_anims && (active_anims || self.anim_phase == AnimComposePhase::Active);
            let settling_cleared_anim =
                self.anim_phase == AnimComposePhase::Active && !has_tagged_anims;
            let force_full = dmg.full_repaint
                || self.surface_paint == SurfacePaintPhase::NeedsFullRepaint
                || settling_cleared_anim;
            let comp_input = krui_renderer::CompositorSceneInput {
                scene: &self.commit_slot.scene,
                layers: &self.commit_slot.layers,
                anims: &self.commit_slot.anims,
                now: now_ts,
            };
            if use_anim_compose || (force_full && has_tagged_anims) {
                let out = r.compose_scene_with_anims(
                    comp_input.scene,
                    comp_input.layers,
                    comp_input.anims,
                    comp_input.now,
                );
                if out.was_presented() {
                    self.anim_phase = if out.active_anims {
                        AnimComposePhase::Active
                    } else {
                        AnimComposePhase::Idle
                    };
                    self.surface_paint = SurfacePaintPhase::Clean;
                    presented = true;
                }
            } else if force_full {
                let stats = r.render_scene(&self.commit_slot.scene);
                let total = self.commit_slot.scene.primitives.len();
                if r.framebuffer_dimensions().is_some()
                    && (total == 0 || stats.draw_primitives_clamped < total)
                {
                    self.anim_phase = AnimComposePhase::Idle;
                    self.surface_paint = SurfacePaintPhase::Clean;
                    presented = true;
                }
            } else if (!self.commit_slot.scene_unchanged
                && (!dmg.rects.is_empty() || dmg.scroll_shift.is_some()))
                || pending_glyphs
            {
                let (rects, shifts) = if self.commit_slot.scene_unchanged {
                    (&[][..], &[][..])
                } else {
                    (dmg.rects.as_slice(), dmg.scroll_shift.as_slice())
                };
                let out = r.compose_scene_with_anims_damaged(comp_input, rects, shifts);
                presented = out.was_presented();
                if presented {
                    self.anim_phase = AnimComposePhase::Idle;
                    self.surface_paint = SurfacePaintPhase::Clean;
                }
            } else if !self.commit_slot.scene_unchanged {
                let pw = ((self.logical_width.max(1) as f32) * self.scale_factor).round() as u32;
                let ph = ((self.logical_height.max(1) as f32) * self.scale_factor).round() as u32;
                let full = [DamageRect::new(0, 0, pw.max(1), ph.max(1))];
                let out = r.compose_scene_with_anims_damaged(comp_input, &full, &[]);
                presented = out.was_presented();
                if presented {
                    self.anim_phase = AnimComposePhase::Idle;
                    self.surface_paint = SurfacePaintPhase::Clean;
                }
            }
            if presented {
                self.last_presented_at = now_ts;
                self.app.note_presented(now_ts);
            }
        }
        let _ = self.app.run_cold(ColdBudget::post_present_small());
        let ime = if presented && !self.commit_slot.anims.is_empty() {
            self.app.ime_output()
        } else {
            std::mem::take(&mut self.commit_slot.platform.ime)
        };
        self.sync_ime_from_output(&ime);
        true
    }

    /// Polls async work and reports whether another frame needs scheduling.
    pub fn poll_needs_frame(&mut self) -> bool {
        let now_ts = self.now_ts();
        let poll = self.app.poll(now_ts);
        self.sync_ime_from_output(&poll.platform.ime);
        poll.needs_frame
            || matches!(poll.next_frame, NextFrame::Active)
            || (!self.commit_slot.scene.prim_layer_ids.is_empty()
                && self.commit_slot.anims.has_active(now_ts))
            || self
                .renderer
                .as_ref()
                .is_some_and(AdaptiveRenderer::pending_glyphs)
    }

    /// Synchronizes `ime_host` from live app state and returns `true` when Android's soft keyboard should be active.
    pub fn should_show_keyboard(&mut self) -> bool {
        let ime = self.app.ime_output();
        self.ime_host.sync_from_output(&ime);
        self.ime_host.keyboard_visible
    }

    /// Synchronizes `ime_host` from live app state and returns the Android `INPUT_KIND_*` integer code.
    pub fn input_kind_code(&mut self) -> i32 {
        let ime = self.app.ime_output();
        self.ime_host.sync_from_output(&ime);
        input_kind_to_android_code(self.ime_host.input_kind)
    }

    /// Synchronizes `ime_host` from live app state and returns the stable focused node identity (`0` when unfocused).
    pub fn focused_node_key(&mut self) -> i64 {
        let ime = self.app.ime_output();
        self.ime_host.sync_from_output(&ime);
        self.ime_host.focused_node_key.unwrap_or(0) as i64
    }

    /// Returns packed physical framebuffer dimensions `(width << 32) | height`, or `0` when unavailable.
    pub fn packed_framebuffer_size(&self) -> i64 {
        let Some((w, h)) = self
            .renderer
            .as_ref()
            .and_then(AdaptiveRenderer::framebuffer_dimensions)
        else {
            return 0;
        };
        ((i64::from(w)) << 32) | i64::from(h)
    }

    /// Updates the OS light/dark color scheme for `@media (prefers-color-scheme: ...)`.
    pub fn set_system_color_scheme(&mut self, scheme: ColorScheme) -> bool {
        self.app.configure(HostEnvPatch {
            color_scheme: Some(scheme),
            ..HostEnvPatch::default()
        });
        let poll = self.app.poll(self.now_ts());
        self.sync_ime_from_output(&poll.platform.ime);
        poll.needs_frame
    }

    /// Converts the latest rendered RGBA8 framebuffer into straight Android `ARGB_8888` `i32`
    /// pixels inside `out` (reusing allocation when `out.capacity()` suffices), checking `max_len`.
    pub fn copy_framebuffer_argb_into(
        &mut self,
        out: &mut Vec<i32>,
        max_len: usize,
    ) -> Option<(u32, u32)> {
        let r = self.renderer.as_mut()?;
        let (w, h) = r.framebuffer_dimensions()?;
        let rgba = r.framebuffer_rgba()?;
        let pixel_count = (w as usize).checked_mul(h as usize)?;
        if pixel_count > max_len || rgba.len() < pixel_count.checked_mul(4)? {
            return None;
        }
        pack_premultiplied_rgba_to_argb8888(rgba, pixel_count, out);
        Some((w, h))
    }

    /// Converts the latest rendered RGBA8 framebuffer into straight Android `ARGB_8888` `i32` pixels
    /// in-place and invokes `f(width, height, pixels)`.
    pub fn with_framebuffer_argb<R>(&mut self, f: impl FnOnce(u32, u32, &[i32]) -> R) -> Option<R> {
        let r = self.renderer.as_mut()?;
        let (w, h) = r.framebuffer_dimensions()?;
        let rgba = r.framebuffer_rgba()?;
        let pixel_count = (w as usize).checked_mul(h as usize)?;
        if rgba.len() < pixel_count.checked_mul(4)? {
            return None;
        }
        pack_premultiplied_rgba_to_argb8888(rgba, pixel_count, &mut self.argb_scratch);
        Some(f(w, h, &self.argb_scratch))
    }

    fn update_dimensions(&mut self, width_px: u32, height_px: u32, scale_factor: f32) {
        let scale = sanitize_scale(scale_factor);
        self.scale_factor = scale;
        let (lw, lh) = compute_logical_size(width_px, height_px, scale);
        self.logical_width = lw;
        self.logical_height = lh;
        self.app.resize(
            Size {
                width: width_px.max(1) as f32,
                height: height_px.max(1) as f32,
            },
            scale,
        );
    }
    /// Dispatches Android `InputConnection.setComposingText(text, newCursorPosition)`.
    pub fn set_composing_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::SetComposingUtf16 {
            text: text.to_string(),
            new_cursor_pos,
        })
    }

    /// Dispatches Android `InputConnection.commitText(text, newCursorPosition)`.
    pub fn commit_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::CommitUtf16 {
            text: text.to_string(),
            new_cursor_pos,
        })
    }

    /// Dispatches `InputConnection.deleteSurroundingText` using UTF-16 code-unit lengths.
    pub fn delete_surrounding_text_utf16(&mut self, before_u16: i32, after_u16: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::DeleteSurroundingUtf16 {
            before_u16,
            after_u16,
        })
    }

    /// Dispatches `InputConnection.setSelection(start, end)` using UTF-16 code-unit offsets.
    pub fn set_selection_utf16(&mut self, start_u16: i32, end_u16: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::SetSelectionUtf16 { start_u16, end_u16 })
    }

    /// Dispatches Android `InputConnection.finishComposingText`.
    pub fn finish_composing_text(&mut self) -> bool {
        self.dispatch_ime_command(HostImeCommand::FinishComposing)
    }

    /// Dispatches Android `InputConnection.performEditorAction(imeAction)`.
    pub fn perform_editor_action(&mut self, ime_action: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::EditorAction(
            editor_action_from_android_code(ime_action),
        ))
    }

    /// Stores a validated non-empty live-preview endpoint address sent by `TEXT_OP_CONNECT_PREVIEW`.
    pub fn set_preview_address(&mut self, address: &str) -> bool {
        let trimmed = address.trim();
        if trimmed.is_empty() {
            self.preview_address = None;
            return false;
        }
        self.preview_address = Some(trimmed.to_string());
        true
    }

    /// Returns the currently configured preview endpoint address, if any.
    pub fn preview_address(&self) -> Option<&str> {
        self.preview_address.as_deref()
    }

    /// Returns the live focused text [`EditingState`] snapshot for JVM IME readback.
    pub fn editing_state(&self) -> Option<EditingState> {
        self.app.ime_output().editing_state
    }

    /// Synchronizes `ime_host` from live app state and returns the active caret rectangle in logical coordinates.
    pub fn caret_rect(&mut self) -> Option<LayoutRect> {
        let ime = self.app.ime_output();
        self.sync_ime_from_output(&ime);
        ime.cursor_area
    }

    fn dispatch_ime_command(&mut self, cmd: HostImeCommand) -> bool {
        let outcome = self.app.input(crate::input_translate::translate_ime(cmd));
        self.sync_ime_from_output(&outcome.platform.ime);
        outcome.handled
    }
}

fn sanitize_non_negative_px(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn sanitize_scale(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor.clamp(1.0, 4.0)
    } else {
        1.0
    }
}

fn compute_logical_size(width_px: u32, height_px: u32, scale: f32) -> (u32, u32) {
    let lw = ((width_px.max(1) as f32) / scale).round().max(1.0) as u32;
    let lh = ((height_px.max(1) as f32) / scale).round().max(1.0) as u32;
    (lw, lh)
}

const fn backend_preference(prefer_gpu: bool) -> RenderBackendPreference {
    if prefer_gpu {
        RenderBackendPreference::Auto
    } else {
        RenderBackendPreference::ForceTinySkia
    }
}

const fn build_unpremul_recip() -> [u32; 256] {
    let mut table = [0_u32; 256];
    let mut a = 1_usize;
    while a < 256 {
        table[a] = (255_u32 << 20).div_ceil(a as u32);
        a += 1;
    }
    table
}

const UNPREMUL_RECIP: [u32; 256] = build_unpremul_recip();

#[inline]
fn argb_from_premul(r: u8, g: u8, b: u8, a: u8) -> i32 {
    let argb = match a {
        255 => (0xFF_u32 << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        0 => 0,
        alpha => {
            let recip = u64::from(UNPREMUL_RECIP[alpha as usize]);
            let ur = (((u64::from(r) * recip + (1 << 19)) >> 20) as u32).min(255);
            let ug = (((u64::from(g) * recip + (1 << 19)) >> 20) as u32).min(255);
            let ub = (((u64::from(b) * recip + (1 << 19)) >> 20) as u32).min(255);
            (u32::from(alpha) << 24) | (ur << 16) | (ug << 8) | ub
        }
    };
    argb as i32
}

pub(crate) fn pack_premultiplied_rgba_to_argb8888(
    rgba: &[u8],
    pixel_count: usize,
    out: &mut Vec<i32>,
) {
    out.resize(pixel_count, 0);
    let src = &rgba[..pixel_count * 4];
    let (src_chunks, src_rem) = src.as_chunks::<16>();
    let (dst_chunks, dst_rem) = out[..pixel_count].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        if (s[3] & s[7] & s[11] & s[15]) == 255 {
            d[0] = ((0xFF_u32 << 24)
                | (u32::from(s[0]) << 16)
                | (u32::from(s[1]) << 8)
                | u32::from(s[2])) as i32;
            d[1] = ((0xFF_u32 << 24)
                | (u32::from(s[4]) << 16)
                | (u32::from(s[5]) << 8)
                | u32::from(s[6])) as i32;
            d[2] = ((0xFF_u32 << 24)
                | (u32::from(s[8]) << 16)
                | (u32::from(s[9]) << 8)
                | u32::from(s[10])) as i32;
            d[3] = ((0xFF_u32 << 24)
                | (u32::from(s[12]) << 16)
                | (u32::from(s[13]) << 8)
                | u32::from(s[14])) as i32;
        } else {
            d[0] = argb_from_premul(s[0], s[1], s[2], s[3]);
            d[1] = argb_from_premul(s[4], s[5], s[6], s[7]);
            d[2] = argb_from_premul(s[8], s[9], s[10], s[11]);
            d[3] = argb_from_premul(s[12], s[13], s[14], s[15]);
        }
    }
    for (&[r, g, b, a], out_px) in src_rem.as_chunks::<4>().0.iter().zip(dst_rem.iter_mut()) {
        *out_px = argb_from_premul(r, g, b, a);
    }
}

#[cfg(test)]
mod tests {
    use super::pack_premultiplied_rgba_to_argb8888;

    #[test]
    fn packs_premultiplied_rgba_to_straight_argb8888() {
        let mut out = Vec::new();
        pack_premultiplied_rgba_to_argb8888(
            &[128, 0, 0, 128, 12, 34, 56, 255, 99, 88, 77, 0],
            3,
            &mut out,
        );
        assert_eq!(out.len(), 3);
        assert_eq!(out[0] as u32, 0x80_FF_00_00);
        assert_eq!(out[1] as u32, 0xFF_0C_22_38);
        assert_eq!(out[2] as u32, 0x00_00_00_00);
    }

    #[test]
    fn unpremul_recip_and_4px_chunks_match_reference() {
        for a in 1_u8..=255 {
            for c in 0..=a {
                let ref_ch = crate::factories::unpremultiply_channel(c, a);
                let fast_ch = (((u64::from(c) * u64::from(super::UNPREMUL_RECIP[a as usize])
                    + (1 << 19))
                    >> 20) as u32)
                    .min(255) as u8;
                assert_eq!(fast_ch, ref_ch);
            }
        }
        let rgba: Vec<u8> = [
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255, 64, 32, 16, 128,
        ]
        .to_vec();
        let mut out = Vec::new();
        pack_premultiplied_rgba_to_argb8888(&rgba, 5, &mut out);
        assert_eq!(out[0] as u32, 0xFF_0A_14_1E);
        assert_eq!(out[3] as u32, 0xFF_64_6E_78);
        assert_eq!(out[4] as u32, 0x80_80_40_20);
    }
}
