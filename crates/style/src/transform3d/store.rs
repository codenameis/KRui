//! Thread-safe `O(1)` static transform-list interning and bounded ephemeral ring storage.

use super::TransformOp;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

const EPHEMERAL_RING_CAP: usize = 2_048;

#[derive(Default)]
struct StaticListStore {
    entries: Vec<Arc<[TransformOp]>>,
    index_by_hash: HashMap<u64, Vec<u32>>,
}

#[derive(Clone, Default)]
struct EphemeralSlot {
    generation: u16,
    ops: Option<Arc<[TransformOp]>>,
}

struct EphemeralRingStore {
    slots: Vec<EphemeralSlot>,
    cursor: usize,
    round: u16,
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
    let f = |v: f32| {
        if v == 0.0 {
            0.0_f32.to_bits()
        } else {
            v.to_bits()
        }
    };
    let mut out = [0u32; 16];
    match op {
        TransformOp::Translate3d(x, y, z) => {
            out[0] = f(x.px);
            out[1] = f(x.pct);
            out[2] = f(y.px);
            out[3] = f(y.pct);
            out[4] = f(z);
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

pub(super) fn intern_transform_ops(ops: &[TransformOp]) -> u32 {
    let h = hash_transform_ops(ops);
    if let Ok(read) = static_store().read() {
        if let Some(bucket) = read.index_by_hash.get(&h) {
            for &idx in bucket {
                if read.entries[idx as usize].as_ref() == ops {
                    return idx;
                }
            }
        }
    }
    let mut write = static_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(bucket) = write.index_by_hash.get(&h) {
        for &idx in bucket {
            if write.entries[idx as usize].as_ref() == ops {
                return idx;
            }
        }
    }
    let idx = write.entries.len() as u32;
    write.entries.push(Arc::from(ops));
    write.index_by_hash.entry(h).or_default().push(idx);
    idx
}

pub(super) fn alloc_ephemeral_ops(ops: &[TransformOp]) -> (u16, u16) {
    let mut write = ephemeral_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if write.slots.len() < EPHEMERAL_RING_CAP {
        let slot = write.slots.len() as u16;
        let gen = 1_u16;
        write.slots.push(EphemeralSlot {
            generation: gen,
            ops: Some(Arc::from(ops)),
        });
        return (slot, gen);
    }
    let slot = write.cursor;
    write.cursor += 1;
    if write.cursor >= EPHEMERAL_RING_CAP {
        write.cursor = 0;
        write.round = write.round.wrapping_add(1).max(2);
    }
    let gen = write.round;
    write.slots[slot] = EphemeralSlot {
        generation: gen,
        ops: Some(Arc::from(ops)),
    };
    (slot as u16, gen)
}

pub(super) fn read_static_ops(idx: u32) -> Option<Arc<[TransformOp]>> {
    static_store()
        .read()
        .ok()
        .and_then(|st| st.entries.get(idx as usize).cloned())
}

pub(super) fn read_ephemeral_ops(slot: u16, gen: u16) -> Option<Arc<[TransformOp]>> {
    ephemeral_store().read().ok().and_then(|st| {
        let entry = st.slots.get(slot as usize)?;
        (entry.generation == gen)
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
