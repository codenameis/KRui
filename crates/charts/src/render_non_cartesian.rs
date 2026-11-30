//! Non-Cartesian `Pie` / `Donut` and multi-axis `Radar` chart rendering.

use crate::data::{ChartDataset, PieSlice, RadarData, SeriesData};
use crate::ids::StrokeColor;
use crate::pane::ChartSpec;
use crate::scratch::RenderScratch;
use crate::style::{PieStyle, RadarStyle, SeriesSpec, SeriesStyle};
use crate::theme::ChartTheme;
use crate::tooltip::format_scalar_compact;
use krui_ui_types::{
    apply_color_alpha, BatchMarker, BatchSegment, CanvasContext2D, CanvasMarkerShape,
    CanvasStrokePaint, CanvasTextAlign, Size,
};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Draws `Pie`/`Donut` or `Radar` series when present in `spec`; returns `true` if drawn.
pub fn render_non_cartesian_charts(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    size: Size,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) -> bool {
    let mut rendered = false;
    for s in &spec.series {
        if !s.visibility.is_visible() {
            continue;
        }
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        if let (SeriesStyle::Pie(style), SeriesData::Pie(slices)) = (&s.style, data) {
            draw_pie_or_donut(ctx, slices, style, size, theme);
            rendered = true;
        }
    }
    if !rendered {
        rendered = render_radar_group(ctx, spec, dataset, size, theme, scratch);
    }
    rendered
}

fn draw_pie_or_donut(
    ctx: &mut CanvasContext2D,
    slices: &[PieSlice],
    style: &PieStyle,
    size: Size,
    theme: &ChartTheme,
) {
    let cx = size.width * 0.5;
    let cy = size.height * 0.5;
    let outer_r = (size.width.min(size.height) * 0.40).max(24.0);
    let inner_r = outer_r * style.inner_radius_ratio.clamp(0.0, 0.85);
    let total: f64 = slices.iter().map(|s| s.value.max(0.0)).sum();
    if total <= 1e-9 {
        return;
    }
    let gap_rad = (style.pad_px / outer_r.max(1.0)).clamp(0.0, 0.04);
    let mut start = -FRAC_PI_2;
    let steps = 20_usize;

    for (idx, sl) in slices.iter().enumerate() {
        let frac = (sl.value.max(0.0) / total) as f32;
        if frac <= 1e-4 {
            continue;
        }
        let sweep = frac * TAU;
        let a0 = start + gap_rad * 0.5;
        let a1 = (start + sweep - gap_rad * 0.5).max(a0 + 0.01);
        let fill = sl.color.unwrap_or_else(|| theme.series_color(idx));

        ctx.begin_path();
        if inner_r > 2.0 {
            ctx.move_to(cx + outer_r * a0.cos(), cy + outer_r * a0.sin());
            for s in 1..=steps {
                let t = a0 + (a1 - a0) * (s as f32 / steps as f32);
                ctx.line_to(cx + outer_r * t.cos(), cy + outer_r * t.sin());
            }
            for s in (0..=steps).rev() {
                let t = a0 + (a1 - a0) * (s as f32 / steps as f32);
                ctx.line_to(cx + inner_r * t.cos(), cy + inner_r * t.sin());
            }
            ctx.close_path();
        } else {
            ctx.move_to(cx, cy);
            for s in 0..=steps {
                let t = a0 + (a1 - a0) * (s as f32 / steps as f32);
                ctx.line_to(cx + outer_r * t.cos(), cy + outer_r * t.sin());
            }
            ctx.close_path();
        }
        ctx.fill_path(fill);
        start += sweep;
    }

    if inner_r > 20.0 && style.show_center_total.is_visible() {
        let total_txt = format_scalar_compact(total);
        ctx.draw_text_styled(
            &total_txt,
            cx,
            cy - 10.0,
            16.0,
            700,
            theme.surface.foreground,
            CanvasTextAlign::Center,
        );
        ctx.draw_text_styled(
            "TOTAL",
            cx,
            cy + 9.0,
            10.0,
            600,
            theme.surface.muted_foreground,
            CanvasTextAlign::Center,
        );
    }
}

