//! Evaluation, lowering, and algebraic reduction helpers for [`DeferredCalc`] and [`MathVal`].

use super::units::clamp_finite;
use super::{DeferredCalc, MathVal};

impl DeferredCalc {
    #[must_use]
    pub(crate) fn eval(&self, basis: f32) -> f32 {
        let v = match self {
            Self::Px(p) => *p,
            Self::PctFraction(f) => f * basis,
            Self::Add(a, b) => a.eval(basis) + b.eval(basis),
            Self::Sub(a, b) => a.eval(basis) - b.eval(basis),
            Self::Mul(a, s) => a.eval(basis) * *s,
            Self::Min(items) => items
                .iter()
                .map(|i| i.eval(basis))
                .fold(f32::INFINITY, f32::min),
            Self::Max(items) => items
                .iter()
                .map(|i| i.eval(basis))
                .fold(f32::NEG_INFINITY, f32::max),
            Self::Clamp(lo, val, hi) => {
                let lo_v = lo.eval(basis);
                let hi_v = hi.eval(basis);
                let v = val.eval(basis);
                v.min(hi_v).max(lo_v)
            }
        };
        if v.is_finite() { v } else { 0.0 }
    }

    #[must_use]
    pub(crate) fn try_fixed_px(&self) -> Option<f32> {
        if self.has_pct() {
            None
        } else {
            Some(self.eval(0.0))
        }
    }

    #[must_use]
    pub(crate) fn has_pct(&self) -> bool {
        match self {
            Self::Px(_) => false,
            Self::PctFraction(_) => true,
            Self::Add(a, b) | Self::Sub(a, b) => a.has_pct() || b.has_pct(),
            Self::Mul(a, _) => a.has_pct(),
            Self::Min(v) | Self::Max(v) => v.iter().any(Self::has_pct),
            Self::Clamp(a, b, c) => a.has_pct() || b.has_pct() || c.has_pct(),
        }
    }

    #[must_use]
    pub(crate) fn try_decompose_linear(&self) -> Option<(f32, f32)> {
        match self {
            Self::Px(p) => Some((*p, 0.0)),
            Self::PctFraction(f) => Some((0.0, f * 100.0)),
            Self::Add(a, b) => {
                let (ax, ap) = a.try_decompose_linear()?;
                let (bx, bp) = b.try_decompose_linear()?;
                Some((ax + bx, ap + bp))
            }
            Self::Sub(a, b) => {
                let (ax, ap) = a.try_decompose_linear()?;
                let (bx, bp) = b.try_decompose_linear()?;
                Some((ax - bx, ap - bp))
            }
            Self::Mul(a, s) => {
                let (ax, ap) = a.try_decompose_linear()?;
                Some((ax * *s, ap * *s))
            }
            Self::Min(_) | Self::Max(_) | Self::Clamp(..) => {
                (!self.has_pct()).then(|| (self.eval(0.0), 0.0))
            }
        }
    }

    #[must_use]
    pub(crate) fn to_style_calc_len(&self) -> krui_style::CalcLenRef {
        let mut ops = Vec::with_capacity(8);
        self.push_rpn(&mut ops);
        krui_style::CalcLenRef::from_ops(ops)
    }

    fn push_rpn(&self, out: &mut Vec<krui_style::CalcLenOp>) {
        use krui_style::CalcLenOp;
        match self {
            Self::Px(p) => out.push(CalcLenOp::Px(*p)),
            Self::PctFraction(f) => out.push(CalcLenOp::PctFraction(*f)),
            Self::Add(a, b) => {
                a.push_rpn(out);
                b.push_rpn(out);
                out.push(CalcLenOp::Add);
            }
            Self::Sub(a, b) => {
                a.push_rpn(out);
                b.push_rpn(out);
                out.push(CalcLenOp::Sub);
            }
            Self::Mul(a, s) => {
                a.push_rpn(out);
                out.push(CalcLenOp::Mul(*s));
            }
            Self::Min(items) => {
                for item in items {
                    item.push_rpn(out);
                }
                let n = u16::try_from(items.len()).unwrap_or(u16::MAX);
                out.push(CalcLenOp::Min(n));
            }
            Self::Max(items) => {
                for item in items {
                    item.push_rpn(out);
                }
                let n = u16::try_from(items.len()).unwrap_or(u16::MAX);
                out.push(CalcLenOp::Max(n));
            }
            Self::Clamp(lo, val, hi) => {
                lo.push_rpn(out);
                val.push_rpn(out);
                hi.push_rpn(out);
                out.push(CalcLenOp::Clamp);
            }
        }
    }
}

