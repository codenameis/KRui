//! Deferred text queueing, axis tick/meta helpers, ColorBar legend, and XYZ triad for 3D overlays.

use crate::chart3d_model::{Bar3dData, Camera3d, Chart3dDataset, Chart3dSpec, Surface3dData};
use crate::render_3d_pick::slice_bounds_f64;
use crate::theme::{ChartTheme, rgba};
use crate::tooltip::format_scalar_compact;
use krui_style::Color;
use krui_ui_types::{
    BatchRect, BatchSegment, CanvasContext2D, CanvasTextAlign, Size, apply_color_alpha,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Axis3dMeta {
    pub(crate) y_bounds: (f64, f64),
    pub(crate) x_ticks: Vec<(f32, String)>,
    pub(crate) z_ticks: Vec<(f32, String)>,
}

#[derive(Clone, Debug)]
pub(crate) struct DeferredText3d {
    pub(crate) text: String,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) size: f32,
    pub(crate) weight: u16,
    pub(crate) color: Color,
    pub(crate) align: CanvasTextAlign,
}

impl DeferredText3d {
    pub(crate) fn push(
        out: &mut Vec<Self>,
        text: impl Into<String>,
        (x, y): (f32, f32),
        (size, weight): (f32, u16),
        color: Color,
        align: CanvasTextAlign,
    ) {
        out.push(Self {
            text: text.into(),
            x,
            y,
            size,
            weight,
            color,
            align,
        });
    }
}

pub(crate) fn flush_deferred_texts(ctx: &mut CanvasContext2D, texts: &[DeferredText3d]) {
    for t in texts {
        ctx.draw_text_styled(&t.text, [t.x, t.y], (t.size, t.weight), t.color, t.align);
    }
}

pub(crate) fn compute_axis_3d_meta(spec: &Chart3dSpec, dataset: &Chart3dDataset) -> Axis3dMeta {
    Axis3dMeta {
        y_bounds: crate::render_3d_pick::resolve_chart3d_y_bounds(spec, dataset),
        x_ticks: collect_axis_ticks(dataset, true),
        z_ticks: collect_axis_ticks(dataset, false),
    }
}

pub(crate) fn collect_axis_ticks(dataset: &Chart3dDataset, is_x: bool) -> Vec<(f32, String)> {
    match dataset {
        Chart3dDataset::Surface(s) => surface_ticks(s, is_x),
        Chart3dDataset::Bar3d(b) => bar_ticks(b, is_x),
        Chart3dDataset::Scatter3d(sc) => {
            let vals = if is_x { sc.xs() } else { sc.zs() };
            let (lo, hi) = slice_bounds_f64(vals);
            (0..5)
                .map(|i| {
                    let frac = i as f32 / 4.0;
                    (
                        frac - 0.5,
                        format_scalar_compact(lo + (hi - lo) * f64::from(frac)),
                    )
                })
                .collect()
        }
    }
}

fn surface_ticks(s: &Surface3dData, is_x: bool) -> Vec<(f32, String)> {
    let (count, labels) = if is_x {
        (s.nx(), s.x_labels())
    } else {
        (s.nz(), s.z_labels())
    };
    let last = count.saturating_sub(1).max(1);
    (0..5)
        .map(|k| {
            let frac = k as f32 / 4.0;
            let idx = (frac * last as f32).round() as usize;
            (
                frac - 0.5,
                labels.get(idx).cloned().unwrap_or_else(|| format!("{idx}")),
            )
        })
        .collect()
}

fn bar_ticks(b: &Bar3dData, is_x: bool) -> Vec<(f32, String)> {
    let (count, labels) = if is_x {
        (b.cols(), b.col_labels())
    } else {
        (b.rows(), b.row_labels())
    };
    let n = count.max(1);
    (0..n)
        .map(|i| {
            (
                ((i as f32 + 0.5) / n as f32) - 0.5,
                labels.get(i).cloned().unwrap_or_else(|| format!("{i}")),
            )
        })
        .collect()
}