fn render_radar_group(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    size: Size,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) -> bool {
    let radars: Vec<(&SeriesSpec, &RadarStyle, &RadarData)> = spec
        .series
        .iter()
        .filter(|s| s.visibility.is_visible())
        .filter_map(|s| match (&s.style, dataset.get(s.id)) {
            (SeriesStyle::Radar(rs), Some(SeriesData::Radar(rd))) => Some((s, rs, rd)),
            _ => None,
        })
        .collect();
    if radars.is_empty() {
        return false;
    }
    let axes = &radars[0].2.axes;
    let n = axes.len();
    if n < 3 {
        return false;
    }
    let max_val = radars
        .iter()
        .filter_map(|(_, _, r)| r.max_value)
        .chain(radars.iter().flat_map(|(_, _, r)| r.values.iter().copied()))
        .fold(1.0_f64, f64::max)
        .max(1e-6);

    let cx = size.width * 0.5;
    let cy = size.height * 0.5;
    let radius = (size.width.min(size.height) * 0.35).max(24.0);
    draw_radar_web(ctx, (cx, cy, radius), axes, theme, scratch);

    for &entry in &radars {
        draw_radar_series(ctx, (cx, cy, radius), max_val, entry, theme, scratch);
    }
    true
}

fn draw_radar_series(
    ctx: &mut CanvasContext2D,
    (cx, cy, radius): (f32, f32, f32),
    max_val: f64,
    (s, rs, rd): (&SeriesSpec, &RadarStyle, &RadarData),
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let n = rd.axes.len();
    let col = match &rs.color {
        StrokeColor::Solid(c) => *c,
        StrokeColor::ThemePalette(i) => theme.series_color(*i),
        _ => theme.series_color(s.palette_index),
    };
    let mut poly = Vec::with_capacity(n + 1);
    scratch.markers.clear();
    for i in 0..n {
        let v = rd.values.get(i).copied().unwrap_or(0.0).max(0.0);
        let frac = (v / max_val).clamp(0.0, 1.0) as f32;
        let ang = -FRAC_PI_2 + (i as f32) * TAU / (n as f32);
        let pt = [
            cx + radius * frac * ang.cos(),
            cy + radius * frac * ang.sin(),
        ];
        poly.push(pt);
        scratch.markers.push(BatchMarker {
            x: pt[0],
            y: pt[1],
            radius: rs.marker.radius.max(3.5),
            fill: col,
            stroke: theme.surface.background,
            stroke_width: 1.5,
        });
    }
    if let Some(&first) = poly.first() {
        poly.push(first);
    }
    ctx.begin_path();
    ctx.move_to(poly[0][0], poly[0][1]);
    for p in &poly[1..] {
        ctx.line_to(p[0], p[1]);
    }
    ctx.close_path();
    ctx.fill_path(apply_color_alpha(col, rs.fill_alpha.clamp(0.08, 0.65)));
    ctx.stroke_polyline(poly, rs.width.max(1.5), CanvasStrokePaint::Solid(col));
    let shape = rs
        .marker
        .shape
        .to_canvas_shape()
        .unwrap_or(CanvasMarkerShape::Circle);
    ctx.draw_markers_batch(shape, std::mem::take(&mut scratch.markers));
}

fn draw_radar_web(
    ctx: &mut CanvasContext2D,
    (cx, cy, radius): (f32, f32, f32),
    axes: &[String],
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let n = axes.len();
    scratch.segments.clear();
    for ring in 1..=4 {
        let r = radius * (ring as f32 / 4.0);
        for i in 0..n {
            let a0 = -FRAC_PI_2 + (i as f32) * TAU / (n as f32);
            let a1 = -FRAC_PI_2 + (((i + 1) % n) as f32) * TAU / (n as f32);
            scratch.segments.push(BatchSegment {
                x1: cx + r * a0.cos(),
                y1: cy + r * a0.sin(),
                x2: cx + r * a1.cos(),
                y2: cy + r * a1.sin(),
                color: theme.axis.grid,
            });
        }
    }
    for (i, label) in axes.iter().enumerate() {
        let a = -FRAC_PI_2 + (i as f32) * TAU / (n as f32);
        let ex = cx + radius * a.cos();
        let ey = cy + radius * a.sin();
        scratch.segments.push(BatchSegment {
            x1: cx,
            y1: cy,
            x2: ex,
            y2: ey,
            color: theme.axis.line,
        });
        let lx = cx + (radius + 14.0) * a.cos();
        let ly = cy + (radius + 14.0) * a.sin() - 6.0;
        let align = if a.cos() > 0.25 {
            CanvasTextAlign::Left
        } else if a.cos() < -0.25 {
            CanvasTextAlign::Right
        } else {
            CanvasTextAlign::Center
        };
        ctx.draw_text_styled(label, lx, ly, 11.0, 600, theme.axis.label, align);
    }
    ctx.stroke_segments_batch(std::mem::take(&mut scratch.segments), 1.0);
}
