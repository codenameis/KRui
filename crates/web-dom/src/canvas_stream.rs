//! Zero-`unsafe` binary typed-array command stream encoder for 1-FFI-call Web Canvas2D (`W1`).

use krui_style::Color;
use krui_ui_types::{
    CanvasCommand as C, CanvasFillRule, CanvasGradient, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasStrokePaint, CanvasTextAlign, PathSegment,
};

pub(crate) const OP_FILL_RECT: u32 = 1;
pub(crate) const OP_STROKE_RECT: u32 = 2;
pub(crate) const OP_FILL_CIRCLE: u32 = 3;
pub(crate) const OP_STROKE_LINE: u32 = 4;
pub(crate) const OP_FILL_PATH: u32 = 5;
pub(crate) const OP_STROKE_PATH: u32 = 6;
pub(crate) const OP_SET_TRANSFORM: u32 = 7;
pub(crate) const OP_PUSH_CLIP: u32 = 8;
pub(crate) const OP_POP_CLIP: u32 = 9;
pub(crate) const OP_FILL_GRADIENT: u32 = 10;
pub(crate) const OP_DRAW_TEXT: u32 = 11;
pub(crate) const OP_FILL_RECTS_BATCH: u32 = 12;
pub(crate) const OP_STROKE_POLYLINE: u32 = 13;
pub(crate) const OP_STROKE_SEGMENTS_BATCH: u32 = 14;
pub(crate) const OP_DRAW_MARKERS_BATCH: u32 = 15;

/// Outcome of encoding a [`CanvasCommand`] slice into [`CanvasStreamBuf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamEncodeStatus {
    /// All commands were encoded into the binary buffers and can run in one JS call.
    Encoded,
    /// At least one command (e.g. raster `DrawImage`) requires the `web-sys` fallback loop.
    FallbackRequired,
}

/// Reusable typed-array staging buffers passed by `(ptr, len)` into `globalThis.__kruiCanvasExec`.
#[derive(Clone, Debug, Default)]
pub struct CanvasStreamBuf {
    ops: Vec<u32>,
    f32s: Vec<f32>,
    utf8: Vec<u8>,
}

impl CanvasStreamBuf {
    /// Creates an empty reusable stream buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears recorded data while retaining heap capacity across consecutive frames.
    pub fn clear(&mut self) {
        self.ops.clear();
        self.f32s.clear();
        self.utf8.clear();
    }

    /// Returns the encoded `u32` opcode/metadata buffer.
    #[must_use]
    pub fn ops(&self) -> &[u32] {
        &self.ops
    }

    /// Returns the encoded `f32` geometry payload buffer.
    #[must_use]
    pub fn f32s(&self) -> &[f32] {
        &self.f32s
    }

    /// Returns the encoded UTF-8 text payload buffer.
    #[must_use]
    pub fn utf8(&self) -> &[u8] {
        &self.utf8
    }

    /// Encodes `commands` exhaustively into binary buffers; returns `FallbackRequired` on `DrawImage`.
    pub fn encode_commands(&mut self, commands: &[C]) -> StreamEncodeStatus {
        self.clear();
        for cmd in commands {
            if !self.encode_one(cmd) {
                return StreamEncodeStatus::FallbackRequired;
            }
        }
        StreamEncodeStatus::Encoded
    }

    fn push_f32_op(&mut self, op: u32, color: Color, vals: &[f32]) {
        self.ops.extend_from_slice(&[op, pack_rgba(color)]);
        self.f32s.extend_from_slice(vals);
    }

    fn push_stroke_line(&mut self, coords: [f32; 5], line_cap: CanvasLineCap, color: Color) {
        self.ops
            .extend_from_slice(&[OP_STROKE_LINE, encode_cap(line_cap), pack_rgba(color)]);
        self.f32s.extend_from_slice(&coords);
    }

    fn push_fill_path(
        &mut self,
        segments: &[PathSegment],
        rule: CanvasFillRule,
        color: Color,
    ) -> bool {
        let Ok(seg_len) = u32::try_from(segments.len()) else {
            return false;
        };
        self.ops
            .extend_from_slice(&[OP_FILL_PATH, encode_fill_rule(rule), pack_rgba(color)]);
        self.push_segments_with_len(segments, seg_len);
        true
    }

