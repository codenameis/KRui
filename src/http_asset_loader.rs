//! Optional pure-Rust `http(s)://` [`AssetLoader`] backed by `ureq` + `rustls` and
//! bounded in-memory / optional on-disk caching (`http-assets` feature).

use crate::{is_remote_url, AssetLoader};
use krui_ui_types::MAX_SVG_ASSET_BYTES;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

const DEFAULT_TIMEOUT_SECS: u64 = 10;
const MAX_MEMORY_CACHE_ENTRIES: usize = 256;
const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0100_0000_01b3;

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct MemoryCache {
    entries: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
}

impl MemoryCache {
    fn insert_bounded(&mut self, uri: String, bytes: Vec<u8>) {
        if let Some(slot) = self.entries.get_mut(&uri) {
            *slot = bytes;
            return;
        }
        while self.entries.len() >= MAX_MEMORY_CACHE_ENTRIES {
            let Some(evicted) = self.order.pop_front() else {
                self.entries.clear();
                break;
            };
            self.entries.remove(&evicted);
        }
        self.order.push_back(uri.clone());
        self.entries.insert(uri, bytes);
    }
}

/// Pure-Rust HTTP(S) asset loader implementing [`AssetLoader`] with memory and optional disk cache.
pub struct HttpAssetLoader {
    agent: ureq::Agent,
    memory_cache: RwLock<MemoryCache>,
    disk_cache_dir: Option<PathBuf>,
    max_bytes: usize,
}

impl Default for HttpAssetLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpAssetLoader {
    /// Creates an in-memory cached [`HttpAssetLoader`] with a 10s request timeout and 2 MiB limit.
    pub fn new() -> Self {
        Self::with_disk_cache(None)
    }

    /// Creates an [`HttpAssetLoader`] persisting downloaded assets under the OS temp cache directory.
    pub fn with_default_disk_cache() -> Self {
        let dir = std::env::temp_dir().join("krui-asset-cache");
        Self::with_disk_cache(Some(dir))
    }

    /// Creates an [`HttpAssetLoader`] with an optional custom on-disk cache directory.
    pub fn with_disk_cache(disk_cache_dir: Option<PathBuf>) -> Self {
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(DEFAULT_TIMEOUT_SECS)))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(cfg),
            memory_cache: RwLock::new(MemoryCache::default()),
            disk_cache_dir,
            max_bytes: MAX_SVG_ASSET_BYTES,
        }
    }

    /// Returns cached bytes in memory or on disk if present without making a network request.
    pub fn cached_bytes(&self, uri: &str) -> Option<Vec<u8>> {
        {
            let guard = self
                .memory_cache
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = guard.entries.get(uri) {
                return Some(hit.clone());
            }
        }
        let path = self.cache_file_path(uri)?;
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if meta.len() > self.max_bytes as u64 {
            return None;
        }
        let mut reader = file.take((self.max_bytes as u64).saturating_add(1));
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).ok()?;
        if bytes.len() > self.max_bytes {
            return None;
        }
        self.insert_memory_cache(uri, bytes.clone());
        Some(bytes)
    }

    fn cache_file_path(&self, uri: &str) -> Option<PathBuf> {
        let dir = self.disk_cache_dir.as_ref()?;
        let hash = fnv1a_64(uri.as_bytes());
        Some(dir.join(format!("{hash:016x}.asset")))
    }

    fn insert_memory_cache(&self, uri: &str, bytes: Vec<u8>) {
        if bytes.len() > self.max_bytes {
            return;
        }
        self.memory_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert_bounded(uri.to_string(), bytes);
    }

    fn store_cached(&self, uri: &str, bytes: &[u8]) -> Result<(), String> {
        self.insert_memory_cache(uri, bytes.to_vec());
        if let Some(path) = self.cache_file_path(uri) {
            write_cache_file_atomic(&path, bytes)?;
        }
        Ok(())
    }
}

fn write_cache_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating HTTP cache dir `{}`: {e}", parent.display()))?;
    }
    let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
    let tmp_path = path.with_file_name(format!("{stem}.{}.{seq}.tmp", std::process::id()));
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        return Err(cleanup_tmp_with_err("write", &tmp_path, &tmp_path, err));
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        return Err(cleanup_tmp_with_err("rename", path, &tmp_path, err));
    }
    Ok(())
}

