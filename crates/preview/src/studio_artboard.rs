//! Artboard presets, zoom/pan transforms, drag-resize handles, and non-destructive diagnostic banner state
//! for the pure KRui visual preview studio.

use krui_compiler::CompileError;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Minimum allowed artboard width in logical pixels.
pub const MIN_ARTBOARD_WIDTH: u32 = 240;
/// Maximum allowed artboard width in logical pixels.
pub const MAX_ARTBOARD_WIDTH: u32 = 3840;
/// Minimum allowed artboard height in logical pixels.
pub const MIN_ARTBOARD_HEIGHT: u32 = 200;
/// Maximum allowed artboard height in logical pixels.
pub const MAX_ARTBOARD_HEIGHT: u32 = 2160;
/// Minimum allowed artboard canvas zoom factor.
pub const MIN_ARTBOARD_ZOOM: f32 = 0.25;
/// Maximum allowed artboard canvas zoom factor.
pub const MAX_ARTBOARD_ZOOM: f32 = 4.0;
/// Default artboard canvas zoom factor (`100%`).
pub const DEFAULT_ARTBOARD_ZOOM: f32 = 1.0;
/// Minimum allowed Hi-Res physical rasterization scale factor.
pub const MIN_STUDIO_RENDER_SCALE: f32 = 1.0;
/// Maximum allowed Hi-Res physical rasterization scale factor.
pub const MAX_STUDIO_RENDER_SCALE: f32 = 3.0;
/// Default Hi-Res physical rasterization scale factor (`1x`).
pub const DEFAULT_STUDIO_RENDER_SCALE: f32 = 1.0;
/// Maximum allowed physical framebuffer edge (pixels) under the 4096 GPU viewport limit.
pub const MAX_STUDIO_PHYSICAL_DIM: u32 = 3840;
/// Maximum allowed physical framebuffer area (pixels) within the 32 MiB frame packet budget.
pub const MAX_STUDIO_PHYSICAL_PIXELS: u64 = 3840 * 2160;
const RENDER_SCALE_EPSILON: f32 = 1e-4;
const RENDER_SCALE_QUANTUM: f64 = 100.0;

const fn default_render_scale() -> f32 {
    DEFAULT_STUDIO_RENDER_SCALE
}

/// Clamps `requested` raster scale to `[1.0, 3.0]` and within physical pixel edge/area budgets.
#[must_use]
pub fn clamp_studio_render_scale(requested: f32, width: u32, height: u32) -> f32 {
    if !requested.is_finite() || requested <= 0.0 {
        return MIN_STUDIO_RENDER_SCALE;
    }
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));
    let max_by_w = f64::from(MAX_STUDIO_PHYSICAL_DIM) / w;
    let max_by_h = f64::from(MAX_STUDIO_PHYSICAL_DIM) / h;
    let max_by_area = (MAX_STUDIO_PHYSICAL_PIXELS as f64 / (w * h)).sqrt();
    let raw_cap = f64::from(MAX_STUDIO_RENDER_SCALE)
        .min(max_by_w)
        .min(max_by_h)
        .min(max_by_area);
    let safe_cap = ((raw_cap * RENDER_SCALE_QUANTUM).floor() / RENDER_SCALE_QUANTUM)
        .max(f64::from(MIN_STUDIO_RENDER_SCALE));
    requested.clamp(MIN_STUDIO_RENDER_SCALE, safe_cap as f32)
}

/// Interactive artboard resolution preset (`HMI` and `Desktop` form factors plus `Custom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtboardPreset {
    /// Embedded HMI touch target (`800x480`).
    Hmi800x480,
    /// Embedded HMI widescreen target (`1024x600`).
    Hmi1024x600,
    /// Compact desktop / laptop studio target (`1280x800`).
    #[default]
    Desktop1280x800,
    /// Full-HD desktop target (`1920x1080`).
    Desktop1920x1080,
    /// Freeform user-dragged or custom `WxH` dimensions.
    Custom { width: u32, height: u32 },
}

