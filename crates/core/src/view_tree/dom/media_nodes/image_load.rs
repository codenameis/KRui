//! Bounded single-handle image file I/O and off-thread dynamic `<img>` decode scheduling.

use crate::media::{DecodedImage, ImageSource};
use crate::view_tree::grapheme::sync_node_text_context;
use crate::view_tree::style_bridge::image_dedup::FileStamp;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::Scope;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use krui_signals::{spawn_tokio_task, try_tokio_handle};
use krui_ui_types::AssetLoader;
use krui_ui_types::{decode_svg_data_uri, is_remote_url, parse_svg_markup_to_template};
use std::path::{Path, PathBuf};
use std::rc::Rc;
#[cfg(not(target_arch = "wasm32"))]
use std::rc::Weak;
use std::sync::Arc;

/// Maximum encoded image file size (`64 MiB`) read from disk.
const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn cancel_pending_image_load(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> Option<Scope> {
    let media = inner.dom.sparse_mut().media.get_mut(&node_id)?;
    media.load_request_seq = media.load_request_seq.wrapping_add(1);
    media.loaded_src_key = None;
    media.last_media_error = None;
    media.load_scope.take()
}

pub(crate) fn cancel_pending_svg_load(inner: &mut ViewTreeInner, node_id: NodeId) -> Option<Scope> {
    let media = inner.dom.sparse_mut().media.get_mut(&node_id)?;
    media.svg_load_request_seq = media.svg_load_request_seq.wrapping_add(1);
    media.loaded_svg_src_key = None;
    media.last_media_error = None;
    media.svg_load_scope.take()
}

use super::record_media_err as record_node_media_error;

impl ViewTree {
    /// Asynchronously loads an `<img>` from a local path, `data:` SVG URI, or remote URL via [`AssetLoader`].
    pub fn load_node_image_src_async(&mut self, node_id: NodeId, src: &str) {
        super::schedule_image_src_load(&self.inner, node_id, src);
    }

    /// Returns the most recent image/SVG load error recorded on `node_id`, if any.
    #[must_use]
    pub fn node_media_error(&self, node_id: NodeId) -> Option<String> {
        self.inner
            .borrow()
            .media(node_id)
            .and_then(|m| m.last_media_error.clone())
    }

    /// Drains accumulated non-fatal image and SVG load diagnostics.
    pub fn take_media_diagnostics(&mut self) -> Vec<String> {
        self.inner.borrow_mut().style.take_media_diagnostics()
    }
}

pub(super) fn open_and_stat_image_file(path: &Path) -> Result<(std::fs::File, FileStamp), String> {
    let file = std::fs::File::open(path)
        .map_err(|e| format!("Failed to open image `{}`: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed to stat image `{}`: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Image path `{}` is not a regular file",
            path.display()
        ));
    }
    if meta.len() > MAX_IMAGE_FILE_BYTES {
        return Err(format!(
            "Image file `{}` ({} bytes) exceeds {} MiB limit",
            path.display(),
            meta.len(),
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        ));
    }
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Ok((
        file,
        FileStamp {
            len: meta.len(),
            modified_ns,
        },
    ))
}

pub(super) fn read_bounded_image_handle(
    file: std::fs::File,
    path: &Path,
) -> Result<DecodedImage, String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read image `{}`: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
        return Err(format!(
            "Image file `{}` exceeded {} MiB limit while reading",
            path.display(),
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        ));
    }
    DecodedImage::from_encoded_bytes(&bytes)
}

#[cfg(not(target_arch = "wasm32"))]
enum ImageFetchTarget {
    Remote(String, Arc<dyn AssetLoader>),
    Local(PathBuf),
}

#[cfg(not(target_arch = "wasm32"))]
type SpawnImagePayload = (Scope, u64, ImageFetchTarget);
#[cfg(target_arch = "wasm32")]
type SpawnImagePayload = ();

#[cfg(not(target_arch = "wasm32"))]
fn read_and_decode_image_target(
    target: ImageFetchTarget,
) -> Result<(DecodedImage, Option<(PathBuf, FileStamp)>), String> {
    match target {
        ImageFetchTarget::Remote(url, loader) => {
            let bytes = loader.load_bytes(&url)?;
            if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
                return Err(format!(
                    "Remote image `{url}` ({} bytes) exceeds {} MiB limit",
                    bytes.len(),
                    MAX_IMAGE_FILE_BYTES / (1024 * 1024)
                ));
            }
            let decoded = DecodedImage::from_encoded_bytes(&bytes)?;
            Ok((decoded, None))
        }
        ImageFetchTarget::Local(path) => {
            let (file, stamp) = open_and_stat_image_file(&path)?;
            let decoded = read_bounded_image_handle(file, &path)?;
            Ok((decoded, Some((path, stamp))))
        }
    }
}