    fn push_stroke_path(
        &mut self,
        segments: &[PathSegment],
        line_width: f32,
        style: (CanvasLineCap, CanvasLineJoin, Color),
    ) -> bool {
        let Ok(seg_len) = u32::try_from(segments.len()) else {
            return false;
        };
        self.ops.extend_from_slice(&[
            OP_STROKE_PATH,
            encode_cap(style.0),
            encode_join(style.1),
            pack_rgba(style.2),
        ]);
        self.f32s.push(line_width);
        self.push_segments_with_len(segments, seg_len);
        true
    }

    fn push_fill_gradient(
        &mut self,
        segments: &[PathSegment],
        rule: CanvasFillRule,
        gradient: &CanvasGradient,
        alpha: f32,
    ) -> bool {
        let (Ok(seg_len), Some(stop_len)) =
            (u32::try_from(segments.len()), gradient_stop_len(gradient))
        else {
            return false;
        };
        self.ops
            .extend_from_slice(&[OP_FILL_GRADIENT, encode_fill_rule(rule)]);
        self.f32s.push(alpha);
        self.push_segments_with_len(segments, seg_len);
        self.push_gradient_with_len(gradient, stop_len);
        true
    }

    fn push_clip(&mut self, segments: &[PathSegment], rule: CanvasFillRule) -> bool {
        let Ok(seg_len) = u32::try_from(segments.len()) else {
            return false;
        };
        self.ops
            .extend_from_slice(&[OP_PUSH_CLIP, encode_fill_rule(rule)]);
        self.push_segments_with_len(segments, seg_len);
        true
    }

    fn encode_one(&mut self, cmd: &C) -> bool {
        match cmd {
            C::FillRect {
                x,
                y,
                w,
                h,
                radius,
                color,
            } => {
                self.push_f32_op(OP_FILL_RECT, *color, &[*x, *y, *w, *h, *radius]);
            }
            C::StrokeRect {
                x,
                y,
                w,
                h,
                line_width,
                color,
            } => {
                self.push_f32_op(OP_STROKE_RECT, *color, &[*x, *y, *w, *h, *line_width]);
            }
            C::FillCircle {
                cx,
                cy,
                radius,
                color,
            } => {
                self.push_f32_op(OP_FILL_CIRCLE, *color, &[*cx, *cy, *radius]);
            }
            C::StrokeLine {
                x1,
                y1,
                x2,
                y2,
                line_width,
                line_cap,
                color,
            } => {
                self.push_stroke_line([*x1, *y1, *x2, *y2, *line_width], *line_cap, *color);
            }
            C::FillPath {
                segments,
                fill_rule,
                color,
            } => return self.push_fill_path(segments, *fill_rule, *color),
            C::StrokePath {
                segments,
                line_width,
                line_cap,
                line_join,
                color,
            } => {
                return self.push_stroke_path(
                    segments,
                    *line_width,
                    (*line_cap, *line_join, *color),
                );
            }
            C::SetTransform(m) => {
                self.ops.push(OP_SET_TRANSFORM);
                self.f32s
                    .extend_from_slice(&[m.a, m.b, m.c, m.d, m.tx, m.ty]);
            }
            C::PushClip {
                segments,
                fill_rule,
            } => return self.push_clip(segments, *fill_rule),
            C::PopClip => self.ops.push(OP_POP_CLIP),
            C::FillGradient {
                segments,
                fill_rule,
                gradient,
                alpha,
            } => return self.push_fill_gradient(segments, *fill_rule, gradient, *alpha),
            C::DrawText {
                text,
                x,
                y,
                font_size,
                font_weight,
                color,
                align,
            } => {
                return self.encode_text(text, (*x, *y, *font_size), *font_weight, *color, *align);
            }
            C::FillRectsBatch { rects } => return self.encode_rects_batch(rects),
            C::StrokePolyline {
                points,
                line_width,
                line_cap,
                line_join,
                paint,
                dash,
                dash_offset,
            } => {
                return self.encode_polyline(
                    points,
                    (*line_width, *dash_offset),
                    (*line_cap, *line_join),
                    paint,
                    dash,
                );
            }
            C::StrokeSegmentsBatch {
                segments,
                line_width,
                line_cap,
            } => {
                return self.encode_segments_batch(segments, *line_width, *line_cap);
            }
            C::DrawMarkersBatch { shape, markers } => {
                return self.encode_markers_batch(*shape, markers);
            }
            C::DrawImage { .. } => return false,
        }
        true
    }

