//! Thread-safe `O(1)` static transform-list interning and bounded ephemeral ring storage.

use super::TransformOp;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

const EPHEMERAL_RING_CAP: usize = 2_048;
const MAX_STATIC_INTERN_ENTRIES: usize = 16_384;

#[derive(Default)]
struct StaticListStore {
    entries: Vec<Arc<[TransformOp]>>,
    index_by_hash: HashMap<u64, Vec<u32>>,
}

#[derive(Clone, Default)]
struct EphemeralSlot {
    generation: u64,
    ops: Option<Arc<[TransformOp]>>,
}

struct EphemeralRingStore {
    slots: Vec<EphemeralSlot>,
    cursor: usize,
    round: u64,
}

impl Default for EphemeralRingStore {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            cursor: 0,
            round: 2,
        }
    }
}

static STATIC_TRANSFORM_LISTS: OnceLock<RwLock<StaticListStore>> = OnceLock::new();
static EPHEMERAL_TRANSFORM_LISTS: OnceLock<RwLock<EphemeralRingStore>> = OnceLock::new();

fn static_store() -> &'static RwLock<StaticListStore> {
    STATIC_TRANSFORM_LISTS.get_or_init(|| RwLock::new(StaticListStore::default()))
}

fn ephemeral_store() -> &'static RwLock<EphemeralRingStore> {
    EPHEMERAL_TRANSFORM_LISTS.get_or_init(|| RwLock::new(EphemeralRingStore::default()))
}

struct FnvHasher(u64);
impl Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

fn op_raw_words(op: TransformOp) -> [u32; 16] {
    let f = crate::calc_len::f32_canonical_bits;
    let mut out = [0u32; 16];
    match op {
        TransformOp::Translate3d(x, y, z) => {
            out[0] = f(x.px);
            out[1] = f(x.pct);
            out[2] = x.calc.raw_id();
            out[3] = f(y.px);
            out[4] = f(y.pct);
            out[5] = y.calc.raw_id();
            out[6] = f(z);
        }
        TransformOp::Scale3d(x, y, z) => {
            out[0] = f(x);
            out[1] = f(y);
            out[2] = f(z);
        }
        TransformOp::RotateZ(a)
        | TransformOp::RotateX(a)
        | TransformOp::RotateY(a)
        | TransformOp::Perspective(a) => out[0] = f(a),
        TransformOp::Rotate3d(x, y, z, a) => {
            out[0] = f(x);
            out[1] = f(y);
            out[2] = f(z);
            out[3] = f(a);
        }
        TransformOp::Skew(ax, ay) => {
            out[0] = f(ax);
            out[1] = f(ay);
        }
        TransformOp::Matrix2d(m) => {
            for (i, &v) in m.iter().enumerate() {
                out[i] = f(v);
            }
        }
        TransformOp::Matrix3d(m) => {
            for (i, &v) in m.iter().enumerate() {
                out[i] = f(v);
            }
        }
    }
    out
}

