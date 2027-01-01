//! Gradient, dash-aware fill/stroke, text, and image drawing methods on [`super::CanvasContext2D`].

use super::CanvasContext2D;
use super::batch::{
    BatchMarker, BatchRect, BatchSegment, CanvasMarkerShape, CanvasStrokePaint, apply_color_alpha,
    scale_gradient_alpha,
};
use super::commands::CanvasCommand;
use super::paint::{
    CanvasGradient, CanvasTextAlign, circle_to_path_segments, dash_path_segments,
    rect_to_path_segments,
};
use super::primitives::{CanvasFillRule, PathSegment};
use crate::image_source::ImageSource;
use krui_style::{Color, LayoutRect};

impl CanvasContext2D {
    /// Fills the current path with `color`.
    pub fn fill_path(&mut self, color: Color) {
        if !self.current_path.is_empty() {
            self.sync_transform();
            let eff = self.effective_color(color);
            self.commands.push(CanvasCommand::FillPath {
                segments: self.current_path.clone(),
                fill_rule: self.state.fill_rule,
                color: eff,
            });
        }
    }

    /// Fills the current path using a linear or radial [`CanvasGradient`].
    pub fn fill_path_gradient(&mut self, gradient: CanvasGradient) {
        if !self.current_path.is_empty() {
            self.sync_transform();
            self.commands.push(CanvasCommand::FillGradient {
                segments: self.current_path.clone(),
                fill_rule: self.state.fill_rule,
                gradient,
                alpha: self.state.global_alpha,
            });
        }
    }

    /// Strokes the current path with `line_width` and `color`.
    pub fn stroke_path(&mut self, line_width: f32, color: Color) {
        if self.current_path.is_empty() || !(line_width.is_finite() && line_width > 0.0) {
            return;
        }
        let segments = if self.state.line_dash.is_empty() {
            self.current_path.clone()
        } else {
            dash_path_segments(
                &self.current_path,
                &self.state.line_dash,
                self.state.line_dash_offset,
            )
        };
        if !segments.is_empty() {
            self.sync_transform();
            let eff = self.effective_color(color);
            self.commands.push(CanvasCommand::StrokePath {
                segments,
                line_width: line_width.max(0.05),
                line_cap: self.state.line_cap,
                line_join: self.state.line_join,
                color: eff,
            });
        }
    }

