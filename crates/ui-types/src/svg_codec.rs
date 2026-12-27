//! Compact `.rodata` binary codec for compiled [`SvgVectorTemplate`] icon descriptors.

use crate::canvas_2d::{CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment};
use crate::media::{SvgColor, SvgVectorOp, SvgVectorTemplate};
use krui_style::Color;
use std::sync::Arc;

const MAGIC: &[u8; 4] = b"KSVG";
const FORMAT_VERSION: u8 = 1;
const MAX_DECODED_OPS: usize = 4096;
const MAX_DECODED_SEGMENTS: usize = 32_768;

/// Encodes `template` into a compact little-endian byte slice for `.rodata` embedding.
pub fn encode_svg_template_compact(template: &SvgVectorTemplate) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + template.ops.len() * 32);
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_VERSION);
    for v in template.view_box {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&template.intrinsic_size.0.to_le_bytes());
    out.extend_from_slice(&template.intrinsic_size.1.to_le_bytes());
    let op_count = u16::try_from(template.ops.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&op_count.to_le_bytes());
    for op in template.ops.iter().take(usize::from(op_count)) {
        encode_op(&mut out, op);
    }
    out
}

/// Decodes a compact `KSVG` byte stream produced by [`encode_svg_template_compact`].
pub fn decode_svg_template_compact(bytes: &[u8]) -> Result<SvgVectorTemplate, String> {
    let mut r = ByteReader::new(bytes);
    if r.read_bytes(4)? != MAGIC {
        return Err("invalid compact SVG header magic".to_string());
    }
    let version = r.read_u8()?;
    if version != FORMAT_VERSION {
        return Err(format!("unsupported compact SVG version {version}"));
    }
    let view_box = [r.read_f32()?, r.read_f32()?, r.read_f32()?, r.read_f32()?];
    let intrinsic_size = (r.read_f32()?, r.read_f32()?);
    let op_count = usize::from(r.read_u16()?);
    if op_count > MAX_DECODED_OPS {
        return Err(format!("compact SVG op count {op_count} exceeds limit"));
    }
    let mut ops = Vec::with_capacity(op_count);
    let mut total_segments = 0_usize;
    for _ in 0..op_count {
        ops.push(decode_op(&mut r, &mut total_segments)?);
    }
    Ok(SvgVectorTemplate {
        view_box,
        intrinsic_size,
        ops: Arc::from(ops),
    })
}

