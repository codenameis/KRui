//! Safe O(1) index-linked intrusive LRU cache with FNV-1a hashing and borrowed key probing.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Fast non-cryptographic 64-bit FNV-1a hasher with SplitMix64 avalanche finalizer.
pub(crate) struct Fnv1a64Hasher(u64);

impl Default for Fnv1a64Hasher {
    fn default() -> Self {
        Self(FNV_OFFSET_BASIS)
    }
}

impl Hasher for Fnv1a64Hasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
        self.0 = h;
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Computes the canonical 64-bit cache hash for `val` using [`Fnv1a64Hasher`].
#[inline]
pub(crate) fn hash_value<T: Hash + ?Sized>(val: &T) -> u64 {
    let mut h = Fnv1a64Hasher::default();
    val.hash(&mut h);
    h.finish()
}

#[derive(Default)]
pub(crate) struct U64PassThroughHasher(u64);

impl Hasher for U64PassThroughHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(FNV_PRIME) ^ (b as u64);
        }
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = i;
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

enum BucketSlot {
    One(usize),
    Many(Vec<usize>),
}

struct LruNode<K, V> {
    hash: u64,
    key: K,
    value: V,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Safe O(1) index-based intrusive LRU cache bounded to `capacity`, supporting borrowed hash lookup.
pub(crate) struct BoundedLruCache<K, V> {
    nodes: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    buckets: HashMap<u64, BucketSlot, BuildHasherDefault<U64PassThroughHasher>>,
    head: Option<usize>,
    tail: Option<usize>,
    len: usize,
    capacity: usize,
}

impl<K: Eq + Hash, V: Clone> BoundedLruCache<K, V> {
    pub(crate) fn with_capacity(cap: usize) -> Self {
        let capacity = cap.max(1);
        let init = capacity.min(64);
        Self {
            nodes: Vec::with_capacity(init),
            free: Vec::new(),
            buckets: HashMap::with_capacity_and_hasher(init, BuildHasherDefault::default()),
            head: None,
            tail: None,
            len: 0,
            capacity,
        }
    }

    pub(crate) fn trim_to_warm_floor(&mut self) {
        let cap = self.capacity;
        let warm_floor = (cap / 4).max(128).min(cap);
        self.set_capacity(warm_floor);
        self.set_capacity(cap);
        self.compact_storage();
    }

    fn compact_storage(&mut self) {
        if self.nodes.capacity() <= 256 || self.len.saturating_mul(4) >= self.nodes.capacity() {
            return;
        }
        let target_cap = self.len.saturating_mul(2).max(64);
        let mut new_nodes: Vec<Option<LruNode<K, V>>> = Vec::with_capacity(target_cap);
        let mut new_buckets: HashMap<u64, BucketSlot, BuildHasherDefault<U64PassThroughHasher>> =
            HashMap::with_capacity_and_hasher(target_cap, BuildHasherDefault::default());
        let mut cur = self.head;
        let mut prev_new: Option<usize> = None;
        while let Some(old_idx) = cur {
            let Some(mut node) = self.nodes[old_idx].take() else {
                break;
            };
            cur = node.next;
            let new_idx = new_nodes.len();
            node.prev = prev_new;
            node.next = None;
            if let Some(p) = prev_new
                && let Some(pn) = new_nodes[p].as_mut()
            {
                pn.next = Some(new_idx);
            }
            let hash = node.hash;
            new_nodes.push(Some(node));
            match new_buckets.get_mut(&hash) {
                None => {
                    new_buckets.insert(hash, BucketSlot::One(new_idx));
                }
                Some(slot) => {
                    let prev_slot = std::mem::replace(slot, BucketSlot::Many(Vec::new()));
                    match prev_slot {
                        BucketSlot::One(old) => *slot = BucketSlot::Many(vec![old, new_idx]),
                        BucketSlot::Many(mut list) => {
                            list.push(new_idx);
                            *slot = BucketSlot::Many(list);
                        }
                    }
                }
            }
            prev_new = Some(new_idx);
        }
        self.nodes = new_nodes;
        self.buckets = new_buckets;
        self.free.clear();
        self.free.shrink_to_fit();
        self.head = (!self.nodes.is_empty()).then_some(0);
        self.tail = prev_new;
        self.len = self.nodes.len();
    }

