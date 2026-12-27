//! Dashed polyline splitting for batched 2D `<canvas>` stroke tessellation (`wgpu`).

pub(super) fn split_dashed_polyline(
    points: &[[f32; 2]],
    dash: &[f32],
    offset: f32,
) -> Vec<Vec<[f32; 2]>> {
    let mut valid_dash: Vec<f32> = dash
        .iter()
        .copied()
        .map(|d| if d.is_finite() && d > 0.0 { d } else { 0.0 })
        .collect();
    if valid_dash.len() % 2 == 1 {
        valid_dash.extend_from_within(..);
    }
    let cycle: f32 = valid_dash.iter().copied().sum();
    if !(cycle.is_finite() && cycle > 1e-4) {
        return vec![points.to_vec()];
    }
    let mut out = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let mut dist_in_cycle = if offset.is_finite() {
        offset.rem_euclid(cycle)
    } else {
        0.0
    };
    for seg in points.windows(2) {
        advance_dashed_segment(
            (seg[0], seg[1]),
            (&valid_dash, cycle),
            &mut dist_in_cycle,
            &mut cur,
            &mut out,
        );
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

fn dash_phase(dash: &[f32], mut dist: f32) -> (usize, bool, f32) {
    for (i, &len) in dash.iter().enumerate() {
        let seg_len = len.max(0.0);
        if dist < seg_len || i + 1 == dash.len() {
            return (i, i % 2 == 0, (seg_len - dist).max(1e-4));
        }
        dist -= seg_len;
    }
    (0, true, 1e6)
}

fn advance_dashed_segment(
    (a, b): ([f32; 2], [f32; 2]),
    (dash, cycle): (&[f32], f32),
    dist_in_cycle: &mut f32,
    cur: &mut Vec<[f32; 2]>,
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let seg_len = dx.hypot(dy);
    if !(seg_len.is_finite() && seg_len > 1e-4) || !(cycle.is_finite() && cycle > 1e-4) {
        return;
    }
    let mut t = 0.0_f32;
    let mut steps = 0_usize;
    while t < seg_len - 1e-4 && steps < 4096 {
        steps += 1;
        let (_idx, draw_on, rem) = dash_phase(dash, *dist_in_cycle);
        let adv = (seg_len - t).min(rem);
        let p0 = [a[0] + dx * (t / seg_len), a[1] + dy * (t / seg_len)];
        let p1 = [
            a[0] + dx * ((t + adv) / seg_len),
            a[1] + dy * ((t + adv) / seg_len),
        ];
        if draw_on {
            if cur.is_empty() {
                cur.push(p0);
            }
            cur.push(p1);
        } else if cur.len() >= 2 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
        t += adv;
        *dist_in_cycle = (*dist_in_cycle + adv) % cycle;
    }
}