pub(super) fn combine_add_sub(a: MathVal, b: MathVal, add: bool) -> Option<MathVal> {
    match (a, b) {
        (MathVal::Num(x), MathVal::Num(y)) => {
            let res = if add { x + y } else { x - y };
            res.is_finite().then_some(MathVal::Num(res))
        }
        (MathVal::Dim(da), MathVal::Dim(db)) => {
            if let (Some(pa), Some(pb)) = (da.try_fixed_px(), db.try_fixed_px()) {
                let res = if add { pa + pb } else { pa - pb };
                res.is_finite()
                    .then_some(MathVal::Dim(DeferredCalc::Px(res)))
            } else {
                let node = if add {
                    DeferredCalc::Add(Box::new(da), Box::new(db))
                } else {
                    DeferredCalc::Sub(Box::new(da), Box::new(db))
                };
                Some(MathVal::Dim(node))
            }
        }
        _ => None,
    }
}

pub(super) fn combine_mul(a: MathVal, b: MathVal) -> Option<MathVal> {
    match (a, b) {
        (MathVal::Num(x), MathVal::Num(y)) => {
            let res = x * y;
            res.is_finite().then_some(MathVal::Num(clamp_finite(res)))
        }
        (MathVal::Dim(d), MathVal::Num(s)) | (MathVal::Num(s), MathVal::Dim(d)) => {
            if !s.is_finite() {
                return None;
            }
            if let Some(px) = d.try_fixed_px() {
                let res = px * s;
                res.is_finite()
                    .then_some(MathVal::Dim(DeferredCalc::Px(clamp_finite(res))))
            } else {
                Some(MathVal::Dim(DeferredCalc::Mul(Box::new(d), s)))
            }
        }
        _ => None,
    }
}

pub(super) fn combine_div(a: MathVal, b: MathVal) -> Option<MathVal> {
    let MathVal::Num(s) = b else {
        return None;
    };
    if !s.is_finite() || s == 0.0 {
        return None;
    }
    match a {
        MathVal::Num(x) => {
            let res = x / s;
            res.is_finite().then_some(MathVal::Num(clamp_finite(res)))
        }
        MathVal::Dim(d) => {
            if let Some(px) = d.try_fixed_px() {
                let res = px / s;
                res.is_finite()
                    .then_some(MathVal::Dim(DeferredCalc::Px(clamp_finite(res))))
            } else {
                let inv = 1.0 / s;
                inv.is_finite()
                    .then_some(MathVal::Dim(DeferredCalc::Mul(Box::new(d), inv)))
            }
        }
    }
}

pub(super) fn negate_val(v: MathVal) -> MathVal {
    match v {
        MathVal::Num(n) => MathVal::Num(-n),
        MathVal::Dim(DeferredCalc::Px(p)) => MathVal::Dim(DeferredCalc::Px(-p)),
        MathVal::Dim(DeferredCalc::PctFraction(f)) => MathVal::Dim(DeferredCalc::PctFraction(-f)),
        MathVal::Dim(d) => MathVal::Dim(DeferredCalc::Mul(Box::new(d), -1.0)),
    }
}

pub(super) fn reduce_min_max(is_min: bool, args: Vec<MathVal>) -> Option<MathVal> {
    if args.iter().all(|v| matches!(v, MathVal::Num(_))) {
        let mut best = if is_min {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
        for v in args {
            if let MathVal::Num(n) = v {
                best = if is_min { best.min(n) } else { best.max(n) };
            }
        }
        return Some(MathVal::Num(best));
    }
    let dims: Option<Vec<DeferredCalc>> = args.into_iter().map(MathVal::into_dim).collect();
    let dims = dims?;
    if dims.iter().all(|d| !d.has_pct()) {
        let mut best = if is_min {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
        for d in dims {
            let px = d.eval(0.0);
            best = if is_min { best.min(px) } else { best.max(px) };
        }
        return Some(MathVal::Dim(DeferredCalc::Px(best)));
    }
    let node = if is_min {
        DeferredCalc::Min(dims)
    } else {
        DeferredCalc::Max(dims)
    };
    Some(MathVal::Dim(node))
}

pub(super) fn reduce_clamp(lo: MathVal, val: MathVal, hi: MathVal) -> Option<MathVal> {
    if let (MathVal::Num(a), MathVal::Num(v), MathVal::Num(b)) = (&lo, &val, &hi) {
        return Some(MathVal::Num(v.min(*b).max(*a)));
    }
    let da = lo.into_dim()?;
    let dv = val.into_dim()?;
    let db = hi.into_dim()?;
    if !da.has_pct() && !dv.has_pct() && !db.has_pct() {
        return Some(MathVal::Dim(DeferredCalc::Px(
            dv.eval(0.0).min(db.eval(0.0)).max(da.eval(0.0)),
        )));
    }
    Some(MathVal::Dim(DeferredCalc::Clamp(
        Box::new(da),
        Box::new(dv),
        Box::new(db),
    )))
}
