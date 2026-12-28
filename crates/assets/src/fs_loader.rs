//! Local filesystem and composite [`AssetLoader`] implementations for non-`wasm32` hosts.

use krui_ui_types::{AssetLoader, is_data_uri, is_remote_url};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Default maximum local asset file size (`64 MiB`).
pub const DEFAULT_MAX_LOCAL_ASSET_BYTES: u64 = 64 * 1024 * 1024;

/// Validates and canonicalizes an external file path (from drag-and-drop or clipboard paste)
/// before any filesystem access is permitted.
pub fn validate_external_file_path(untrusted_path: &Path) -> Result<PathBuf, String> {
    let path_str = untrusted_path
        .to_str()
        .ok_or_else(|| "Rejected non-UTF8 external path".to_string())?;
    if path_str.contains('\0') {
        return Err("Rejected external path containing NUL byte".to_string());
    }
    std::fs::canonicalize(untrusted_path)
        .map_err(|e| format!("Failed to canonicalize external path `{path_str}`: {e}"))
}

/// Bounded local filesystem [`AssetLoader`] with optional base directory and sandbox root.
#[derive(Clone, Debug)]
pub struct FsAssetLoader {
    base_dir: Option<PathBuf>,
    sandbox_root: Option<PathBuf>,
    max_bytes: u64,
}

impl Default for FsAssetLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl FsAssetLoader {
    /// Creates an unrestricted local filesystem loader with the default `64 MiB` cap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            base_dir: None,
            sandbox_root: None,
            max_bytes: DEFAULT_MAX_LOCAL_ASSET_BYTES,
        }
    }

    /// Resolves relative URIs against `base_dir`.
    #[must_use]
    pub fn with_base_dir(mut self, base_dir: PathBuf) -> Self {
        self.base_dir = Some(base_dir);
        self
    }

    /// Restricts all loaded paths to canonical descendants of `root`.
    pub fn with_sandbox_root(mut self, root: PathBuf) -> Result<Self, String> {
        let canon = validate_external_file_path(&root)?;
        self.sandbox_root = Some(canon);
        Ok(self)
    }

    /// Overrides the maximum readable file size in bytes.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    fn resolve_candidate(&self, raw: &str) -> Result<PathBuf, String> {
        if raw.contains('\0') {
            return Err("Rejected local asset path containing NUL byte".to_string());
        }
        let path = Path::new(raw);
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else if let Some(base) = &self.base_dir {
            base.join(path)
        } else {
            path.to_path_buf()
        };
        if let Some(root) = &self.sandbox_root {
            let canon = validate_external_file_path(&joined)?;
            if !canon.starts_with(root) {
                return Err(format!(
                    "Asset path `{raw}` escapes sandbox root `{}`",
                    root.display()
                ));
            }
            return Ok(canon);
        }
        Ok(joined)
    }
}

impl AssetLoader for FsAssetLoader {
    fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String> {
        let trimmed = uri.trim();
        if trimmed.is_empty() {
            return Err("Local asset path is empty".to_string());
        }
        if is_remote_url(trimmed) || is_data_uri(trimmed) {
            return Err(format!(
                "FsAssetLoader only supports local file paths: `{trimmed}`"
            ));
        }
        let path = self.resolve_candidate(trimmed)?;
        let file = File::open(&path)
            .map_err(|e| format!("Failed to open asset `{}`: {e}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("Failed to stat asset `{}`: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "Asset path `{}` is not a regular file",
                path.display()
            ));
        }
        if meta.len() > self.max_bytes {
            return Err(format!(
                "Asset file `{}` ({} bytes) exceeds {} byte limit",
                path.display(),
                meta.len(),
                self.max_bytes
            ));
        }
        let mut bytes = Vec::new();
        file.take(self.max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Failed to read asset `{}`: {e}", path.display()))?;
        if bytes.len() as u64 > self.max_bytes {
            return Err(format!(
                "Asset file `{}` exceeded {} byte limit while reading",
                path.display(),
                self.max_bytes
            ));
        }
        Ok(bytes)
    }
}

