//! Lyon 2D path construction and fill/stroke tessellation helpers for `krui-renderer`.

use crate::ATLAS_SIZE;
use crate::tessellate_aa::{
    AaStrokeTarget, tessellate_aa_fill, tessellate_aa_hairline_stroke, tessellate_aa_scaled_stroke,
    to_lyon_fill_rule, to_lyon_line_cap, to_lyon_line_join,
};
use crate::tessellate_batch::{
    BatchStrokeEnv, tessellate_fill_rects_batch, tessellate_polyline_stroke,
    tessellate_segments_batch,
};
use crate::tessellate_batch_markers::tessellate_markers_batch;
use crate::tessellate_vertex::{GpuVertex, apply_opacity, build_custom_lyon_path, to_ndc};
use krui_style::Affine2;
use krui_ui_types::CanvasCommand;
use lyon_path::Path as LyonPath;
use lyon_path::math::point;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

const SOLID_WHITE_UV: [f32; 2] = [1.5 / ATLAS_SIZE as f32, 1.5 / ATLAS_SIZE as f32];
const CIRCLE_KAPPA: f32 = 0.552_284_8;

struct CanvasTessEnv<'a> {
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
    fill_tess: &'a mut FillTessellator,
    stroke_tess: &'a mut StrokeTessellator,
    mesh: &'a mut VertexBuffers<GpuVertex, u32>,
}

impl<'a> CanvasTessEnv<'a> {
    fn new(
        (phys_tx, opacity, vp): (Affine2, f32, (f32, f32)),
        (fill_tess, stroke_tess): (&'a mut FillTessellator, &'a mut StrokeTessellator),
        mesh: &'a mut VertexBuffers<GpuVertex, u32>,
    ) -> Self {
        Self {
            phys_tx,
            opacity,
            vp,
            fill_tess,
            stroke_tess,
            mesh,
        }
    }

    fn grad(
        &mut self,
        segments: &[krui_ui_types::PathSegment],
        fill_rule: krui_ui_types::CanvasFillRule,
        gradient: &krui_ui_types::CanvasGradient,
        alpha: f32,
    ) {
        let env = (self.phys_tx, self.opacity, self.vp);
        crate::tessellate_canvas_grad::tessellate_canvas_gradient_fill(
            segments,
            (fill_rule, gradient, alpha),
            env,
            self.fill_tess,
            self.mesh,
        );
    }

    fn fill_rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), radius: f32, c: krui_style::Color) {
        let env = crate::tessellate_batch::BatchStrokeEnv {
            phys_tx: self.phys_tx,
            opacity: self.opacity,
            vp: self.vp,
        };
        if !crate::tessellate_batch::try_tessellate_solid_rect(
            (x, y, w, h),
            radius,
            c,
            env,
            self.mesh,
        ) {
            let p = build_rect_lyon_path(x, y, w, h, radius, self.phys_tx);
            self.fill_path(p, FillRule::NonZero, c);
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, c: krui_style::Color) {
        let p = build_circle_lyon_path(cx, cy, radius, self.phys_tx);
        self.fill_path(p, FillRule::NonZero, c);
    }

    fn fill_custom(
        &mut self,
        segments: &[krui_ui_types::PathSegment],
        rule: krui_ui_types::CanvasFillRule,
        c: krui_style::Color,
    ) {
        let p = build_custom_lyon_path(segments, self.phys_tx);
        self.fill_path(p, to_lyon_fill_rule(rule), c);
    }

    fn stroke_rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), lw: f32, c: krui_style::Color) {
        self.stroke_with(
            |tx| build_rect_lyon_path(x, y, w, h, 0.0, tx),
            (lw, LineCap::Butt, LineJoin::Miter),
            c,
        );
    }

    fn stroke_line(
        &mut self,
        (x1, y1, x2, y2): (f32, f32, f32, f32),
        lw: f32,
        cap: krui_ui_types::CanvasLineCap,
        c: krui_style::Color,
    ) {
        self.stroke_with(
            |tx| build_line_lyon_path(x1, y1, x2, y2, tx),
            (lw, to_lyon_line_cap(cap), LineJoin::Miter),
            c,
        );
    }

    fn stroke_custom(
        &mut self,
        segments: &[krui_ui_types::PathSegment],
        (lw, cap, join): (
            f32,
            krui_ui_types::CanvasLineCap,
            krui_ui_types::CanvasLineJoin,
        ),
        c: krui_style::Color,
    ) {
        self.stroke_with(
            |tx| build_custom_lyon_path(segments, tx),
            (lw, to_lyon_line_cap(cap), to_lyon_line_join(join)),
            c,
        );
    }

    fn fill_path(&mut self, path: LyonPath, rule: FillRule, color: krui_style::Color) {
        let rgba = apply_opacity(color, self.opacity);
        tessellate_aa_fill(&path, rule, rgba, self.vp, self.fill_tess, self.mesh);
    }

    fn stroke_with(
        &mut self,
        build_path: impl FnOnce(Affine2) -> LyonPath,
        style: (f32, LineCap, LineJoin),
        color: krui_style::Color,
    ) {
        let env = (self.phys_tx, self.vp, &mut *self.stroke_tess);
        let rgba = apply_opacity(color, self.opacity);
        tessellate_aa_canvas_stroke(build_path, style, rgba, env, self.mesh);
    }
}