fn hash_transform_ops(ops: &[TransformOp]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &op in ops {
        let mut s = FnvHasher(h);
        std::mem::discriminant(&op).hash(&mut s);
        h = s.0;
        for w in op_raw_words(op) {
            h ^= u64::from(w);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

pub(super) fn try_intern_transform_ops(ops: &[TransformOp]) -> Option<u32> {
    let h = hash_transform_ops(ops);
    if let Ok(read) = static_store().read()
        && let Some(bucket) = read.index_by_hash.get(&h) {
            for &idx in bucket {
                if read.entries[idx as usize].as_ref() == ops {
                    return Some(idx);
                }
            }
        }
    let mut write = static_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(bucket) = write.index_by_hash.get(&h) {
        for &idx in bucket {
            if write.entries[idx as usize].as_ref() == ops {
                return Some(idx);
            }
        }
    }
    if write.entries.len() >= MAX_STATIC_INTERN_ENTRIES {
        return None;
    }
    let idx = write.entries.len() as u32;
    write.entries.push(Arc::from(ops));
    write.index_by_hash.entry(h).or_default().push(idx);
    Some(idx)
}

pub(super) fn alloc_ephemeral_ops(ops: &[TransformOp]) -> (u32, u64) {
    let mut write = ephemeral_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if write.slots.len() < EPHEMERAL_RING_CAP {
        let slot = write.slots.len() as u32;
        let generation = 1_u64;
        write.slots.push(EphemeralSlot {
            generation,
            ops: Some(Arc::from(ops)),
        });
        return (slot, generation);
    }
    let slot = write.cursor;
    let generation = write.round;
    write.cursor += 1;
    if write.cursor >= EPHEMERAL_RING_CAP {
        write.cursor = 0;
        write.round = write.round.saturating_add(1);
    }
    write.slots[slot] = EphemeralSlot {
        generation,
        ops: Some(Arc::from(ops)),
    };
    (slot as u32, generation)
}

pub(super) fn read_static_ops(idx: u32) -> Option<Arc<[TransformOp]>> {
    static_store()
        .read()
        .ok()
        .and_then(|st| st.entries.get(idx as usize).cloned())
}

pub(super) fn read_ephemeral_ops(slot: u32, generation: u64) -> Option<Arc<[TransformOp]>> {
    ephemeral_store().read().ok().and_then(|st| {
        let entry = st.slots.get(slot as usize)?;
        (entry.generation == generation)
            .then(|| entry.ops.as_ref().cloned())
            .flatten()
    })
}

#[cfg(test)]
pub(super) fn static_interned_count() -> usize {
    static_store().read().map(|s| s.entries.len()).unwrap_or(0)
}

#[cfg(test)]
pub(super) fn ephemeral_slot_count() -> usize {
    ephemeral_store().read().map(|s| s.slots.len()).unwrap_or(0)
}

#[cfg(test)]
pub(super) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_ephemeral_ops_keeps_round_generation_on_last_slot_before_wrap() {
        let _g = test_guard();
        let op = [TransformOp::RotateZ(1.0)];
        let mut prev = (0_u32, 0_u64);
        let mut wrapped_zero = None;
        for _ in 0..(EPHEMERAL_RING_CAP * 2 + 2) {
            let cur = alloc_ephemeral_ops(&op);
            if cur.0 == 0 && prev.0 as usize == EPHEMERAL_RING_CAP - 1 {
                wrapped_zero = Some((prev, cur));
                break;
            }
            prev = cur;
        }
        let ((last_slot, last_gen), (zero_slot, zero_gen)) =
            wrapped_zero.expect("must observe wrap from last slot to slot 0");
        assert_eq!(last_slot as usize, EPHEMERAL_RING_CAP - 1);
        assert_eq!(zero_slot, 0);
        assert!(
            zero_gen > last_gen,
            "wrapped slot 0 generation {zero_gen} must exceed prior last slot {last_gen}"
        );
        // Second full wrap must keep slot CAP-1 on zero_gen (not prematurely bumped).
        let mut penultimate_gen = 0_u64;
        let mut final_slot_gen = 0_u64;
        for _ in 0..EPHEMERAL_RING_CAP {
            let (slot, generation) = alloc_ephemeral_ops(&op);
            if slot as usize == EPHEMERAL_RING_CAP - 2 {
                penultimate_gen = generation;
            } else if slot as usize == EPHEMERAL_RING_CAP - 1 {
                final_slot_gen = generation;
            }
        }
        assert_eq!(
            final_slot_gen, penultimate_gen,
            "last slot of ring must share round generation with penultimate slot"
        );
    }

    #[test]
    fn transform_hash_canonicalizes_zero_nan_and_distinguishes_calc_len() {
        let _g = test_guard();
        let neg_zero = [TransformOp::RotateZ(-0.0)];
        let pos_zero = [TransformOp::RotateZ(0.0)];
        assert_eq!(hash_transform_ops(&neg_zero), hash_transform_ops(&pos_zero));
        assert_eq!(
            try_intern_transform_ops(&neg_zero),
            try_intern_transform_ops(&pos_zero)
        );
        let nan_a = [TransformOp::RotateZ(f32::from_bits(0x7fc0_0001))];
        let nan_b = [TransformOp::RotateZ(f32::from_bits(0x7fc0_0042))];
        assert_eq!(nan_a, nan_b);
        assert_eq!(hash_transform_ops(&nan_a), hash_transform_ops(&nan_b));
        let calc_a = crate::calc_len::CalcLenRef::from_ops(vec![
            crate::calc_len::CalcLenOp::Px(10.0),
            crate::calc_len::CalcLenOp::PctFraction(0.5),
            crate::calc_len::CalcLenOp::Min(2),
        ]);
        let calc_b = crate::calc_len::CalcLenRef::from_ops(vec![
            crate::calc_len::CalcLenOp::Px(20.0),
            crate::calc_len::CalcLenOp::PctFraction(0.5),
            crate::calc_len::CalcLenOp::Min(2),
        ]);
        let op_a = [TransformOp::Translate3d(
            crate::transform3d::TransformLength::calc_expr(calc_a),
            crate::transform3d::TransformLength::ZERO,
            0.0,
        )];
        let op_b = [TransformOp::Translate3d(
            crate::transform3d::TransformLength::calc_expr(calc_b),
            crate::transform3d::TransformLength::ZERO,
            0.0,
        )];
        assert_ne!(hash_transform_ops(&op_a), hash_transform_ops(&op_b));
    }
}
