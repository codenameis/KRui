//! Sans-IO off-thread dynamic `<img>` decode scheduling via [`AssetLoader`] and [`TaskSpawner`].

use super::record_media_err as record_node_media_error;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::Scope;
use krui_ui_types::{AssetLoader, DecodedImage, ImageSource, TaskSpawner, is_remote_url};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Maximum encoded image payload size (`64 MiB`) accepted from an [`AssetLoader`].
pub(crate) const MAX_IMAGE_FILE_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn is_oversized_data_uri(uri: &str) -> bool {
    let limit = if uri
        .get(..18)
        .is_some_and(|p| p.eq_ignore_ascii_case("data:image/svg+xml"))
    {
        krui_ui_types::MAX_SVG_ASSET_BYTES
            .saturating_mul(3)
            .saturating_add(64)
    } else {
        MAX_IMAGE_FILE_BYTES
    };
    uri.len() > limit
}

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

impl ViewTree {
    /// Asynchronously loads an `<img>` from a local path, `data:` SVG URI, or remote URL
    /// via the host-injected [`AssetLoader`] and [`TaskSpawner`].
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

struct SpawnImagePayload {
    scope: Scope,
    req_seq: u64,
    cache_key: String,
    loader: Arc<dyn AssetLoader>,
    spawner: Arc<dyn TaskSpawner>,
}

pub(super) fn schedule_dynamic_image_load(
    rc: &Rc<RefCell<ViewTreeInner>>,
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    trimmed: String,
    resolved: PathBuf,
) {
    let (prev_scope, maybe_spawn) = {
        let mut inner = rc.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        if trimmed.is_empty() {
            let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) else {
                return;
            };
            if media.loaded_src_key.is_none()
                && media.image_source.is_none()
                && media.svg_template.is_none()
                && media.load_scope.is_none()
                && media.last_media_error.is_none()
            {
                return;
            }
            let prev_scope = media.load_scope.take();
            media.load_request_seq = media.load_request_seq.wrapping_add(1);
            media.loaded_src_key = None;
            media.last_media_error = None;
            crate::view_tree::media_nodes::clear_media_visuals(&mut inner, node_id);
            mark_image_node_dirty(&mut inner, node_id);
            (prev_scope, None)
        } else {
            let cache_key = if is_remote_url(&trimmed) || krui_ui_types::is_data_uri(&trimmed) {
                trimmed.clone()
            } else {
                resolved.to_string_lossy().into_owned()
            };
            let media = inner.ensure_media(node_id);
            if media.loaded_src_key.as_deref() == Some(cache_key.as_str()) {
                return;
            }
            let prev_scope = media.load_scope.take();
            media.load_request_seq = media.load_request_seq.wrapping_add(1);
            let req_seq = media.load_request_seq;
            media.loaded_src_key = Some(cache_key.clone());
            media.last_media_error = None;
            let spawn =
                prepare_dynamic_image_source(&mut inner, node_id, &trimmed, cache_key, req_seq);
            (prev_scope, spawn)
        }
    };
    if let Some(s) = prev_scope {
        s.dispose();
    }
    if let Some(payload) = maybe_spawn {
        spawn_image_load_task(tree_weak, node_id, payload);
    }
}