pub(crate) fn tessellate_canvas_cmd(
    cmd: &CanvasCommand,
    (phys_tx, opacity, phys_w, phys_h): (Affine2, f32, f32, f32),
    tess: (&mut FillTessellator, &mut StrokeTessellator),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    use CanvasCommand as C;
    let env = BatchStrokeEnv::new(phys_tx, opacity, (phys_w, phys_h));
    let mut e = CanvasTessEnv::new((phys_tx, opacity, env.vp), tess, mesh);
    match *cmd {
        C::FillGradient {
            ref segments,
            fill_rule,
            ref gradient,
            alpha,
        } => e.grad(segments, fill_rule, gradient, alpha),
        C::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => e.fill_rect((x, y, w, h), radius, color),
        C::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => e.fill_circle(cx, cy, radius, color),
        C::FillPath {
            ref segments,
            fill_rule,
            color,
        } => e.fill_custom(segments, fill_rule, color),
        C::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => e.stroke_rect((x, y, w, h), line_width, color),
        C::StrokeLine {
            x1,
            y1,
            x2,
            y2,
            line_width,
            line_cap,
            color,
        } => e.stroke_line((x1, y1, x2, y2), line_width, line_cap, color),
        C::StrokePath {
            ref segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => e.stroke_custom(segments, (line_width, line_cap, line_join), color),
        C::FillRectsBatch { ref rects } => tessellate_fill_rects_batch(rects, env, e.mesh),
        C::StrokeSegmentsBatch {
            ref segments,
            line_width: lw,
            line_cap: cap,
        } => tessellate_segments_batch(segments, lw, cap, env, e.mesh),
        C::StrokePolyline {
            ref points,
            line_width: lw,
            line_cap: cap,
            ref paint,
            ref dash,
            dash_offset: off,
            ..
        } => tessellate_polyline_stroke(points, (lw, cap), paint, (dash, off), env, e.mesh),
        C::DrawMarkersBatch {
            shape,
            markers: ref m,
        } => tessellate_markers_batch(shape, m, phys_tx, opacity, env.vp, e.mesh),
        C::SetTransform(_)
        | C::PushClip { .. }
        | C::PopClip
        | C::DrawText { .. }
        | C::DrawImage { .. } => {}
    }
}

fn tessellate_aa_canvas_stroke(
    build_path: impl FnOnce(Affine2) -> LyonPath,
    (line_width, cap, join): (f32, LineCap, LineJoin),
    rgba: [f32; 4],
    (phys_tx, phys_size, stroke_tess): (Affine2, (f32, f32), &mut StrokeTessellator),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let sx = phys_tx.a.hypot(phys_tx.b);
    let sy = phys_tx.c.hypot(phys_tx.d);
    let s_min = sx.min(sy);
    let s_max = sx.max(sy).max(1e-4);
    if line_width * s_min >= 1.25 {
        let local_path = build_path(Affine2::IDENTITY);
        tessellate_aa_scaled_stroke(
            &local_path,
            phys_tx,
            (line_width, cap, join, s_max),
            AaStrokeTarget { rgba, phys_size },
            stroke_tess,
            mesh,
        );
    } else {
        let w_phys = line_width * 0.5 * (sx + sy);
        let phys_path = build_path(phys_tx);
        tessellate_aa_hairline_stroke(
            &phys_path,
            (w_phys, cap, join),
            rgba,
            phys_size,
            stroke_tess,
            mesh,
        );
    }
}

fn build_line_lyon_path(x1: f32, y1: f32, x2: f32, y2: f32, tx: Affine2) -> LyonPath {
    let mut b = LyonPath::builder();
    let ((p1x, p1y), (p2x, p2y)) = (tx.transform_point(x1, y1), tx.transform_point(x2, y2));
    b.begin(point(p1x, p1y));
    b.line_to(point(p2x, p2y));
    b.end(false);
    b.build()
}

pub(crate) fn build_rect_lyon_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    tx: Affine2,
) -> LyonPath {
    let mut b = LyonPath::builder();
    if w <= 0.0 || h <= 0.0 {
        return b.build();
    }
    let max_scale = tx.a.hypot(tx.b).max(tx.c.hypot(tx.d)).max(1.0);
    let r = radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
    let p = |lx: f32, ly: f32| {
        let (px, py) = tx.transform_point(lx, ly);
        point(px, py)
    };
    if r * max_scale <= 0.05 {
        b.begin(p(x, y));
        b.line_to(p(x + w, y));
        b.line_to(p(x + w, y + h));
        b.line_to(p(x, y + h));
        b.close();
        return b.build();
    }
    let k = r * CIRCLE_KAPPA;
    b.begin(p(x + r, y));
    b.line_to(p(x + w - r, y));
    b.cubic_bezier_to(p(x + w - r + k, y), p(x + w, y + r - k), p(x + w, y + r));
    b.line_to(p(x + w, y + h - r));
    b.cubic_bezier_to(
        p(x + w, y + h - r + k),
        p(x + w - r + k, y + h),
        p(x + w - r, y + h),
    );
    b.line_to(p(x + r, y + h));
    b.cubic_bezier_to(p(x + r - k, y + h), p(x, y + h - r + k), p(x, y + h - r));
    b.line_to(p(x, y + r));
    b.cubic_bezier_to(p(x, y + r - k), p(x + r - k, y), p(x + r, y));
    b.close();
    b.build()
}

