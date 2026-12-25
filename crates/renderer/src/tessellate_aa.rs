//! Physical-pixel geometric Fringe AA and subpixel hairline energy conservation for `<canvas>`/`<svg>`.

use crate::tessellate::vertex::GpuVertex;
use krui_core::{CanvasCommand, CanvasFillRule, CanvasLineCap, CanvasLineJoin};
use krui_style::Color;
use lyon_path::Path as LyonPath;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

pub(crate) const AA_TOLERANCE_PHYS_PX: f32 = 0.12;
const MIN_HAIRLINE_CORE_PX: f32 = 0.08;
const MAX_MITER_SCALE: f32 = 2.0;

#[derive(Clone, Copy)]
pub(crate) enum CanvasCmdStyle {
    Fill(FillRule, Color),
    Stroke {
        width: f32,
        cap: LineCap,
        join: LineJoin,
        color: Color,
    },
}

fn to_lyon_fill_rule(rule: CanvasFillRule) -> FillRule {
    match rule {
        CanvasFillRule::NonZero => FillRule::NonZero,
        CanvasFillRule::EvenOdd => FillRule::EvenOdd,
    }
}

fn to_lyon_line_cap(cap: CanvasLineCap) -> LineCap {
    match cap {
        CanvasLineCap::Butt => LineCap::Butt,
        CanvasLineCap::Round => LineCap::Round,
        CanvasLineCap::Square => LineCap::Square,
    }
}

fn to_lyon_line_join(join: CanvasLineJoin) -> LineJoin {
    match join {
        CanvasLineJoin::Miter => LineJoin::Miter,
        CanvasLineJoin::Round => LineJoin::Round,
        CanvasLineJoin::Bevel => LineJoin::Bevel,
    }
}

