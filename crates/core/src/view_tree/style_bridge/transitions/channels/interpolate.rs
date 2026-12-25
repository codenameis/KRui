//! Box decoration, gradient interpolation, and running paint-slot synchronization.

use super::super::{RunningPaintSlot, SlotTiming};
use super::TransitionChannelValue;
use krui_style::{
    lerp_color, lerp_f32, lerp_opt_conic, lerp_opt_linear, lerp_opt_radial, lerp_opt_shadow,
    paint_differs_on_mask, PaintStyle, ShadowStack, TransitionClause, TransitionMask,
};

pub(super) fn lerp_box_decor_channel(
    a: TransitionChannelValue,
    b: TransitionChannelValue,
    clamped_t: f32,
) -> TransitionChannelValue {
    use TransitionChannelValue::{BorderColor, BorderWidth, BoxShadow, Outline};
    match (a, b) {
        (
            BorderColor {
                primary: pa,
                sides: sa,
            },
            BorderColor {
                primary: pb,
                sides: sb,
            },
        ) => BorderColor {
            primary: lerp_color(pa, pb, clamped_t),
            sides: (sa.is_some() || sb.is_some()).then(|| {
                let fa = sa.unwrap_or([pa; 4]);
                let ta = sb.unwrap_or([pb; 4]);
                [0, 1, 2, 3].map(|i| lerp_color(fa[i], ta[i], clamped_t))
            }),
        },
        (
            BoxShadow {
                primary: pa,
                secondary: sa,
                stack: xa,
            },
            BoxShadow {
                primary: pb,
                secondary: sb,
                stack: xb,
            },
        ) => BoxShadow {
            primary: lerp_opt_shadow(pa, pb, clamped_t),
            secondary: lerp_opt_shadow(sa, sb, clamped_t),
            stack: ShadowStack::lerp(xa, xb, clamped_t),
        },
        (
            BorderWidth {
                width: wa,
                bottom_width: ba,
                style_mask: ma,
            },
            BorderWidth {
                width: wb,
                bottom_width: bb,
                style_mask: mb,
            },
        ) => {
            let bw = lerp_f32(wa, wb, clamped_t).max(0.0);
            BorderWidth {
                width: bw,
                bottom_width: lerp_f32(ba, bb, clamped_t).max(0.0),
                style_mask: if bw > 0.0 { ma | mb } else { 0 },
            }
        }
        (
            Outline {
                outline_color: oa,
                bottom_color: ba,
                outline_width: wa,
                outline_offset: fa,
            },
            Outline {
                outline_color: ob,
                bottom_color: bb,
                outline_width: wb,
                outline_offset: fb,
            },
        ) => Outline {
            outline_color: lerp_color(oa, ob, clamped_t),
            bottom_color: lerp_color(ba, bb, clamped_t),
            outline_width: lerp_f32(wa, wb, clamped_t).max(0.0),
            outline_offset: lerp_f32(fa, fb, clamped_t),
        },
        (_, target) => target,
    }
}

pub(super) fn lerp_gradient_channel(
    a: TransitionChannelValue,
    b: TransitionChannelValue,
    clamped_t: f32,
) -> TransitionChannelValue {
    let (
        TransitionChannelValue::Gradients {
            radial: ra,
            conic: ca,
            linear: la,
            bg_size_scale: sa,
            bg_position: pa,
        },
        TransitionChannelValue::Gradients {
            radial: rb,
            conic: cb,
            linear: lb,
            bg_size_scale: sb,
            bg_position: pb,
        },
    ) = (a, b)
    else {
        return b;
    };
    let bg_size_scale = match (sa, sb) {
        (Some(x), Some(y)) => Some((
            lerp_f32(x.0, y.0, clamped_t).max(0.0),
            lerp_f32(x.1, y.1, clamped_t).max(0.0),
        )),
        (Some(x), None) => Some((
            lerp_f32(x.0, 1.0, clamped_t).max(0.0),
            lerp_f32(x.1, 1.0, clamped_t).max(0.0),
        )),
        (None, Some(y)) => Some((
            lerp_f32(1.0, y.0, clamped_t).max(0.0),
            lerp_f32(1.0, y.1, clamped_t).max(0.0),
        )),
        (None, None) => None,
    };
    TransitionChannelValue::Gradients {
        radial: lerp_opt_radial(ra, rb, clamped_t),
        conic: lerp_opt_conic(ca, cb, clamped_t),
        linear: lerp_opt_linear(la, lb, clamped_t),
        bg_size_scale,
        bg_position: if clamped_t < 0.5 { pa } else { pb },
    }
}

pub(in crate::view_tree::style_bridge::transitions) fn sync_paint_slot(
    slots: &mut Vec<RunningPaintSlot>,
    bit: u16,
    prev_target: &PaintStyle,
    new_target: &PaintStyle,
    cl: Option<TransitionClause>,
    box_size: (f32, f32),
) {
    let existing_idx = slots.iter().position(|s| s.bit == bit);
    let Some(cl) = cl.filter(|c| c.duration_ms > 0 || c.delay_ms > 0) else {
        if let Some(i) = existing_idx {
            slots.remove(i);
        }
        return;
    };
    if let Some(idx) = existing_idx {
        let old = slots[idx];
        if !old.to.differs_from_paint(bit, new_target) {
            return;
        }
        let (_, eased) = old.timing.raw_and_eased();
        let cur = old.from.lerp(old.to, box_size, eased);
        let reversing = !old
            .reversing_adjusted_start
            .differs_from_paint(bit, new_target);
        let (reversing_adjusted_start, timing) = if reversing {
            (
                old.to,
                old.timing.reversed(cl.duration_ms, cl.delay_ms, cl.curve),
            )
        } else {
            (
                TransitionChannelValue::extract(prev_target, bit),
                SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
            )
        };
        slots[idx] = RunningPaintSlot {
            bit,
            from: cur,
            to: TransitionChannelValue::extract(new_target, bit),
            reversing_adjusted_start,
            timing,
        };
        return;
    }
    if paint_differs_on_mask(prev_target, new_target, TransitionMask(bit)) {
        slots.push(RunningPaintSlot::from_paint(
            bit,
            prev_target,
            new_target,
            prev_target,
            SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
        ));
    }
}
