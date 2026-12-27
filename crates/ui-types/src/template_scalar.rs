//! DSL template condition, scalar arithmetic/relational helpers, and iterable traits.

use krui_signals::{Computed, ReadSignal, Signal};
use std::fmt;

/// Trait allowing `.krui` boolean conditions (`test={...}`, `disabled={...}`) to accept `bool`, `Signal<bool>`, or `Computed<bool>`.
pub trait KruiBoolCondition {
    /// Evaluates the boolean condition (subscribing if reactive).
    fn eval_krui_bool(&self) -> bool;
}

impl KruiBoolCondition for bool {
    fn eval_krui_bool(&self) -> bool {
        *self
    }
}

impl KruiBoolCondition for Signal<bool> {
    fn eval_krui_bool(&self) -> bool {
        self.try_get().unwrap_or(false)
    }
}

impl KruiBoolCondition for Computed<bool> {
    fn eval_krui_bool(&self) -> bool {
        self.as_signal().try_get().unwrap_or(false)
    }
}

impl KruiBoolCondition for ReadSignal<bool> {
    fn eval_krui_bool(&self) -> bool {
        self.try_get().unwrap_or(false)
    }
}

impl<E: 'static> KruiBoolCondition for ReadSignal<Option<E>> {
    fn eval_krui_bool(&self) -> bool {
        self.try_with(Option::is_some).unwrap_or(false)
    }
}

impl<T> KruiBoolCondition for Option<T> {
    fn eval_krui_bool(&self) -> bool {
        self.is_some()
    }
}

/// Scalar value produced by a `.krui` template expression (`bool`, `i64`, `f64`, or `String`).
#[derive(Clone, Debug)]
pub enum KruiTemplateScalar {
    /// Boolean scalar (`true` / `false`).
    Bool(bool),
    /// 64-bit signed integer scalar.
    Int(i64),
    /// 64-bit floating-point scalar.
    Float(f64),
    /// UTF-8 string scalar.
    Str(String),
}

impl fmt::Display for KruiTemplateScalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::Str(s) => f.write_str(s),
        }
    }
}

fn approx_f64_eq(a: f64, b: f64) -> bool {
    a == b || (a.is_finite() && b.is_finite() && (a - b).abs() <= f64::EPSILON)
}

impl PartialEq for KruiTemplateScalar {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => approx_f64_eq(*a, *b),
            (Self::Int(a), Self::Float(b)) => approx_f64_eq(*a as f64, *b),
            (Self::Float(a), Self::Int(b)) => approx_f64_eq(*a, *b as f64),
            (Self::Str(a), Self::Str(b)) => a == b,
            _ => false,
        }
    }
}

impl KruiBoolCondition for KruiTemplateScalar {
    fn eval_krui_bool(&self) -> bool {
        self.is_truthy()
    }
}

impl KruiTemplateScalar {
    /// Returns `true` if this scalar is truthy (`Bool(true)`).
    pub fn is_truthy(&self) -> bool {
        matches!(self, Self::Bool(true))
    }

    /// Converts numeric scalars (`Int` or `Float`) to `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(n) => Some(*n as f64),
            Self::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// Converts numeric scalars (`Int` or `Float`) to `f32`.
    pub fn as_f32(&self) -> f32 {
        self.as_f64().unwrap_or(0.0) as f32
    }

    /// Saturating unary negation (`-expr`); returns `0` / `0.0` on non-numeric scalars.
    pub fn checked_neg(self) -> Self {
        match self {
            Self::Int(n) => Self::Int(n.saturating_neg()),
            Self::Float(v) => Self::Float(-v),
            _ => Self::Int(0),
        }
    }

    /// Saturating addition (`lhs + rhs`), supporting `Int + Int`, `Float` promotion, and `Str` concatenation.
    pub fn checked_add(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => Self::Int(a.saturating_add(b)),
            (Self::Str(a), b) => Self::Str(format!("{a}{b}")),
            (a, Self::Str(b)) => Self::Str(format!("{a}{b}")),
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                Self::Float(l + r)
            }
        }
    }

    /// Saturating subtraction (`lhs - rhs`).
    pub fn checked_sub(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => Self::Int(a.saturating_sub(b)),
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                Self::Float(l - r)
            }
        }
    }

    /// Saturating multiplication (`lhs * rhs`).
    pub fn checked_mul(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => Self::Int(a.saturating_mul(b)),
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                Self::Float(l * r)
            }
        }
    }

    /// Non-panicking division (`lhs / rhs`), returning `0` / `0.0` on zero divisor or `i64::MIN / -1`.
    pub fn safe_div(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => {
                if b == 0 {
                    Self::Int(0)
                } else {
                    Self::Int(a.saturating_div(b))
                }
            }
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                if r == 0.0 || !r.is_finite() {
                    Self::Float(0.0)
                } else {
                    Self::Float(l / r)
                }
            }
        }
    }

    /// Non-panicking remainder (`lhs % rhs`), returning `0` / `0.0` on zero divisor.
    pub fn safe_rem(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => {
                if b == 0 {
                    Self::Int(0)
                } else {
                    Self::Int(a.wrapping_rem(b))
                }
            }
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                if r == 0.0 || !r.is_finite() {
                    Self::Float(0.0)
                } else {
                    Self::Float(l % r)
                }
            }
        }
    }

    /// Checked division (`lhs / rhs`), delegating to non-panicking [`Self::safe_div`].
    pub fn checked_div(self, rhs: Self) -> Self {
        self.safe_div(rhs)
    }

    /// Total, NaN-safe relational comparison (`<`, `<=`, `>`, `>=`) on scalar types.
    pub fn compare_ord(&self, rhs: &Self) -> std::cmp::Ordering {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Str(a), Self::Str(b)) => a.cmp(b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (lhs, rhs) => {
                let l = lhs.as_f64().unwrap_or(0.0);
                let r = rhs.as_f64().unwrap_or(0.0);
                l.total_cmp(&r)
            }
        }
    }
}

mod conversions;
pub use self::conversions::{
    with_krui_for_source, IntoKruiTemplateScalar, KruiIterableSource, KruiLoopItem,
};
