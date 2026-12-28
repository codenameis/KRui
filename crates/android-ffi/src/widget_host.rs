//! Headless offscreen mobile home-screen widget snapshot & action host over [`WidgetSnapshotApp`].

use krui_host_api::WidgetSnapshotApp;
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{GpuResourceLimits, PaintScene};
use krui_style::{Color, ColorScheme};
use krui_ui_types::{WidgetHotspot, WidgetRenderConfig, WidgetSnapshot};

/// Default widget increment action ID emitted by the reference counter widget.
pub const WIDGET_ACTION_INCREMENT: u32 = 1;
/// Default widget reset action ID emitted by the reference counter widget.
pub const WIDGET_ACTION_RESET: u32 = 2;

struct EmptyWidgetApp {
    scene: PaintScene,
}

impl EmptyWidgetApp {
    fn new(config: WidgetRenderConfig) -> Self {
        let (lw, lh) = config.logical_size();
        Self {
            scene: PaintScene::new(lw, lh, Color::TRANSPARENT),
        }
    }
}

impl WidgetSnapshotApp for EmptyWidgetApp {
    fn resize(&mut self, config: WidgetRenderConfig) {
        let (lw, lh) = config.logical_size();
        self.scene = PaintScene::new(lw, lh, Color::TRANSPARENT);
    }

    fn render_scene(&mut self) -> (&PaintScene, Vec<WidgetHotspot>) {
        (&self.scene, Vec::new())
    }

    fn dispatch_action(&mut self, _action_id: u32) -> bool {
        false
    }
}

/// Offscreen software-rendered host for a mobile home-screen widget wrapping [`WidgetSnapshotApp`].
pub struct AndroidWidgetHost {
    app: Box<dyn WidgetSnapshotApp>,
    renderer: TinySkiaRenderer,
    config: WidgetRenderConfig,
    last_snapshot: Option<WidgetSnapshot>,
    revision: u64,
    argb_scratch: Vec<i32>,
    hotspot_scratch: Vec<i32>,
}

impl AndroidWidgetHost {
    /// Creates an [`AndroidWidgetHost`] using the registered [`crate::AndroidWidgetFactory`]
    /// (or an empty fallback when no factory is registered).
    pub fn new(width_px: u32, height_px: u32, scale_factor: f32, dark_mode: bool) -> Self {
        let config = WidgetRenderConfig::from_physical_px(
            width_px,
            height_px,
            scale_factor,
            scheme_from_dark_flag(dark_mode),
        );
        let app = crate::factories::build_default_widget(config)
            .unwrap_or_else(|| Box::new(EmptyWidgetApp::new(config)));
        Self::from_config(app, config)
    }

    /// Creates an [`AndroidWidgetHost`] wrapping an explicit [`WidgetSnapshotApp`].
    pub fn with_app(
        app: Box<dyn WidgetSnapshotApp>,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        dark_mode: bool,
    ) -> Self {
        let config = WidgetRenderConfig::from_physical_px(
            width_px,
            height_px,
            scale_factor,
            scheme_from_dark_flag(dark_mode),
        );
        Self::from_config(app, config)
    }

    fn from_config(mut app: Box<dyn WidgetSnapshotApp>, config: WidgetRenderConfig) -> Self {
        let (lw, lh) = config.logical_size();
        app.resize(config);
        let renderer = TinySkiaRenderer::new(lw, lh, GpuResourceLimits::default());
        Self {
            app,
            renderer,
            config,
            last_snapshot: None,
            revision: 0,
            argb_scratch: Vec::new(),
            hotspot_scratch: Vec::new(),
        }
    }

    /// Resizes the widget surface and updates OS light/dark theme scheme via pure-CSS `@media`.
    pub fn resize(
        &mut self,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        dark_mode: bool,
    ) -> bool {
        let scheme = scheme_from_dark_flag(dark_mode);
        self.config =
            WidgetRenderConfig::from_physical_px(width_px, height_px, scale_factor, scheme);
        self.app.resize(self.config);
        true
    }