pub(super) fn schedule_dynamic_image_load(
    rc: &Rc<std::cell::RefCell<ViewTreeInner>>,
    #[cfg(not(target_arch = "wasm32"))] tree_weak: &Weak<std::cell::RefCell<ViewTreeInner>>,
    node_id: NodeId,
    trimmed: String,
    resolved: PathBuf,
) {
    let (prev_scope, maybe_spawn) = {
        let mut inner = rc.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        let loader_opt = inner.style.asset_loader();
        let media = inner.ensure_media(node_id);
        if media.loaded_src_key.as_deref() == Some(trimmed.as_str()) {
            return;
        }
        let prev_scope = media.load_scope.take();
        media.load_request_seq = media.load_request_seq.wrapping_add(1);
        let req_seq = media.load_request_seq;
        media.loaded_src_key = Some(trimmed.clone());
        media.last_media_error = None;
        let spawn = prepare_dynamic_image_source(
            &mut inner, node_id, &trimmed, &resolved, loader_opt, req_seq,
        );
        (prev_scope, spawn)
    };
    if let Some(s) = prev_scope {
        s.dispose();
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((load_scope, req_seq, target)) = maybe_spawn {
        spawn_image_load_task(tree_weak, load_scope, node_id, req_seq, target);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = maybe_spawn;
}

fn prepare_dynamic_image_source(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    trimmed: &str,
    resolved: &Path,
    loader_opt: Option<Arc<dyn AssetLoader>>,
    req_seq: u64,
) -> Option<SpawnImagePayload> {
    if trimmed.is_empty() {
        crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
        mark_image_node_dirty(inner, node_id);
        return None;
    }
    if krui_ui_types::is_data_uri(trimmed) {
        apply_data_uri_image(inner, node_id, trimmed);
        mark_image_node_dirty(inner, node_id);
        return None;
    }
    if is_remote_url(trimmed) {
        return prepare_remote_image_load(inner, node_id, trimmed, loader_opt, req_seq);
    }
    if let Some(cached) = inner.style.image_dedup().get_live_by_path(resolved) {
        let media = inner.ensure_media(node_id);
        media.image_source = Some(ImageSource::Decoded(cached));
        media.svg_template = None;
        media.svg_cached = None;
        media.host_mounted_image = false;
        mark_image_node_dirty(inner, node_id);
        return None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let load_scope = Scope::new();
        inner.ensure_media(node_id).load_scope = Some(load_scope);
        Some((
            load_scope,
            req_seq,
            ImageFetchTarget::Local(resolved.to_path_buf()),
        ))
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
        inner.ensure_media(node_id).loaded_src_key = None;
        record_node_media_error(
            inner,
            node_id,
            format!(
                "Disk image path `{}` is unavailable on wasm32",
                resolved.display()
            ),
        );
        None
    }
}

fn mark_image_node_dirty(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some(n) = inner.node_mut(node_id) {
        n.set_text_dirty(true);
    }
    sync_node_text_context(inner, node_id);
    inner.mark_dirty();
}

fn apply_data_uri_image(inner: &mut ViewTreeInner, node_id: NodeId, trimmed: &str) {
    if let Some(xml) = decode_svg_data_uri(trimmed) {
        match parse_svg_markup_to_template(&xml) {
            Ok(tpl) => {
                let media = inner.ensure_media(node_id);
                media.image_source = None;
                media.svg_template = Some(tpl);
                media.svg_cached = None;
            }
            Err(e) => {
                crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                inner.ensure_media(node_id).loaded_src_key = None;
                record_node_media_error(inner, node_id, e);
            }
        }
    } else {
        crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
        inner.ensure_media(node_id).loaded_src_key = None;
        record_node_media_error(
            inner,
            node_id,
            "Unsupported data: URI for <img> source".to_string(),
        );
    }
}

fn prepare_remote_image_load(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    trimmed: &str,
    loader_opt: Option<Arc<dyn AssetLoader>>,
    req_seq: u64,
) -> Option<SpawnImagePayload> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(loader) = loader_opt {
        let load_scope = Scope::new();
        inner.ensure_media(node_id).load_scope = Some(load_scope);
        return Some((
            load_scope,
            req_seq,
            ImageFetchTarget::Remote(trimmed.to_owned(), loader),
        ));
    }
    #[cfg(target_arch = "wasm32")]
    drop((loader_opt, req_seq));
    crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
    inner.ensure_media(node_id).loaded_src_key = None;
    record_node_media_error(
        inner,
        node_id,
        format!("Remote image URL `{trimmed}` requires an AssetLoader"),
    );
    inner.mark_dirty();
    None
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn spawn_image_load_task(
    tree_weak: &Weak<std::cell::RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    target: ImageFetchTarget,
) {
    let weak_done = tree_weak.clone();
    load_scope.run(move || {
        let _handle = spawn_tokio_task(
            async move {
                let handle = try_tokio_handle()
                    .map_err(|e| format!("Tokio runtime unavailable for image load: {e}"))?;
                handle
                    .spawn_blocking(move || read_and_decode_image_target(target))
                    .await
                    .map_err(|e| format!("Image load worker task failed: {e}"))?
            },
            move |res| {
                apply_async_image_result(&weak_done, node_id, req_seq, res);
            },
        );
    });
}

#[cfg(all(not(feature = "tokio"), not(target_arch = "wasm32")))]
fn spawn_image_load_task(
    tree_weak: &Weak<std::cell::RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    target: ImageFetchTarget,
) {
    let wake = krui_signals::current_wake_handle();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let enqueued = crate::view_tree::dom::asset_pool::try_enqueue(move || {
        let res = read_and_decode_image_target(target);
        drop(tx.try_send(res));
        wake.wake();
    });
    if let Err(err) = enqueued {
        load_scope.dispose();
        apply_async_image_result(tree_weak, node_id, req_seq, Err(err));
        return;
    }
    let weak_done = tree_weak.clone();
    let rx_cell = std::cell::RefCell::new(Some(rx));
    load_scope.run(move || {
        krui_signals::register_async_poller_with_retention(move || {
            let Ok(mut slot) = rx_cell.try_borrow_mut() else {
                return (true, false);
            };
            let Some(rx_ref) = slot.as_ref() else {
                return (false, false);
            };
            match rx_ref.try_recv() {
                Ok(res) => {
                    slot.take();
                    drop(slot);
                    apply_async_image_result(&weak_done, node_id, req_seq, res);
                    (false, true)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (true, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    slot.take();
                    drop(slot);
                    apply_async_image_result(
                        &weak_done,
                        node_id,
                        req_seq,
                        Err("Image load worker disconnected".to_string()),
                    );
                    (false, false)
                }
            }
        });
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_async_image_result(
    weak_tree: &Weak<std::cell::RefCell<ViewTreeInner>>,
    node_id: NodeId,
    req_seq: u64,
    result: Result<(DecodedImage, Option<(PathBuf, FileStamp)>), String>,
) {
    let Some(rc) = weak_tree.upgrade() else {
        return;
    };
    let finished_scope = {
        let mut inner = rc.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        if inner
            .media(node_id)
            .is_none_or(|m| m.load_request_seq != req_seq)
        {
            return;
        }
        let shared = match result {
            Ok((decoded, Some((resolved_path, stamp)))) => Some(
                inner
                    .style
                    .image_dedup_mut()
                    .intern_file(resolved_path, stamp, decoded),
            ),
            Ok((decoded, None)) => Some(decoded),
            Err(err) => {
                record_node_media_error(&mut inner, node_id, err);
                None
            }
        };
        let media = inner.ensure_media(node_id);
        let sc = media.load_scope.take();
        let loaded_ok = shared.is_some();
        media.image_source = shared.map(ImageSource::Decoded);
        media.svg_template = None;
        media.svg_cached = None;
        if !loaded_ok {
            media.loaded_src_key = None;
        } else {
            media.last_media_error = None;
        }
        media.host_mounted_image = false;
        if let Some(n) = inner.node_mut(node_id) {
            n.set_text_dirty(true);
        }
        sync_node_text_context(&mut inner, node_id);
        inner.mark_dirty();
        sc
    };
    if let Some(s) = finished_scope {
        s.dispose();
    }
}