pub(crate) fn resolve_canvas_cmd_style(cmd: &CanvasCommand) -> CanvasCmdStyle {
    match *cmd {
        CanvasCommand::FillRect { color, .. } | CanvasCommand::FillCircle { color, .. } => {
            CanvasCmdStyle::Fill(FillRule::NonZero, color)
        }
        CanvasCommand::FillPath {
            fill_rule, color, ..
        } => CanvasCmdStyle::Fill(to_lyon_fill_rule(fill_rule), color),
        CanvasCommand::StrokeRect {
            line_width, color, ..
        } => CanvasCmdStyle::Stroke {
            width: line_width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            color,
        },
        CanvasCommand::StrokeLine {
            line_width,
            line_cap,
            color,
            ..
        } => CanvasCmdStyle::Stroke {
            width: line_width,
            cap: to_lyon_line_cap(line_cap),
            join: LineJoin::Miter,
            color,
        },
        CanvasCommand::StrokePath {
            line_width,
            line_cap,
            line_join,
            color,
            ..
        } => CanvasCmdStyle::Stroke {
            width: line_width,
            cap: to_lyon_line_cap(line_cap),
            join: to_lyon_line_join(line_join),
            color,
        },
        CanvasCommand::SetTransform(_)
        | CanvasCommand::PushClip { .. }
        | CanvasCommand::PopClip
        | CanvasCommand::FillGradient { .. }
        | CanvasCommand::DrawText { .. }
        | CanvasCommand::DrawImage { .. }
        | CanvasCommand::FillRectsBatch { .. }
        | CanvasCommand::StrokePolyline { .. }
        | CanvasCommand::StrokeSegmentsBatch { .. }
        | CanvasCommand::DrawMarkersBatch { .. } => {
            CanvasCmdStyle::Fill(FillRule::NonZero, Color::TRANSPARENT)
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BoundaryAcc {
    n0: [f32; 2],
    n1: [f32; 2],
    count: u8,
    min_edge_len: f32,
}

impl BoundaryAcc {
    fn push(&mut self, n: [f32; 2], edge_len: f32) {
        if self.count == 0 {
            self.n0 = n;
            self.min_edge_len = edge_len;
        } else if self.count == 1 {
            self.n1 = n;
            self.min_edge_len = self.min_edge_len.min(edge_len);
        } else {
            self.min_edge_len = self.min_edge_len.min(edge_len);
        }
        self.count = self.count.saturating_add(1);
    }

    fn resolve_miter(&self) -> (bool, [f32; 2], bool) {
        if self.count == 0 {
            return (false, [0.0, 0.0], false);
        }
        if self.count == 1 {
            return (true, self.n0, false);
        }
        if self.count > 2 {
            let sum = [self.n0[0] + self.n1[0], self.n0[1] + self.n1[1]];
            let len = sum[0].hypot(sum[1]);
            let dir = if len > 1e-4 {
                [sum[0] / len, sum[1] / len]
            } else {
                self.n0
            };
            return (true, dir, false);
        }
        let dot = (self.n0[0] * self.n1[0] + self.n0[1] * self.n1[1]).clamp(-1.0, 1.0);
        let sum = [self.n0[0] + self.n1[0], self.n0[1] + self.n1[1]];
        let len = sum[0].hypot(sum[1]);
        if len <= 1e-4 {
            return (true, self.n0, false);
        }
        let half_cos = ((1.0 + dot) * 0.5)
            .max(0.0)
            .sqrt()
            .max(1.0 / MAX_MITER_SCALE);
        let scale = (1.0 / half_cos).min(MAX_MITER_SCALE);
        (true, [sum[0] / len * scale, sum[1] / len * scale], true)
    }
}

pub(crate) fn tessellate_aa_fill(
    path: &LyonPath,
    fill_rule: FillRule,
    rgba: [f32; 4],
    (phys_w, phys_h): (f32, f32),
    tess: &mut FillTessellator,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if rgba[3] <= 0.0 {
        return;
    }
    let mut raw: VertexBuffers<[f32; 2], u32> = VertexBuffers::with_capacity(128, 384);
    let opts = FillOptions::default()
        .with_fill_rule(fill_rule)
        .with_tolerance(AA_TOLERANCE_PHYS_PX);
    if tess
        .tessellate_path(
            path,
            &opts,
            &mut BuffersBuilder::new(&mut raw, |v: FillVertex| v.position().to_array()),
        )
        .is_err()
    {
        return;
    }
    emit_aa_fringe_from_physical_mesh(
        &raw.vertices,
        &raw.indices,
        (true, 1.0),
        rgba,
        (phys_w, phys_h),
        mesh,
    );
}

#[derive(Clone, Copy)]
pub(crate) struct AaStrokeTarget {
    pub(crate) rgba: [f32; 4],
    pub(crate) phys_size: (f32, f32),
}

pub(crate) fn tessellate_aa_scaled_stroke(
    local_path: &LyonPath,
    phys_tx: krui_style::Affine2,
    (line_width, cap, join, s_max): (f32, LineCap, LineJoin, f32),
    target: AaStrokeTarget,
    tess: &mut StrokeTessellator,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let AaStrokeTarget {
        rgba,
        phys_size: (phys_w, phys_h),
    } = target;
    if line_width <= 0.0 || rgba[3] <= 0.0 {
        return;
    }
    let tol = (AA_TOLERANCE_PHYS_PX / s_max).clamp(1e-4, 0.25);
    let opts = StrokeOptions::default()
        .with_tolerance(tol)
        .with_line_width(line_width)
        .with_line_cap(cap)
        .with_line_join(join);
    let mut raw: VertexBuffers<[f32; 2], u32> = VertexBuffers::with_capacity(128, 384);
    if tess
        .tessellate_path(
            local_path,
            &opts,
            &mut BuffersBuilder::new(&mut raw, |v: StrokeVertex| {
                let p = v.position();
                let (px, py) = phys_tx.transform_point(p.x, p.y);
                [px, py]
            }),
        )
        .is_err()
    {
        return;
    }
    emit_aa_fringe_from_physical_mesh(
        &raw.vertices,
        &raw.indices,
        (true, 1.0),
        rgba,
        (phys_w, phys_h),
        mesh,
    );
}

pub(crate) fn tessellate_aa_hairline_stroke(
    path: &LyonPath,
    (w_phys, cap, join): (f32, LineCap, LineJoin),
    rgba: [f32; 4],
    (phys_w, phys_h): (f32, f32),
    tess: &mut StrokeTessellator,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if w_phys <= 1e-4 || rgba[3] <= 0.0 {
        return;
    }
    let core_w = (w_phys - 1.0).max(MIN_HAIRLINE_CORE_PX);
    let skirt_w = 1.0_f32;
    let eff_alpha = (rgba[3] * (w_phys / (core_w + skirt_w)).clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let mut raw: VertexBuffers<[f32; 2], u32> = VertexBuffers::with_capacity(128, 384);
    let opts = StrokeOptions::default()
        .with_tolerance(AA_TOLERANCE_PHYS_PX)
        .with_line_width(core_w)
        .with_line_cap(cap)
        .with_line_join(join);
    if tess
        .tessellate_path(
            path,
            &opts,
            &mut BuffersBuilder::new(&mut raw, |v: StrokeVertex| v.position().to_array()),
        )
        .is_err()
    {
        return;
    }
    let color = [rgba[0], rgba[1], rgba[2], eff_alpha];
    emit_aa_fringe_from_physical_mesh(
        &raw.vertices,
        &raw.indices,
        (false, skirt_w),
        color,
        (phys_w, phys_h),
        mesh,
    );
}

mod fringe;
pub(crate) use self::fringe::emit_aa_fringe_from_physical_mesh;
