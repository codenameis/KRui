//! Bounded single-handle image file I/O and off-thread dynamic `<img>` decode scheduling.

use crate::media::{DecodedImage, ImageSource};
use crate::view_tree::grapheme::sync_node_text_context;
use crate::view_tree::style_bridge::image_dedup::FileStamp;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_signals::Scope;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use krui_signals::{spawn_tokio_task, try_tokio_handle};
use std::path::{Path, PathBuf};
use std::rc::Rc;
#[cfg(not(target_arch = "wasm32"))]
use std::rc::Weak;

/// Maximum encoded image file size (`64 MiB`) read from disk.
const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;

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
fn read_and_decode_image_file(path: &Path) -> Result<(DecodedImage, FileStamp), String> {
    let (file, stamp) = open_and_stat_image_file(path)?;
    let decoded = read_bounded_image_handle(file, path)?;
    Ok((decoded, stamp))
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
        let media = inner.ensure_media(node_id);
        if media.loaded_src_key.as_deref() == Some(trimmed.as_str()) {
            return;
        }
        let prev_scope = media.load_scope.take();
        media.load_request_seq = media.load_request_seq.wrapping_add(1);
        let req_seq = media.load_request_seq;
        media.loaded_src_key = Some(trimmed);
        if resolved.as_os_str().is_empty() {
            media.image_source = None;
            media.host_mounted_image = false;
            if let Some(n) = inner.node_mut(node_id) {
                n.set_text_dirty(true);
            }
            sync_node_text_context(&mut inner, node_id);
            inner.mark_dirty();
            (prev_scope, None)
        } else if let Some(cached) = inner.style.image_dedup().get_live_by_path(&resolved) {
            let media = inner.ensure_media(node_id);
            media.image_source = Some(ImageSource::Decoded(cached));
            media.host_mounted_image = false;
            if let Some(n) = inner.node_mut(node_id) {
                n.set_text_dirty(true);
            }
            sync_node_text_context(&mut inner, node_id);
            inner.mark_dirty();
            (prev_scope, None)
        } else {
            let load_scope = Scope::new();
            inner.ensure_media(node_id).load_scope = Some(load_scope);
            (prev_scope, Some((load_scope, req_seq)))
        }
    };
    if let Some(s) = prev_scope {
        s.dispose();
    }
    let Some((load_scope, req_seq)) = maybe_spawn else {
        return;
    };
    spawn_disk_image_load(
        #[cfg(not(target_arch = "wasm32"))]
        tree_weak,
        load_scope,
        node_id,
        req_seq,
        resolved,
    );
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn spawn_disk_image_load(
    tree_weak: &Weak<std::cell::RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    resolved: PathBuf,
) {
    let weak_done = tree_weak.clone();
    let resolved_for_cache = resolved.clone();
    load_scope.run(move || {
        let _handle = spawn_tokio_task(
            async move {
                let handle = try_tokio_handle().ok()?;
                handle
                    .spawn_blocking(move || read_and_decode_image_file(&resolved).ok())
                    .await
                    .ok()
                    .flatten()
            },
            move |decoded_opt| {
                apply_async_image_result(
                    &weak_done,
                    node_id,
                    req_seq,
                    resolved_for_cache,
                    decoded_opt,
                );
            },
        );
    });
}

#[cfg(all(not(feature = "tokio"), not(target_arch = "wasm32")))]
fn spawn_disk_image_load(
    tree_weak: &Weak<std::cell::RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    resolved: PathBuf,
) {
    let wake = krui_signals::current_wake_handle();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let path_for_worker = resolved.clone();
    let spawned = std::thread::Builder::new()
        .name("krui-asset-load".to_string())
        .spawn(move || {
            let decoded = read_and_decode_image_file(&path_for_worker).ok();
            drop(tx.try_send(decoded));
            wake.wake();
        });
    if spawned.is_err() {
        load_scope.dispose();
        apply_async_image_result(tree_weak, node_id, req_seq, resolved, None);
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
                Ok(decoded_opt) => {
                    slot.take();
                    drop(slot);
                    apply_async_image_result(
                        &weak_done,
                        node_id,
                        req_seq,
                        resolved.clone(),
                        decoded_opt,
                    );
                    (false, true)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (true, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    slot.take();
                    drop(slot);
                    apply_async_image_result(&weak_done, node_id, req_seq, resolved.clone(), None);
                    (false, false)
                }
            }
        });
    });
}

#[cfg(target_arch = "wasm32")]
fn spawn_disk_image_load(load_scope: Scope, _node_id: NodeId, _req_seq: u64, _resolved: PathBuf) {
    load_scope.dispose();
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_async_image_result(
    weak_tree: &Weak<std::cell::RefCell<ViewTreeInner>>,
    node_id: NodeId,
    req_seq: u64,
    resolved_path: PathBuf,
    decoded_opt: Option<(DecodedImage, FileStamp)>,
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
        let shared = decoded_opt.map(|(decoded, stamp)| {
            inner
                .style
                .image_dedup_mut()
                .intern_file(resolved_path, stamp, decoded)
        });
        let media = inner.ensure_media(node_id);
        let sc = media.load_scope.take();
        let loaded_ok = shared.is_some();
        media.image_source = shared.map(ImageSource::Decoded);
        if !loaded_ok {
            media.loaded_src_key = None;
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
