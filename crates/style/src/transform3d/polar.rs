//! 2x2 complex-rotor polar matrix interpolation and transform-list interpolation.

use super::algebra::TransformListRef;
use super::{Mat4, TransformLength, TransformOp, eval_ops_affine2_at_rect};
use crate::affine::{Affine2, fast_sin_cos_rad};
use crate::layout_rect::LayoutRect;
use crate::origin_axis::OriginAxis;
use std::ops::Mul;

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy)]
struct PolarDecomp2D {
    u: f32,
    v: f32,
    s00: f32,
    s01: f32,
    s11: f32,
    flip_x: f32,
    degenerate: bool,
}

fn polar_decompose_2x2(a: f32, b: f32, c: f32, d: f32) -> PolarDecomp2D {
    let det = f64::from(a) * f64::from(d) - f64::from(b) * f64::from(c);
    let flip_x = if det < 0.0 { -1.0 } else { 1.0 };
    let (pa, pb, pc, pd) = (a * flip_x, b * flip_x, c, d);
    let zx = f64::from(pa) + f64::from(pd);
    let zy = f64::from(pb) - f64::from(pc);
    let norm = (zx * zx + zy * zy).sqrt();
    if !norm.is_finite() || !det.is_finite() || norm <= 1e-6 || det.abs() <= 1e-6 {
        return PolarDecomp2D {
            u: 1.0,
            v: 0.0,
            s00: pa,
            s01: 0.5 * (pb + pc),
            s11: pd,
            flip_x,
            degenerate: true,
        };
    }
    let inv = 1.0 / norm;
    let (u, v) = ((zx * inv) as f32, (zy * inv) as f32);
    // S = R^T * P where R = [u -v; v u] => S is guaranteed symmetric.
    let s00 = u * pa + v * pb;
    let s01 = u * pc + v * pd;
    let s11 = -v * pc + u * pd;
    PolarDecomp2D {
        u,
        v,
        s00,
        s01,
        s11,
        flip_x,
        degenerate: false,
    }
}

/// Interpolates two 2D affine transforms via 2x2 polar decomposition (`A = R(theta) * S_sym`).
fn polar_lerp_affine2(a: Affine2, b: Affine2, t: f32) -> [f32; 6] {
    if t <= 0.0 {
        return [a.a, a.b, a.c, a.d, a.tx, a.ty];
    }
    if t >= 1.0 {
        return [b.a, b.b, b.c, b.d, b.tx, b.ty];
    }
    let pa = polar_decompose_2x2(a.a, a.b, a.c, a.d);
    let pb = polar_decompose_2x2(b.a, b.b, b.c, b.d);
    if pa.degenerate || pb.degenerate {
        return [
            lerp_f32(a.a, b.a, t),
            lerp_f32(a.b, b.b, t),
            lerp_f32(a.c, b.c, t),
            lerp_f32(a.d, b.d, t),
            lerp_f32(a.tx, b.tx, t),
            lerp_f32(a.ty, b.ty, t),
        ];
    }
    let dot = pa.u * pb.u + pa.v * pb.v;
    let cross = pa.u * pb.v - pa.v * pb.u;
    let delta_theta = cross.atan2(dot);
    let (sin_dt, cos_dt) = fast_sin_cos_rad(delta_theta * t);
    let u = pa.u * cos_dt - pa.v * sin_dt;
    let v = pa.u * sin_dt + pa.v * cos_dt;
    // Scale first column by flip sign inside stretch matrix when one endpoint reflects.
    let (s00, s10, s01, s11) = if pa.flip_x * pb.flip_x < 0.0 {
        (
            lerp_f32(pa.s00 * pa.flip_x, pb.s00 * pb.flip_x, t),
            lerp_f32(pa.s01 * pa.flip_x, pb.s01 * pb.flip_x, t),
            lerp_f32(pa.s01, pb.s01, t),
            lerp_f32(pa.s11, pb.s11, t),
        )
    } else {
        let s_sym01 = lerp_f32(pa.s01, pb.s01, t);
        let shared_flip = pa.flip_x;
        (
            lerp_f32(pa.s00, pb.s00, t) * shared_flip,
            s_sym01 * shared_flip,
            s_sym01,
            lerp_f32(pa.s11, pb.s11, t),
        )
    };
    let ra = u * s00 - v * s10;
    let rb = v * s00 + u * s10;
    let rc = u * s01 - v * s11;
    let rd = v * s01 + u * s11;
    [
        ra,
        rb,
        rc,
        rd,
        lerp_f32(a.tx, b.tx, t),
        lerp_f32(a.ty, b.ty, t),
    ]
}