impl ArtboardPreset {
    /// Standard preset choices shown in UI dropdowns and CLI help.
    pub const STANDARD_PRESETS: [Self; 4] = [
        Self::Hmi800x480,
        Self::Hmi1024x600,
        Self::Desktop1280x800,
        Self::Desktop1920x1080,
    ];

    /// Parses a CLI `--preset` or UI slug (`hmi-800x480`, `desktop-1280x800`, or `WxH`).
    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "hmi-800x480" | "800x480" | "hmi800x480" => Some(Self::Hmi800x480),
            "hmi-1024x600" | "1024x600" | "hmi1024x600" => Some(Self::Hmi1024x600),
            "desktop-1280x800" | "1280x800" | "desktop1280x800" | "desktop" => {
                Some(Self::Desktop1280x800)
            }
            "desktop-1920x1080" | "1920x1080" | "desktop1920x1080" | "fhd" => {
                Some(Self::Desktop1920x1080)
            }
            _ => parse_custom_dimensions(&norm),
        }
    }

    /// Returns clamped `(width, height)` in logical pixels for this preset.
    #[must_use]
    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Hmi800x480 => (800, 480),
            Self::Hmi1024x600 => (1024, 600),
            Self::Desktop1280x800 => (1280, 800),
            Self::Desktop1920x1080 => (1920, 1080),
            Self::Custom { width, height } => (clamp_width(width), clamp_height(height)),
        }
    }

    /// Returns a canonical CLI/wire slug (`hmi-800x480`, `custom-900x600`, etc.).
    #[must_use]
    pub fn slug(self) -> String {
        match self {
            Self::Hmi800x480 => "hmi-800x480".to_string(),
            Self::Hmi1024x600 => "hmi-1024x600".to_string(),
            Self::Desktop1280x800 => "desktop-1280x800".to_string(),
            Self::Desktop1920x1080 => "desktop-1920x1080".to_string(),
            Self::Custom { width, height } => {
                format!("custom-{}x{}", clamp_width(width), clamp_height(height))
            }
        }
    }
}

/// Interactive resize handle around the studio artboard frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResizeHandleKind {
    /// Drag right border horizontally.
    Right,
    /// Drag bottom border vertically.
    Bottom,
    /// Drag bottom-right corner on both axes.
    Corner,
}

/// Viewport state for the interactive preview studio artboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtboardViewport {
    /// Selected resolution preset or `Custom`.
    pub preset: ArtboardPreset,
    /// Active artboard logical width in CSS pixels.
    pub width: u32,
    /// Active artboard logical height in CSS pixels.
    pub height: u32,
    /// Current viewport zoom scale factor (`0.25..=4.0`).
    pub zoom: f32,
    /// Horizontal pan offset in outer canvas pixels.
    pub pan_x: f32,
    /// Vertical pan offset in outer canvas pixels.
    pub pan_y: f32,
    /// Hi-Res physical rasterization scale factor (`1.0..=3.0`, bounded by physical pixel budget).
    #[serde(default = "default_render_scale")]
    pub render_scale: f32,
    /// Optional `<component name="...">` currently isolated on the artboard.
    pub isolated_component: Option<String>,
    #[serde(skip)]
    active_resize: Option<ResizeHandleKind>,
}

impl Default for ArtboardViewport {
    fn default() -> Self {
        Self::new(ArtboardPreset::default())
    }
}

impl ArtboardViewport {
    /// Creates an `ArtboardViewport` initialized to `preset` at `100%` zoom and `(0, 0)` pan.
    #[must_use]
    pub const fn new(preset: ArtboardPreset) -> Self {
        let (width, height) = preset.dimensions();
        Self {
            preset,
            width,
            height,
            zoom: DEFAULT_ARTBOARD_ZOOM,
            pan_x: 0.0,
            pan_y: 0.0,
            render_scale: DEFAULT_STUDIO_RENDER_SCALE,
            isolated_component: None,
            active_resize: None,
        }
    }