fn cleanup_tmp_with_err(op: &str, target: &Path, tmp_path: &Path, err: std::io::Error) -> String {
    let mut msg = format!(
        "Failed HTTP asset cache {op} for `{}`: {err}",
        target.display()
    );
    if let Err(rm_err) = std::fs::remove_file(tmp_path) {
        if rm_err.kind() != std::io::ErrorKind::NotFound {
            msg.push_str(&format!(
                "; failed removing temp `{}`: {rm_err}",
                tmp_path.display()
            ));
        }
    }
    msg
}

impl AssetLoader for HttpAssetLoader {
    fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String> {
        let trimmed = uri.trim();
        if !is_remote_url(trimmed) {
            return Err(format!(
                "HttpAssetLoader only supports http(s) URIs: `{trimmed}`"
            ));
        }
        if let Some(hit) = self.cached_bytes(trimmed) {
            return Ok(hit);
        }
        let response = self
            .agent
            .get(trimmed)
            .header("Accept", "image/svg+xml,application/xml,text/xml,*/*")
            .call()
            .map_err(|e| format!("HTTP asset fetch failed for `{trimmed}`: {e}"))?;
        let mut reader = response
            .into_body()
            .into_reader()
            .take((self.max_bytes as u64).saturating_add(1));
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed reading HTTP body for `{trimmed}`: {e}"))?;
        if buf.len() > self.max_bytes {
            return Err(format!(
                "HTTP asset `{trimmed}` exceeds {} byte limit",
                self.max_bytes
            ));
        }
        self.store_cached(trimmed, &buf)?;
        Ok(buf)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = FNV1A_64_OFFSET_BASIS;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV1A_64_PRIME);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_cache_caps_entries_and_evicts_fifo() {
        let loader = HttpAssetLoader::new();
        let total = MAX_MEMORY_CACHE_ENTRIES + 8;
        for idx in 0..total {
            let uri = format!("https://example.test/icon_{idx}.svg");
            loader.insert_memory_cache(&uri, vec![idx as u8]);
        }
        let len = loader
            .memory_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len();
        assert_eq!(len, MAX_MEMORY_CACHE_ENTRIES);
        assert!(loader
            .cached_bytes("https://example.test/icon_0.svg")
            .is_none());
        assert!(loader
            .cached_bytes("https://example.test/icon_7.svg")
            .is_none());
        assert_eq!(
            loader.cached_bytes("https://example.test/icon_8.svg"),
            Some(vec![8])
        );
        assert_eq!(
            loader.cached_bytes(&format!("https://example.test/icon_{}.svg", total - 1)),
            Some(vec![(total - 1) as u8])
        );
    }

    #[test]
    fn cached_bytes_rejects_oversized_disk_file_and_store_writes_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "krui_http_loader_test_{}_{}",
            std::process::id(),
            CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old test dir");
        }
        let loader = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        let uri = "https://example.test/large.svg";
        let path = loader.cache_file_path(uri).expect("disk cache path");
        std::fs::create_dir_all(&dir).expect("create cache dir");
        std::fs::write(&path, vec![b'a'; loader.max_bytes + 1]).expect("write oversized file");
        assert!(loader.cached_bytes(uri).is_none());

        let small_uri = "https://example.test/small.svg";
        loader
            .store_cached(small_uri, b"<svg/>")
            .expect("atomic store first");
        loader
            .store_cached(small_uri, b"<svg>2</svg>")
            .expect("atomic overwrite second");
        let fresh_loader = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        assert_eq!(
            fresh_loader.cached_bytes(small_uri).as_deref(),
            Some(b"<svg>2</svg>".as_slice())
        );
        let has_tmp = std::fs::read_dir(&dir)
            .expect("read cache dir")
            .filter_map(Result::ok)
            .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("tmp"));
        assert!(!has_tmp, "temp files must not remain after atomic store");
        std::fs::remove_dir_all(&dir).expect("cleanup test dir");
    }
}
