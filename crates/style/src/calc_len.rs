//! Bounded hash-indexed interner, canonical float equality, and non-linear CSS `calc()` lengths.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

pub(crate) const MAX_INTERNED_SLOTS: usize = 65_536;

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

struct InternEntry<T> {
    data: Arc<[T]>,
    generation: u16,
    key_hash: u64,
}

/// Fixed-capacity hash-indexed generational interner storing `Arc<[T]>`.
/// Handles pack `(gen: u16, slot_idx: u16)` in `u32` (`gen >= 1`, `0` reserved for empty).
pub(crate) struct BoundedSliceInterner<T> {
    slots: Vec<InternEntry<T>>,
    buckets: HashMap<u64, Vec<u32>>,
    max_slots: usize,
    evict_cursor: usize,
}

impl<T> Default for BoundedSliceInterner<T> {
    fn default() -> Self {
        Self::with_max_slots(MAX_INTERNED_SLOTS)
    }
}

impl<T> BoundedSliceInterner<T> {
    pub(crate) fn with_max_slots(max_slots: usize) -> Self {
        Self {
            slots: Vec::new(),
            buckets: HashMap::new(),
            max_slots: max_slots.clamp(1, MAX_INTERNED_SLOTS),
            evict_cursor: 0,
        }
    }

    pub(crate) fn get(&self, id: u32) -> Option<Arc<[T]>> {
        if id == 0 {
            return None;
        }
        let slot_idx = (id & 0xFFFF) as usize;
        let generation = (id >> 16) as u16;
        let entry = self.slots.get(slot_idx)?;
        (generation != 0 && entry.generation == generation).then(|| Arc::clone(&entry.data))
    }

    fn find_existing(
        &self,
        items: &[T],
        key_hash: u64,
        eq_fn: &impl Fn(&[T], &[T]) -> bool,
    ) -> Option<u32> {
        let indices = self.buckets.get(&key_hash)?;
        for &id in indices {
            let slot_idx = (id & 0xFFFF) as usize;
            let generation = (id >> 16) as u16;
            if self
                .slots
                .get(slot_idx)
                .is_some_and(|e| e.generation == generation && eq_fn(&e.data, items))
            {
                return Some(id);
            }
        }
        None
    }

    pub(crate) fn intern_evicting_with(
        &mut self,
        items: Vec<T>,
        key_hash: u64,
        eq_fn: impl Fn(&[T], &[T]) -> bool,
    ) -> Option<u32> {
        if let Some(hit) = self.find_existing(&items, key_hash, &eq_fn) {
            return Some(hit);
        }
        if self.slots.len() < self.max_slots {
            let slot_idx = self.slots.len();
            self.slots.push(InternEntry {
                data: Arc::from(items),
                generation: 1,
                key_hash,
            });
            let id = (1_u32 << 16) | (slot_idx as u32);
            self.buckets.entry(key_hash).or_default().push(id);
            return Some(id);
        }
        let slot_idx = self.evict_cursor % self.max_slots;
        self.evict_cursor = (slot_idx + 1) % self.max_slots;
        let entry = self.slots.get_mut(slot_idx)?;
        let old_id = ((entry.generation as u32) << 16) | (slot_idx as u32);
        let old_hash = entry.key_hash;
        if let Some(bucket) = self.buckets.get_mut(&old_hash) {
            bucket.retain(|&id| id != old_id);
            if bucket.is_empty() {
                self.buckets.remove(&old_hash);
            }
        }
        let next_gen = if entry.generation == u16::MAX {
            1
        } else {
            entry.generation + 1
        };
        entry.data = Arc::from(items);
        entry.generation = next_gen;
        entry.key_hash = key_hash;
        let new_id = ((next_gen as u32) << 16) | (slot_idx as u32);
        self.buckets.entry(key_hash).or_default().push(new_id);
        Some(new_id)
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
pub struct CalcLenRef(u32);

impl CalcLenRef {
    /// Empty sentinel handle.
    pub const EMPTY: Self = Self(0);

    #[inline]
    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub(crate) const fn raw_id(self) -> u32 {
        self.0
    }

    /// Interns an RPN instruction slice (`min`/`max`/`clamp` over `px` and `%`).
    pub fn from_ops(ops: Vec<CalcLenOp>) -> Self {
        if ops.is_empty() {
            return Self::EMPTY;
        }
        let key_hash = hash_ops(&ops);
        let mut store = calc_len_store().write().unwrap_or_else(|p| p.into_inner());
        Self(
            store
                .intern_evicting_with(ops, key_hash, |a, b| a == b)
                .unwrap_or(0),
        )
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
}

#[cfg(test)]
impl<T> BoundedSliceInterner<T> {
    fn intern_with(
        &mut self,
        items: Vec<T>,
        key_hash: u64,
        eq_fn: impl Fn(&[T], &[T]) -> bool,
    ) -> Option<u32> {
        if let Some(hit) = self.find_existing(&items, key_hash, &eq_fn) {
            return Some(hit);
        }
        if self.slots.len() >= self.max_slots {
            return None;
        }
        let slot_idx = self.slots.len();
        self.slots.push(InternEntry {
            data: Arc::from(items),
            generation: 1,
            key_hash,
        });
        let id = (1_u32 << 16) | (slot_idx as u32);
        self.buckets.entry(key_hash).or_default().push(id);
        Some(id)
    }

    fn len(&self) -> usize {
        self.slots.len()
    }
}

#[cfg(test)]
impl CalcLenRef {
    pub(crate) fn store_len() -> usize {
        calc_len_store().read().ok().map_or(0, |s| s.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_interner_preserves_live_handles_when_full() {
        let mut pool: BoundedSliceInterner<u32> = BoundedSliceInterner::with_max_slots(4);
        let id1 = pool.intern_with(vec![1], 1, |a, b| a == b).expect("slot 1");
        let id2 = pool.intern_with(vec![2], 2, |a, b| a == b).expect("slot 2");
        let id3 = pool.intern_with(vec![3], 3, |a, b| a == b).expect("slot 3");
        let id4 = pool.intern_with(vec![4], 4, |a, b| a == b).expect("slot 4");
        assert_eq!(pool.intern_with(vec![5], 5, |a, b| a == b), None);
        assert_eq!(pool.len(), 4);
        assert_eq!(pool.get(id1).as_deref(), Some(&[1][..]));
        assert_eq!(pool.get(id2).as_deref(), Some(&[2][..]));
        assert_eq!(pool.get(id3).as_deref(), Some(&[3][..]));
        assert_eq!(pool.get(id4).as_deref(), Some(&[4][..]));

        let expr = CalcLenRef::from_ops(vec![
            CalcLenOp::PctFraction(0.5),
            CalcLenOp::Px(40.0),
            CalcLenOp::Min(2),
        ]);
        assert!(CalcLenRef::store_len() >= 1);
        assert_eq!(expr.eval(200.0), 40.0);
        assert_eq!(expr.eval(60.0), 30.0);

        let mut evicting: BoundedSliceInterner<u32> = BoundedSliceInterner::with_max_slots(2);
        let e1 = evicting
            .intern_evicting_with(vec![10], 10, |a, b| a == b)
            .expect("e1");
        let e2 = evicting
            .intern_evicting_with(vec![20], 20, |a, b| a == b)
            .expect("e2");
        let e3 = evicting
            .intern_evicting_with(vec![30], 30, |a, b| a == b)
            .expect("e3");
        assert_eq!(evicting.get(e1), None);
        assert_eq!(evicting.get(e2).as_deref(), Some(&[20][..]));
        assert_eq!(evicting.get(e3).as_deref(), Some(&[30][..]));
    }
}