    /// Switches to `preset` and updates target logical `(width, height)`.
    pub fn set_preset(&mut self, preset: ArtboardPreset) {
        let (width, height) = preset.dimensions();
        self.preset = preset;
        self.width = width;
        self.height = height;
        self.render_scale = clamp_studio_render_scale(self.render_scale, self.width, self.height);
    }

    /// Sets custom clamped dimensions and marks `preset` as `ArtboardPreset::Custom`.
    pub fn set_custom_size(&mut self, width: u32, height: u32) {
        let cw = clamp_width(width);
        let ch = clamp_height(height);
        self.width = cw;
        self.height = ch;
        self.preset = ArtboardPreset::Custom {
            width: cw,
            height: ch,
        };
        self.render_scale = clamp_studio_render_scale(self.render_scale, self.width, self.height);
    }

    /// Updates Hi-Res physical rasterization scale factor, returning `true` when changed.
    pub fn set_render_scale(&mut self, scale: f32) -> bool {
        if !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let next = clamp_studio_render_scale(scale, self.width, self.height);
        if (next - self.render_scale).abs() <= RENDER_SCALE_EPSILON {
            return false;
        }
        self.render_scale = next;
        true
    }

    /// Begins dragging a resize handle (`Right`, `Bottom`, or `Corner`).
    pub fn begin_resize(&mut self, handle: ResizeHandleKind) {
        self.active_resize = Some(handle);
    }

    /// Applies an incremental drag delta in outer canvas coordinates to the active handle.
    pub fn drag_resize_by(&mut self, delta_x: f32, delta_y: f32) -> bool {
        let Some(handle) = self.active_resize else {
            return false;
        };
        self.drag_resize_handle(handle, delta_x, delta_y)
    }

    /// Applies an incremental drag delta to a specific `handle` (`Right`, `Bottom`, or `Corner`).
    pub fn drag_resize_handle(&mut self, handle: ResizeHandleKind, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let inv_zoom = 1.0 / self.zoom.max(MIN_ARTBOARD_ZOOM);
        let next_w = match handle {
            ResizeHandleKind::Right | ResizeHandleKind::Corner => {
                let raw = (self.width as f32 + dx * inv_zoom).round();
                if raw.is_finite() {
                    clamp_width(raw.max(0.0) as u32)
                } else {
                    self.width
                }
            }
            ResizeHandleKind::Bottom => self.width,
        };
        let next_h = match handle {
            ResizeHandleKind::Bottom | ResizeHandleKind::Corner => {
                let raw = (self.height as f32 + dy * inv_zoom).round();
                if raw.is_finite() {
                    clamp_height(raw.max(0.0) as u32)
                } else {
                    self.height
                }
            }
            ResizeHandleKind::Right => self.height,
        };
        let changed = next_w != self.width || next_h != self.height;
        self.set_custom_size(next_w, next_h);
        changed
    }

    /// Ends the current handle drag interaction.
    pub fn end_resize(&mut self) {
        self.active_resize = None;
    }

    /// Sets zoom scale factor if finite and positive, clamping to `[0.25, 4.0]`.
    pub fn set_zoom(&mut self, zoom: f32) -> bool {
        if !zoom.is_finite() || zoom <= 0.0 {
            return false;
        }
        self.zoom = zoom.clamp(MIN_ARTBOARD_ZOOM, MAX_ARTBOARD_ZOOM);
        true
    }

    /// Multiplies current zoom by `factor` if finite and positive.
    pub fn zoom_by(&mut self, factor: f32) -> bool {
        if !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        self.set_zoom(self.zoom * factor)
    }

    /// Pans the artboard canvas offset by finite `(dx, dy)`.
    pub fn pan_by(&mut self, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        self.pan_x += dx;
        self.pan_y += dy;
        true
    }

