//! Batch drawing methods implemented on [`super::CanvasContext2D`].

use super::CanvasContext2D;
use super::batch::{
    BatchMarker, BatchRect, BatchSegment, CanvasMarkerShape, CanvasStrokePaint, apply_color_alpha,
    scale_gradient_alpha,
};
use super::commands::CanvasCommand;

impl CanvasContext2D {
    /// Appends a single batched command filling many axis-aligned rectangles.
    pub fn fill_rects_batch(&mut self, mut rects: Vec<BatchRect>) {
        rects.retain(|r| {
            r.x.is_finite()
                && r.y.is_finite()
                && r.w.is_finite()
                && r.h.is_finite()
                && r.w > 0.0
                && r.h > 0.0
        });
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
        if !(line_width.is_finite() && line_width > 0.0) {
            return;
        }
        segments.retain(|s| {
            s.x1.is_finite() && s.y1.is_finite() && s.x2.is_finite() && s.y2.is_finite()
        });
        if segments.is_empty() {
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
        mut points: Vec<[f32; 2]>,
        line_width: f32,
        paint: CanvasStrokePaint,
    ) {
        if !(line_width.is_finite() && line_width > 0.0) {
            return;
        }
        points.retain(|p| p[0].is_finite() && p[1].is_finite());
        if points.len() < 2 {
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
        markers.retain(|m| {
            m.x.is_finite()
                && m.y.is_finite()
                && m.radius.is_finite()
                && m.radius >= 0.0
                && m.stroke_width.is_finite()
                && m.stroke_width >= 0.0
        });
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