fn try_lerp_inline(a: TransformListRef, b: TransformListRef, t: f32) -> Option<TransformListRef> {
    match (a, b) {
        (TransformListRef::Empty, TransformListRef::Empty) => Some(TransformListRef::Empty),
        (TransformListRef::Translate2d(ax, ay), TransformListRef::Translate2d(bx, by)) => Some(
            TransformListRef::Translate2d(ax.lerp(bx, t), ay.lerp(by, t)),
        ),
        (TransformListRef::Empty, TransformListRef::Translate2d(bx, by)) => {
            Some(TransformListRef::Translate2d(
                TransformLength::ZERO.lerp(bx, t),
                TransformLength::ZERO.lerp(by, t),
            ))
        }
        (TransformListRef::Translate2d(ax, ay), TransformListRef::Empty) => {
            Some(TransformListRef::Translate2d(
                ax.lerp(TransformLength::ZERO, t),
                ay.lerp(TransformLength::ZERO, t),
            ))
        }
        (
            TransformListRef::Trs2d {
                ops_mask: ma,
                tx: ax,
                ty: ay,
                rot_deg: ar,
                sx: asx,
                sy: asy,
            },
            TransformListRef::Trs2d {
                ops_mask: mb,
                tx: bx,
                ty: by,
                rot_deg: br,
                sx: bsx,
                sy: bsy,
            },
        ) if ma == mb => Some(TransformListRef::Trs2d {
            ops_mask: ma,
            tx: ax.lerp(bx, t),
            ty: ay.lerp(by, t),
            rot_deg: lerp_f32(ar, br, t),
            sx: lerp_f32(asx, bsx, t),
            sy: lerp_f32(asy, bsy, t),
        }),
        (
            TransformListRef::Empty,
            TransformListRef::Trs2d {
                ops_mask,
                tx,
                ty,
                rot_deg,
                sx,
                sy,
            },
        ) => Some(TransformListRef::Trs2d {
            ops_mask,
            tx: TransformLength::ZERO.lerp(tx, t),
            ty: TransformLength::ZERO.lerp(ty, t),
            rot_deg: lerp_f32(0.0, rot_deg, t),
            sx: lerp_f32(1.0, sx, t),
            sy: lerp_f32(1.0, sy, t),
        }),
        (
            TransformListRef::Trs2d {
                ops_mask,
                tx,
                ty,
                rot_deg,
                sx,
                sy,
            },
            TransformListRef::Empty,
        ) => Some(TransformListRef::Trs2d {
            ops_mask,
            tx: tx.lerp(TransformLength::ZERO, t),
            ty: ty.lerp(TransformLength::ZERO, t),
            rot_deg: lerp_f32(rot_deg, 0.0, t),
            sx: lerp_f32(sx, 1.0, t),
            sy: lerp_f32(sy, 1.0, t),
        }),
        _ => None,
    }
}

/// Interpolates two ordered [`TransformListRef`]s op-by-op when compatible or via 2D matrix polar lerp.
pub fn lerp_transform_list(
    a: TransformListRef,
    b: TransformListRef,
    box_w: f32,
    box_h: f32,
    t: f32,
) -> TransformListRef {
    if let Some(inline) = try_lerp_inline(a, b, t) {
        return inline;
    }
    a.with_ops(|oa| b.with_ops(|ob| lerp_op_slices(oa, ob, box_w, box_h, t)))
}

fn lerp_op_slices(
    oa: &[TransformOp],
    ob: &[TransformOp],
    box_w: f32,
    box_h: f32,
    t: f32,
) -> TransformListRef {
    if oa.is_empty() && ob.is_empty() {
        return TransformListRef::Empty;
    }
    if oa.is_empty() {
        return lerp_single_empty_side(ob, true, t);
    }
    if ob.is_empty() {
        return lerp_single_empty_side(oa, false, t);
    }
    if oa.len() == ob.len() && oa.iter().zip(ob.iter()).all(|(x, y)| same_variant(*x, *y)) {
        return lerp_matching_op_slices(oa, ob, t);
    }
    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: box_w,
        height: box_h,
    };
    let origin = (OriginAxis::Px(0.0), OriginAxis::Px(0.0));
    let a2 = eval_ops_affine2_at_rect(oa, rect, origin).unwrap_or_else(|| {
        oa.iter()
            .fold(Mat4::IDENTITY, |m, op| m.mul(op.to_mat4(box_w, box_h)))
            .to_affine2_projected()
    });
    let b2 = eval_ops_affine2_at_rect(ob, rect, origin).unwrap_or_else(|| {
        ob.iter()
            .fold(Mat4::IDENTITY, |m, op| m.mul(op.to_mat4(box_w, box_h)))
            .to_affine2_projected()
    });
    TransformListRef::Matrix2d(polar_lerp_affine2(a2, b2, t))
}

