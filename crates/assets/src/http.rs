//! Optional pure-Rust `http(s)://` [`AssetLoader`] backed by `ureq` + `rustls`,
//! SSRF public-IP validation, SHA-256 URI-verified disk caching, and bounded memory cache
//! (`http-assets` feature).

mod cache;
mod sha256;
mod ssrf;

use cache::{
    CACHE_HEADER_FIXED_BYTES, MAX_DISK_CACHE_BYTES, MAX_DISK_CACHE_ENTRIES, MemoryCache,
    cache_file_path, decode_verified_cache_entry, default_private_cache_dir,
    encode_verified_cache_entry, open_verified_cache_file, prune_disk_cache_dir,
    write_cache_file_atomic,
};
use krui_ui_types::{AssetLoader, MAX_SVG_ASSET_BYTES, is_remote_url};
use ssrf::{PublicIpResolver, resolve_redirect_url, validate_http_target_syntax};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use ureq::unversioned::transport::DefaultConnector;

const DEFAULT_TIMEOUT_SECS: u64 = 10;
const MAX_REDIRECT_HOPS: usize = 5;

/// Pure-Rust HTTP(S) asset loader implementing [`AssetLoader`] with SSRF filtering,
/// SHA-256 URI-verified disk caching, and byte-bounded memory caching.
///
/// `load_bytes` performs blocking network I/O and must run on a background worker thread,
/// never directly on the UI thread.
pub struct HttpAssetLoader {
    agent: ureq::Agent,
    memory_cache: RwLock<MemoryCache>,
    disk_cache_dir: Option<PathBuf>,
    last_disk_cache_error: RwLock<Option<String>>,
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

    /// Creates an [`HttpAssetLoader`] persisting assets under a user-private cache directory.
    pub fn with_default_disk_cache() -> Self {
        Self::with_disk_cache(default_private_cache_dir())
    }