    /// Resets zoom back to `1.0`, pan back to `(0.0, 0.0)`, and render scale to `1.0`.
    pub fn reset_view(&mut self) {
        self.zoom = DEFAULT_ARTBOARD_ZOOM;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.render_scale = DEFAULT_STUDIO_RENDER_SCALE;
    }

    /// Sets or clears single-component isolation name.
    pub fn set_isolated_component(&mut self, component: Option<String>) {
        self.isolated_component = component.filter(|s| !s.trim().is_empty());
    }

    /// Converts outer canvas coordinates into artboard `ViewTree` coordinates, rejecting non-finite
    /// or out-of-bounds points.
    #[must_use]
    pub fn canvas_to_artboard(&self, cx: f32, cy: f32) -> Option<(f32, f32)> {
        if !cx.is_finite() || !cy.is_finite() || self.zoom <= 0.0 || !self.zoom.is_finite() {
            return None;
        }
        let ax = (cx - self.pan_x) / self.zoom;
        let ay = (cy - self.pan_y) / self.zoom;
        if !ax.is_finite()
            || !ay.is_finite()
            || ax < 0.0
            || ay < 0.0
            || ax > self.width as f32
            || ay > self.height as f32
        {
            return None;
        }
        Some((ax, ay))
    }

    /// Converts artboard `ViewTree` coordinates back into outer canvas coordinates.
    #[must_use]
    pub fn artboard_to_canvas(&self, ax: f32, ay: f32) -> Option<(f32, f32)> {
        if !ax.is_finite() || !ay.is_finite() || !self.zoom.is_finite() {
            return None;
        }
        Some((ax * self.zoom + self.pan_x, ay * self.zoom + self.pan_y))
    }
}

/// Non-destructive compile/reload diagnostic banner displayed above the preserved valid frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticBannerState {
    /// File path associated with the syntax/binding error.
    pub file: String,
    /// 1-based source line.
    pub line: u32,
    /// 1-based source column.
    pub column: u32,
    /// Human-readable compiler or CSS/registry error message.
    pub message: String,
    /// `true` while showing the last valid UI frame underneath the error banner.
    pub recovery_active: bool,
}

impl DiagnosticBannerState {
    /// Builds a [`DiagnosticBannerState`] from a `CompileError` with an optional fallback path.
    #[must_use]
    pub fn from_compile_error(err: &CompileError, fallback_file: Option<&Path>) -> Self {
        let file = err
            .file
            .as_deref()
            .or(fallback_file)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<krui>".to_string());
        Self {
            file,
            line: err.line.max(1) as u32,
            column: err.column.max(1) as u32,
            message: err.message.clone(),
            recovery_active: true,
        }
    }

    /// Formats the compact single-line header (`file:line:col — message`).
    #[must_use]
    pub fn summary_line(&self) -> String {
        let short_file = Path::new(&self.file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.file);
        format!(
            "CompileError ({short_file}:{}:{}): {}",
            self.line, self.column, self.message
        )
    }
}

const fn clamp_width(w: u32) -> u32 {
    if w < MIN_ARTBOARD_WIDTH {
        MIN_ARTBOARD_WIDTH
    } else if w > MAX_ARTBOARD_WIDTH {
        MAX_ARTBOARD_WIDTH
    } else {
        w
    }
}

const fn clamp_height(h: u32) -> u32 {
    if h < MIN_ARTBOARD_HEIGHT {
        MIN_ARTBOARD_HEIGHT
    } else if h > MAX_ARTBOARD_HEIGHT {
        MAX_ARTBOARD_HEIGHT
    } else {
        h
    }
}

fn parse_custom_dimensions(norm: &str) -> Option<ArtboardPreset> {
    let dim_part = norm.strip_prefix("custom-").unwrap_or(norm);
    let (w_str, h_str) = dim_part.split_once('x')?;
    let width: u32 = w_str.trim().parse().ok()?;
    let height: u32 = h_str.trim().parse().ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    Some(ArtboardPreset::Custom {
        width: clamp_width(width),
        height: clamp_height(height),
    })
}
