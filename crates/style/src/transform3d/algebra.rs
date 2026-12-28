//! Inline `TransformListRef` representation, `O(1)` static interning, bounded ephemeral
//! storage for 3D keyframe/transition steps, and 2x2 complex-rotor polar decomposition.

use super::store::{
    alloc_ephemeral_ops, read_ephemeral_ops, read_static_ops, try_intern_transform_ops,
};
use super::{eval_ops_affine2_at_rect, Mat4, TransformLength, TransformOp};
use crate::affine::{Affine2, Transform2D};
use crate::calc_len::f32_eq_canonical;
use crate::layout_rect::LayoutRect;
use crate::origin_axis::OriginAxis;
use std::ops::Mul;

const OP_TRANSLATE_2D: u8 = 0b001;
const OP_ROTATE_Z: u8 = 0b010;
const OP_SCALE_2D: u8 = 0b100;

/// `Copy` + `const`-constructible ordered transform list reference for `PaintStyle`.
#[derive(Clone, Copy, Debug, Default)]
pub enum TransformListRef {
    #[default]
    Empty,
    Static(&'static [TransformOp]),
    Translate2d(TransformLength, TransformLength),
    Trs2d {
        ops_mask: u8,
        tx: TransformLength,
        ty: TransformLength,
        rot_deg: f32,
        sx: f32,
        sy: f32,
    },
    Matrix2d([f32; 6]),
    Interned(u32),
    Ephemeral {
        slot: u32,
        generation: u64,
    },
}

fn try_pack_inline(ops: &[TransformOp]) -> Option<TransformListRef> {
    if ops.is_empty() {
        return Some(TransformListRef::Empty);
    }
    if ops.len() == 1 {
        return match ops[0] {
            TransformOp::Translate3d(tx, ty, tz) if tz.abs() <= 1e-6 => {
                Some(TransformListRef::Translate2d(tx, ty))
            }
            TransformOp::Matrix2d(m) => Some(TransformListRef::Matrix2d(m)),
            TransformOp::RotateZ(deg) => Some(TransformListRef::Trs2d {
                ops_mask: OP_ROTATE_Z,
                tx: TransformLength::ZERO,
                ty: TransformLength::ZERO,
                rot_deg: deg,
                sx: 1.0,
                sy: 1.0,
            }),
            TransformOp::Scale3d(sx, sy, sz) if (sz - 1.0).abs() <= 1e-6 => {
                Some(TransformListRef::Trs2d {
                    ops_mask: OP_SCALE_2D,
                    tx: TransformLength::ZERO,
                    ty: TransformLength::ZERO,
                    rot_deg: 0.0,
                    sx,
                    sy,
                })
            }
            _ => None,
        };
    }
    if ops.len() <= 3 {
        let mut idx = 0usize;
        let mut ops_mask = 0u8;
        let mut tx = TransformLength::ZERO;
        let mut ty = TransformLength::ZERO;
        let mut rot_deg = 0.0f32;
        let mut sx = 1.0f32;
        let mut sy = 1.0f32;
        if let Some(&TransformOp::Translate3d(lx, ly, tz)) = ops.get(idx)
            && tz.abs() <= 1e-6 {
                tx = lx;
                ty = ly;
                ops_mask |= OP_TRANSLATE_2D;
                idx += 1;
            }
        if let Some(&TransformOp::RotateZ(deg)) = ops.get(idx) {
            rot_deg = deg;
            ops_mask |= OP_ROTATE_Z;
            idx += 1;
        }
        if let Some(&TransformOp::Scale3d(scale_x, scale_y, sz)) = ops.get(idx)
            && (sz - 1.0).abs() <= 1e-6 {
                sx = scale_x;
                sy = scale_y;
                ops_mask |= OP_SCALE_2D;
                idx += 1;
            }
        if idx == ops.len() && ops_mask != 0 {
            return Some(TransformListRef::Trs2d {
                ops_mask,
                tx,
                ty,
                rot_deg,
                sx,
                sy,
            });
        }
    }
    None
}

impl TransformListRef {
    /// Creates a `const` static list reference.
    pub const fn static_ref(ops: &'static [TransformOp]) -> Self {
        if ops.is_empty() {
            Self::Empty
        } else {
            Self::Static(ops)
        }
    }

    /// Creates a `TransformListRef` from dynamic slice of ordered [`TransformOp`]s.
    pub fn from_ops(ops: &[TransformOp]) -> Self {
        if let Some(inline) = try_pack_inline(ops) {
            return inline;
        }
        if let Some(idx) = try_intern_transform_ops(ops) {
            return Self::Interned(idx);
        }
        Self::from_ephemeral_ops(ops)
    }

    /// Promotes a live ephemeral transform handle into static storage so paused/`forwards`
    /// animations are not evicted when the bounded ephemeral ring wraps around.
    #[must_use]
    pub fn promote_to_static(self) -> Self {
        let Self::Ephemeral { slot, generation } = self else {
            return self;
        };
        let Some(ops) = read_ephemeral_ops(slot, generation) else {
            return self;
        };
        Self::from_ops(&ops)
    }

