//! Bounded `Weak`-referenced decoded image deduplication cache for `<img>` assets.

pub(crate) use crate::view_tree::dom::dom_store::components::BytesImageCacheKey;
use krui_ui_types::{DecodedImage, ImageId};
use std::collections::HashMap;
use std::sync::Weak;

const MAX_IMAGE_DEDUP_ENTRIES: usize = 512;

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

/// Shares decoded `Arc<[u8]>` pixel buffers across duplicate `<img>` nodes without pinning dead pixels.
#[derive(Default)]
pub(crate) struct DecodedImageCache {
    by_uri: HashMap<String, WeakDecodedImage>,
    by_bytes: HashMap<BytesImageCacheKey, WeakDecodedImage>,
}

impl DecodedImageCache {
    /// UI-thread-safe URI lookup performing zero filesystem I/O.
    pub(crate) fn get_live_by_uri(&self, uri: &str) -> Option<DecodedImage> {
        self.by_uri.get(uri)?.upgrade()
    }

    pub(crate) fn insert_uri(&mut self, uri: String, img: &DecodedImage) {
        if self.by_uri.len() >= MAX_IMAGE_DEDUP_ENTRIES {
            self.by_uri.retain(|_, e| e.is_alive());
        }
        if self.by_uri.len() >= MAX_IMAGE_DEDUP_ENTRIES && !self.by_uri.contains_key(&uri) {
            return;
        }
        self.by_uri.insert(uri, WeakDecodedImage::from_decoded(img));
    }

    /// Coalesces duplicate decodes of the same live URI onto a single `ImageId` + `Arc<[u8]>`.
    pub(crate) fn intern_uri(&mut self, uri: String, decoded: DecodedImage) -> DecodedImage {
        if let Some(existing) = self.get_live_by_uri(&uri) {
            return existing;
        }
        self.insert_uri(uri, &decoded);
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
        self.by_uri.retain(|_, e| e.is_alive());
        if self.by_uri.is_empty() || self.by_uri.len() * 4 < self.by_uri.capacity() {
            self.by_uri.shrink_to_fit();
        }
        self.by_bytes.retain(|_, e| e.is_alive());
        if self.by_bytes.is_empty() || self.by_bytes.len() * 4 < self.by_bytes.capacity() {
            self.by_bytes.shrink_to_fit();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.by_uri.clear();
        self.by_uri.shrink_to_fit();
        self.by_bytes.clear();
        self.by_bytes.shrink_to_fit();
    }
}
