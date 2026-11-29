//! Optional pure-Rust `http(s)://` [`AssetLoader`] backed by `ureq` + `rustls` and
//! bounded in-memory / optional on-disk caching (`http-assets` feature).

use crate::{is_remote_url, AssetLoader};
use krui_ui_types::MAX_SVG_ASSET_BYTES;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::Duration;

const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// Pure-Rust HTTP(S) asset loader implementing [`AssetLoader`] with memory and optional disk cache.
pub struct HttpAssetLoader {
    agent: ureq::Agent,
    memory_cache: RwLock<HashMap<String, Vec<u8>>>,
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
            memory_cache: RwLock::new(HashMap::new()),
            disk_cache_dir,
            max_bytes: MAX_SVG_ASSET_BYTES,
        }
    }

    /// Returns cached bytes in memory or on disk if present without making a network request.
    pub fn cached_bytes(&self, uri: &str) -> Option<Vec<u8>> {
        if let Ok(guard) = self.memory_cache.read() {
            if let Some(hit) = guard.get(uri) {
                return Some(hit.clone());
            }
        }
        let path = self.cache_file_path(uri)?;
        let bytes = std::fs::read(path).ok()?;
        if bytes.len() <= self.max_bytes {
            if let Ok(mut guard) = self.memory_cache.write() {
                guard.insert(uri.to_string(), bytes.clone());
            }
            Some(bytes)
        } else {
            None
        }
    }

    fn cache_file_path(&self, uri: &str) -> Option<PathBuf> {
        let dir = self.disk_cache_dir.as_ref()?;
        let hash = fnv1a_64(uri.as_bytes());
        Some(dir.join(format!("{hash:016x}.asset")))
    }

    fn store_cached(&self, uri: &str, bytes: &[u8]) {
        if let Ok(mut guard) = self.memory_cache.write() {
            guard.insert(uri.to_string(), bytes.to_vec());
        }
        if let Some(path) = self.cache_file_path(uri) {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, bytes);
        }
    }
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
        self.store_cached(trimmed, &buf);
        Ok(buf)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