    fn encode_text(
        &mut self,
        text: &str,
        (x, y, font_size): (f32, f32, f32),
        font_weight: u16,
        color: Color,
        align: CanvasTextAlign,
    ) -> bool {
        let (Ok(start), Ok(len)) = (u32::try_from(self.utf8.len()), u32::try_from(text.len()))
        else {
            return false;
        };
        self.utf8.extend_from_slice(text.as_bytes());
        self.ops.extend_from_slice(&[
            OP_DRAW_TEXT,
            u32::from(font_weight),
            pack_rgba(color),
            encode_align(align),
            start,
            len,
        ]);
        self.f32s.extend_from_slice(&[x, y, font_size]);
        true
    }

    fn encode_rects_batch(&mut self, rects: &[krui_ui_types::BatchRect]) -> bool {
        let Ok(count) = u32::try_from(rects.len()) else {
            return false;
        };
        self.ops.extend_from_slice(&[OP_FILL_RECTS_BATCH, count]);
        for r in rects {
            self.ops.push(pack_rgba(r.color));
            self.f32s.extend_from_slice(&[r.x, r.y, r.w, r.h]);
        }
        true
    }

    fn encode_polyline(
        &mut self,
        points: &[[f32; 2]],
        (line_width, dash_offset): (f32, f32),
        (line_cap, line_join): (CanvasLineCap, CanvasLineJoin),
        paint: &CanvasStrokePaint,
        dash: &[f32],
    ) -> bool {
        let (Ok(pt_count), Ok(dash_count)) =
            (u32::try_from(points.len()), u32::try_from(dash.len()))
        else {
            return false;
        };
        let stop_len = match paint {
            CanvasStrokePaint::Gradient(g) => {
                let Some(n) = gradient_stop_len(g) else {
                    return false;
                };
                Some(n)
            }
            CanvasStrokePaint::Solid(_) => None,
        };
        self.ops.extend_from_slice(&[
            OP_STROKE_POLYLINE,
            encode_cap(line_cap),
            encode_join(line_join),
            pt_count,
            dash_count,
        ]);
        self.f32s.extend_from_slice(&[line_width, dash_offset]);
        match (paint, stop_len) {
            (CanvasStrokePaint::Solid(c), _) => self.ops.extend_from_slice(&[0, pack_rgba(*c)]),
            (CanvasStrokePaint::Gradient(g), Some(n)) => {
                self.ops.push(1);
                self.push_gradient_with_len(g, n);
            }
            (CanvasStrokePaint::Gradient(_), None) => return false,
        }
        for p in points {
            self.f32s.extend_from_slice(&[p[0], p[1]]);
        }
        self.f32s.extend_from_slice(dash);
        true
    }

    fn encode_segments_batch(
        &mut self,
        segments: &[krui_ui_types::BatchSegment],
        line_width: f32,
        line_cap: CanvasLineCap,
    ) -> bool {
        let Ok(count) = u32::try_from(segments.len()) else {
            return false;
        };
        self.ops
            .extend_from_slice(&[OP_STROKE_SEGMENTS_BATCH, encode_cap(line_cap), count]);
        self.f32s.push(line_width);
        for seg in segments {
            self.ops.push(pack_rgba(seg.color));
            self.f32s
                .extend_from_slice(&[seg.x1, seg.y1, seg.x2, seg.y2]);
        }
        true
    }

    fn encode_markers_batch(
        &mut self,
        shape: CanvasMarkerShape,
        markers: &[krui_ui_types::BatchMarker],
    ) -> bool {
        let Ok(count) = u32::try_from(markers.len()) else {
            return false;
        };
        self.ops
            .extend_from_slice(&[OP_DRAW_MARKERS_BATCH, encode_marker(shape), count]);
        for m in markers {
            self.ops.push(pack_rgba(m.fill));
            self.ops.push(pack_rgba(m.stroke));
            self.f32s
                .extend_from_slice(&[m.x, m.y, m.radius, m.stroke_width]);
        }
        true
    }

    fn push_segments_with_len(&mut self, segments: &[PathSegment], seg_len: u32) {
        self.ops.push(seg_len);
        for seg in segments {
            match *seg {
                PathSegment::MoveTo(x, y) => {
                    self.ops.push(0);
                    self.f32s.extend_from_slice(&[x, y]);
                }
                PathSegment::LineTo(x, y) => {
                    self.ops.push(1);
                    self.f32s.extend_from_slice(&[x, y]);
                }
                PathSegment::QuadTo { cx, cy, x, y } => {
                    self.ops.push(2);
                    self.f32s.extend_from_slice(&[cx, cy, x, y]);
                }
                PathSegment::CubicTo {
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    x,
                    y,
                } => {
                    self.ops.push(3);
                    self.f32s.extend_from_slice(&[c1x, c1y, c2x, c2y, x, y]);
                }
                PathSegment::Arc {
                    cx,
                    cy,
                    rx,
                    ry,
                    start_rad,
                    sweep_rad,
                    x_rotation_rad,
                } => {
                    self.ops.push(4);
                    self.f32s.extend_from_slice(&[
                        cx,
                        cy,
                        rx,
                        ry,
                        start_rad,
                        sweep_rad,
                        x_rotation_rad,
                    ]);
                }
                PathSegment::Close => {
                    self.ops.push(5);
                }
            }
        }
    }

