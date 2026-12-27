//! Two-tier `@keyframes` and CSS `animation` model + interpolation helpers.

pub use crate::animation_spec::{
    AnimationDirection, AnimationFillMode, AnimationListRef, AnimationSpec, StaticAnimationSpec,
};
use crate::box_layout::LayoutStyle;
use crate::class_patch::{LayoutPatchOp, PaintPatchOp};
use crate::easing::{lerp_f32, TransitionCurve};
use crate::paint_style::PaintStyle;
use crate::transition::TransitionMask;
use crate::transition_lerp::interpolate_paint_with_size;

/// Single normalized keyframe stop (`0.0..=1.0`).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeStop {
    pub offset: f32,
    pub paint_ops: Vec<PaintPatchOp>,
    pub layout_ops: Vec<LayoutPatchOp>,
    /// Per-keyframe `animation-timing-function` governing the interval starting at this stop.
    pub easing: Option<TransitionCurve>,
}

/// Compiled `@keyframes <name>` definition across Tier-1 paint and Tier-2 layout properties.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframesDef {
    pub name: String,
    pub stops: Vec<KeyframeStop>,
    /// `true` when any stop mutates a Taffy [`LayoutStyle`] field (Tier-2 layout track).
    pub touches_layout: bool,
}

#[derive(Clone, Copy)]
enum StopChoice {
    Idx(usize),
    Implicit(f32),
}

impl StopChoice {
    fn offset(self, stops: &[KeyframeStop]) -> f32 {
        match self {
            Self::Idx(i) => stops[i].offset,
            Self::Implicit(o) => o,
        }
    }

    fn apply_paint(self, stops: &[KeyframeStop], base: &PaintStyle) -> PaintStyle {
        let mut out = *base;
        if let Self::Idx(i) = self {
            for &op in &stops[i].paint_ops {
                op.apply_to(&mut out);
            }
        }
        out
    }

    fn apply_layout(self, stops: &[KeyframeStop], base: &LayoutStyle) -> LayoutStyle {
        let mut out = *base;
        if let Self::Idx(i) = self {
            for &op in &stops[i].layout_ops {
                op.apply_to(&mut out);
            }
        }
        out
    }

    fn easing(self, stops: &[KeyframeStop]) -> Option<TransitionCurve> {
        match self {
            Self::Idx(i) => stops[i].easing,
            Self::Implicit(_) => None,
        }
    }
}

fn select_stop_interval(stops: &[KeyframeStop], t: f32) -> (StopChoice, StopChoice) {
    let first = stops[0].offset;
    let last_idx = stops.len() - 1;
    let last = stops[last_idx].offset;
    if t <= first {
        return if first <= 1e-5 {
            (StopChoice::Idx(0), StopChoice::Idx(0))
        } else {
            (StopChoice::Implicit(0.0), StopChoice::Idx(0))
        };
    }
    if t >= last {
        return if last >= 1.0 - 1e-5 {
            (StopChoice::Idx(last_idx), StopChoice::Idx(last_idx))
        } else {
            (StopChoice::Idx(last_idx), StopChoice::Implicit(1.0))
        };
    }
    let mut prev_idx = 0usize;
    let mut next_idx = last_idx;
    for (idx, stop) in stops.iter().enumerate() {
        if stop.offset <= t {
            prev_idx = idx;
        }
        if stop.offset > t {
            next_idx = idx;
            break;
        }
    }
    (StopChoice::Idx(prev_idx), StopChoice::Idx(next_idx))
}

/// Evaluates `def` at eased progress `t in [0.0, 1.0]` using linear interval pacing.
pub fn sample_keyframes(
    def: &KeyframesDef,
    base_paint: &PaintStyle,
    base_layout: &LayoutStyle,
    eased_t: f32,
) -> (PaintStyle, LayoutStyle) {
    sample_keyframes_with_timing(
        def,
        base_paint,
        base_layout,
        eased_t,
        TransitionCurve::Linear,
    )
}

/// Evaluates `def` at un-eased directed progress `t in [0.0, 1.0]` honoring W3C per-interval easing
/// and implicit `0%` / `100%` underlying stops when omitted.
pub fn sample_keyframes_with_timing(
    def: &KeyframesDef,
    base_paint: &PaintStyle,
    base_layout: &LayoutStyle,
    progress_t: f32,
    default_timing: TransitionCurve,
) -> (PaintStyle, LayoutStyle) {
    sample_keyframes_with_timing_and_size(
        def,
        base_paint,
        base_layout,
        progress_t,
        default_timing,
        (0.0, 0.0),
    )
}