fn lerp_single_empty_side(ops: &[TransformOp], from_empty: bool, t: f32) -> TransformListRef {
    let mut stack_buf = [TransformOp::RotateZ(0.0); 8];
    if ops.len() <= stack_buf.len() {
        for (i, &op) in ops.iter().enumerate() {
            let id = op.matching_identity();
            stack_buf[i] = if from_empty {
                lerp_op(id, op, t)
            } else {
                lerp_op(op, id, t)
            };
        }
        return TransformListRef::from_ephemeral_ops(&stack_buf[..ops.len()]);
    }
    let mut out = Vec::with_capacity(ops.len());
    for &op in ops {
        let id = op.matching_identity();
        out.push(if from_empty {
            lerp_op(id, op, t)
        } else {
            lerp_op(op, id, t)
        });
    }
    TransformListRef::from_ephemeral_ops(&out)
}

fn same_variant(a: TransformOp, b: TransformOp) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}

fn lerp_matching_op_slices(oa: &[TransformOp], ob: &[TransformOp], t: f32) -> TransformListRef {
    let mut stack_buf = [TransformOp::RotateZ(0.0); 8];
    if oa.len() <= stack_buf.len() {
        for (i, (&x, &y)) in oa.iter().zip(ob.iter()).enumerate() {
            stack_buf[i] = lerp_op(x, y, t);
        }
        return TransformListRef::from_ephemeral_ops(&stack_buf[..oa.len()]);
    }
    let mut out = Vec::with_capacity(oa.len());
    for (&x, &y) in oa.iter().zip(ob.iter()) {
        out.push(lerp_op(x, y, t));
    }
    TransformListRef::from_ephemeral_ops(&out)
}

