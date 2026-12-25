//! Bounded hash-indexed interner, canonical float equality, and non-linear CSS `calc()` lengths.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

pub(crate) const MAX_INTERNED_SLOTS: usize = 4096;

/// Canonicalizes `-0.0` to `+0.0` and all `NaN` bit patterns to a single quiet `NaN`.
#[inline]
pub(crate) fn f32_canonical_bits(v: f32) -> u32 {
    if v.is_nan() {
        f32::NAN.to_bits()
    } else if v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    }
}

/// Reflexive, symmetric, transitive float comparison aligned with [`f32_canonical_bits`].
#[inline]
pub(crate) fn f32_eq_canonical(a: f32, b: f32) -> bool {
    f32_canonical_bits(a) == f32_canonical_bits(b)
}

#[inline]
pub(crate) fn hash_mix(h: &mut u64, val: u64) {
    *h = (*h ^ val).wrapping_mul(0x0100_0000_01b3);
}

/// Fixed-capacity (`MAX_INTERNED_SLOTS`) hash-indexed ring interner storing `Arc<[T]>`.
/// Slot indices are 1-based (`0` is reserved for empty sentinels).
pub(crate) struct BoundedSliceInterner<T> {
    slots: Vec<Arc<[T]>>,
    slot_hashes: Vec<u64>,
    buckets: HashMap<u64, Vec<u32>>,
    cursor: usize,
}

impl<T> Default for BoundedSliceInterner<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            slot_hashes: Vec::new(),
            buckets: HashMap::new(),
            cursor: 0,
        }
    }
}

impl<T> BoundedSliceInterner<T> {
    pub(crate) fn get(&self, id: u32) -> Option<Arc<[T]>> {
        let slot = id.checked_sub(1)? as usize;
        self.slots.get(slot).cloned()
    }

    pub(crate) fn intern_with(
        &mut self,
        items: Vec<T>,
        key_hash: u64,
        eq_fn: impl Fn(&[T], &[T]) -> bool,
    ) -> u32 {
        if let Some(indices) = self.buckets.get(&key_hash) {
            for &id in indices {
                if self
                    .slots
                    .get((id - 1) as usize)
                    .is_some_and(|existing| eq_fn(existing, &items))
                {
                    return id;
                }
            }
        }
        let arc: Arc<[T]> = Arc::from(items);
        let id = if self.slots.len() < MAX_INTERNED_SLOTS {
            let slot_idx = self.slots.len();
            self.slots.push(arc);
            self.slot_hashes.push(key_hash);
            (slot_idx + 1) as u32
        } else {
            let slot_idx = self.cursor % MAX_INTERNED_SLOTS;
            self.cursor = self.cursor.wrapping_add(1);
            let old_id = (slot_idx + 1) as u32;
            let old_hash = self.slot_hashes[slot_idx];
            if let Some(bucket) = self.buckets.get_mut(&old_hash) {
                bucket.retain(|&entry| entry != old_id);
                if bucket.is_empty() {
                    self.buckets.remove(&old_hash);
                }
            }
            self.slots[slot_idx] = arc;
            self.slot_hashes[slot_idx] = key_hash;
            old_id
        };
        self.buckets.entry(key_hash).or_default().push(id);
        id
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
}

/// Reverse-Polish instruction for deferred CSS length math (`calc`, `min`, `max`, `clamp`).
#[derive(Clone, Copy, Debug)]
pub enum CalcLenOp {
    Px(f32),
    PctFraction(f32),
    Add,
    Sub,
    Mul(f32),
    Min(u16),
    Max(u16),
    Clamp,
}

impl PartialEq for CalcLenOp {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Px(a), Self::Px(b))
            | (Self::PctFraction(a), Self::PctFraction(b))
            | (Self::Mul(a), Self::Mul(b)) => f32_eq_canonical(a, b),
            (Self::Add, Self::Add) | (Self::Sub, Self::Sub) | (Self::Clamp, Self::Clamp) => true,
            (Self::Min(a), Self::Min(b)) | (Self::Max(a), Self::Max(b)) => a == b,
            _ => false,
        }
    }
}
impl Eq for CalcLenOp {}

impl Hash for CalcLenOp {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match *self {
            Self::Px(v) | Self::PctFraction(v) | Self::Mul(v) => {
                f32_canonical_bits(v).hash(state);
            }
            Self::Min(n) | Self::Max(n) => n.hash(state),
            Self::Add | Self::Sub | Self::Clamp => {}
        }
    }
}

