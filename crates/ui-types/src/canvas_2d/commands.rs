//! Recorded 2D canvas draw command enum.

use super::batch::{BatchMarker, BatchRect, BatchSegment, CanvasMarkerShape, CanvasStrokePaint};
use super::paint::{CanvasGradient, CanvasTextAlign};
use super::primitives::{CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment};
use crate::media::image::ImageSource;
use krui_style::{Affine2, Color, LayoutRect};

/// Recorded 2D vector command executed by `wgpu`, `tiny-skia`, or browser `CanvasRenderingContext2d`.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasCommand {
    /// Filled rectangle (with optional uniform corner `radius`).
    FillRect {
        /// Top-left X.
        x: f32,
        /// Top-left Y.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
        /// Uniform corner radius.
        radius: f32,
        /// Fill color.
        color: Color,
    },
    /// Stroked rectangle outline.
    StrokeRect {
        /// Top-left X.
        x: f32,
        /// Top-left Y.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
        /// Stroke width.
        line_width: f32,
        /// Stroke color.
        color: Color,
    },
    /// Filled circle.
    FillCircle {
        /// Center X.
        cx: f32,
        /// Center Y.
        cy: f32,
        /// Circle radius.
        radius: f32,
        /// Fill color.
        color: Color,
    },
    /// Stroked line segment.
    StrokeLine {
        /// Start X.
        x1: f32,
        /// Start Y.
        y1: f32,
        /// End X.
        x2: f32,
        /// End Y.
        y2: f32,
        /// Stroke width.
        line_width: f32,
        /// Cap style.
        line_cap: CanvasLineCap,
        /// Stroke color.
        color: Color,
    },
    /// Filled arbitrary vector path.
    FillPath {
        /// Path segments.
        segments: Vec<PathSegment>,
        /// Fill parity rule.
        fill_rule: CanvasFillRule,
        /// Fill color.
        color: Color,
    },
    /// Stroked arbitrary vector path.
    StrokePath {
        /// Path segments.
        segments: Vec<PathSegment>,
        /// Stroke width.
        line_width: f32,
        /// Cap style.
        line_cap: CanvasLineCap,
        /// Join style.
        line_join: CanvasLineJoin,
        /// Stroke color.
        color: Color,
    },
    /// Updates the local 2D affine transform applied to subsequent canvas commands.
    SetTransform(Affine2),
    /// Pushes an arbitrary vector clip path intersected with any active ancestor clip.
    PushClip {
        /// Clip path segments.
        segments: Vec<PathSegment>,
        /// Fill parity rule.
        fill_rule: CanvasFillRule,
    },
    /// Pops the most recently pushed canvas clip path.
    PopClip,
    /// Fills an arbitrary vector path with a linear or radial [`CanvasGradient`].
    FillGradient {
        /// Path segments.
        segments: Vec<PathSegment>,
        /// Fill parity rule.
        fill_rule: CanvasFillRule,
        /// Gradient definition.
        gradient: CanvasGradient,
        /// Global alpha multiplier.
        alpha: f32,
    },
    /// Draws a styled text string anchored at `(x, y)`.
    DrawText {
        /// String content.
        text: String,
        /// Anchor X.
        x: f32,
        /// Anchor Y.
        y: f32,
        /// Font size in logical px.
        font_size: f32,
        /// Numeric font weight.
        font_weight: u16,
        /// Text color.
        color: Color,
        /// Horizontal anchor alignment.
        align: CanvasTextAlign,
    },
    /// Draws a decoded or external raster image into `dst_rect` with optional source pixel crop.
    DrawImage {
        /// Image source.
        source: ImageSource,
        /// Optional source pixel crop `[sx, sy, sw, sh]`.
        src_rect: Option<[f32; 4]>,
        /// Destination rectangle in logical px.
        dst_rect: LayoutRect,
        /// Global alpha multiplier.
        alpha: f32,
    },
    /// Fills a batch of solid axis-aligned rectangles in one command.
    FillRectsBatch {
        /// Rectangle list.
        rects: Vec<BatchRect>,
    },
    /// Strokes a contiguous polyline with optional dash pattern and solid or gradient paint.
    StrokePolyline {
        /// Polyline vertices `[x, y]`.
        points: Vec<[f32; 2]>,
        /// Stroke width in logical px.
        line_width: f32,
        /// Endpoint cap style.
        line_cap: CanvasLineCap,
        /// Corner join style.
        line_join: CanvasLineJoin,
        /// Solid color or gradient paint.
        paint: CanvasStrokePaint,
        /// Optional dash pattern (`[]` = solid).
        dash: Vec<f32>,
        /// Dash pattern phase offset.
        dash_offset: f32,
    },
    /// Strokes many independent straight line segments in one command.
    StrokeSegmentsBatch {
        /// Segment list.
        segments: Vec<BatchSegment>,
        /// Stroke width in logical px.
        line_width: f32,
        /// Endpoint cap style.
        line_cap: CanvasLineCap,
    },
    /// Draws a homogeneous batch of point markers in one command.
    DrawMarkersBatch {
        /// Marker geometry variant.
        shape: CanvasMarkerShape,
        /// Marker instances.
        markers: Vec<BatchMarker>,
    },
}

impl CanvasCommand {
    /// Returns `true` when this command pushes a vector clip path onto the canvas stack.
    #[must_use]
    pub const fn is_push_clip(&self) -> bool {
        matches!(self, Self::PushClip { .. })
    }

    /// Returns the local transform when this command is [`CanvasCommand::SetTransform`].
    #[must_use]
    pub const fn as_transform(&self) -> Option<Affine2> {
        if let Self::SetTransform(m) = *self {
            Some(m)
        } else {
            None
        }
    }

    /// Returns the conservative lower-bound `(vertices, indices)` required to tessellate this command.
    #[must_use]
    pub fn min_tessellation_budget(&self) -> (usize, usize) {
        match self {
            Self::FillRectsBatch { rects } => {
                (rects.len().saturating_mul(4), rects.len().saturating_mul(6))
            }
            Self::StrokeSegmentsBatch { segments, .. } => (
                segments.len().saturating_mul(4),
                segments.len().saturating_mul(6),
            ),
            Self::DrawMarkersBatch { markers, .. } => (
                markers.len().saturating_mul(3),
                markers.len().saturating_mul(3),
            ),
            Self::StrokePolyline { points, .. } if points.len() >= 2 => {
                let segs = points.len() - 1;
                (segs.saturating_mul(4), segs.saturating_mul(6))
            }
            Self::FillPath { segments, .. }
            | Self::StrokePath { segments, .. }
            | Self::FillGradient { segments, .. } => (
                segments.len().saturating_mul(2),
                segments.len().saturating_mul(3),
            ),
            Self::FillRect { .. }
            | Self::StrokeRect { .. }
            | Self::FillCircle { .. }
            | Self::StrokeLine { .. }
            | Self::SetTransform(_)
            | Self::PushClip { .. }
            | Self::PopClip
            | Self::DrawText { .. }
            | Self::DrawImage { .. }
            | Self::StrokePolyline { .. } => (0, 0),
        }
    }
}