    pub(super) fn from_ephemeral_ops(ops: &[TransformOp]) -> Self {
        if let Some(inline) = try_pack_inline(ops) {
            return inline;
        }
        let (slot, generation) = alloc_ephemeral_ops(ops);
        Self::Ephemeral { slot, generation }
    }

    #[inline]
    pub fn is_empty(self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Passes the underlying [`TransformOp`] slice without allocations or holding locks during `f`.
    pub fn with_ops<R>(self, f: impl FnOnce(&[TransformOp]) -> R) -> R {
        match self {
            Self::Empty => f(&[]),
            Self::Static(s) => f(s),
            Self::Translate2d(tx, ty) => {
                let single = [TransformOp::Translate3d(tx, ty, 0.0)];
                f(&single)
            }
            Self::Trs2d {
                ops_mask,
                tx,
                ty,
                rot_deg,
                sx,
                sy,
            } => {
                let mut buf = [TransformOp::RotateZ(0.0); 3];
                let mut len = 0usize;
                if (ops_mask & OP_TRANSLATE_2D) != 0 {
                    buf[len] = TransformOp::Translate3d(tx, ty, 0.0);
                    len += 1;
                }
                if (ops_mask & OP_ROTATE_Z) != 0 {
                    buf[len] = TransformOp::RotateZ(rot_deg);
                    len += 1;
                }
                if (ops_mask & OP_SCALE_2D) != 0 {
                    buf[len] = TransformOp::Scale3d(sx, sy, 1.0);
                    len += 1;
                }
                f(&buf[..len])
            }
            Self::Matrix2d(m) => {
                let single = [TransformOp::Matrix2d(m)];
                f(&single)
            }
            Self::Interned(idx) => match read_static_ops(idx) {
                Some(a) => f(&a),
                None => f(&[]),
            },
            Self::Ephemeral { slot, generation } => match read_ephemeral_ops(slot, generation) {
                Some(a) => f(&a),
                None => f(&[]),
            },
        }
    }

    /// Evaluates pure 2D transform lists directly into [`Affine2`] without 4x4 matrix construction.
    #[inline]
    pub fn eval_affine2_at_rect(
        self,
        rect: LayoutRect,
        origin: (OriginAxis, OriginAxis),
    ) -> Option<Affine2> {
        let ox = origin.0.resolve(rect.x, rect.width);
        let oy = origin.1.resolve(rect.y, rect.height);
        match self {
            Self::Empty => Some(Affine2::IDENTITY),
            Self::Translate2d(tx, ty) => Some(Affine2::translation(
                tx.resolve(rect.width),
                ty.resolve(rect.height),
            )),
            Self::Trs2d {
                tx,
                ty,
                rot_deg,
                sx,
                sy,
                ..
            } => Some(Affine2::from_transform2d_at_origin(
                Transform2D {
                    translate_x: tx.resolve(rect.width),
                    translate_y: ty.resolve(rect.height),
                    scale_x: sx,
                    scale_y: sy,
                    rotate_deg: rot_deg,
                    ..Transform2D::IDENTITY
                },
                ox,
                oy,
            )),
            Self::Matrix2d(m) => Some(Affine2::around_origin(m, ox, oy)),
            Self::Static(s) => eval_ops_affine2_at_rect(s, rect, origin),
            Self::Interned(_) | Self::Ephemeral { .. } => {
                self.with_ops(|ops| eval_ops_affine2_at_rect(ops, rect, origin))
            }
        }
    }

    /// Evaluates the full ordered 4x4 matrix around `transform-origin` relative to `rect`.
    pub fn eval_mat4_at_rect(self, rect: LayoutRect, origin: (OriginAxis, OriginAxis)) -> Mat4 {
        let px = origin.0.resolve(rect.x, rect.width);
        let py = origin.1.resolve(rect.y, rect.height);
        self.with_ops(|ops| {
            let mut m = Mat4::translation(px, py, 0.0);
            for &op in ops {
                m = m.mul(op.to_mat4(rect.width, rect.height));
            }
            m.mul(Mat4::translation(-px, -py, 0.0))
        })
    }
}

impl PartialEq for TransformListRef {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Static(a), Self::Static(b)) => a == b,
            (Self::Translate2d(ax, ay), Self::Translate2d(bx, by)) => ax == bx && ay == by,
            (Self::Matrix2d(a), Self::Matrix2d(b)) => a
                .iter()
                .zip(b.iter())
                .all(|(&x, &y)| f32_eq_canonical(x, y)),
            (
                Self::Trs2d {
                    ops_mask: ma,
                    tx: ax,
                    ty: ay,
                    rot_deg: ar,
                    sx: asx,
                    sy: asy,
                },
                Self::Trs2d {
                    ops_mask: mb,
                    tx: bx,
                    ty: by,
                    rot_deg: br,
                    sx: bsx,
                    sy: bsy,
                },
            ) if ma == mb => {
                ax == bx
                    && ay == by
                    && f32_eq_canonical(*ar, *br)
                    && f32_eq_canonical(*asx, *bsx)
                    && f32_eq_canonical(*asy, *bsy)
            }
            (Self::Interned(a), Self::Interned(b)) if a == b => true,
            _ => self.with_ops(|a| other.with_ops(|b| a == b)),
        }
    }
}
impl Eq for TransformListRef {}