    fn push_gradient_with_len(&mut self, gradient: &CanvasGradient, stop_len: u32) {
        match gradient {
            CanvasGradient::Linear {
                x0,
                y0,
                x1,
                y1,
                stops,
            } => {
                self.ops.push(0);
                self.ops.push(stop_len);
                self.f32s.extend_from_slice(&[*x0, *y0, *x1, *y1]);
                for s in stops {
                    self.ops.push(pack_rgba(s.color));
                    self.f32s.push(s.offset);
                }
            }
            CanvasGradient::Radial {
                x0,
                y0,
                r0,
                x1,
                y1,
                r1,
                stops,
            } => {
                self.ops.push(1);
                self.ops.push(stop_len);
                self.f32s.extend_from_slice(&[*x0, *y0, *r0, *x1, *y1, *r1]);
                for s in stops {
                    self.ops.push(pack_rgba(s.color));
                    self.f32s.push(s.offset);
                }
            }
        }
    }
}

#[inline]
fn gradient_stop_len(gradient: &CanvasGradient) -> Option<u32> {
    match gradient {
        CanvasGradient::Linear { stops, .. } | CanvasGradient::Radial { stops, .. } => {
            u32::try_from(stops.len()).ok()
        }
    }
}

#[inline]
const fn pack_rgba(c: Color) -> u32 {
    ((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | (c.a as u32)
}

#[inline]
const fn encode_fill_rule(r: CanvasFillRule) -> u32 {
    match r {
        CanvasFillRule::NonZero => 0,
        CanvasFillRule::EvenOdd => 1,
    }
}

#[inline]
const fn encode_cap(c: CanvasLineCap) -> u32 {
    match c {
        CanvasLineCap::Butt => 0,
        CanvasLineCap::Round => 1,
        CanvasLineCap::Square => 2,
    }
}

#[inline]
const fn encode_join(j: CanvasLineJoin) -> u32 {
    match j {
        CanvasLineJoin::Miter => 0,
        CanvasLineJoin::Round => 1,
        CanvasLineJoin::Bevel => 2,
    }
}

#[inline]
const fn encode_align(a: CanvasTextAlign) -> u32 {
    match a {
        CanvasTextAlign::Left => 0,
        CanvasTextAlign::Center => 1,
        CanvasTextAlign::Right => 2,
    }
}

#[inline]
const fn encode_marker(s: CanvasMarkerShape) -> u32 {
    match s {
        CanvasMarkerShape::Circle => 0,
        CanvasMarkerShape::Square => 1,
        CanvasMarkerShape::Diamond => 2,
        CanvasMarkerShape::TriangleUp => 3,
        CanvasMarkerShape::TriangleDown => 4,
        CanvasMarkerShape::Cross => 5,
        CanvasMarkerShape::Plus => 6,
        CanvasMarkerShape::Ring => 7,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{Affine2, LayoutRect};
    use krui_ui_types::{BatchMarker, BatchRect, BatchSegment, DecodedImage, ImageId, ImageSource};
    use std::sync::Arc;

    fn sample_vector_commands() -> Vec<C> {
        let mut grad = CanvasGradient::linear(0.0, 0.0, 100.0, 0.0);
        grad.add_stop(0.0, Color::BLACK);
        grad.add_stop(1.0, Color::WHITE);
        let segs = vec![
            PathSegment::MoveTo(0.0, 0.0),
            PathSegment::LineTo(10.0, 10.0),
            PathSegment::Close,
        ];
        vec![
            C::FillRect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
                radius: 1.0,
                color: Color::WHITE,
            },
            C::StrokeRect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
                line_width: 1.5,
                color: Color::BLACK,
            },
            C::FillCircle {
                cx: 5.0,
                cy: 6.0,
                radius: 7.0,
                color: Color::WHITE,
            },
            C::StrokeLine {
                x1: 0.0,
                y1: 0.0,
                x2: 5.0,
                y2: 5.0,
                line_width: 1.0,
                line_cap: CanvasLineCap::Round,
                color: Color::WHITE,
            },
            C::FillPath {
                segments: segs.clone(),
                fill_rule: CanvasFillRule::EvenOdd,
                color: Color::WHITE,
            },
            C::StrokePath {
                segments: segs.clone(),
                line_width: 2.0,
                line_cap: CanvasLineCap::Square,
                line_join: CanvasLineJoin::Bevel,
                color: Color::BLACK,
            },
            C::SetTransform(Affine2::IDENTITY),
            C::PushClip {
                segments: segs.clone(),
                fill_rule: CanvasFillRule::NonZero,
            },
            C::PopClip,
            C::FillGradient {
                segments: segs,
                fill_rule: CanvasFillRule::NonZero,
                gradient: grad.clone(),
                alpha: 0.5,
            },
            C::DrawText {
                text: "한글OK".into(),
                x: 10.0,
                y: 20.0,
                font_size: 14.0,
                font_weight: 600,
                color: Color::WHITE,
                align: CanvasTextAlign::Center,
            },
            C::FillRectsBatch {
                rects: vec![BatchRect {
                    x: 0.0,
                    y: 0.0,
                    w: 4.0,
                    h: 4.0,
                    color: Color::WHITE,
                }],
            },
            C::StrokePolyline {
                points: vec![[0.0, 0.0], [10.0, 5.0]],
                line_width: 2.0,
                line_cap: CanvasLineCap::Butt,
                line_join: CanvasLineJoin::Miter,
                paint: CanvasStrokePaint::Gradient(grad),
                dash: vec![4.0, 2.0],
                dash_offset: 1.0,
            },
            C::StrokeSegmentsBatch {
                segments: vec![BatchSegment {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                    color: Color::BLACK,
                }],
                line_width: 1.0,
                line_cap: CanvasLineCap::Butt,
            },
            C::DrawMarkersBatch {
                shape: CanvasMarkerShape::Diamond,
                markers: vec![BatchMarker {
                    x: 2.0,
                    y: 3.0,
                    radius: 4.0,
                    fill: Color::WHITE,
                    stroke: Color::BLACK,
                    stroke_width: 1.0,
                }],
            },
        ]
    }

    #[test]
    fn encodes_all_15_vector_variants_and_falls_back_on_draw_image() {
        let cmds = sample_vector_commands();
        let mut buf = CanvasStreamBuf::new();
        assert_eq!(buf.encode_commands(&cmds), StreamEncodeStatus::Encoded);
        assert_eq!(buf.ops()[0], OP_FILL_RECT);
        assert_eq!(buf.utf8(), "한글OK".as_bytes());
        assert!(buf.f32s().len() >= 40);

        let img = DecodedImage {
            id: ImageId(1),
            width: 1,
            height: 1,
            rgba8: Arc::from([255, 0, 0, 255].as_slice()),
        };
        let with_img = vec![C::DrawImage {
            source: ImageSource::Decoded(img),
            src_rect: None,
            dst_rect: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            alpha: 1.0,
        }];
        assert_eq!(
            buf.encode_commands(&with_img),
            StreamEncodeStatus::FallbackRequired
        );
    }

    #[test]
    fn encodes_2000_markers_and_1000_rects_reusing_capacity() {
        let markers: Vec<BatchMarker> = (0..2000)
            .map(|i| BatchMarker {
                x: i as f32,
                y: (i % 100) as f32,
                radius: 3.0,
                fill: Color::WHITE,
                stroke: Color::BLACK,
                stroke_width: 1.0,
            })
            .collect();
        let rects: Vec<BatchRect> = (0..1000)
            .map(|i| BatchRect {
                x: i as f32,
                y: 0.0,
                w: 2.0,
                h: 10.0,
                color: Color::WHITE,
            })
            .collect();
        let cmds = vec![
            C::FillRectsBatch { rects },
            C::DrawMarkersBatch {
                shape: CanvasMarkerShape::Circle,
                markers,
            },
        ];
        let mut buf = CanvasStreamBuf::new();
        assert_eq!(buf.encode_commands(&cmds), StreamEncodeStatus::Encoded);
        let (op_cap, f_cap, u_cap) = (buf.ops.capacity(), buf.f32s.capacity(), buf.utf8.capacity());
        assert_eq!(buf.encode_commands(&cmds), StreamEncodeStatus::Encoded);
        assert_eq!(buf.ops.capacity(), op_cap);
        assert_eq!(buf.f32s.capacity(), f_cap);
        assert_eq!(buf.utf8.capacity(), u_cap);
    }
}