pub(crate) fn draw_colormap_bar(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    size: Size,
    theme: &ChartTheme,
    texts: &mut Vec<DeferredText3d>,
) {
    let bx = (size.width - 70.0).max(16.0);
    let top = 34.0_f32;
    let h = (size.height - 80.0).clamp(80.0, 250.0);
    let steps = 48;
    let step_h = h / steps as f32;
    let mut rects = Vec::with_capacity(steps);
    for i in 0..steps {
        let t = 1.0 - (i as f32 + 0.5) / steps as f32;
        rects.push(BatchRect {
            x: bx,
            y: top + i as f32 * step_h,
            w: 14.0,
            h: step_h + 0.5,
            color: spec.color_map.sample(t),
        });
    }
    ctx.fill_rects_batch(rects);
    ctx.stroke_rect(
        krui_style::LayoutRect {
            x: bx,
            y: top,
            width: 14.0,
            height: h,
        },
        1.0,
        apply_color_alpha(theme.axis.line, 0.9),
    );
    DeferredText3d::push(
        texts,
        &spec.y_title,
        (bx + 7.0, (top - 18.0).max(8.0)),
        (10.0, 700),
        theme.surface.foreground,
        CanvasTextAlign::Center,
    );
    let mut ticks = Vec::with_capacity(5);
    for i in 0..5 {
        let frac = i as f32 / 4.0;
        let py = top + (1.0 - frac) * h;
        let val = v_min + (v_max - v_min) * f64::from(frac);
        ticks.push(BatchSegment {
            x1: bx + 14.0,
            y1: py,
            x2: bx + 18.0,
            y2: py,
            color: theme.axis.line,
        });
        DeferredText3d::push(
            texts,
            format_scalar_compact(val),
            (bx + 21.0, py - 5.0),
            (9.5, 500),
            theme.axis.label,
            CanvasTextAlign::Left,
        );
    }
    ctx.stroke_segments_batch(ticks, 1.0);
}

pub(crate) fn draw_orientation_triad(
    ctx: &mut CanvasContext2D,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
    texts: &mut Vec<DeferredText3d>,
) {
    let anchor = [40.0_f32, (size.height - 38.0).max(44.0)];
    let (safe_yaw, safe_pitch, _) = cam.sanitized_pose();
    let yaw = safe_yaw.to_radians();
    let pitch = safe_pitch.clamp(5.0, 86.0).to_radians();
    let axes = [
        ([1.0_f32, 0.0, 0.0], rgba(0xef, 0x44, 0x44, 255), "X"),
        ([0.0, 1.0, 0.0], rgba(0x22, 0xc5, 0x5e, 255), "Y"),
        ([0.0, 0.0, 1.0], rgba(0x38, 0xbd, 0xf8, 255), "Z"),
    ];
    let badge_bg = if theme.is_dark {
        rgba(0x0f, 0x17, 0x2a, 165)
    } else {
        rgba(0xff, 0xff, 0xff, 200)
    };
    ctx.fill_circle(anchor[0], anchor[1], 32.0, badge_bg);
    ctx.stroke_circle(
        anchor[0],
        anchor[1],
        32.0,
        1.0,
        apply_color_alpha(theme.axis.line, 0.45),
    );
    ctx.fill_circle(anchor[0], anchor[1], 3.0, theme.axis.line);
    let mut segs = Vec::with_capacity(3);
    for (dir, col, lbl) in axes {
        let rx = dir[0] * yaw.cos() - dir[2] * yaw.sin();
        let rz = dir[0] * yaw.sin() + dir[2] * yaw.cos();
        let wy = dir[1] * pitch.cos() + rz * pitch.sin();
        segs.push(BatchSegment {
            x1: anchor[0],
            y1: anchor[1],
            x2: anchor[0] + rx * 18.0,
            y2: anchor[1] - wy * 18.0,
            color: col,
        });
        DeferredText3d::push(
            texts,
            lbl,
            (anchor[0] + rx * 25.0, anchor[1] - wy * 25.0 - 5.0),
            (9.0, 700),
            col,
            CanvasTextAlign::Center,
        );
    }
    ctx.stroke_segments_batch(segs, 1.8);
    DeferredText3d::push(
        texts,
        format!("Yaw {:.0}° · Pitch {:.0}°", cam.yaw_deg, cam.pitch_deg),
        (anchor[0].max(48.0), (anchor[1] - 46.0).max(8.0)),
        (9.5, 600),
        theme.axis.label,
        CanvasTextAlign::Center,
    );
}