fn prepare_dynamic_image_source(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    trimmed: &str,
    cache_key: String,
    req_seq: u64,
) -> Option<SpawnImagePayload> {
    let loader_opt = inner.style.asset_loader();
    let spawner_opt = inner.style.task_spawner();
    if krui_ui_types::is_data_uri(trimmed) {
        if is_oversized_data_uri(trimmed) {
            fail_sync_image_load(inner, node_id, "Data URI exceeds size limit".to_string());
            return None;
        }
        let cold_key = crate::view_tree::dom::dom_store::components::BytesImageCacheKey::from_bytes(
            trimmed.as_bytes(),
        );
        inner.enqueue_cold(
            crate::view_tree::cold_queue::ColdKey::SvgDataUri(cold_key),
            crate::view_tree::cold_queue::ColdPriority::Visible,
            crate::view_tree::cold_queue::ColdPayload::SvgDataUri {
                targets: vec![crate::view_tree::cold_queue::ColdMediaTarget {
                    node_id,
                    req_seq,
                    seq_kind: crate::view_tree::cold_queue::MediaSeqKind::ImageLoad,
                    cancelled: None,
                }],
                uri: trimmed.to_owned(),
                cache_key: None,
            },
        );
        return None;
    }
    if let Some(cached) = inner.style.image_dedup().get_live_by_uri(&cache_key) {
        let media = inner.ensure_media(node_id);
        media.image_source = Some(ImageSource::Decoded(cached));
        media.svg_template = None;
        media.svg_cached = None;
        media.host_mounted_image = false;
        mark_image_node_dirty(inner, node_id);
        return None;
    }
    let Some(loader) = loader_opt else {
        let msg = if is_remote_url(trimmed) {
            format!("Remote image URL `{trimmed}` requires an AssetLoader")
        } else {
            format!("Local image path `{trimmed}` requires an AssetLoader")
        };
        fail_sync_image_load(inner, node_id, msg);
        return None;
    };
    let Some(spawner) = spawner_opt else {
        fail_sync_image_load(
            inner,
            node_id,
            format!("Async image load `{trimmed}` requires a TaskSpawner"),
        );
        return None;
    };
    let scope = Scope::new();
    inner.ensure_media(node_id).load_scope = Some(scope);
    Some(SpawnImagePayload {
        scope,
        req_seq,
        cache_key,
        loader,
        spawner,
    })
}

fn fail_sync_image_load(inner: &mut ViewTreeInner, node_id: NodeId, err: String) {
    crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
    inner.ensure_media(node_id).loaded_src_key = None;
    record_node_media_error(inner, node_id, err);
    inner.mark_dirty();
}

fn mark_image_node_dirty(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some(n) = inner.node_mut(node_id) {
        n.set_text_dirty(true);
    }
    sync_node_text_context(inner, node_id);
    inner.mark_dirty();
}

fn fetch_and_decode_image(
    uri: &str,
    loader: &dyn AssetLoader,
    cancelled: &AtomicBool,
) -> Result<DecodedImage, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Image load cancelled".to_string());
    }
    let bytes = loader.load_bytes(uri)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("Image load cancelled".to_string());
    }
    if bytes.len() > MAX_IMAGE_FILE_BYTES {
        return Err(format!(
            "Image `{uri}` ({} bytes) exceeds {} MiB limit",
            bytes.len(),
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        ));
    }
    #[cfg(feature = "image-decode")]
    {
        DecodedImage::from_encoded_bytes(&bytes)
    }
    #[cfg(not(feature = "image-decode"))]
    {
        drop(bytes);
        Err("Image decoding requires the `image-decode` feature".to_string())
    }
}