pub(crate) fn build_circle_lyon_path(cx: f32, cy: f32, radius: f32, tx: Affine2) -> LyonPath {
    let mut b = LyonPath::builder();
    if radius <= 0.0 {
        return b.build();
    }
    let k = radius * CIRCLE_KAPPA;
    let p = |lx: f32, ly: f32| {
        let (px, py) = tx.transform_point(lx, ly);
        point(px, py)
    };
    b.begin(p(cx + radius, cy));
    b.cubic_bezier_to(
        p(cx + radius, cy + k),
        p(cx + k, cy + radius),
        p(cx, cy + radius),
    );
    b.cubic_bezier_to(
        p(cx - k, cy + radius),
        p(cx - radius, cy + k),
        p(cx - radius, cy),
    );
    b.cubic_bezier_to(
        p(cx - radius, cy - k),
        p(cx - k, cy - radius),
        p(cx, cy - radius),
    );
    b.cubic_bezier_to(
        p(cx + k, cy - radius),
        p(cx + radius, cy - k),
        p(cx + radius, cy),
    );
    b.close();
    b.build()
}

pub(crate) fn tessellate_fill(
    path: &LyonPath,
    color: [f32; 4],
    vw: f32,
    vh: f32,
    tess: &mut FillTessellator,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if tess
        .tessellate_path(
            path,
            &FillOptions::non_zero(),
            &mut BuffersBuilder::new(mesh, |vertex: FillVertex| GpuVertex {
                position: to_ndc(vertex.position().x, vertex.position().y, vw, vh),
                uv: SOLID_WHITE_UV,
                color,
            }),
        )
        .is_err()
    {}
}

pub(crate) fn tessellate_stroke(
    path: &LyonPath,
    line_width: f32,
    color: [f32; 4],
    (vw, vh): (f32, f32),
    tess: &mut StrokeTessellator,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if tess
        .tessellate_path(
            path,
            &StrokeOptions::default().with_line_width(line_width),
            &mut BuffersBuilder::new(mesh, |vertex: StrokeVertex| GpuVertex {
                position: to_ndc(vertex.position().x, vertex.position().y, vw, vh),
                uv: SOLID_WHITE_UV,
                color,
            }),
        )
        .is_err()
    {}
}

pub(crate) fn push_transformed_textured_quad(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    corners: [(f32, f32); 4],
    [u0, v0, u1, v1]: [f32; 4],
    color: [f32; 4],
    vw: f32,
    vh: f32,
) {
    let base = mesh.vertices.len() as u32;
    for (pt, uv) in corners
        .into_iter()
        .zip([[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
    {
        mesh.vertices.push(GpuVertex {
            position: to_ndc(pt.0, pt.1, vw, vh),
            uv,
            color,
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}