fn lerp_op(a: TransformOp, b: TransformOp, t: f32) -> TransformOp {
    match (a, b) {
        (TransformOp::Translate3d(ax, ay, az), TransformOp::Translate3d(bx, by, bz)) => {
            TransformOp::Translate3d(ax.lerp(bx, t), ay.lerp(by, t), lerp_f32(az, bz, t))
        }
        (TransformOp::Scale3d(ax, ay, az), TransformOp::Scale3d(bx, by, bz)) => {
            TransformOp::Scale3d(
                lerp_f32(ax, bx, t),
                lerp_f32(ay, by, t),
                lerp_f32(az, bz, t),
            )
        }
        (TransformOp::RotateZ(x), TransformOp::RotateZ(y)) => {
            TransformOp::RotateZ(lerp_f32(x, y, t))
        }
        (TransformOp::RotateX(x), TransformOp::RotateX(y)) => {
            TransformOp::RotateX(lerp_f32(x, y, t))
        }
        (TransformOp::RotateY(x), TransformOp::RotateY(y)) => {
            TransformOp::RotateY(lerp_f32(x, y, t))
        }
        (TransformOp::Rotate3d(ax, ay, az, aa), TransformOp::Rotate3d(bx, by, bz, ba)) => {
            TransformOp::Rotate3d(
                lerp_f32(ax, bx, t),
                lerp_f32(ay, by, t),
                lerp_f32(az, bz, t),
                lerp_f32(aa, ba, t),
            )
        }
        (TransformOp::Skew(ax, ay), TransformOp::Skew(bx, by)) => {
            TransformOp::Skew(lerp_f32(ax, bx, t), lerp_f32(ay, by, t))
        }
        (TransformOp::Perspective(x), TransformOp::Perspective(y)) => {
            TransformOp::Perspective(lerp_f32(x, y, t).max(1.0))
        }
        (TransformOp::Matrix2d(ma), TransformOp::Matrix2d(mb)) => {
            let a = Affine2 {
                a: ma[0],
                b: ma[1],
                c: ma[2],
                d: ma[3],
                tx: ma[4],
                ty: ma[5],
            };
            let b = Affine2 {
                a: mb[0],
                b: mb[1],
                c: mb[2],
                d: mb[3],
                tx: mb[4],
                ty: mb[5],
            };
            TransformOp::Matrix2d(polar_lerp_affine2(a, b, t))
        }
        (TransformOp::Matrix3d(ma), TransformOp::Matrix3d(mb)) => {
            let mut m = [0.0; 16];
            for i in 0..16 {
                m[i] = lerp_f32(ma[i], mb[i], t);
            }
            TransformOp::Matrix3d(m)
        }
        _ if t < 0.5 => a,
        _ => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform3d::store::{ephemeral_slot_count, static_interned_count, test_guard};

    #[test]
    fn continuous_2d_and_3d_transform_lerps_add_zero_static_interned_entries() {
        let _guard = test_guard();
        let rot = TransformListRef::from_ops(&[TransformOp::RotateZ(0.0)]);
        let rot_end = TransformListRef::from_ops(&[TransformOp::RotateZ(180.0)]);
        let complex_a = TransformListRef::from_ops(&[
            TransformOp::Perspective(800.0),
            TransformOp::RotateY(0.0),
        ]);
        let complex_b = TransformListRef::from_ops(&[
            TransformOp::Perspective(800.0),
            TransformOp::RotateY(60.0),
        ]);

        let before = static_interned_count();
        let first_3d = lerp_transform_list(complex_a, complex_b, 120.0, 40.0, 0.25);
        for frame in 1..=2_500 {
            let t = (frame as f32) / 2_501.0;
            let cur2d = lerp_transform_list(rot, rot_end, 120.0, 40.0, t);
            assert!(matches!(cur2d, TransformListRef::Trs2d { .. }));
            let cur3d = lerp_transform_list(complex_a, complex_b, 120.0, 40.0, t);
            assert!(matches!(cur3d, TransformListRef::Ephemeral { .. }));
            cur3d.with_ops(|ops| assert_eq!(ops.len(), 2));
        }
        // Evicted first handle (after >2,048 ephemeral steps) must yield empty instead of aliasing slot 0.
        first_3d.with_ops(|ops| assert!(ops.is_empty(), "evicted handle must expire cleanly"));
        let after = static_interned_count();
        assert_eq!(
            after, before,
            "interpolated frames must never leak into static intern table"
        );
        assert!(ephemeral_slot_count() <= 2_048);
    }

    #[test]
    fn polar_lerp_preserves_determinant_across_180_deg_mismatch_fallback() {
        let _guard = test_guard();
        let a = TransformListRef::from_ops(&[
            TransformOp::RotateZ(0.0),
            TransformOp::Scale3d(1.0, 1.0, 1.0),
        ]);
        let b = TransformListRef::from_ops(&[
            TransformOp::RotateZ(180.0),
            TransformOp::Translate3d(TransformLength::px(40.0), TransformLength::ZERO, 0.0),
        ]);
        let mid = lerp_transform_list(a, b, 100.0, 100.0, 0.5);
        assert!(matches!(mid, TransformListRef::Matrix2d(_)));
        let af = mid
            .eval_affine2_at_rect(
                LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                (OriginAxis::Px(0.0), OriginAxis::Px(0.0)),
            )
            .expect("2d polar fallback must evaluate as Affine2");
        let det = af.a * af.d - af.b * af.c;
        assert!(
            (det - 1.0).abs() < 1e-4,
            "polar midpoint must preserve rotation det (~1.0), got det={det} (a={},b={},c={},d={})",
            af.a,
            af.b,
            af.c,
            af.d
        );
        assert!(
            (af.b.abs() - 1.0).abs() < 1e-4,
            "expected ~90deg midpoint rotation, b={}",
            af.b
        );
    }

    #[test]
    fn inline_roundtrip_matches_static_ops() {
        const STATIC_OPS: &[TransformOp] = &[
            TransformOp::Translate3d(
                TransformLength::px(12.0),
                TransformLength::percent(25.0),
                0.0,
            ),
            TransformOp::RotateZ(30.0),
            TransformOp::Scale3d(1.25, 0.75, 1.0),
        ];
        let s = TransformListRef::static_ref(STATIC_OPS);
        let d = TransformListRef::from_ops(STATIC_OPS);
        assert!(matches!(d, TransformListRef::Trs2d { .. }));
        assert_eq!(s, d);
    }
}