    /// Renders a fresh offscreen [`WidgetSnapshot`] from the hosted [`WidgetSnapshotApp`].
    pub fn render_snapshot(&mut self) -> Option<&WidgetSnapshot> {
        let (lw, lh) = self.config.logical_size();
        let scale = self.config.sanitized_scale();
        let (scene, hotspots) = self.app.render_scene();
        let _ = self.renderer.render_scene(scene);
        let (pw, ph) = self.renderer.framebuffer_dimensions()?;
        let rgba = self.renderer.framebuffer_rgba()?;
        let expected_bytes = (pw as usize).checked_mul(ph as usize)?.checked_mul(4)?;
        if rgba.len() < expected_bytes {
            return None;
        }
        let mut straight_rgba = Vec::with_capacity(expected_bytes);
        for &[r, g, b, a] in rgba[..expected_bytes].as_chunks::<4>().0 {
            if a == 255 || a == 0 {
                straight_rgba.extend_from_slice(&[r, g, b, a]);
            } else {
                straight_rgba.extend_from_slice(&[
                    crate::factories::unpremultiply_channel(r, a),
                    crate::factories::unpremultiply_channel(g, a),
                    crate::factories::unpremultiply_channel(b, a),
                    a,
                ]);
            }
        }
        self.revision = self.revision.saturating_add(1);
        self.last_snapshot = Some(WidgetSnapshot {
            width_px: pw,
            height_px: ph,
            logical_width: lw,
            logical_height: lh,
            scale_factor: scale,
            revision: self.revision,
            rgba8: straight_rgba,
            hotspots,
        });
        self.last_snapshot.as_ref()
    }

    /// Dispatches a home-screen tap `action_id` and re-renders the widget snapshot if handled.
    pub fn dispatch_action(&mut self, action_id: u32) -> bool {
        if self.app.dispatch_action(action_id) {
            return self.render_snapshot().is_some();
        }
        false
    }

    /// Returns the monotonic snapshot revision number (`0` before the first render).
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the latest rendered snapshot if available.
    pub const fn last_snapshot(&self) -> Option<&WidgetSnapshot> {
        self.last_snapshot.as_ref()
    }

    /// Returns packed physical snapshot size `(width_px << 32) | height_px`, or `0` before render.
    pub fn packed_snapshot_size(&self) -> i64 {
        let Some(snap) = &self.last_snapshot else {
            return 0;
        };
        ((i64::from(snap.width_px)) << 32) | i64::from(snap.height_px)
    }

    /// Returns the number of clickable [`WidgetHotspot`] targets in the latest snapshot.
    pub fn hotspot_count(&self) -> usize {
        self.last_snapshot.as_ref().map_or(0, |s| s.hotspots.len())
    }

    /// Converts the latest snapshot pixels into `ARGB_8888` `i32` values inside `out`.
    pub fn copy_snapshot_argb_into(
        &mut self,
        out: &mut Vec<i32>,
        max_len: usize,
    ) -> Option<(u32, u32)> {
        let snap = self.last_snapshot.as_ref()?;
        let px_len = (snap.width_px as usize).checked_mul(snap.height_px as usize)?;
        if px_len > max_len {
            return None;
        }
        snap.to_argb8888(out);
        Some((snap.width_px, snap.height_px))
    }

    /// Packs hotspot tuples `[action_id, x_px, y_px, w_px, h_px, ...]` into `out`.
    pub fn copy_packed_hotspots_into(
        &mut self,
        out: &mut Vec<i32>,
        max_len: usize,
    ) -> Option<usize> {
        let snap = self.last_snapshot.as_ref()?;
        let needed = snap.hotspots.len().checked_mul(5)?;
        if needed > max_len {
            return None;
        }
        out.clear();
        out.reserve(needed);
        for spot in &snap.hotspots {
            out.extend_from_slice(&spot.to_physical_i32_tuple(snap.scale_factor));
        }
        Some(needed)
    }

    /// Converts the latest snapshot pixels into `ARGB_8888` `i32` values and invokes `f`.
    pub fn with_snapshot_argb<R>(&mut self, f: impl FnOnce(u32, u32, &[i32]) -> R) -> Option<R> {
        let snap = self.last_snapshot.as_ref()?;
        snap.to_argb8888(&mut self.argb_scratch);
        Some(f(snap.width_px, snap.height_px, &self.argb_scratch))
    }

    /// Packs hotspot tuples `[action_id, x_px, y_px, w_px, h_px, ...]` into `i32`s and invokes `f`.
    pub fn with_packed_hotspots<R>(&mut self, f: impl FnOnce(&[i32]) -> R) -> Option<R> {
        let snap = self.last_snapshot.as_ref()?;
        self.hotspot_scratch.clear();
        self.hotspot_scratch.reserve(snap.hotspots.len() * 5);
        for spot in &snap.hotspots {
            self.hotspot_scratch
                .extend_from_slice(&spot.to_physical_i32_tuple(snap.scale_factor));
        }
        Some(f(&self.hotspot_scratch))
    }
}

const fn scheme_from_dark_flag(dark_mode: bool) -> ColorScheme {
    if dark_mode {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}