fn spawn_image_load_task(
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    payload: SpawnImagePayload,
) {
    let SpawnImagePayload {
        scope,
        req_seq,
        cache_key,
        loader,
        spawner,
    } = payload;
    let wake = krui_signals::current_wake_handle();
    let wake_spawner = Arc::clone(&spawner);
    let uri = cache_key.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_worker = Arc::clone(&cancelled);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let abort = match spawner.spawn_blocking(Box::new(move || {
        let res = fetch_and_decode_image(&uri, loader.as_ref(), cancelled_worker.as_ref());
        drop(tx.try_send(res));
        wake.wake();
        wake_spawner.wake_ui();
    })) {
        Ok(tok) => tok,
        Err(err) => {
            scope.dispose();
            apply_async_image_result(tree_weak, node_id, req_seq, &cache_key, Err(err));
            return;
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    let done_cleanup = Arc::clone(&done);
    scope.on_cleanup(move || {
        if !done_cleanup.load(Ordering::Acquire) {
            cancelled.store(true, Ordering::Release);
            abort.cancel();
        }
    });
    let weak_done = tree_weak.clone();
    let rx_cell = RefCell::new(Some(rx));
    scope.run(move || {
        krui_signals::register_async_poller_with_retention(move || {
            let Ok(mut slot) = rx_cell.try_borrow_mut() else {
                return (true, false);
            };
            let Some(rx_ref) = slot.as_ref() else {
                return (false, false);
            };
            match rx_ref.try_recv() {
                Ok(res) => {
                    done.store(true, Ordering::Release);
                    slot.take();
                    drop(slot);
                    apply_async_image_result(&weak_done, node_id, req_seq, &cache_key, res);
                    (false, true)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (true, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done.store(true, Ordering::Release);
                    slot.take();
                    drop(slot);
                    apply_async_image_result(
                        &weak_done,
                        node_id,
                        req_seq,
                        &cache_key,
                        Err("Image load worker disconnected".to_string()),
                    );
                    (false, false)
                }
            }
        });
    });
}

fn apply_async_image_result(
    weak_tree: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    req_seq: u64,
    cache_key: &str,
    result: Result<DecodedImage, String>,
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
            Ok(decoded) => Some(
                inner
                    .style
                    .image_dedup_mut()
                    .intern_uri(cache_key.to_owned(), decoded),
            ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use krui_ui_types::AbortToken;
    use std::sync::{Mutex, PoisonError};

    #[derive(Default)]
    struct RecordingLoader {
        seen: Mutex<Vec<String>>,
    }

    impl AssetLoader for RecordingLoader {
        fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(uri.to_string());
            Err("stub stop".to_string())
        }
    }

    #[derive(Default)]
    struct RecordingSpawner {
        tasks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    }

    impl TaskSpawner for RecordingSpawner {
        fn spawn(&self, task: Box<dyn FnOnce() + Send>) {
            self.tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        }

        fn spawn_blocking(&self, task: Box<dyn FnOnce() + Send>) -> Result<AbortToken, String> {
            self.tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
            Ok(AbortToken::passive())
        }

        fn wake_ui(&self) {}
    }

    #[test]
    fn schedule_dynamic_image_load_reloads_when_base_dir_changes_and_skips_empty_alloc() {
        krui_signals::ReactiveSession::new().enter(|| {
            let mut tree = ViewTree::new();
            let fresh = tree.create_element_node(
                None,
                "img",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            let weak = Rc::downgrade(&tree.inner);
            schedule_dynamic_image_load(&tree.inner, &weak, fresh, String::new(), PathBuf::new());
            assert!(tree.inner.borrow().media(fresh).is_none());

            let loader = Arc::new(RecordingLoader::default());
            let spawner = Arc::new(RecordingSpawner::default());
            tree.set_asset_loader(loader.clone());
            tree.set_task_spawner(spawner.clone());

            schedule_dynamic_image_load(
                &tree.inner,
                &weak,
                fresh,
                "photo.png".to_string(),
                PathBuf::from("dir_a/photo.png"),
            );
            let task_a = spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .expect("dir_a task");
            task_a();

            schedule_dynamic_image_load(
                &tree.inner,
                &weak,
                fresh,
                "photo.png".to_string(),
                PathBuf::from("dir_b/photo.png"),
            );
            let task_b = spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .expect("dir_b task must be dispatched for changed base_dir");
            task_b();
            let seen = loader.seen.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(
                seen.as_slice(),
                &["dir_a/photo.png".to_string(), "dir_b/photo.png".to_string()]
            );
        });
    }

    #[test]
    fn apply_data_uri_image_clears_host_mounted_image_flag() {
        let mut tree = ViewTree::new();
        let img = tree.create_element_node(
            None,
            "img",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let decoded = DecodedImage::from_rgba8(1, 1, vec![255, 0, 0, 255]).expect("1x1 image");
        tree.set_node_decoded_image(img, decoded);
        assert!(
            tree.inner
                .borrow()
                .media(img)
                .expect("media")
                .host_mounted_image
        );

        let weak = Rc::downgrade(&tree.inner);
        let svg_data_uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='red'/></svg>";
        schedule_dynamic_image_load(
            &tree.inner,
            &weak,
            img,
            svg_data_uri.to_string(),
            PathBuf::new(),
        );
        let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
        let inner = tree.inner.borrow();
        let media = inner.media(img).expect("media");
        assert!(media.image_source.is_none());
        assert!(media.svg_template.is_some());
        assert!(!media.host_mounted_image);
    }
}