fn hash_ops(ops: &[CalcLenOp]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    hash_mix(&mut h, ops.len() as u64);
    for op in ops {
        match *op {
            CalcLenOp::Px(v) => {
                hash_mix(&mut h, 1);
                hash_mix(&mut h, f32_canonical_bits(v) as u64);
            }
            CalcLenOp::PctFraction(v) => {
                hash_mix(&mut h, 2);
                hash_mix(&mut h, f32_canonical_bits(v) as u64);
            }
            CalcLenOp::Add => hash_mix(&mut h, 3),
            CalcLenOp::Sub => hash_mix(&mut h, 4),
            CalcLenOp::Mul(s) => {
                hash_mix(&mut h, 5);
                hash_mix(&mut h, f32_canonical_bits(s) as u64);
            }
            CalcLenOp::Min(n) => {
                hash_mix(&mut h, 6);
                hash_mix(&mut h, u64::from(n));
            }
            CalcLenOp::Max(n) => {
                hash_mix(&mut h, 7);
                hash_mix(&mut h, u64::from(n));
            }
            CalcLenOp::Clamp => hash_mix(&mut h, 8),
        }
    }
    h
}

static CALC_LEN_INTERNER: OnceLock<RwLock<BoundedSliceInterner<CalcLenOp>>> = OnceLock::new();

fn calc_len_store() -> &'static RwLock<BoundedSliceInterner<CalcLenOp>> {
    CALC_LEN_INTERNER.get_or_init(|| RwLock::new(BoundedSliceInterner::default()))
}

/// Compact 4-byte handle to an interned non-linear CSS length expression (`0` = empty).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CalcLenRef(pub u32);

impl CalcLenRef {
    /// Interns an RPN instruction slice (`min`/`max`/`clamp` over `px` and `%`).
    pub fn from_ops(ops: Vec<CalcLenOp>) -> Self {
        if ops.is_empty() {
            return Self(0);
        }
        let key_hash = hash_ops(&ops);
        let mut store = calc_len_store().write().unwrap_or_else(|p| p.into_inner());
        Self(store.intern_with(ops, key_hash, |a, b| a == b))
    }

    /// Evaluates the expression against the element's laid-out `box_span` in logical pixels.
    #[must_use]
    pub fn eval(self, box_span: f32) -> f32 {
        if self.0 == 0 || !box_span.is_finite() {
            return 0.0;
        }
        let Some(ops) = calc_len_store().read().ok().and_then(|s| s.get(self.0)) else {
            return 0.0;
        };
        let mut stack: Vec<f32> = Vec::with_capacity(8);
        for &op in ops.iter() {
            match op {
                CalcLenOp::Px(p) => stack.push(p),
                CalcLenOp::PctFraction(f) => stack.push(f * box_span),
                CalcLenOp::Add => {
                    let b = stack.pop().unwrap_or(0.0);
                    let a = stack.pop().unwrap_or(0.0);
                    stack.push(a + b);
                }
                CalcLenOp::Sub => {
                    let b = stack.pop().unwrap_or(0.0);
                    let a = stack.pop().unwrap_or(0.0);
                    stack.push(a - b);
                }
                CalcLenOp::Mul(s) => {
                    let a = stack.pop().unwrap_or(0.0);
                    stack.push(a * s);
                }
                CalcLenOp::Min(n) => {
                    let mut acc = f32::INFINITY;
                    for _ in 0..n {
                        acc = acc.min(stack.pop().unwrap_or(f32::INFINITY));
                    }
                    stack.push(if acc.is_finite() { acc } else { 0.0 });
                }
                CalcLenOp::Max(n) => {
                    let mut acc = f32::NEG_INFINITY;
                    for _ in 0..n {
                        acc = acc.max(stack.pop().unwrap_or(f32::NEG_INFINITY));
                    }
                    stack.push(if acc.is_finite() { acc } else { 0.0 });
                }
                CalcLenOp::Clamp => {
                    let hi = stack.pop().unwrap_or(0.0);
                    let val = stack.pop().unwrap_or(0.0);
                    let lo = stack.pop().unwrap_or(0.0);
                    stack.push(val.min(hi).max(lo));
                }
            }
        }
        stack.pop().filter(|v| v.is_finite()).unwrap_or(0.0)
    }

    #[cfg(test)]
    pub(crate) fn store_len() -> usize {
        calc_len_store().read().ok().map_or(0, |s| s.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_interner_caps_at_4096_and_evicts_old_hash_entries() {
        let mut pool: BoundedSliceInterner<u32> = BoundedSliceInterner::default();
        for i in 0..5_000_u32 {
            let _ = pool.intern_with(vec![i], u64::from(i), |a, b| a == b);
        }
        assert_eq!(pool.len(), MAX_INTERNED_SLOTS);
        assert!(pool.buckets.len() <= MAX_INTERNED_SLOTS);

        let expr = CalcLenRef::from_ops(vec![
            CalcLenOp::PctFraction(0.5),
            CalcLenOp::Px(40.0),
            CalcLenOp::Min(2),
        ]);
        assert!(CalcLenRef::store_len() >= 1);
        assert_eq!(expr.eval(200.0), 40.0);
        assert_eq!(expr.eval(60.0), 30.0);
    }
}