/// Routes `http(s)://` URIs to a remote loader and all other paths to a local loader.
#[derive(Clone, Default)]
pub struct CompositeAssetLoader {
    local: Option<Arc<dyn AssetLoader>>,
    remote: Option<Arc<dyn AssetLoader>>,
}

impl CompositeAssetLoader {
    /// Creates a composite loader with optional local and remote backends.
    #[must_use]
    pub fn new(local: Option<Arc<dyn AssetLoader>>, remote: Option<Arc<dyn AssetLoader>>) -> Self {
        Self { local, remote }
    }
}

impl AssetLoader for CompositeAssetLoader {
    fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String> {
        let trimmed = uri.trim();
        if is_remote_url(trimmed) {
            return self
                .remote
                .as_deref()
                .ok_or_else(|| format!("Remote asset `{trimmed}` requires a remote AssetLoader"))?
                .load_bytes(trimmed);
        }
        self.local
            .as_deref()
            .ok_or_else(|| format!("Local asset `{trimmed}` requires a local AssetLoader"))?
            .load_bytes(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "krui_assets_{label}_{}_{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    struct StubRemote;
    impl AssetLoader for StubRemote {
        fn load_bytes(&self, _uri: &str) -> Result<Vec<u8>, String> {
            Ok(b"remote".to_vec())
        }
    }

    #[test]
    fn fs_loader_reads_bounded_file_and_rejects_oversized_or_remote() {
        let dir = TempDirGuard::new("fs_basic");
        let file = dir.0.join("ok.bin");
        std::fs::write(&file, b"hello").expect("write ok file");

        let loader = FsAssetLoader::new()
            .with_base_dir(dir.0.clone())
            .with_max_bytes(5);
        assert_eq!(
            loader.load_bytes("ok.bin").as_deref(),
            Ok(b"hello".as_slice())
        );

        let too_big = dir.0.join("big.bin");
        std::fs::write(&too_big, b"123456").expect("write big file");
        assert!(loader.load_bytes("big.bin").is_err());
        assert!(loader.load_bytes("https://example.test/a.png").is_err());
        assert!(loader.load_bytes("data:image/svg+xml;utf8,<svg/>").is_err());
        assert!(loader.load_bytes("bad\0path").is_err());
        assert!(loader.load_bytes("").is_err());
    }

    #[test]
    fn fs_loader_sandbox_blocks_parent_traversal() {
        let outer = TempDirGuard::new("sandbox_outer");
        let root = outer.0.join("root");
        std::fs::create_dir_all(&root).expect("create sandbox root");
        let inside = root.join("inside.txt");
        let outside = outer.0.join("secret.txt");
        std::fs::write(&inside, b"ok").expect("write inside");
        std::fs::write(&outside, b"no").expect("write outside");

        let loader = FsAssetLoader::new()
            .with_base_dir(root.clone())
            .with_sandbox_root(root)
            .expect("canonical sandbox root");
        assert_eq!(
            loader.load_bytes("inside.txt").as_deref(),
            Ok(b"ok".as_slice())
        );
        assert!(loader.load_bytes("../secret.txt").is_err());
    }

    #[test]
    fn composite_loader_routes_remote_and_local_separately() {
        let dir = TempDirGuard::new("composite");
        let local_file = dir.0.join("local.txt");
        std::fs::write(&local_file, b"local").expect("write local file");

        let composite = CompositeAssetLoader::new(
            Some(Arc::new(FsAssetLoader::new().with_base_dir(dir.0.clone()))),
            Some(Arc::new(StubRemote)),
        );
        assert_eq!(
            composite.load_bytes("local.txt").as_deref(),
            Ok(b"local".as_slice())
        );
        assert_eq!(
            composite
                .load_bytes("https://example.test/r.svg")
                .as_deref(),
            Ok(b"remote".as_slice())
        );

        let local_only = CompositeAssetLoader::new(None, None);
        assert!(local_only.load_bytes("local.txt").is_err());
        assert!(local_only.load_bytes("https://example.test/r.svg").is_err());
    }
}
