//! GPU/WASM-friendly batch drawing types and methods for [`super::CanvasContext2D`].

use super::{CanvasCommand, CanvasContext2D, CanvasGradient, CanvasGradientStop};
use krui_style::Color;

/// Single filled axis-aligned rectangle inside [`CanvasCommand::FillRectsBatch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchRect {
    /// Top-left X in logical pixels.
    pub x: f32,
    /// Top-left Y in logical pixels.
    pub y: f32,
    /// Width in logical pixels.
    pub w: f32,
    /// Height in logical pixels.
    pub h: f32,
    /// Fill RGBA color.
    pub color: Color,
}

/// Single stroked segment inside [`CanvasCommand::StrokeSegmentsBatch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchSegment {
    /// Start X in logical pixels.
    pub x1: f32,
    /// Start Y in logical pixels.
    pub y1: f32,
    /// End X in logical pixels.
    pub x2: f32,
    /// End Y in logical pixels.
    pub y2: f32,
    /// Stroke RGBA color.
    pub color: Color,
}

/// Vector point-marker shape rendered by [`CanvasCommand::DrawMarkersBatch`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CanvasMarkerShape {
    /// Filled / outlined circle.
    #[default]
    Circle,
    /// Axis-aligned square.
    Square,
    /// 45-degree diamond.
    Diamond,
    /// Upward-pointing triangle.
    TriangleUp,
    /// Downward-pointing triangle.
    TriangleDown,
    /// Diagonal X cross.
    Cross,
    /// Axis-aligned + plus.
    Plus,
    /// Hollow circular ring (filled center clear, thick stroke ring).
    Ring,
}

/// Single point marker instance inside [`CanvasCommand::DrawMarkersBatch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchMarker {
    /// Center X in logical pixels.
    pub x: f32,
    /// Center Y in logical pixels.
    pub y: f32,
    /// Half-size radius in logical pixels.
    pub radius: f32,
    /// Interior fill RGBA color (`alpha == 0` skips fill).
    pub fill: Color,
    /// Outline stroke RGBA color (`alpha == 0` or `stroke_width <= 0` skips stroke).
    pub stroke: Color,
    /// Outline stroke thickness in logical pixels.
    pub stroke_width: f32,
}

/// Stroke paint style for [`CanvasCommand::StrokePolyline`].
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasStrokePaint {
    /// Uniform solid RGBA color.
    Solid(Color),
    /// Linear or radial gradient evaluated along the polyline stroke (e.g., threshold crossing).
    Gradient(CanvasGradient),
}

/// Scales `color.a` by `alpha` (`0.0..=1.0`).
pub fn apply_color_alpha(color: Color, alpha: f32) -> Color {
    let clamped = alpha.clamp(0.0, 1.0);
    if (clamped - 1.0).abs() <= 1e-5 {
        return color;
    }
    let a = ((color.a as f32) * clamped).round().clamp(0.0, 255.0) as u8;
    Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a,
    }
}

fn scale_gradient_alpha(grad: CanvasGradient, alpha: f32) -> CanvasGradient {
    if (alpha - 1.0).abs() <= 1e-5 {
        return grad;
    }
    let scale_stops = |stops: Vec<CanvasGradientStop>| -> Vec<CanvasGradientStop> {
        stops
            .into_iter()
            .map(|s| CanvasGradientStop {
                offset: s.offset,
                color: apply_color_alpha(s.color, alpha),
            })
            .collect()
    };
    match grad {
        CanvasGradient::Linear {
            x0,
            y0,
            x1,
            y1,
            stops,
        } => CanvasGradient::Linear {
            x0,
            y0,
            x1,
            y1,
            stops: scale_stops(stops),
        },
        CanvasGradient::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
            stops,
        } => CanvasGradient::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
            stops: scale_stops(stops),
        },
    }
}

impl CanvasContext2D {
    /// Appends a single batched command filling many axis-aligned rectangles.
    pub fn fill_rects_batch(&mut self, mut rects: Vec<BatchRect>) {
        if rects.is_empty() {
            return;
        }
        self.sync_transform();
        let alpha = self.state.global_alpha;
        if (alpha - 1.0).abs() > 1e-5 {
            for r in &mut rects {
                r.color = apply_color_alpha(r.color, alpha);
            }
        }
        self.commands.push(CanvasCommand::FillRectsBatch { rects });
    }

    /// Appends a single batched command stroking many independent line segments.
    pub fn stroke_segments_batch(&mut self, mut segments: Vec<BatchSegment>, line_width: f32) {
        if segments.is_empty() || line_width <= 0.0 || !line_width.is_finite() {
            return;
        }
        self.sync_transform();
        let alpha = self.state.global_alpha;
        if (alpha - 1.0).abs() > 1e-5 {
            for s in &mut segments {
                s.color = apply_color_alpha(s.color, alpha);
            }
        }
        self.commands.push(CanvasCommand::StrokeSegmentsBatch {
            segments,
            line_width: line_width.max(0.05),
            line_cap: self.state.line_cap,
        });
    }

    /// Appends a single batched command stroking a contiguous polyline with solid or gradient paint.
    pub fn stroke_polyline(
        &mut self,
        points: Vec<[f32; 2]>,
        line_width: f32,
        paint: CanvasStrokePaint,
    ) {
        if points.len() < 2 || line_width <= 0.0 || !line_width.is_finite() {
            return;
        }
        self.sync_transform();
        let alpha = self.state.global_alpha;
        let scaled_paint = match paint {
            CanvasStrokePaint::Solid(c) => CanvasStrokePaint::Solid(apply_color_alpha(c, alpha)),
            CanvasStrokePaint::Gradient(g) => {
                CanvasStrokePaint::Gradient(scale_gradient_alpha(g, alpha))
            }
        };
        self.commands.push(CanvasCommand::StrokePolyline {
            points,
            line_width: line_width.max(0.05),
            line_cap: self.state.line_cap,
            line_join: self.state.line_join,
            paint: scaled_paint,
            dash: self.state.line_dash.clone(),
            dash_offset: self.state.line_dash_offset,
        });
    }

    /// Appends a single batched command drawing homogeneous point markers.
    pub fn draw_markers_batch(&mut self, shape: CanvasMarkerShape, mut markers: Vec<BatchMarker>) {
        if markers.is_empty() {
            return;
        }
        self.sync_transform();
        let alpha = self.state.global_alpha;
        if (alpha - 1.0).abs() > 1e-5 {
            for m in &mut markers {
                m.fill = apply_color_alpha(m.fill, alpha);
                m.stroke = apply_color_alpha(m.stroke, alpha);
            }
        }
        self.commands
            .push(CanvasCommand::DrawMarkersBatch { shape, markers });
    }
}