fn encode_color(out: &mut Vec<u8>, color: SvgColor) {
    match color {
        SvgColor::CurrentColor => out.push(0),
        SvgColor::Explicit(c) => {
            out.push(1);
            out.extend_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }
}

fn encode_op(out: &mut Vec<u8>, op: &SvgVectorOp) {
    match op {
        SvgVectorOp::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => {
            out.push(0);
            for v in [*x, *y, *w, *h, *radius] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            encode_color(out, *color);
        }
        SvgVectorOp::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => {
            out.push(1);
            for v in [*x, *y, *w, *h, *line_width] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            encode_color(out, *color);
        }
        SvgVectorOp::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => {
            out.push(2);
            for v in [*cx, *cy, *radius] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            encode_color(out, *color);
        }
        SvgVectorOp::StrokeCircle {
            cx,
            cy,
            radius,
            line_width,
            color,
        } => {
            out.push(3);
            for v in [*cx, *cy, *radius, *line_width] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            encode_color(out, *color);
        }
        SvgVectorOp::FillPath {
            segments,
            fill_rule,
            color,
        } => encode_fill_path(out, segments, *fill_rule, *color),
        SvgVectorOp::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => encode_stroke_path(out, segments, *line_width, *line_cap, *line_join, *color),
    }
}

fn encode_fill_path(
    out: &mut Vec<u8>,
    segments: &[PathSegment],
    fill_rule: CanvasFillRule,
    color: SvgColor,
) {
    out.push(4);
    out.push(u8::from(fill_rule == CanvasFillRule::EvenOdd));
    encode_color(out, color);
    encode_segments(out, segments);
}

fn encode_stroke_path(
    out: &mut Vec<u8>,
    segments: &[PathSegment],
    line_width: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    color: SvgColor,
) {
    out.push(5);
    out.extend_from_slice(&line_width.to_le_bytes());
    out.push(match line_cap {
        CanvasLineCap::Butt => 0,
        CanvasLineCap::Round => 1,
        CanvasLineCap::Square => 2,
    });
    out.push(match line_join {
        CanvasLineJoin::Miter => 0,
        CanvasLineJoin::Round => 1,
        CanvasLineJoin::Bevel => 2,
    });
    encode_color(out, color);
    encode_segments(out, segments);
}

fn encode_segments(out: &mut Vec<u8>, segments: &[PathSegment]) {
    let seg_count = u32::try_from(segments.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&seg_count.to_le_bytes());
    for seg in segments.iter().take(seg_count as usize) {
        match *seg {
            PathSegment::MoveTo(x, y) => {
                out.push(0);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            PathSegment::LineTo(x, y) => {
                out.push(1);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            PathSegment::QuadTo { cx, cy, x, y } => {
                out.push(2);
                for v in [cx, cy, x, y] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                out.push(3);
                for v in [c1x, c1y, c2x, c2y, x, y] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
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
                out.push(4);
                for v in [cx, cy, rx, ry, start_rad, sweep_rad, x_rotation_rad] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            PathSegment::Close => out.push(5),
        }
    }
}

fn decode_op(r: &mut ByteReader<'_>, total_segments: &mut usize) -> Result<SvgVectorOp, String> {
    match r.read_u8()? {
        0 => Ok(SvgVectorOp::FillRect {
            x: r.read_f32()?,
            y: r.read_f32()?,
            w: r.read_f32()?,
            h: r.read_f32()?,
            radius: r.read_f32()?,
            color: r.read_color()?,
        }),
        1 => Ok(SvgVectorOp::StrokeRect {
            x: r.read_f32()?,
            y: r.read_f32()?,
            w: r.read_f32()?,
            h: r.read_f32()?,
            line_width: r.read_f32()?,
            color: r.read_color()?,
        }),
        2 => Ok(SvgVectorOp::FillCircle {
            cx: r.read_f32()?,
            cy: r.read_f32()?,
            radius: r.read_f32()?,
            color: r.read_color()?,
        }),
        3 => Ok(SvgVectorOp::StrokeCircle {
            cx: r.read_f32()?,
            cy: r.read_f32()?,
            radius: r.read_f32()?,
            line_width: r.read_f32()?,
            color: r.read_color()?,
        }),
        tag => decode_path_op(r, tag, total_segments),
    }
}

fn decode_path_op(
    r: &mut ByteReader<'_>,
    tag: u8,
    total_segments: &mut usize,
) -> Result<SvgVectorOp, String> {
    match tag {
        4 => {
            let fill_rule = if r.read_u8()? == 1 {
                CanvasFillRule::EvenOdd
            } else {
                CanvasFillRule::NonZero
            };
            let color = r.read_color()?;
            let segments = r.read_segments(total_segments)?;
            Ok(SvgVectorOp::FillPath {
                segments,
                fill_rule,
                color,
            })
        }
        5 => {
            let line_width = r.read_f32()?;
            let line_cap = match r.read_u8()? {
                1 => CanvasLineCap::Round,
                2 => CanvasLineCap::Square,
                _ => CanvasLineCap::Butt,
            };
            let line_join = match r.read_u8()? {
                1 => CanvasLineJoin::Round,
                2 => CanvasLineJoin::Bevel,
                _ => CanvasLineJoin::Miter,
            };
            let color = r.read_color()?;
            let segments = r.read_segments(total_segments)?;
            Ok(SvgVectorOp::StrokePath {
                segments,
                line_width,
                line_cap,
                line_join,
                color,
            })
        }
        other => Err(format!("unknown compact SVG op tag {other}")),
    }
}

struct ByteReader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> ByteReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or_else(|| "compact SVG cursor overflow".to_string())?;
        let slice = self
            .bytes
            .get(self.cursor..end)
            .ok_or_else(|| "unexpected end of compact SVG stream".to_string())?;
        self.cursor = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, String> {
        let b = self.read_bytes(4)?;
        let val = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if !val.is_finite() {
            return Err("non-finite float in compact SVG stream".to_string());
        }
        Ok(val)
    }

    fn read_color(&mut self) -> Result<SvgColor, String> {
        match self.read_u8()? {
            0 => Ok(SvgColor::CurrentColor),
            1 => {
                let c = self.read_bytes(4)?;
                Ok(SvgColor::Explicit(Color {
                    r: c[0],
                    g: c[1],
                    b: c[2],
                    a: c[3],
                }))
            }
            tag => Err(format!("unknown compact SVG color tag {tag}")),
        }
    }

    fn read_segments(&mut self, total_segments: &mut usize) -> Result<Vec<PathSegment>, String> {
        let count = self.read_u32()? as usize;
        let next_total = total_segments
            .checked_add(count)
            .ok_or_else(|| "compact SVG total segment count overflow".to_string())?;
        if count > MAX_DECODED_SEGMENTS || next_total > MAX_DECODED_SEGMENTS {
            return Err(format!(
                "compact SVG segment count {next_total} exceeds limit"
            ));
        }
        *total_segments = next_total;
        let mut segs = Vec::with_capacity(count);
        for _ in 0..count {
            segs.push(self.read_segment()?);
        }
        Ok(segs)
    }

    fn read_segment(&mut self) -> Result<PathSegment, String> {
        match self.read_u8()? {
            0 => Ok(PathSegment::MoveTo(self.read_f32()?, self.read_f32()?)),
            1 => Ok(PathSegment::LineTo(self.read_f32()?, self.read_f32()?)),
            2 => Ok(PathSegment::QuadTo {
                cx: self.read_f32()?,
                cy: self.read_f32()?,
                x: self.read_f32()?,
                y: self.read_f32()?,
            }),
            3 => Ok(PathSegment::CubicTo {
                c1x: self.read_f32()?,
                c1y: self.read_f32()?,
                c2x: self.read_f32()?,
                c2y: self.read_f32()?,
                x: self.read_f32()?,
                y: self.read_f32()?,
            }),
            4 => Ok(PathSegment::Arc {
                cx: self.read_f32()?,
                cy: self.read_f32()?,
                rx: self.read_f32()?,
                ry: self.read_f32()?,
                start_rad: self.read_f32()?,
                sweep_rad: self.read_f32()?,
                x_rotation_rad: self.read_f32()?,
            }),
            5 => Ok(PathSegment::Close),
            tag => Err(format!("unknown compact SVG path tag {tag}")),
        }
    }
}
