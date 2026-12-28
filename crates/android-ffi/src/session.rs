//! Safe Android lifecycle session (`AndroidSession`) over [`HostedApp`] (zero `unsafe`).

mod ime_ops;

use crate::ime_bridge::{
    input_kind_to_android_code, touch_phase_from_android_action, AndroidTextInputHost,
};
use krui_a11y::AccessTree;
use krui_host_api::{
    Frame, HostEnvPatch, HostInputEvent, HostedApp, ImeOutput, InputOutcome, NextFrame,
    PlatformOutput, PollOutcome,
};
use krui_renderer::AdaptiveRenderer;
use krui_scene::{FrameDamageOutput, GpuResourceLimits, PaintScene, RenderBackendPreference};
use krui_style::{Color, ColorScheme};
use krui_ui_types::{Size, Timestamp, UiWaker, ViewportInsets};
use std::sync::Arc;

struct EmptyHostedApp {
    scene: PaintScene,
    damage: FrameDamageOutput,
}

impl EmptyHostedApp {
    fn new(w: u32, h: u32) -> Self {
        Self {
            scene: PaintScene::new(w.max(1), h.max(1), Color::TRANSPARENT),
            damage: FrameDamageOutput::default(),
        }
    }
}

impl HostedApp for EmptyHostedApp {
    fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}

    fn resize(&mut self, size: Size, _scale: f32) {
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
        self.scene = PaintScene::new(w, h, Color::TRANSPARENT);
    }

    fn configure(&mut self, _patch: HostEnvPatch) {}
    fn invalidate_damage(&mut self) {}
    fn trim_idle_memory(&mut self) {}

    fn poll(&mut self, _now: Timestamp) -> PollOutcome {
        PollOutcome::default()
    }

    fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
        InputOutcome::default()
    }

    fn frame(&mut self, _now: Timestamp) -> Frame<'_> {
        Frame {
            scene: &self.scene,
            damage: &self.damage,
            did_relayout: false,
            next_frame: NextFrame::Idle,
            platform: PlatformOutput::default(),
        }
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

/// Complete Android-hosted KRui session wrapping any [`HostedApp`], recoverable
/// [`AdaptiveRenderer`], and [`AndroidTextInputHost`].
pub struct AndroidSession {
    app: Box<dyn HostedApp>,
    /// Surface renderer (`None` between `on_surface_destroyed` and `on_surface_created`).
    pub renderer: Option<AdaptiveRenderer>,
    /// Safe state mirror implementing `TextInputHost` for `KruiView.kt`.
    pub ime_host: AndroidTextInputHost,
    prefer_gpu: bool,
    scale_factor: f32,
    logical_width: u32,
    logical_height: u32,
    insets: ViewportInsets,
    surface_alive: bool,
    preview_address: Option<String>,
    argb_scratch: Vec<i32>,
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
            preview_address: None,
            argb_scratch: Vec::new(),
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
        self.surface_alive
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
        let s = self.scale_factor.max(1.0);
        let dt = if dt_seconds.is_finite() {
            dt_seconds.max(0.0)
        } else {
            0.0
        };
        let outcome = self.app.input(HostInputEvent::Touch {
            id: pointer_id,
            phase,
            x: x_px / s,
            y: y_px / s,
            dt_secs: dt,
        });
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
        let frame = self.app.frame(now_ts);
        if let Some(r) = self.renderer.as_mut() {
            let _ = r.render_scene(frame.scene);
        }
        let ime = frame.platform.ime;
        self.sync_ime_from_output(&ime);
        true
    }

    /// Polls async work and reports whether another frame needs scheduling.
    pub fn poll_needs_frame(&mut self) -> bool {
        let poll = self.app.poll(self.now_ts());
        self.sync_ime_from_output(&poll.platform.ime);
        poll.needs_frame || matches!(poll.next_frame, NextFrame::Immediate)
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
}

fn sanitize_non_negative_px(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

fn sanitize_scale(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor >= 1.0 {
        scale_factor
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

pub(crate) fn pack_premultiplied_rgba_to_argb8888(
    rgba: &[u8],
    pixel_count: usize,
    out: &mut Vec<i32>,
) {
    out.clear();
    out.reserve(pixel_count);
    for &[r, g, b, a] in rgba[..pixel_count * 4].as_chunks::<4>().0 {
        let argb = match a {
            255 => (0xFF_u32 << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
            0 => 0,
            alpha => {
                let ur = u32::from(crate::factories::unpremultiply_channel(r, alpha));
                let ug = u32::from(crate::factories::unpremultiply_channel(g, alpha));
                let ub = u32::from(crate::factories::unpremultiply_channel(b, alpha));
                (u32::from(alpha) << 24) | (ur << 16) | (ug << 8) | ub
            }
        };
        out.push(argb as i32);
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
}
