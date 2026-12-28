//! Bounded in-memory and atomic URI-verified disk cache helpers for `http_asset_loader`.

mod disk_io;
#[cfg(test)]
pub(super) use disk_io::ensure_private_cache_dir;
#[cfg(any(unix, test))]
pub(super) use disk_io::parse_proc_effective_uid;
pub(super) use disk_io::{
    hex_nibble, open_verified_cache_file, prune_disk_cache_dir, write_cache_file_atomic,
};

use super::sha256::sha256_bytes;
use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasher;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const MAX_MEMORY_CACHE_ENTRIES: usize = 256;
pub(super) const MAX_MEMORY_CACHE_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_DISK_CACHE_ENTRIES: usize = 256;
pub(super) const MAX_DISK_CACHE_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const CACHE_HEADER_FIXED_BYTES: usize = 4 + 32;
const MAX_CREATE_ATTEMPTS: usize = 16;

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct MemoryCache {
    pub(super) entries: HashMap<String, Arc<[u8]>>,
    pub(super) order: VecDeque<String>,
    pub(super) total_bytes: usize,
}

impl MemoryCache {
    pub(super) fn insert_bounded(&mut self, uri: String, bytes: Arc<[u8]>) {
        if bytes.len() > MAX_MEMORY_CACHE_BYTES {
            return;
        }
        if let Some(prev) = self.entries.get_mut(&uri) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
            *prev = bytes;
            self.total_bytes = self.total_bytes.saturating_add(prev.len());
            self.order.retain(|k| k != &uri);
            self.order.push_back(uri);
            while self.total_bytes > MAX_MEMORY_CACHE_BYTES && self.order.len() > 1 {
                if !self.evict_oldest() {
                    break;
                }
            }
            return;
        }
        while self.entries.len() >= MAX_MEMORY_CACHE_ENTRIES
            || self.total_bytes.saturating_add(bytes.len()) > MAX_MEMORY_CACHE_BYTES
        {
            if !self.evict_oldest() {
                break;
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.order.push_back(uri.clone());
        self.entries.insert(uri, bytes);
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(evicted) = self.order.pop_front() else {
            self.entries.clear();
            self.total_bytes = 0;
            return false;
        };
        if let Some(removed) = self.entries.remove(&evicted) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.len());
        }
        true
    }
}

pub(super) fn cache_file_path(dir: Option<&Path>, uri: &str) -> Option<PathBuf> {
    let dir = dir?;
    let digest = sha256_bytes(uri.as_bytes());
    let mut name = String::with_capacity(64 + 6);
    for byte in digest {
        name.push(hex_nibble(byte >> 4));
        name.push(hex_nibble(byte & 0x0f));
    }
    name.push_str(".asset");
    Some(dir.join(name))
}

pub(super) fn next_tmp_seq() -> u64 {
    CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn random_hex_suffix() -> String {
    let rs1 = std::collections::hash_map::RandomState::new();
    let rs2 = std::collections::hash_map::RandomState::new();
    let hi = rs1.hash_one((std::process::id(), next_tmp_seq()));
    let lo = rs2.hash_one((std::thread::current().id(), next_tmp_seq()));
    format!("{hi:016x}{lo:016x}")
}

fn abs_env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub(super) fn default_private_cache_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(base) = abs_env_dir("LOCALAPPDATA").or_else(|| abs_env_dir("XDG_CACHE_HOME")) {
            return Some(base.join("krui").join("asset-cache"));
        }
        if let Some(home) = abs_env_dir("USERPROFILE") {
            return Some(home.join(".cache").join("krui-asset-cache"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = abs_env_dir("XDG_CACHE_HOME") {
            return Some(base.join("krui").join("asset-cache"));
        }
        if let Some(home) = abs_env_dir("HOME") {
            return Some(home.join(".cache").join("krui-asset-cache"));
        }
    }
    for _ in 0..MAX_CREATE_ATTEMPTS {
        let candidate =
            std::env::temp_dir().join(format!("krui-asset-cache-{}", random_hex_suffix()));
        let created = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(&candidate)
            }
            #[cfg(not(unix))]
            {
                std::fs::create_dir(&candidate)
            }
        };
        match created {
            Ok(()) => return Some(candidate),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

pub(super) fn encode_verified_cache_entry(uri: &str, payload: &[u8]) -> Result<Vec<u8>, String> {
    let uri_len = u32::try_from(uri.len())
        .map_err(|_| "HTTP cache URI exceeds u32 length limit".to_string())?;
    let total = CACHE_HEADER_FIXED_BYTES
        .checked_add(uri.len())
        .and_then(|n| n.checked_add(payload.len()))
        .ok_or_else(|| "HTTP cache entry size overflow".to_string())?;
    let digest = sha256_bytes(payload);
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .map_err(|_| "HTTP cache entry allocation failed".to_string())?;
    out.extend_from_slice(&uri_len.to_le_bytes());
    out.extend_from_slice(uri.as_bytes());
    out.extend_from_slice(&digest);
    out.extend_from_slice(payload);
    Ok(out)
}

pub(super) fn decode_verified_cache_entry(
    raw: &[u8],
    expected_uri: &str,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let header: [u8; 4] = raw.get(..4)?.try_into().ok()?;
    let uri_len = u32::from_le_bytes(header) as usize;
    let uri_end = 4_usize.checked_add(uri_len)?;
    let stored_uri = raw.get(4..uri_end)?;
    if stored_uri != expected_uri.as_bytes() {
        return None;
    }
    let payload_start = uri_end.checked_add(32)?;
    let stored_digest: [u8; 32] = raw.get(uri_end..payload_start)?.try_into().ok()?;
    let payload = raw.get(payload_start..)?;
    if payload.len() > max_bytes || sha256_bytes(payload) != stored_digest {
        return None;
    }
    Some(payload.to_vec())
}
