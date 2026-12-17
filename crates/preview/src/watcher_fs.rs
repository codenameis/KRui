//! Filesystem timestamp, hash, and path resolution helpers for [`DevFileWatcher`](crate::DevFileWatcher).

use krui_compiler::{compile_krui_source_from_path, CompileError, CompiledDocument};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const ATOMIC_READ_MAX_ATTEMPTS: usize = 4;
const ATOMIC_READ_RETRY_SLEEP: Duration = Duration::from_millis(5);

pub(crate) enum WorkerFileEvent {
    Compiled {
        doc: Box<CompiledDocument>,
        fingerprints: Vec<(Option<SystemTime>, u64)>,
    },
    Error(CompileError),
}

/// Reads text from `path` with bounded backoff across OS atomic-save rename races.
pub fn read_text_with_atomic_retry(path: &Path) -> std::io::Result<String> {
    read_with_atomic_retry(path, |p| std::fs::read_to_string(p), String::is_empty)
}

/// Reads raw bytes from `path` with bounded backoff across OS atomic-save rename races.
pub fn read_bytes_with_atomic_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    read_with_atomic_retry(path, |p| std::fs::read(p), Vec::is_empty)
}

fn read_with_atomic_retry<T>(
    path: &Path,
    mut read_fn: impl FnMut(&Path) -> std::io::Result<T>,
    is_empty: fn(&T) -> bool,
) -> std::io::Result<T> {
    let mut last_err = None;
    for attempt in 0..ATOMIC_READ_MAX_ATTEMPTS {
        let meta_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        match read_fn(path) {
            Ok(val) => {
                if !is_empty(&val) || meta_len == 0 || attempt + 1 >= ATOMIC_READ_MAX_ATTEMPTS {
                    return Ok(val);
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
                ) && attempt + 1 < ATOMIC_READ_MAX_ATTEMPTS =>
            {
                last_err = Some(err);
            }
            Err(err) => return Err(err),
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "Bounded 4x5ms backoff for OS atomic-save rename race in dev file watcher"
        )]
        std::thread::sleep(ATOMIC_READ_RETRY_SLEEP);
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Failed to read `{}` after retries", path.display()),
        )
    }))
}

pub(crate) fn compile_worker_event(
    krui_path: &Path,
    cur_src_res: std::io::Result<String>,
    shared_extra: &Arc<Mutex<Vec<PathBuf>>>,
    prev_fp: &mut Vec<(Option<SystemTime>, u64)>,
) -> WorkerFileEvent {
    match cur_src_res {
        Ok(src) => match compile_krui_source_from_path(krui_path, &src) {
            Ok(doc) => {
                let next_extra =
                    combine_extra_paths(&doc.external_css_paths, &doc.external_component_paths);
                *shared_extra
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = next_extra.clone();
                let next_fp = collect_fingerprints(krui_path, &next_extra);
                *prev_fp = next_fp.clone();
                WorkerFileEvent::Compiled {
                    doc: Box::new(doc),
                    fingerprints: next_fp,
                }
            }
            Err(err) => WorkerFileEvent::Error(err),
        },
        Err(io_err) => WorkerFileEvent::Error(
            CompileError::new(
                1,
                1,
                format!("Failed to read `{}`: {io_err}", krui_path.display()),
            )
            .with_file(krui_path.to_path_buf()),
        ),
    }
}

pub(crate) fn read_initial_doc(path: &Path) -> (Option<CompiledDocument>, Option<CompileError>) {
    match read_text_with_atomic_retry(path) {
        Ok(src) => match compile_krui_source_from_path(path, &src) {
            Ok(doc) => (Some(doc), None),
            Err(err) => (None, Some(err)),
        },
        Err(io_err) => {
            let err = CompileError::new(
                1,
                1,
                format!("Failed to read `{}`: {io_err}", path.display()),
            )
            .with_file(path.to_path_buf());
            (None, Some(err))
        }
    }
}

pub(crate) fn combine_extra_paths(css: &[PathBuf], components: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(css.len() + components.len());
    out.extend_from_slice(css);
    out.extend_from_slice(components);
    out
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn file_fingerprint(path: &Path) -> (Option<SystemTime>, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (None, 0);
    };
    let ts = meta.modified().ok();
    let hash = match std::fs::read(path) {
        Ok(bytes) if !bytes.is_empty() || meta.len() == 0 => hash_bytes(&bytes),
        _ => read_text_with_atomic_retry(path).map_or(0, |s| hash_bytes(s.as_bytes())),
    };
    (ts, hash)
}

/// Computes `(mtime, content_hash)` fingerprints for `.krui`, every linked/imported CSS & component,
/// and companion `.css` so edits within identical filesystem timestamp granularity never slip through.
pub(crate) fn collect_fingerprints(
    krui_path: &Path,
    extra_paths: &[PathBuf],
) -> Vec<(Option<SystemTime>, u64)> {
    let mut out = Vec::with_capacity(extra_paths.len() + 2);
    out.push(file_fingerprint(krui_path));
    for extra in extra_paths {
        out.push(file_fingerprint(extra));
    }
    let companion = krui_path.with_extension("css");
    out.push(file_fingerprint(&companion));
    out
}

/// Resolves a relative `.krui` path against the current working directory, executable ancestors,
/// or workspace root.
pub fn resolve_krui_path(rel: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::fs::canonicalize(rel) {
        return Some(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut ancestor = exe.parent();
        while let Some(dir) = ancestor {
            let candidate = dir.join(rel);
            if let Ok(p) = std::fs::canonicalize(&candidate) {
                return Some(p);
            }
            ancestor = dir.parent();
        }
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Ok(p) = std::fs::canonicalize(manifest_dir.join(rel)) {
        return Some(p);
    }
    if let Some(ws_root) = manifest_dir.parent().and_then(|p| p.parent()) {
        if let Ok(p) = std::fs::canonicalize(ws_root.join(rel)) {
            return Some(p);
        }
    }
    None
}