    /// Creates an [`HttpAssetLoader`] with an optional custom on-disk cache directory.
    pub fn with_disk_cache(disk_cache_dir: Option<PathBuf>) -> Self {
        // [Domain Why]: Disable env proxies so `PublicIpResolver` cannot be bypassed by `HTTP_PROXY`/`HTTPS_PROXY`.
        let cfg = ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(DEFAULT_TIMEOUT_SECS)))
            .max_redirects(0)
            .build();
        Self {
            agent: ureq::Agent::with_parts(
                cfg,
                DefaultConnector::default(),
                PublicIpResolver::default(),
            ),
            memory_cache: RwLock::new(MemoryCache::default()),
            disk_cache_dir,
            last_disk_cache_error: RwLock::new(None),
            max_bytes: MAX_SVG_ASSET_BYTES,
        }
    }

    /// Overrides the maximum response and cached entry byte limit.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Returns cached bytes in memory or on disk if present and URI-verified without network I/O.
    pub fn cached_bytes(&self, uri: &str) -> Option<Vec<u8>> {
        let uri = uri.trim();
        let shared = {
            let guard = self
                .memory_cache
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            guard.entries.get(uri).cloned()
        };
        if let Some(hit) = shared {
            return Some(hit.as_ref().to_vec());
        }
        let path = cache_file_path(self.disk_cache_dir.as_deref(), uri)?;
        let (file, file_len) = open_verified_cache_file(&path)?;
        let max_disk = (self.max_bytes as u64)
            .saturating_add(CACHE_HEADER_FIXED_BYTES as u64)
            .saturating_add(uri.len() as u64);
        if file_len > max_disk {
            return None;
        }
        let mut raw = Vec::new();
        file.take(max_disk.saturating_add(1))
            .read_to_end(&mut raw)
            .ok()?;
        let payload = decode_verified_cache_entry(&raw, uri, self.max_bytes)?;
        self.insert_memory_cache(uri, Arc::from(payload.as_slice()));
        Some(payload)
    }

    fn insert_memory_cache(&self, uri: &str, bytes: Arc<[u8]>) {
        if bytes.len() > self.max_bytes {
            return;
        }
        self.memory_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert_bounded(uri.to_string(), bytes);
    }

    /// Returns the most recent non-fatal disk cache write error, if any.
    pub fn last_disk_cache_error(&self) -> Option<String> {
        self.last_disk_cache_error
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn store_cached(&self, uri: &str, bytes: &[u8]) {
        self.insert_memory_cache(uri, Arc::from(bytes));
        let Some(path) = cache_file_path(self.disk_cache_dir.as_deref(), uri) else {
            return;
        };
        let disk_res = encode_verified_cache_entry(uri, bytes).and_then(|enc| {
            write_cache_file_atomic(&path, &enc)?;
            if let Some(parent) = path.parent() {
                prune_disk_cache_dir(parent, MAX_DISK_CACHE_ENTRIES, MAX_DISK_CACHE_BYTES);
            }
            Ok(())
        });
        let mut err_slot = self
            .last_disk_cache_error
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *err_slot = disk_res.err();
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
        validate_http_target_syntax(trimmed)?;
        if let Some(hit) = self.cached_bytes(trimmed) {
            return Ok(hit);
        }
        let mut current = trimmed.to_string();
        for _hop in 0..=MAX_REDIRECT_HOPS {
            validate_http_target_syntax(&current)?;
            let response = self
                .agent
                .get(&current)
                .header("Accept", "image/svg+xml,application/xml,text/xml,*/*")
                .call()
                .map_err(|e| format!("HTTP asset fetch failed for `{current}`: {e}"))?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let loc = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| format!("Redirect missing Location header for `{current}`"))?;
                current = resolve_redirect_url(&current, loc)?;
                continue;
            }
            if !(200..=299).contains(&status) {
                return Err(format!(
                    "HTTP asset fetch returned non-2xx status {status} for `{current}`"
                ));
            }
            let mut buf = Vec::new();
            response
                .into_body()
                .into_reader()
                .take((self.max_bytes as u64).saturating_add(1))
                .read_to_end(&mut buf)
                .map_err(|e| format!("Failed reading HTTP body for `{current}`: {e}"))?;
            if buf.len() > self.max_bytes {
                return Err(format!(
                    "HTTP asset `{current}` exceeds {} byte limit",
                    self.max_bytes
                ));
            }
            self.store_cached(trimmed, &buf);
            return Ok(buf);
        }
        Err(format!(
            "Too many HTTP redirects while fetching `{trimmed}`"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::cache::{
        MAX_MEMORY_CACHE_BYTES, MAX_MEMORY_CACHE_ENTRIES, hex_nibble, next_tmp_seq,
    };
    use super::sha256::sha256_bytes;
    use super::*;

    fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            s.push(hex_nibble(b >> 4));
            s.push(hex_nibble(b & 0x0f));
        }
        s
    }

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            to_hex(&sha256_bytes(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            to_hex(&sha256_bytes(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn ssrf_guard_blocks_private_loopback_metadata_and_non_http() {
        for bad in [
            "http://127.0.0.1/a.svg",
            "http://10.0.0.1/a.svg",
            "http://169.254.169.254/latest/meta-data",
            "http://100.64.0.1/a.svg",
            "http://0.1.2.3/a.svg",
            "http://192.0.0.1/a.svg",
            "http://192.88.99.1/a.svg",
            "http://[::1]/a.svg",
            "http://[fc00::1]/a.svg",
            "http://[fec0::1]/a.svg",
            "http://[fe80::1]/a.svg",
            "http://[4000::1]/a.svg",
            "http://[::ffff:127.0.0.1]/a.svg",
            "http://[::ffff:0:127.0.0.1]/a.svg",
            "http://[::127.0.0.1]/a.svg",
            "http://[100::1]/a.svg",
            "http://[64:ff9b::127.0.0.1]/a.svg",
            "http://[2002:7f00:0001::]/a.svg",
            "http://[2001:0000::1]/a.svg",
            "http://[2001:2::1]/a.svg",
            "http://[3fff::1]/a.svg",
            "http://[5f00::1]/a.svg",
            "http://localhost/internal.svg",
            "http://sub.localhost./internal.svg",
            "https://93.184.216.34:6379/a.svg",
            "http://93.184.216.34:8080/a.svg",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_http_target_syntax(bad).is_err(),
                "expected SSRF guard to block `{bad}`"
            );
        }
        assert!(validate_http_target_syntax("https://93.184.216.34/icon.svg").is_ok());
        assert!(validate_http_target_syntax("HTTPS://93.184.216.34/icon.svg").is_ok());
    }

    #[test]
    fn redirect_resolution_handles_query_fragment_and_blocks_downgrade() {
        assert_eq!(
            resolve_redirect_url("https://example.test/a/b.svg?v=1#top", "c.svg").as_deref(),
            Ok("https://example.test/a/c.svg")
        );
        assert_eq!(
            resolve_redirect_url("https://example.test/a/b.svg?v=1#top", "?v=2").as_deref(),
            Ok("https://example.test/a/b.svg?v=2")
        );
        assert_eq!(
            resolve_redirect_url("https://example.test/a/b.svg?v=1#top", "#bot").as_deref(),
            Ok("https://example.test/a/b.svg?v=1#bot")
        );
        assert_eq!(
            resolve_redirect_url("https://example.test", "c.svg").as_deref(),
            Ok("https://example.test/c.svg")
        );
        assert_eq!(
            resolve_redirect_url("https://example.test/a/b.svg?x=1/2", "../c.svg").as_deref(),
            Ok("https://example.test/a/../c.svg")
        );
        assert_eq!(
            resolve_redirect_url("https://example.test/a/b.svg", "//cdn.example.test/c.svg")
                .as_deref(),
            Ok("https://cdn.example.test/c.svg")
        );
        assert!(
            resolve_redirect_url("https://example.test/a.svg", "http://example.test/b.svg")
                .is_err()
        );
        assert!(
            resolve_redirect_url("http://example.test/a.svg", "https://example.test/b.svg").is_ok()
        );
    }

    #[test]
    fn memory_cache_overwrite_of_front_key_at_byte_limit_keeps_key() {
        let mut cache = MemoryCache::default();
        let front = "https://example.test/front.svg".to_string();
        let other = "https://example.test/other.svg".to_string();
        cache.insert_bounded(front.clone(), Arc::from(vec![1_u8; 16]));
        cache.insert_bounded(other.clone(), Arc::from(vec![2_u8; 16]));
        cache.insert_bounded(front.clone(), Arc::from(vec![3_u8; MAX_MEMORY_CACHE_BYTES]));
        assert_eq!(
            cache.entries.get(&front).map(|b| b.len()),
            Some(MAX_MEMORY_CACHE_BYTES)
        );
        assert!(!cache.entries.contains_key(&other));
        assert_eq!(cache.total_bytes, MAX_MEMORY_CACHE_BYTES);
        assert_eq!(cache.order.len(), 1);
        assert_eq!(cache.order.front(), Some(&front));
    }

    #[test]
    fn memory_cache_caps_entries_and_evicts_fifo() {
        let loader = HttpAssetLoader::new();
        let total = MAX_MEMORY_CACHE_ENTRIES + 8;
        for idx in 0..total {
            let uri = format!("https://example.test/icon_{idx}.svg");
            loader.insert_memory_cache(&uri, Arc::from(vec![idx as u8]));
        }
        let len = loader
            .memory_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len();
        assert_eq!(len, MAX_MEMORY_CACHE_ENTRIES);
        assert!(
            loader
                .cached_bytes("https://example.test/icon_0.svg")
                .is_none()
        );
        assert!(
            loader
                .cached_bytes("https://example.test/icon_7.svg")
                .is_none()
        );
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
    fn cached_bytes_verifies_uri_header_and_writes_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "krui_http_loader_test_{}_{}",
            std::process::id(),
            next_tmp_seq()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old test dir");
        }
        let loader = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        let uri = "https://example.test/small.svg";
        loader.store_cached(uri, b"<svg/>");
        assert_eq!(loader.last_disk_cache_error(), None);
        loader.store_cached(uri, b"<svg>2</svg>");
        assert_eq!(loader.last_disk_cache_error(), None);
        let fresh = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        assert_eq!(
            fresh.cached_bytes(uri).as_deref(),
            Some(b"<svg>2</svg>".as_slice())
        );
        let path = cache_file_path(Some(&dir), uri).expect("cache path");
        let forged = encode_verified_cache_entry("https://evil.test/x.svg", b"<svg>bad</svg>")
            .expect("encode forged");
        std::fs::write(&path, forged).expect("overwrite with mismatched uri");
        let fresh2 = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        assert!(fresh2.cached_bytes(uri).is_none());
        let oversized = encode_verified_cache_entry(uri, &vec![b'a'; loader.max_bytes + 1])
            .expect("encode oversized");
        assert!(decode_verified_cache_entry(&oversized, uri, loader.max_bytes).is_none());
        std::fs::write(&path, &oversized).expect("write oversized cache");
        let fresh3 = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        assert!(
            fresh3.cached_bytes(uri).is_none(),
            "oversized disk cache entry must be rejected"
        );
        let file_as_dir = dir.join("not_a_dir");
        std::fs::write(&file_as_dir, b"x").expect("write blocking file");
        assert!(cache::ensure_private_cache_dir(&file_as_dir).is_err());
        let bad_target = dir.join("subdir_target");
        std::fs::create_dir(&bad_target).expect("create target dir");
        assert!(write_cache_file_atomic(&bad_target, b"payload").is_err());
        let has_tmp = std::fs::read_dir(&dir)
            .expect("read cache dir")
            .filter_map(Result::ok)
            .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("tmp"));
        assert!(!has_tmp, "temp files must not remain after atomic store");
        std::fs::remove_dir_all(&dir).expect("cleanup test dir");
    }

    #[test]
    fn cached_bytes_rejects_corrupt_digest_truncated_header_and_missing_dir() {
        let dir = std::env::temp_dir().join(format!(
            "krui_http_loader_edge_{}_{}",
            std::process::id(),
            next_tmp_seq()
        ));
        let loader = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        let uri = "https://example.test/small.svg";
        let missing_dir = dir.join("missing/nested");
        let miss_loader = HttpAssetLoader::with_disk_cache(Some(missing_dir.clone()));
        assert!(miss_loader.cached_bytes(&format!("  {uri}  ")).is_none());
        assert!(miss_loader.load_bytes("http://127.0.0.1/x.svg").is_err());
        assert!(!missing_dir.exists(), "read lookup must not create dirs");
        let blocked = "http://127.0.0.1/internal.svg";
        let blocked_path = cache_file_path(Some(&dir), blocked).expect("blocked path");
        let seeded = encode_verified_cache_entry(blocked, b"<svg/>").expect("seed blocked");
        cache::write_cache_file_atomic(&blocked_path, &seeded).expect("write seeded blocked");
        assert_eq!(
            loader.cached_bytes(blocked).as_deref(),
            Some(b"<svg/>".as_slice())
        );
        assert!(
            loader.load_bytes(blocked).is_err(),
            "SSRF check must reject pre-cached loopback URI"
        );
        let blocked_host = "http://localhost/internal.svg";
        let blocked_host_path = cache_file_path(Some(&dir), blocked_host).expect("host path");
        let seeded_host =
            encode_verified_cache_entry(blocked_host, b"<svg/>").expect("seed host blocked");
        cache::write_cache_file_atomic(&blocked_host_path, &seeded_host)
            .expect("write seeded host blocked");
        assert!(
            loader.load_bytes(blocked_host).is_err(),
            "SSRF check must reject pre-cached localhost hostname before cache lookup"
        );
        assert_seeded_ssrf_uris_rejected(&loader, &dir);
        assert_eq!(
            cache::parse_proc_effective_uid("Name:\tx\nUid:\t1000\t1001\t1002\t1003\n"),
            Some(1001)
        );
        assert_eq!(cache::parse_proc_effective_uid("Uid:\t1000\n"), None);
        loader.store_cached(uri, b"<svg>2</svg>");
        assert_eq!(
            loader.cached_bytes(&format!("  {uri}  ")).as_deref(),
            Some(b"<svg>2</svg>".as_slice())
        );
        let path = cache_file_path(Some(&dir), uri).expect("cache path");
        let mut corrupted =
            encode_verified_cache_entry(uri, b"<svg>ok</svg>").expect("encode valid");
        let last_idx = corrupted.len() - 1;
        corrupted[last_idx] ^= 0xff;
        assert!(decode_verified_cache_entry(&corrupted, uri, loader.max_bytes).is_none());
        let mut bad_digest =
            encode_verified_cache_entry(uri, b"<svg>ok</svg>").expect("encode valid");
        bad_digest[4 + uri.len()] ^= 0xff;
        assert!(decode_verified_cache_entry(&bad_digest, uri, loader.max_bytes).is_none());
        assert!(decode_verified_cache_entry(&[0xff; 3], uri, loader.max_bytes).is_none());
        assert!(
            decode_verified_cache_entry(&u32::MAX.to_le_bytes(), uri, loader.max_bytes).is_none()
        );
        std::fs::write(&path, &corrupted).expect("write corrupted payload");
        let fresh_corrupt = HttpAssetLoader::with_disk_cache(Some(dir.clone()));
        assert!(fresh_corrupt.cached_bytes(uri).is_none());
        std::fs::remove_dir_all(&dir).expect("cleanup edge test dir");
    }

    fn assert_seeded_ssrf_uris_rejected(loader: &HttpAssetLoader, dir: &std::path::Path) {
        for ssrf_uri in [
            "http://sub.localhost/a.svg",
            "http://example.com:8080/a.svg",
            "http://[2001::1]/a.svg",
            "http://[3fff::1]/a.svg",
        ] {
            let p = cache_file_path(Some(dir), ssrf_uri).expect("ssrf path");
            let entry = encode_verified_cache_entry(ssrf_uri, b"<svg/>").expect("seed ssrf");
            cache::write_cache_file_atomic(&p, &entry).expect("write seeded ssrf");
            assert!(
                loader.load_bytes(ssrf_uri).is_err(),
                "SSRF check must reject pre-cached URI {ssrf_uri}"
            );
        }
    }

    #[test]
    fn ssrf_rejects_noncanonical_ipv4_and_ipv6_zone_hosts() {
        for bad in [
            "http://2130706433/a.svg",
            "http://0x7f000001/a.svg",
            "http://0177.0.0.1/a.svg",
            "http://127.1/a.svg",
            "http://127.0.1/a.svg",
            "http://0x7f.0.0.1/a.svg",
            "http://08.0.0.1/a.svg",
            "http://[fe80::1%eth0]/a.svg",
        ] {
            assert!(
                validate_http_target_syntax(bad).is_err(),
                "expected SSRF rejection for {bad}"
            );
        }
        assert!(validate_http_target_syntax("https://example.com/a.svg").is_ok());
        assert!(validate_http_target_syntax("https://123.example.com/a.svg").is_ok());
        assert!(validate_http_target_syntax("https://93.184.216.34/a.svg").is_ok());
    }

    #[test]
    fn store_cached_keeps_memory_entry_when_disk_cache_unwritable() {
        let blocker = std::env::temp_dir().join(format!(
            "krui_http_loader_file_blocker_{}_{}",
            std::process::id(),
            next_tmp_seq()
        ));
        std::fs::write(&blocker, b"not-a-dir").expect("create blocker file");
        let loader = HttpAssetLoader::with_disk_cache(Some(blocker.clone()));
        let uri = "https://example.test/mem-survives.svg";
        loader.store_cached(uri, b"<svg>ok</svg>");
        assert!(
            loader.last_disk_cache_error().is_some(),
            "disk write failure must be recorded without discarding downloaded bytes"
        );
        assert_eq!(
            loader.cached_bytes(uri).as_deref(),
            Some(b"<svg>ok</svg>".as_slice())
        );
        std::fs::remove_file(&blocker).expect("cleanup blocker file");
    }

    #[test]
    fn prune_disk_cache_dir_evicts_oldest_entries_by_count_and_bytes() {
        let dir = std::env::temp_dir().join(format!(
            "krui_http_prune_test_{}_{}",
            std::process::id(),
            next_tmp_seq()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let p1 = dir.join("01.asset");
        let p2 = dir.join("02.asset");
        let p3 = dir.join("03.asset");
        for (idx, p) in [&p1, &p2, &p3].into_iter().enumerate() {
            let f = std::fs::File::create(p).expect("create cache file");
            std::io::Write::write_all(&mut &f, &[(idx + 1) as u8; 64]).expect("write cache");
            f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(100 + idx as u64 * 10))
                .expect("set deterministic mtime");
        }

        prune_disk_cache_dir(&dir, 2, 1024);
        assert!(!p1.exists(), "oldest entry must be evicted by count limit");
        assert!(p2.exists() && p3.exists());

        prune_disk_cache_dir(&dir, 10, 80);
        assert!(!p2.exists(), "older entry must be evicted by byte limit");
        assert!(p3.exists(), "newest entry must remain");
        std::fs::remove_dir_all(&dir).expect("cleanup prune test dir");
    }
}
