//! Unit-aware per-corner `border-radius` interpolation helper.

use crate::box_layout::CornerRadii;
use crate::easing::lerp_f32;
use crate::paint_style::PaintStyle;

pub(super) fn lerp_corner_radii_with_size(
    from: &PaintStyle,
    to: &PaintStyle,
    t: f32,
    (box_w, box_h): (f32, f32),
) -> (CornerRadii, u8) {
    let (a, b) = (from.effective_corner_radii(), to.effective_corner_radii());
    let av = [a.top_left, a.top_right, a.bottom_right, a.bottom_left];
    let bv = [b.top_left, b.top_right, b.bottom_right, b.bottom_left];
    let ref_dim = box_w.min(box_h);
    let can_resolve = ref_dim.is_finite() && ref_dim > 0.0;
    let mut out = [0.0_f32; 4];
    let mut mask = 0_u8;
    for i in 0..4 {
        let bit = 1_u8 << i;
        let a_pct = (from.corner_radii_pct_mask & bit) != 0;
        let b_pct = (to.corner_radii_pct_mask & bit) != 0;
        if a_pct == b_pct {
            out[i] = lerp_f32(av[i], bv[i], t).max(0.0);
            if a_pct {
                mask |= bit;
            }
        } else if can_resolve {
            let apx = if a_pct { av[i] * 0.01 * ref_dim } else { av[i] };
            let bpx = if b_pct { bv[i] * 0.01 * ref_dim } else { bv[i] };
            out[i] = lerp_f32(apx, bpx, t).max(0.0);
        } else if t < 0.5 {
            out[i] = av[i].max(0.0);
            if a_pct {
                mask |= bit;
            }
        } else {
            out[i] = bv[i].max(0.0);
            if b_pct {
                mask |= bit;
            }
        }
    }
    let cr = CornerRadii {
        top_left: out[0],
        top_right: out[1],
        bottom_right: out[2],
        bottom_left: out[3],
    };
    (cr, mask)
}
