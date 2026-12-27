//! Curve sampling, stop normalization, and cubic-bezier solving for CSS easing functions.

use super::{LinearStop, StepPosition};

pub(super) fn normalize_linear_stops(raw: &mut [(f32, Option<f32>)]) -> Vec<LinearStop> {
    if raw[0].1.is_none() {
        raw[0].1 = Some(0.0);
    }
    let mut max_in = raw[0].1.unwrap_or(0.0);
    for (_, pos) in raw.iter_mut() {
        if let Some(p) = pos {
            if *p < max_in {
                *p = max_in;
            } else {
                max_in = *p;
            }
        }
    }
    let last = raw.len() - 1;
    if raw[last].1.is_none() {
        raw[last].1 = Some(max_in.max(1.0));
    }
    let mut i = 0;
    while i < raw.len() {
        if raw[i].1.is_some() {
            i += 1;
            continue;
        }
        let prev_idx = i - 1;
        let next_idx = ((i + 1)..raw.len())
            .find(|&k| raw[k].1.is_some())
            .unwrap_or(last);
        let t0 = raw[prev_idx].1.unwrap_or(0.0);
        let t1 = raw[next_idx].1.unwrap_or(1.0);
        let span = (next_idx - prev_idx) as f32;
        for (offset, slot) in raw[i..next_idx].iter_mut().enumerate() {
            let frac = (i + offset - prev_idx) as f32 / span;
            slot.1 = Some(t0 + (t1 - t0) * frac);
        }
        i = next_idx + 1;
    }
    raw.iter()
        .map(|(y, t)| LinearStop {
            t: t.unwrap_or(0.0),
            y: *y,
        })
        .collect()
}

pub(super) fn sample_steps(count: u16, pos: StepPosition, t: f32, before: bool) -> f32 {
    if t.is_nan() {
        return 0.0;
    }
    if !t.is_finite() {
        return if t.is_sign_positive() { 1.0 } else { 0.0 };
    }
    let n = f64::from(count.max(1));
    let raw_prod = f64::from(t) * n;
    let nearest = raw_prod.round();
    let prod = if (nearest - raw_prod).abs() < 1e-6 {
        nearest
    } else {
        raw_prod
    };
    let mut step = prod.floor() as i32;
    if matches!(pos, StepPosition::JumpStart | StepPosition::JumpBoth) {
        step = step.saturating_add(1);
    }
    if before && (prod - prod.floor()).abs() < 1e-6 {
        step = step.saturating_sub(1);
    }
    if t >= 0.0 && step < 0 {
        step = 0;
    }
    let jumps = match pos {
        StepPosition::JumpStart | StepPosition::JumpEnd => i32::from(count.max(1)),
        StepPosition::JumpNone => i32::from(count.max(1)) - 1,
        StepPosition::JumpBoth => i32::from(count.max(1)).saturating_add(1),
    };
    if t <= 1.0 && step > jumps {
        step = jumps;
    }
    let denom = match pos {
        StepPosition::JumpStart | StepPosition::JumpEnd => n,
        StepPosition::JumpNone => f64::from(count.saturating_sub(1)).max(1.0),
        StepPosition::JumpBoth => n + 1.0,
    };
    (f64::from(step) / denom) as f32
}

pub(super) fn sample_linear_stops(stops: &[LinearStop], x: f32, before: bool) -> f32 {
    if !x.is_finite() {
        return if x.is_nan() || x.is_sign_negative() {
            0.0
        } else {
            1.0
        };
    }
    if stops.is_empty() {
        return x;
    }
    if stops.len() == 1 {
        return stops[0].y;
    }
    if x < stops[0].t {
        let dx = stops[1].t - stops[0].t;
        return if dx.abs() > 1e-6 {
            stops[0].y + (stops[1].y - stops[0].y) * ((x - stops[0].t) / dx)
        } else {
            stops[0].y
        };
    }
    let last = stops.len() - 1;
    if x > stops[last].t {
        let dx = stops[last].t - stops[last - 1].t;
        return if dx.abs() > 1e-6 {
            stops[last].y + (stops[last].y - stops[last - 1].y) * ((x - stops[last].t) / dx)
        } else {
            stops[last].y
        };
    }
    if before {
        if let Some(first_eq) = stops.iter().position(|s| (s.t - x).abs() <= 1e-6) {
            return stops[first_eq].y;
        }
    }
    let a = stops.iter().rposition(|s| s.t <= x).unwrap_or(0);
    if a == last {
        return stops[last].y;
    }
    let b = a + 1;
    let dx = stops[b].t - stops[a].t;
    if dx.abs() <= 1e-6 {
        stops[a].y
    } else {
        stops[a].y + (stops[b].y - stops[a].y) * ((x - stops[a].t) / dx)
    }
}

/// Linearly interpolates between two `f32` values (unclamped `t` preserves spring overshoot).
#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn cubic_bezier_coord(p1: f32, p2: f32, u: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
}

#[inline]
fn cubic_bezier_deriv(p1: f32, p2: f32, u: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * p1 + 6.0 * inv * u * (p2 - p1) + 3.0 * u * u * (1.0 - p2)
}

/// Evaluates a CSS `cubic-bezier(x1, y1, x2, y2)` easing curve at `target_x`.
pub fn solve_cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, target_x: f32) -> f32 {
    if target_x.is_nan() || target_x <= 0.0 {
        return 0.0;
    }
    if target_x >= 1.0 {
        return 1.0;
    }
    if !x1.is_finite() || !x2.is_finite() || !y1.is_finite() || !y2.is_finite() {
        return target_x;
    }
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let (mut lo, mut hi, mut u) = (0.0_f32, 1.0_f32, target_x);
    for _ in 0..8 {
        let err = cubic_bezier_coord(x1, x2, u) - target_x;
        if err.abs() < 1e-5 {
            return cubic_bezier_coord(y1, y2, u);
        }
        if err < 0.0 {
            lo = u;
        } else {
            hi = u;
        }
        let d = cubic_bezier_deriv(x1, x2, u);
        u = if d.abs() > 1e-5 {
            (u - err / d).clamp(lo, hi)
        } else {
            0.5 * (lo + hi)
        };
    }
    for _ in 0..8 {
        let err = cubic_bezier_coord(x1, x2, u) - target_x;
        if err.abs() < 1e-5 {
            break;
        }
        if err < 0.0 {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    cubic_bezier_coord(y1, y2, u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_steps_before_near_integer_does_not_double_decrement() {
        let got = sample_steps(10, StepPosition::JumpEnd, 0.7_f32, true);
        assert!(
            (got - 0.6).abs() < 1e-5,
            "expected 0.6 for count=10 JumpEnd t=0.7 before=true, got {got}"
        );
        let exact = sample_steps(10, StepPosition::JumpEnd, 0.7_f32, false);
        assert!(
            (exact - 0.7).abs() < 1e-5,
            "expected 0.7 for count=10 JumpEnd t=0.7 before=false, got {exact}"
        );
        let exact_hundred = sample_steps(100, StepPosition::JumpEnd, 0.29_f32, false);
        assert!(
            (exact_hundred - 0.29).abs() < 1e-5,
            "expected 0.29 for count=100 JumpEnd t=0.29 before=false, got {exact_hundred}"
        );
    }
}
