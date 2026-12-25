//! Compact string interning pool (`AtomId`) and FNV-1a hashing for CSS identifiers.

use std::collections::HashMap;

/// Interned identifier handle into [`AtomPool`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct AtomId(pub(crate) u32);

impl AtomId {
    pub(crate) const INVALID: Self = Self(u32::MAX);
}

/// Well-known pre-interned HTML tag and attribute atoms for zero-allocation checks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WellKnownAtoms {
    pub(crate) html: AtomId,
    pub(crate) body: AtomId,
    pub(crate) id: AtomId,
    pub(crate) class: AtomId,
    pub(crate) style: AtomId,
    pub(crate) dir: AtomId,
    pub(crate) href: AtomId,
}

/// Bidirectional string interner for tags, IDs, classes, attributes, and custom properties.
pub(crate) struct AtomPool {
    strings: Vec<String>,
    map: HashMap<String, AtomId>,
    hashes: Vec<u64>,
    pub(crate) wk: WellKnownAtoms,
}

impl Default for AtomPool {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomPool {
    pub(crate) fn new() -> Self {
        let mut pool = Self {
            strings: Vec::with_capacity(128),
            map: HashMap::with_capacity(128),
            hashes: Vec::with_capacity(128),
            wk: WellKnownAtoms {
                html: AtomId::INVALID,
                body: AtomId::INVALID,
                id: AtomId::INVALID,
                class: AtomId::INVALID,
                style: AtomId::INVALID,
                dir: AtomId::INVALID,
                href: AtomId::INVALID,
            },
        };
        pool.wk = WellKnownAtoms {
            html: pool.intern("html"),
            body: pool.intern("body"),
            id: pool.intern("id"),
            class: pool.intern("class"),
            style: pool.intern("style"),
            dir: pool.intern("dir"),
            href: pool.intern("href"),
        };
        pool
    }

    /// Interns an exact string slice.
    pub(crate) fn intern(&mut self, s: &str) -> AtomId {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = AtomId(self.strings.len() as u32);
        let owned = s.to_owned();
        let hash = fnv1a_hash(owned.as_bytes());
        self.strings.push(owned.clone());
        self.hashes.push(hash);
        self.map.insert(owned, id);
        id
    }

    /// Interns an ASCII-lowercased form of `s` (for HTML tag and attribute names).
    pub(crate) fn intern_ascii_lower(&mut self, s: &str) -> AtomId {
        if s.bytes().all(|b| !b.is_ascii_uppercase()) {
            return self.intern(s);
        }
        let lower = s.to_ascii_lowercase();
        self.intern(&lower)
    }

    /// Resolves `s` without mutating the pool if already interned.
    #[inline]
    pub(crate) fn lookup(&self, s: &str) -> Option<AtomId> {
        self.map.get(s).copied()
    }

    /// Returns the string text for `id`.
    #[inline]
    pub(crate) fn as_str(&self, id: AtomId) -> &str {
        self.strings.get(id.0 as usize).map_or("", String::as_str)
    }

    /// Returns a 64-bit Bloom bitmask for `id` (two probe bits set).
    #[inline]
    pub(crate) fn bloom_mask(&self, id: AtomId) -> u64 {
        let h = self.hashes.get(id.0 as usize).copied().unwrap_or(0);
        let b1 = (h & 63) as u32;
        let b2 = ((h >> 6) & 63) as u32;
        (1_u64 << b1) | (1_u64 << b2)
    }
}

#[inline]
fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
