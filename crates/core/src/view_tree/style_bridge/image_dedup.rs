//! Bounded `Weak`-referenced decoded image deduplication cache for `<img>` assets.

use crate::media::{DecodedImage, ImageId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Weak;

const MAX_IMAGE_DEDUP_ENTRIES: usize = 512;
const FNV_OFFSET_BASIS_A: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_OFFSET_BASIS_B: u64 = 0x9e37_79b9_7f4a_7c15;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// File metadata stamp used to validate cached file-backed `DecodedImage` entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub(crate) len: u64,
    pub(crate) modified_ns: u128,
}

/// Compact 128-bit dual-hash + boundary-byte fingerprint for encoded `<img>` byte slices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BytesImageCacheKey {
    len: usize,
    hash_a: u64,
    hash_b: u64,
    head_tail: [u8; 16],
}

impl BytesImageCacheKey {
    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let mut hash_a = FNV_OFFSET_BASIS_A;
        for &b in bytes {
            hash_a ^= u64::from(b);
            hash_a = hash_a.wrapping_mul(FNV_PRIME);
        }
        let mut hash_b = FNV_OFFSET_BASIS_B;
        for &b in bytes.iter().rev() {
            hash_b ^= u64::from(b);
            hash_b = hash_b.wrapping_mul(FNV_PRIME);
        }
        hash_b = hash_b.rotate_left(17) ^ (bytes.len() as u64);

        let mut head_tail = [0_u8; 16];
        let head_len = bytes.len().min(8);
        head_tail[..head_len].copy_from_slice(&bytes[..head_len]);
        let tail_len = bytes.len().min(8);
        let tail_start = bytes.len() - tail_len;
        head_tail[8..8 + tail_len].copy_from_slice(&bytes[tail_start..]);

        Self {
            len: bytes.len(),
            hash_a,
            hash_b,
            head_tail,
        }
    }
}

struct WeakDecodedImage {
    id: ImageId,
    width: u32,
    height: u32,
    rgba8: Weak<[u8]>,
}

impl WeakDecodedImage {
    fn from_decoded(img: &DecodedImage) -> Self {
        Self {
            id: img.id,
            width: img.width,
            height: img.height,
            rgba8: std::sync::Arc::downgrade(&img.rgba8),
        }
    }

    fn upgrade(&self) -> Option<DecodedImage> {
        Some(DecodedImage {
            id: self.id,
            width: self.width,
            height: self.height,
            rgba8: self.rgba8.upgrade()?,
        })
    }

    fn is_alive(&self) -> bool {
        self.rgba8.strong_count() > 0
    }
}

struct FileCacheEntry {
    stamp: FileStamp,
    img: WeakDecodedImage,
}

/// Shares decoded `Arc<[u8]>` pixel buffers across duplicate `<img>` nodes without pinning dead pixels.
#[derive(Default)]
pub(crate) struct DecodedImageCache {
    by_path: HashMap<PathBuf, FileCacheEntry>,
    by_bytes: HashMap<BytesImageCacheKey, WeakDecodedImage>,
}

impl DecodedImageCache {
    pub(crate) fn get_file_hit(&self, path: &Path, stamp: FileStamp) -> Option<DecodedImage> {
        let entry = self.by_path.get(path)?;
        if entry.stamp != stamp {
            return None;
        }
        entry.img.upgrade()
    }

    /// UI-thread-safe lookup performing zero filesystem I/O.
    pub(crate) fn get_live_by_path(&self, path: &Path) -> Option<DecodedImage> {
        self.by_path.get(path)?.img.upgrade()
    }

    pub(crate) fn insert_file(&mut self, path: PathBuf, stamp: FileStamp, img: &DecodedImage) {
        if self.by_path.len() >= MAX_IMAGE_DEDUP_ENTRIES {
            self.by_path.retain(|_, e| e.img.is_alive());
        }
        if self.by_path.len() >= MAX_IMAGE_DEDUP_ENTRIES && !self.by_path.contains_key(&path) {
            return;
        }
        self.by_path.insert(
            path,
            FileCacheEntry {
                stamp,
                img: WeakDecodedImage::from_decoded(img),
            },
        );
    }

    /// Coalesces concurrent decodes of the same file stamp onto a single `ImageId` + `Arc<[u8]>`.
    pub(crate) fn intern_file(
        &mut self,
        path: PathBuf,
        stamp: FileStamp,
        decoded: DecodedImage,
    ) -> DecodedImage {
        if let Some(existing) = self.get_file_hit(&path, stamp) {
            return existing;
        }
        self.insert_file(path, stamp, &decoded);
        decoded
    }

    pub(crate) fn get_bytes_hit(&self, key: &BytesImageCacheKey) -> Option<DecodedImage> {
        self.by_bytes.get(key)?.upgrade()
    }

    pub(crate) fn insert_bytes(&mut self, key: BytesImageCacheKey, img: &DecodedImage) {
        if self.by_bytes.len() >= MAX_IMAGE_DEDUP_ENTRIES {
            self.by_bytes.retain(|_, e| e.is_alive());
        }
        if self.by_bytes.len() >= MAX_IMAGE_DEDUP_ENTRIES && !self.by_bytes.contains_key(&key) {
            return;
        }
        self.by_bytes
            .insert(key, WeakDecodedImage::from_decoded(img));
    }

    pub(crate) fn prune_dead(&mut self) {
        self.by_path.retain(|_, e| e.img.is_alive());
        if self.by_path.is_empty() || self.by_path.len() * 4 < self.by_path.capacity() {
            self.by_path.shrink_to_fit();
        }
        self.by_bytes.retain(|_, e| e.is_alive());
        if self.by_bytes.is_empty() || self.by_bytes.len() * 4 < self.by_bytes.capacity() {
            self.by_bytes.shrink_to_fit();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.by_path.clear();
        self.by_path.shrink_to_fit();
        self.by_bytes.clear();
        self.by_bytes.shrink_to_fit();
    }
}
