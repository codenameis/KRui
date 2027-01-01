//! Artboard presets, HiDPI render scale clamping, and non-destructive diagnostic banner state.

use crate::panel_wire::PreviewDiagnostic;

pub const MIN_ARTBOARD_WIDTH: u32 = 240;
pub const MAX_ARTBOARD_WIDTH: u32 = 3840;
pub const MIN_ARTBOARD_HEIGHT: u32 = 200;
pub const MAX_ARTBOARD_HEIGHT: u32 = 2160;
pub const MIN_STUDIO_RENDER_SCALE: f32 = 1.0;
pub const MAX_STUDIO_RENDER_SCALE: f32 = 3.0;
pub const MAX_STUDIO_PHYSICAL_DIM: u32 = 3840;
pub const MAX_STUDIO_PHYSICAL_PIXELS: u64 = 3840 * 2160;

/// Clamps `requested` raster scale to `[1.0, 3.0]` and within physical pixel edge/area budgets.
#[must_use]
pub fn clamp_studio_render_scale(requested: f32, width: u32, height: u32) -> f32 {
    if !requested.is_finite() || requested <= 0.0 {
        return MIN_STUDIO_RENDER_SCALE;
    }
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));
    let max_by_dim =
        (f64::from(MAX_STUDIO_PHYSICAL_DIM) / w).min(f64::from(MAX_STUDIO_PHYSICAL_DIM) / h);
    let max_by_area = (MAX_STUDIO_PHYSICAL_PIXELS as f64 / (w * h)).sqrt();
    let cap = (f64::from(MAX_STUDIO_RENDER_SCALE)
        .min(max_by_dim)
        .min(max_by_area)
        * 100.0)
        .floor()
        / 100.0;
    let safe_cap = if cap.is_finite() && cap >= f64::from(MIN_STUDIO_RENDER_SCALE) {
        cap as f32
    } else {
        MIN_STUDIO_RENDER_SCALE
    };
    let quantized = ((f64::from(requested) * 100.0).round() / 100.0) as f32;
    if !quantized.is_finite() || quantized < MIN_STUDIO_RENDER_SCALE {
        MIN_STUDIO_RENDER_SCALE
    } else {
        quantized.min(safe_cap)
    }
}

/// Named artboard resolution presets mirroring the VS Code preview toolbar dropdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArtboardPreset {
    Hmi800x480,
    Hmi1024x600,
    #[default]
    Desktop1280x800,
    Desktop1920x1080,
    Custom {
        width: u32,
        height: u32,
    },
}

impl ArtboardPreset {
    #[must_use]
    pub fn parse(slug: &str) -> Option<Self> {
        let lower = slug.trim().to_ascii_lowercase();
        match lower.as_str() {
            "hmi-800x480" => Some(Self::Hmi800x480),
            "hmi-1024x600" => Some(Self::Hmi1024x600),
            "desktop-1280x800" | "desktop" => Some(Self::Desktop1280x800),
            "desktop-1920x1080" | "full-hd" => Some(Self::Desktop1920x1080),
            _ => {
                let dims = lower.strip_prefix("custom-").unwrap_or(&lower);
                let (ws, hs) = dims.split_once('x')?;
                let w = ws.parse::<u32>().ok()?;
                let h = hs.parse::<u32>().ok()?;
                Some(Self::Custom {
                    width: w.clamp(MIN_ARTBOARD_WIDTH, MAX_ARTBOARD_WIDTH),
                    height: h.clamp(MIN_ARTBOARD_HEIGHT, MAX_ARTBOARD_HEIGHT),
                })
            }
        }
    }

    #[must_use]
    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Hmi800x480 => (800, 480),
            Self::Hmi1024x600 => (1024, 600),
            Self::Desktop1280x800 => (1280, 800),
            Self::Desktop1920x1080 => (1920, 1080),
            Self::Custom { width, height } => (width, height),
        }
    }

    #[must_use]
    pub fn slug(self) -> String {
        match self {
            Self::Hmi800x480 => "hmi-800x480".to_string(),
            Self::Hmi1024x600 => "hmi-1024x600".to_string(),
            Self::Desktop1280x800 => "desktop-1280x800".to_string(),
            Self::Desktop1920x1080 => "desktop-1920x1080".to_string(),
            Self::Custom { width, height } => format!("custom-{width}x{height}"),
        }
    }
}

/// Active logical artboard dimensions and HiDPI physical scale factor.
#[derive(Clone, Debug, PartialEq)]
pub struct ArtboardViewport {
    pub preset: ArtboardPreset,
    pub render_scale: f32,
}

impl Default for ArtboardViewport {
    fn default() -> Self {
        Self {
            preset: ArtboardPreset::Desktop1280x800,
            render_scale: MIN_STUDIO_RENDER_SCALE,
        }
    }
}

impl ArtboardViewport {
    #[must_use]
    pub fn new(preset: ArtboardPreset) -> Self {
        Self {
            preset,
            render_scale: MIN_STUDIO_RENDER_SCALE,
        }
    }

    #[must_use]
    pub const fn logical_size(&self) -> (u32, u32) {
        self.preset.dimensions()
    }

    #[must_use]
    pub fn physical_size(&self) -> (u32, u32) {
        let (lw, lh) = self.logical_size();
        let scale = clamp_studio_render_scale(self.render_scale, lw, lh);
        let pw = (lw as f32 * scale)
            .round()
            .clamp(1.0, MAX_STUDIO_PHYSICAL_DIM as f32) as u32;
        let ph = (lh as f32 * scale)
            .round()
            .clamp(1.0, MAX_STUDIO_PHYSICAL_DIM as f32) as u32;
        (pw, ph)
    }

    pub fn set_preset(&mut self, preset: ArtboardPreset) {
        self.preset = preset;
        let (w, h) = self.logical_size();
        self.render_scale = clamp_studio_render_scale(self.render_scale, w, h);
    }

    pub fn set_custom_size(&mut self, width: u32, height: u32) {
        self.set_preset(ArtboardPreset::Custom {
            width: width.clamp(MIN_ARTBOARD_WIDTH, MAX_ARTBOARD_WIDTH),
            height: height.clamp(MIN_ARTBOARD_HEIGHT, MAX_ARTBOARD_HEIGHT),
        });
    }

    pub fn set_render_scale(&mut self, requested: f32) -> bool {
        let (w, h) = self.logical_size();
        let next = clamp_studio_render_scale(requested, w, h);
        if (next - self.render_scale).abs() <= 1e-4 {
            return false;
        }
        self.render_scale = next;
        true
    }
}

/// Latest non-destructive parse/load diagnostic displayed above the last good frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticBannerState {
    pub active: Option<PreviewDiagnostic>,
}

impl DiagnosticBannerState {
    pub fn clear(&mut self) {
        self.active = None;
    }

    pub fn set(&mut self, diag: PreviewDiagnostic) {
        self.active = Some(diag);
    }
}