/// Evaluates `def` with real element `(box_w, box_h)` for percentage transforms and corner radii.
pub fn sample_keyframes_with_timing_and_size(
    def: &KeyframesDef,
    base_paint: &PaintStyle,
    base_layout: &LayoutStyle,
    progress_t: f32,
    default_timing: TransitionCurve,
    box_size: (f32, f32),
) -> (PaintStyle, LayoutStyle) {
    if def.stops.is_empty() {
        return (*base_paint, *base_layout);
    }
    let t = progress_t.clamp(0.0, 1.0);
    let (prev, next) = select_stop_interval(&def.stops, t);
    let off_a = prev.offset(&def.stops);
    let off_b = next.offset(&def.stops);
    let span = (off_b - off_a).abs();
    let local_t = if span <= 1e-5 {
        0.0
    } else {
        let raw = ((t - off_a) / span).clamp(0.0, 1.0);
        prev.easing(&def.stops)
            .unwrap_or(default_timing)
            .sample(raw)
    };
    let paint_a = prev.apply_paint(&def.stops, base_paint);
    let paint_b = next.apply_paint(&def.stops, base_paint);
    let out_paint = if span <= 1e-5 {
        paint_a
    } else {
        interpolate_paint_with_size(&paint_a, &paint_b, TransitionMask::ALL, local_t, box_size)
    };
    if !def.touches_layout {
        return (out_paint, *base_layout);
    }
    let layout_a = prev.apply_layout(&def.stops, base_layout);
    let layout_b = next.apply_layout(&def.stops, base_layout);
    let out_layout = interpolate_layout_numeric(&layout_a, &layout_b, local_t);
    (out_paint, out_layout)
}

fn interpolate_layout_numeric(a: &LayoutStyle, b: &LayoutStyle, t: f32) -> LayoutStyle {
    let mut out = if t < 0.5 { *a } else { *b };
    out.width = lerp_dim(a.width, b.width, t);
    out.height = lerp_dim(a.height, b.height, t);
    out.min_width = lerp_dim(a.min_width, b.min_width, t);
    out.min_height = lerp_dim(a.min_height, b.min_height, t);
    out.max_width = lerp_dim(a.max_width, b.max_width, t);
    out.max_height = lerp_dim(a.max_height, b.max_height, t);
    out.gap = lerp_f32(a.gap, b.gap, t).max(0.0);
    out.set_padding_all_with_explicit(
        crate::transition_layout::lerp_edge_dims(
            a.effective_padding_dims(),
            b.effective_padding_dims(),
            t,
            true,
        ),
        a.explicit_flags.padding_explicit() || b.explicit_flags.padding_explicit(),
    );
    out.set_margin_all(crate::transition_layout::lerp_edge_dims(
        a.effective_margin_dims(),
        b.effective_margin_dims(),
        t,
        false,
    ));
    out
}

fn lerp_dim(
    a: crate::box_layout::Dimension,
    b: crate::box_layout::Dimension,
    t: f32,
) -> crate::box_layout::Dimension {
    use crate::box_layout::Dimension;
    match (a, b) {
        (Dimension::Px(x), Dimension::Px(y)) => Dimension::Px(lerp_f32(x, y, t).max(0.0)),
        (Dimension::Percent(x), Dimension::Percent(y)) => {
            Dimension::Percent(lerp_f32(x, y, t).max(0.0))
        }
        _ if t < 0.5 => a,
        _ => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::Transform2D;

    #[test]
    fn samples_compositor_keyframes_and_directions() {
        let def = KeyframesDef {
            name: "spin".into(),
            touches_layout: false,
            stops: vec![
                KeyframeStop {
                    offset: 0.0,
                    paint_ops: vec![PaintPatchOp::Transform(Transform2D::IDENTITY)],
                    layout_ops: Vec::new(),
                    easing: None,
                },
                KeyframeStop {
                    offset: 1.0,
                    paint_ops: vec![PaintPatchOp::Transform(Transform2D {
                        rotate_deg: 360.0,
                        ..Transform2D::IDENTITY
                    })],
                    layout_ops: Vec::new(),
                    easing: None,
                },
            ],
        };
        let (p, _) = sample_keyframes(&def, &PaintStyle::default(), &LayoutStyle::default(), 0.5);
        assert!((p.transform.rotate_deg - 180.0).abs() < 0.01);
    }
}