    /// Fills a sharp rectangle at `(x, y)` of size `(w, h)`.
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.fill_round_rect(
            LayoutRect {
                x,
                y,
                width: w,
                height: h,
            },
            0.0,
            color,
        );
    }

    /// Fills a rounded rectangle `rect` with uniform corner `radius`.
    pub fn fill_round_rect(&mut self, rect: LayoutRect, radius: f32, color: Color) {
        let LayoutRect {
            x,
            y,
            width: w,
            height: h,
        } = rect;
        if ![x, y, w, h, radius].iter().all(|v| v.is_finite()) {
            return;
        }
        self.sync_transform();
        let eff = self.effective_color(color);
        self.commands.push(CanvasCommand::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color: eff,
        });
    }

    /// Fills a sharp or rounded rectangle `rect` using `gradient`.
    pub fn fill_rect_gradient(&mut self, rect: LayoutRect, radius: f32, gradient: CanvasGradient) {
        let LayoutRect {
            x,
            y,
            width: w,
            height: h,
        } = rect;
        if ![x, y, w, h, radius].iter().all(|v| v.is_finite()) {
            return;
        }
        let segments = rect_to_path_segments(x, y, w, h, radius);
        if !segments.is_empty() {
            self.sync_transform();
            self.commands.push(CanvasCommand::FillGradient {
                segments,
                fill_rule: CanvasFillRule::NonZero,
                gradient,
                alpha: self.state.global_alpha,
            });
        }
    }

    /// Alias of [`Self::fill_round_rect`] for CSS-style naming consistency.
    pub fn fill_rounded_rect(&mut self, rect: LayoutRect, radius: f32, color: Color) {
        self.fill_round_rect(rect, radius, color);
    }

    /// Strokes a rectangle outline `rect`.
    pub fn stroke_rect(&mut self, rect: LayoutRect, line_width: f32, color: Color) {
        let LayoutRect {
            x,
            y,
            width: w,
            height: h,
        } = rect;
        if ![x, y, w, h].iter().all(|v| v.is_finite())
            || !(line_width.is_finite() && line_width > 0.0)
        {
            return;
        }
        self.sync_transform();
        let eff = self.effective_color(color);
        if self.state.line_dash.is_empty() {
            self.commands.push(CanvasCommand::StrokeRect {
                x,
                y,
                w,
                h,
                line_width: line_width.max(0.05),
                color: eff,
            });
        } else {
            let segs = dash_path_segments(
                &rect_to_path_segments(x, y, w, h, 0.0),
                &self.state.line_dash,
                self.state.line_dash_offset,
            );
            if !segs.is_empty() {
                self.commands.push(CanvasCommand::StrokePath {
                    segments: segs,
                    line_width: line_width.max(0.05),
                    line_cap: self.state.line_cap,
                    line_join: self.state.line_join,
                    color: eff,
                });
            }
        }
    }

    /// Fills a circle centered at `(cx, cy)` with `radius`.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color) {
        if !(cx.is_finite() && cy.is_finite() && radius.is_finite()) {
            return;
        }
        self.sync_transform();
        let eff = self.effective_color(color);
        self.commands.push(CanvasCommand::FillCircle {
            cx,
            cy,
            radius,
            color: eff,
        });
    }

    /// Fills a circle centered at `(cx, cy)` with `radius` using `gradient`.
    pub fn fill_circle_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        gradient: CanvasGradient,
    ) {
        if !(cx.is_finite() && cy.is_finite() && radius.is_finite()) {
            return;
        }
        let segments = circle_to_path_segments(cx, cy, radius);
        if !segments.is_empty() {
            self.sync_transform();
            self.commands.push(CanvasCommand::FillGradient {
                segments,
                fill_rule: CanvasFillRule::NonZero,
                gradient,
                alpha: self.state.global_alpha,
            });
        }
    }

    /// Strokes a circle centered at `(cx, cy)` with `radius` and `line_width`.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, radius: f32, line_width: f32, color: Color) {
        if ![cx, cy, radius].iter().all(|v| v.is_finite())
            || !(line_width.is_finite() && line_width > 0.0)
        {
            return;
        }
        let raw = circle_to_path_segments(cx, cy, radius);
        if raw.is_empty() {
            return;
        }
        let segments = if self.state.line_dash.is_empty() {
            raw
        } else {
            dash_path_segments(&raw, &self.state.line_dash, self.state.line_dash_offset)
        };
        if !segments.is_empty() {
            self.sync_transform();
            let eff = self.effective_color(color);
            self.commands.push(CanvasCommand::StrokePath {
                segments,
                line_width: line_width.max(0.05),
                line_cap: self.state.line_cap,
                line_join: self.state.line_join,
                color: eff,
            });
        }
    }

    /// Strokes a straight line segment from `from` to `to`.
    pub fn stroke_line(
        &mut self,
        [x1, y1]: [f32; 2],
        [x2, y2]: [f32; 2],
        line_width: f32,
        color: Color,
    ) {
        if ![x1, y1, x2, y2].iter().all(|v| v.is_finite())
            || !(line_width.is_finite() && line_width > 0.0)
        {
            return;
        }
        self.sync_transform();
        let eff = self.effective_color(color);
        if self.state.line_dash.is_empty() {
            self.commands.push(CanvasCommand::StrokeLine {
                x1,
                y1,
                x2,
                y2,
                line_width: line_width.max(0.05),
                line_cap: self.state.line_cap,
                color: eff,
            });
        } else {
            let raw = [PathSegment::MoveTo(x1, y1), PathSegment::LineTo(x2, y2)];
            let segments =
                dash_path_segments(&raw, &self.state.line_dash, self.state.line_dash_offset);
            if !segments.is_empty() {
                self.commands.push(CanvasCommand::StrokePath {
                    segments,
                    line_width: line_width.max(0.05),
                    line_cap: self.state.line_cap,
                    line_join: self.state.line_join,
                    color: eff,
                });
            }
        }
    }

    /// Draws text `text` with top-left baseline box at `(x, y)` using `font_size` and `color`.
    pub fn draw_text(
        &mut self,
        text: impl Into<String>,
        x: f32,
        y: f32,
        font_size: f32,
        color: Color,
    ) {
        self.draw_text_styled(text, [x, y], (font_size, 400), color, CanvasTextAlign::Left);
    }

    /// Draws text `text` at `pos` with explicit `(font_size, font_weight)`, `color`, and `align`.
    pub fn draw_text_styled(
        &mut self,
        text: impl Into<String>,
        [x, y]: [f32; 2],
        (font_size, font_weight): (f32, u16),
        color: Color,
        align: CanvasTextAlign,
    ) {
        let text = text.into();
        if text.is_empty() || !(x.is_finite() && y.is_finite() && font_size.is_finite()) {
            return;
        }
        self.sync_transform();
        let eff = self.effective_color(color);
        self.commands.push(CanvasCommand::DrawText {
            text,
            x,
            y,
            font_size: font_size.max(1.0),
            font_weight,
            color: eff,
            align,
        });
    }

    /// Draws a decoded RGBA8 or external texture `image` stretched into `(x, y, w, h)`.
    pub fn draw_image(&mut self, image: impl Into<ImageSource>, x: f32, y: f32, w: f32, h: f32) {
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0)
        {
            return;
        }
        self.sync_transform();
        self.commands.push(CanvasCommand::DrawImage {
            source: image.into(),
            src_rect: None,
            dst_rect: LayoutRect {
                x,
                y,
                width: w,
                height: h,
            },
            alpha: self.state.global_alpha,
        });
    }

    /// Draws a sub-rectangle `src_rect` (`[sx, sy, sw, sh]` in source pixels) into `dst_rect`.
    pub fn draw_image_region(
        &mut self,
        image: impl Into<ImageSource>,
        src_rect: [f32; 4],
        dst_rect: LayoutRect,
    ) {
        if !(dst_rect.x.is_finite()
            && dst_rect.y.is_finite()
            && dst_rect.width.is_finite()
            && dst_rect.height.is_finite()
            && dst_rect.width > 0.0
            && dst_rect.height > 0.0
            && src_rect.iter().all(|v| v.is_finite())
            && src_rect[2] > 0.0
            && src_rect[3] > 0.0)
        {
            return;
        }
        self.sync_transform();
        self.commands.push(CanvasCommand::DrawImage {
            source: image.into(),
            src_rect: Some(src_rect),
            dst_rect,
            alpha: self.state.global_alpha,
        });
    }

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
