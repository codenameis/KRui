//! Safe Android lifecycle session (`AndroidSession`) and handle table (zero `unsafe`).

mod ime_ops;

use crate::ime_bridge::{
    input_kind_to_android_code, touch_phase_from_android_action, AndroidTextInputHost,
};
use krui_core::{GpuResourceLimits, RenderBackendPreference, ViewTree, ViewportInsets};
use krui_renderer::AdaptiveRenderer;
use krui_signals::{poll_async_tasks, FrameClock, ReactiveSession};

/// Complete Android-hosted KRui session owning an isolated `ReactiveSession`, `ViewTree`,
/// `FrameClock`, recoverable `AdaptiveRenderer`, and `AndroidTextInputHost`.
pub struct AndroidSession {
    /// Isolated reactive runtime owning all signals, effects, and async tasks for this session.
    pub reactive_session: ReactiveSession,
    /// Platform-neutral UI tree, layout engine, touch tracker, and IME state machine.
    pub tree: ViewTree,
    /// Animation and inertial fling clock tied to this session.
    pub clock: FrameClock,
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
}

impl AndroidSession {
    /// Creates a new isolated [`AndroidSession`] with safe software fallback when `prefer_gpu` is false.
    pub fn new(width_px: u32, height_px: u32, scale_factor: f32, prefer_gpu: bool) -> Self {
        let scale = sanitize_scale(scale_factor);
        let (logical_width, logical_height) = compute_logical_size(width_px, height_px, scale);
        let pref = backend_preference(prefer_gpu);
        let reactive_session = ReactiveSession::new();
        let (tree, clock, renderer, ime_host) = reactive_session.enter(|| {
            let renderer = AdaptiveRenderer::new(
                logical_width,
                logical_height,
                pref,
                GpuResourceLimits::default(),
            );
            let mut tree = ViewTree::new();
            tree.set_scale_factor(scale);
            let _ = tree.sync_viewport_and_media(logical_width as f32, logical_height as f32);
            let mut ime_host = AndroidTextInputHost::default();
            tree.sync_text_input_host(&mut ime_host);
            (tree, FrameClock::new(), renderer, ime_host)
        });
        Self {
            reactive_session,
            tree,
            clock,
            renderer: Some(renderer),
            ime_host,
            prefer_gpu,
            scale_factor: scale,
            logical_width,
            logical_height,
            insets: ViewportInsets::default(),
            surface_alive: true,
            preview_address: None,
            argb_scratch: Vec::new(),
        }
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

    /// Creates or restores the backing renderer when Android `SurfaceHolder.surfaceCreated` fires.
    pub fn on_surface_created(&mut self, width_px: u32, height_px: u32, scale_factor: f32) -> bool {
        self.update_dimensions(width_px, height_px, scale_factor);
        let (w, h, pref) = (
            self.logical_width,
            self.logical_height,
            backend_preference(self.prefer_gpu),
        );
        let tree = &mut self.tree;
        let insets = self.insets;
        let ime_host = &mut self.ime_host;
        if self.renderer.is_none() {
            let renderer = self
                .reactive_session
                .enter(|| AdaptiveRenderer::new(w, h, pref, GpuResourceLimits::default()));
            self.renderer = Some(renderer);
        }
        self.reactive_session.enter(|| {
            let _ = tree.sync_viewport_and_media(w as f32, h as f32);
            tree.set_viewport_insets(insets, h as f32);
            tree.sync_text_input_host(ime_host);
        });
        self.surface_alive = true;
        true
    }

    /// Updates logical size when Android `SurfaceHolder.surfaceChanged` fires.
    pub fn on_surface_resized(&mut self, width_px: u32, height_px: u32, scale_factor: f32) -> bool {
        self.update_dimensions(width_px, height_px, scale_factor);
        let (w, h, insets) = (self.logical_width, self.logical_height, self.insets);
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            let _ = tree.sync_viewport_and_media(w as f32, h as f32);
            tree.set_viewport_insets(insets, h as f32);
            tree.sync_text_input_host(ime_host);
        });
        true
    }

    /// Drops the GPU/SW surface renderer cleanly while preserving `ViewTree`, `Signal`s, and IME state.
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
        let (h, insets) = (self.logical_height as f32, self.insets);
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            tree.set_viewport_insets(insets, h);
            tree.sync_text_input_host(ime_host);
            tree.is_paint_dirty()
        })
    }

    /// Routes an Android `MotionEvent` into [`ViewTree::dispatch_touch`] in logical pixels.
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
        let lx = x_px / s;
        let ly = y_px / s;
        let dt = if dt_seconds.is_finite() {
            dt_seconds.max(0.0)
        } else {
            0.0
        };
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            let handled = tree.dispatch_touch(clock, pointer_id, phase, (lx, ly), dt);
            tree.sync_text_input_host(ime_host);
            handled
        })
    }

    /// Advances async tasks, animations, layout, and rendering for one frame.
    pub fn step_frame(&mut self, dt_seconds: f32) -> bool {
        let (w, h) = (self.logical_width, self.logical_height);
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        let renderer = &mut self.renderer;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            let _ = poll_async_tasks();
            let dt = if dt_seconds.is_finite() {
                dt_seconds.clamp(0.0001, 0.05)
            } else {
                1.0 / 60.0
            };
            if clock.has_active_animations() {
                let _ = clock.tick(dt);
            }
            tree.flush_pending_restyle_if_dirty();
            if tree.has_active_transitions() {
                let _ = tree.tick_transitions(dt);
            }
            let (scene, _) = tree.build_paint_scene(w, h);
            if let Some(r) = renderer.as_mut() {
                let _ = r.render_scene(&scene);
            }
            tree.sync_text_input_host(ime_host);
            true
        })
    }

    /// Polls async work and reports whether another frame needs scheduling.
    pub fn poll_needs_frame(&mut self) -> bool {
        let tree = &self.tree;
        let clock = &self.clock;
        self.reactive_session.enter(|| {
            let _ = poll_async_tasks();
            tree.is_paint_dirty()
                || tree.has_pending_restyle()
                || clock.has_active_animations()
                || tree.has_active_transitions()
        })
    }

    /// Synchronizes `ime_host` and returns `true` when Android's soft keyboard should be active.
    pub fn should_show_keyboard(&mut self) -> bool {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            tree.sync_text_input_host(ime_host);
            ime_host.keyboard_visible
        })
    }

    /// Synchronizes `ime_host` and returns the Android `INPUT_KIND_*` integer code.
    pub fn input_kind_code(&mut self) -> i32 {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            tree.sync_text_input_host(ime_host);
            input_kind_to_android_code(ime_host.input_kind)
        })
    }

    /// Synchronizes `ime_host` and returns the stable focused node identity (`0` when unfocused).
    pub fn focused_node_key(&mut self) -> i64 {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            tree.sync_text_input_host(ime_host);
            ime_host.focused_node_key.unwrap_or(0) as i64
        })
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
    pub fn set_system_color_scheme(&mut self, scheme: krui_style::ColorScheme) -> bool {
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            tree.set_system_color_scheme(scheme);
            tree.flush_pending_restyle_if_dirty();
            tree.is_paint_dirty()
        })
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
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            tree.set_scale_factor(scale);
        });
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

#[inline]
pub(crate) fn unpremultiply_channel(c: u8, a: u8) -> u8 {
    let a32 = u32::from(a);
    ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8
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
                let ur = u32::from(unpremultiply_channel(r, alpha));
                let ug = u32::from(unpremultiply_channel(g, alpha));
                let ub = u32::from(unpremultiply_channel(b, alpha));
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
