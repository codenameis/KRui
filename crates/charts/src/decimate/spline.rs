//! Fritsch-Carlson monotone cubic spline expansion for `decimate`.

/// Samples a Fritsch-Carlson monotone cubic spline through `pts` into `out` without overshoot.
pub fn expand_monotone_cubic(pts: &[[f32; 2]], out: &mut Vec<[f32; 2]>) {
    out.clear();
    let n = pts.len();
    if n <= 2 {
        out.extend_from_slice(pts);
        return;
    }
    let mut slopes = Vec::with_capacity(n - 1);
    for i in 0..(n - 1) {
        let dx = pts[i + 1][0] - pts[i][0];
        let dy = pts[i + 1][1] - pts[i][1];
        let m = if dx.abs() > 1e-4 { dy / dx } else { 0.0 };
        slopes.push(if m.is_finite() { m } else { 0.0 });
    }
    let mut tangents = vec![0.0_f32; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[n - 2];
    for i in 1..(n - 1) {
        let (m0, m1) = (slopes[i - 1], slopes[i]);
        if m0 * m1 > 0.0 {
            tangents[i] = 0.5 * (m0 + m1);
        }
    }
    clamp_monotone_tangents(&slopes, &mut tangents);
    const STEPS: usize = 5;
    out.push(pts[0]);
    for i in 0..(n - 1) {
        let (p0, p1) = (pts[i], pts[i + 1]);
        let dx = p1[0] - p0[0];
        let (t0, t1) = (tangents[i], tangents[i + 1]);
        for s in 1..=STEPS {
            let t = s as f32 / STEPS as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            let x = p0[0] + dx * t;
            let y = h00 * p0[1] + h10 * dx * t0 + h01 * p1[1] + h11 * dx * t1;
            out.push([x, y]);
        }
    }
}

fn clamp_monotone_tangents(slopes: &[f32], tangents: &mut [f32]) {
    for (i, &m) in slopes.iter().enumerate() {
        if !m.is_finite() || m.abs() <= 1e-6 {
            tangents[i] = 0.0;
            tangents[i + 1] = 0.0;
            continue;
        }
        let m64 = f64::from(m);
        let a = f64::from(tangents[i]) / m64;
        let b = f64::from(tangents[i + 1]) / m64;
        let scale = a.abs().max(b.abs());
        if !scale.is_finite() || scale == 0.0 {
            continue;
        }
        if scale > 3.0 {
            let (sa, sb) = (a / scale, b / scale);
            let h = sa * sa + sb * sb;
            let tau = 3.0 / (scale * h.sqrt());
            let t0 = (tau * a * m64) as f32;
            let t1 = (tau * b * m64) as f32;
            tangents[i] = if t0.is_finite() { t0 } else { 0.0 };
            tangents[i + 1] = if t1.is_finite() { t1 } else { 0.0 };
        } else {
            let h = a * a + b * b;
            if h > 9.0 {
                let tau = 3.0 / h.sqrt();
                tangents[i] = (tau * a * m64) as f32;
                tangents[i + 1] = (tau * b * m64) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotone_cubic_handles_extreme_slope_without_nan() {
        let mut out = Vec::new();
        expand_monotone_cubic(
            &[[0.0, 0.0], [1.0, 1e-5], [1.001, 1e32], [2.0, 1e32]],
            &mut out,
        );
        assert!(!out.is_empty());
        assert!(out.iter().all(|p| p[0].is_finite() && p[1].is_finite()));
    }
}