    pub(crate) fn set_capacity(&mut self, cap: usize) {
        self.capacity = cap.max(1);
        while self.len > self.capacity {
            if !self.pop_lru() {
                break;
            }
        }
        if self.len == 0 {
            self.nodes.clear();
            self.nodes.shrink_to_fit();
            self.free.clear();
            self.free.shrink_to_fit();
            self.buckets.clear();
            self.buckets.shrink_to_fit();
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.free.clear();
        self.buckets.clear();
        self.head = None;
        self.tail = None;
        self.len = 0;
    }

    pub(crate) fn clear_and_shrink(&mut self) {
        self.clear();
        self.nodes.shrink_to_fit();
        self.free.shrink_to_fit();
        self.buckets.shrink_to_fit();
    }

    pub(crate) fn get_and_touch(&mut self, key: &K) -> Option<V> {
        let hash = hash_value(key);
        self.get_and_touch_by_hash(hash, |k| k == key)
    }

    pub(crate) fn get_and_touch_by_hash(
        &mut self,
        hash: u64,
        mut matches: impl FnMut(&K) -> bool,
    ) -> Option<V> {
        let idx = self.find_idx(hash, &mut matches)?;
        self.move_to_front(idx);
        self.nodes[idx].as_ref().map(|n| n.value.clone())
    }

    pub(crate) fn touch_by_hash_ref(
        &mut self,
        hash: u64,
        mut matches: impl FnMut(&K) -> bool,
    ) -> Option<&V> {
        let idx = self.find_idx(hash, &mut matches)?;
        self.move_to_front(idx);
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    pub(crate) fn peek(&self, key: &K) -> Option<&V> {
        let hash = hash_value(key);
        self.peek_by_hash(hash, |k| k == key)
    }

    pub(crate) fn peek_by_hash(
        &self,
        hash: u64,
        mut matches: impl FnMut(&K) -> bool,
    ) -> Option<&V> {
        let idx = self.find_idx(hash, &mut matches)?;
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        let hash = hash_value(&key);
        if let Some(idx) = self.find_idx(hash, &mut |k| k == &key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                node.value = value;
            }
            self.move_to_front(idx);
            return;
        }
        while self.len >= self.capacity {
            if !self.pop_lru() {
                break;
            }
        }
        let idx = self.alloc_slot(LruNode {
            hash,
            key,
            value,
            prev: None,
            next: None,
        });
        self.bucket_insert(hash, idx);
        self.push_front(idx);
        self.len += 1;
    }

    fn find_idx(&self, hash: u64, matches: &mut impl FnMut(&K) -> bool) -> Option<usize> {
        match self.buckets.get(&hash)? {
            BucketSlot::One(idx) => {
                let node = self.nodes[*idx].as_ref()?;
                matches(&node.key).then_some(*idx)
            }
            BucketSlot::Many(list) => list.iter().copied().find(|&idx| {
                self.nodes[idx]
                    .as_ref()
                    .is_some_and(|node| matches(&node.key))
            }),
        }
    }

    fn alloc_slot(&mut self, node: LruNode<K, V>) -> usize {
        if let Some(idx) = self.free.pop() {
            self.nodes[idx] = Some(node);
            idx
        } else {
            let idx = self.nodes.len();
            self.nodes.push(Some(node));
            idx
        }
    }

    fn bucket_insert(&mut self, hash: u64, idx: usize) {
        match self.buckets.get_mut(&hash) {
            None => {
                self.buckets.insert(hash, BucketSlot::One(idx));
            }
            Some(slot) => {
                let prev = std::mem::replace(slot, BucketSlot::Many(Vec::new()));
                match prev {
                    BucketSlot::One(old) => *slot = BucketSlot::Many(vec![old, idx]),
                    BucketSlot::Many(mut list) => {
                        list.push(idx);
                        *slot = BucketSlot::Many(list);
                    }
                }
            }
        }
    }

    fn bucket_remove(&mut self, hash: u64, idx: usize) {
        let mut replace_with_one = None;
        let remove_entry = match self.buckets.get_mut(&hash) {
            None => false,
            Some(BucketSlot::One(cur)) => *cur == idx,
            Some(BucketSlot::Many(list)) => {
                if let Some(pos) = list.iter().position(|&x| x == idx) {
                    list.swap_remove(pos);
                }
                if list.len() == 1 {
                    replace_with_one = Some(list[0]);
                    false
                } else {
                    list.is_empty()
                }
            }
        };
        if remove_entry {
            self.buckets.remove(&hash);
        } else if let Some(only) = replace_with_one
            && let Some(slot) = self.buckets.get_mut(&hash)
        {
            *slot = BucketSlot::One(only);
        }
    }

    fn detach(&mut self, idx: usize) {
        let (prev, next) = match self.nodes[idx].as_mut() {
            Some(node) => (node.prev.take(), node.next.take()),
            None => return,
        };
        match prev {
            Some(p) => {
                if let Some(pn) = self.nodes[p].as_mut() {
                    pn.next = next;
                }
            }
            None => self.head = next,
        }
        match next {
            Some(n) => {
                if let Some(nn) = self.nodes[n].as_mut() {
                    nn.prev = prev;
                }
            }
            None => self.tail = prev,
        }
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes[idx].as_mut() {
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head {
            if let Some(hn) = self.nodes[h].as_mut() {
                hn.prev = Some(idx);
            }
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head != Some(idx) {
            self.detach(idx);
            self.push_front(idx);
        }
    }

    fn pop_lru(&mut self) -> bool {
        let Some(victim) = self.tail else {
            return false;
        };
        self.detach(victim);
        match self.nodes[victim].take() {
            Some(old) => {
                self.bucket_remove(old.hash, victim);
                self.free.push(victim);
                self.len -= 1;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Eq, PartialEq)]
    struct FixedHashKey {
        hash_val: u64,
        id: &'static str,
    }

    impl Hash for FixedHashKey {
        fn hash<H: Hasher>(&self, state: &mut H) {
            state.write_u64(self.hash_val);
        }
    }

    #[test]
    fn intrusive_lru_evicts_least_recently_used_and_touches_on_get() {
        let mut cache = BoundedLruCache::with_capacity(2);
        cache.insert("a", 1_u32);
        cache.insert("b", 2_u32);
        assert_eq!(cache.get_and_touch(&"a"), Some(1));
        cache.insert("c", 3_u32);
        assert_eq!(cache.peek(&"b"), None);
        assert_eq!(cache.peek(&"a"), Some(&1));
        assert_eq!(cache.peek(&"c"), Some(&3));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn intrusive_lru_handles_hash_collisions_and_borrowed_probes() {
        let mut cache = BoundedLruCache::with_capacity(4);
        let k1 = FixedHashKey {
            hash_val: 777,
            id: "first",
        };
        let k2 = FixedHashKey {
            hash_val: 777,
            id: "second",
        };
        let k3 = FixedHashKey {
            hash_val: 777,
            id: "third",
        };
        let h = hash_value(&k1);
        cache.insert(k1.clone(), 10_u32);
        cache.insert(k2.clone(), 20_u32);
        cache.insert(k3, 30_u32);
        assert_eq!(
            cache.get_and_touch_by_hash(h, |k| k.id == "second"),
            Some(20)
        );
        assert_eq!(cache.peek_by_hash(h, |k| k.id == "first"), Some(&10));
        assert_eq!(cache.peek_by_hash(h, |k| k.id == "third"), Some(&30));
    }

    #[test]
    fn lazy_lru_starts_compact_and_respects_set_capacity() {
        let mut cache: BoundedLruCache<u32, u32> = BoundedLruCache::with_capacity(4_096);
        assert!(cache.nodes.capacity() <= 64);
        assert!(cache.buckets.capacity() <= 128);
        for i in 0..100 {
            cache.insert(i, i * 10);
        }
        assert_eq!(cache.len, 100);
        cache.set_capacity(8);
        assert_eq!(cache.len, 8);
        assert_eq!(cache.capacity, 8);
        assert_eq!(cache.peek(&99), Some(&990));
        assert_eq!(cache.peek(&0), None);
    }

    #[test]
    fn trim_to_warm_floor_compacts_storage_and_preserves_lru_order() {
        let mut cache: BoundedLruCache<u32, u32> = BoundedLruCache::with_capacity(1_024);
        for i in 0..800 {
            cache.insert(i, i * 3);
        }
        let before_cap = cache.nodes.capacity();
        assert!(before_cap >= 800);
        cache.set_capacity(32);
        cache.trim_to_warm_floor();
        assert_eq!(cache.len(), 32);
        assert!(
            cache.nodes.capacity() < before_cap / 2,
            "expected compacted capacity: {before_cap} -> {}",
            cache.nodes.capacity()
        );
        assert_eq!(cache.get_and_touch(&799), Some(799 * 3));
        assert_eq!(cache.peek(&768), Some(&(768 * 3)));
        assert_eq!(cache.peek(&767), None);
        // Evicting next item must remove 768 (oldest) while keeping 799 (most recently touched).
        cache.insert(999, 999);
        assert_eq!(cache.peek(&768), None);
        assert_eq!(cache.peek(&799), Some(&(799 * 3)));
        assert_eq!(cache.peek(&999), Some(&999));
    }
}
