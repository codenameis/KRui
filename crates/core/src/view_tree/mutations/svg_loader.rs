//! Sans-IO runtime `data:` and [`AssetLoader`]-backed `<svg src="...">` resolution for `ViewTree`.

use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::{Effect, Scope};
use krui_ui_types::{
    AssetLoader, MAX_SVG_ASSET_BYTES, SvgVectorTemplate, TaskSpawner, is_remote_url,
    parse_svg_markup_to_template,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

impl ViewTree {
    /// Registers a host-provided [`AssetLoader`] for SVG and media URI loading.
    pub fn set_asset_loader(&mut self, loader: Arc<dyn AssetLoader>) {
        self.inner.borrow_mut().style.set_asset_loader(loader);
    }

    /// Registers a host-provided [`TaskSpawner`] for asynchronous image and SVG loads.
    pub fn set_task_spawner(&mut self, spawner: Arc<dyn TaskSpawner>) {
        self.inner.borrow_mut().style.set_task_spawner(spawner);
    }

    /// Loads an SVG icon resource from a static path, `data:` URI, or remote URL via [`AssetLoader`].
    pub fn set_node_svg_src(&mut self, node_id: NodeId, src: &str) {
        self.apply_svg_src_once(node_id, None, src);
    }

    /// Loads an SVG icon resource resolving relative paths from `base_dir`.
    pub fn set_node_svg_src_in_dir(&mut self, node_id: NodeId, base_dir: PathBuf, src: &str) {
        self.apply_svg_src_once(node_id, Some(&base_dir), src);
    }

    /// Reactively binds `<svg src={expr}>` onto `node_id`.
    pub fn bind_dynamic_svg_src(&mut self, node_id: NodeId, getter: impl Fn() -> String + 'static) {
        self.bind_dynamic_svg_src_rc(node_id, None, Rc::new(getter));
    }

    /// Reactively binds `<svg src={expr}>` onto `node_id` resolving relative paths via `base_dir`.
    pub fn bind_dynamic_svg_src_in_dir(
        &mut self,
        node_id: NodeId,
        base_dir: PathBuf,
        getter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_svg_src_rc(node_id, Some(base_dir), Rc::new(getter));
    }

    fn apply_svg_src_once(&mut self, node_id: NodeId, base_dir: Option<&Path>, src: &str) {
        let trimmed = src.trim().to_string();
        let tree_weak = Rc::downgrade(&self.inner);
        schedule_svg_load(&self.inner, &tree_weak, node_id, base_dir, trimmed);
    }

    fn bind_dynamic_svg_src_rc(
        &mut self,
        node_id: NodeId,
        base_dir: Option<PathBuf>,
        getter: Rc<dyn Fn() -> String>,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let raw_src = getter();
            let Some(rc) = tree_weak.upgrade() else {
                return;
            };
            let trimmed = raw_src.trim().to_string();
            schedule_svg_load(&rc, &tree_weak, node_id, base_dir.as_deref(), trimmed);
        });
        self.attach_effect(node_id, effect);
    }
}

pub(crate) fn schedule_svg_src_load(
    rc: &Rc<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    raw_src: &str,
) {
    let trimmed = raw_src.trim().to_string();
    let tree_weak = Rc::downgrade(rc);
    schedule_svg_load(rc, &tree_weak, node_id, None, trimmed);
}

struct PreparedSvgJob {
    scope: Scope,
    req_seq: u64,
    cache_key: String,
    loader: Arc<dyn AssetLoader>,
    spawner: Arc<dyn TaskSpawner>,
}

fn schedule_svg_load(
    rc: &Rc<RefCell<ViewTreeInner>>,
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    base_dir: Option<&Path>,
    trimmed: String,
) {
    let (prev_scope, immediate, job) = prepare_svg_load(rc, node_id, base_dir, &trimmed);
    if let Some(s) = prev_scope {
        s.dispose();
    }
    if let Some(tpl_opt) = immediate {
        apply_template_direct(rc, node_id, tpl_opt);
        return;
    }
    if let Some(payload) = job {
        spawn_svg_load_task(tree_weak, node_id, payload);
    }
}

fn prepare_svg_load(
    rc: &Rc<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    base_dir: Option<&Path>,
    trimmed: &str,
) -> (
    Option<Scope>,
    Option<Option<SvgVectorTemplate>>,
    Option<PreparedSvgJob>,
) {
    let mut inner = rc.borrow_mut();
    if inner.node(node_id).is_none() {
        return (None, None, None);
    }
    if trimmed.is_empty() {
        let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) else {
            return (None, None, None);
        };
        if media.loaded_svg_src_key.is_none()
            && media.svg_template.is_none()
            && media.svg_load_scope.is_none()
            && media.last_media_error.is_none()
        {
            return (None, None, None);
        }
        let prev_scope = media.svg_load_scope.take();
        media.svg_load_request_seq = media.svg_load_request_seq.wrapping_add(1);
        media.loaded_svg_src_key = None;
        media.last_media_error = None;
        return (prev_scope, Some(None), None);
    }
    let cache_key = svg_cache_key(trimmed, base_dir);
    let cached = inner.style.cached_svg(&cache_key);
    let loader_opt = inner.style.asset_loader();
    let spawner_opt = inner.style.task_spawner();
    let media = inner.ensure_media(node_id);
    if media.loaded_svg_src_key.as_deref() == Some(cache_key.as_str()) {
        return (None, None, None);
    }
    let prev_scope = media.svg_load_scope.take();
    media.svg_load_request_seq = media.svg_load_request_seq.wrapping_add(1);
    let req_seq = media.svg_load_request_seq;
    media.loaded_svg_src_key = Some(cache_key.clone());
    media.last_media_error = None;

    if let Some(hit) = cached {
        return (prev_scope, Some(Some(hit)), None);
    }
    if krui_ui_types::is_data_uri(trimmed) {
        let is_svg_prefix = trimmed
            .get(..18)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:image/svg+xml"));
        if !is_svg_prefix {
            media.loaded_svg_src_key = None;
            crate::view_tree::media_nodes::record_media_err(
                &mut inner,
                node_id,
                format!("Invalid or unsupported SVG data URI `{trimmed}`"),
            );
            return (prev_scope, Some(None), None);
        }
        if crate::view_tree::media_nodes::is_oversized_data_uri(trimmed) {
            media.loaded_svg_src_key = None;
            crate::view_tree::media_nodes::record_media_err(
                &mut inner,
                node_id,
                "SVG data URI exceeds size limit".to_string(),
            );
            return (prev_scope, Some(None), None);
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
                    seq_kind: crate::view_tree::cold_queue::MediaSeqKind::SvgLoad,
                    cancelled: None,
                }],
                uri: trimmed.to_owned(),
                cache_key: Some(cache_key),
            },
        );
        return (prev_scope, None, None);
    }
    let Some(loader) = loader_opt else {
        media.loaded_svg_src_key = None;
        let msg = if is_remote_url(trimmed) {
            format!("Remote SVG URL `{trimmed}` requires an AssetLoader")
        } else {
            format!("SVG source `{trimmed}` requires an AssetLoader")
        };
        crate::view_tree::media_nodes::record_media_err(&mut inner, node_id, msg);
        return (prev_scope, Some(None), None);
    };
    let Some(spawner) = spawner_opt else {
        media.loaded_svg_src_key = None;
        crate::view_tree::media_nodes::record_media_err(
            &mut inner,
            node_id,
            format!("Async SVG load `{trimmed}` requires a TaskSpawner"),
        );
        return (prev_scope, Some(None), None);
    };
    let scope = Scope::new();
    media.svg_load_scope = Some(scope);
    (
        prev_scope,
        None,
        Some(PreparedSvgJob {
            scope,
            req_seq,
            cache_key,
            loader,
            spawner,
        }),
    )
}

fn svg_cache_key(trimmed: &str, base_dir: Option<&Path>) -> String {
    if is_remote_url(trimmed) || krui_ui_types::is_data_uri(trimmed) {
        trimmed.to_string()
    } else {
        resolve_svg_asset_path(trimmed, base_dir)
            .to_string_lossy()
            .into_owned()
    }
}

fn apply_template_direct(
    rc: &Rc<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    tpl: Option<SvgVectorTemplate>,
) {
    let mut inner = rc.borrow_mut();
    if inner.node(node_id).is_none() {
        return;
    }
    let media = inner.ensure_media(node_id);
    media.svg_template = tpl;
    media.svg_cached = None;
    if let Some(n) = inner.node_mut(node_id) {
        n.set_text_dirty(true);
    }
    sync_node_text_context(&mut inner, node_id);
    inner.mark_dirty();
}

fn load_and_parse_svg_uri(
    uri: &str,
    loader: &dyn AssetLoader,
    cancelled: &AtomicBool,
) -> Result<SvgVectorTemplate, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("SVG load cancelled".to_string());
    }
    let bytes = loader.load_bytes(uri)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("SVG load cancelled".to_string());
    }
    if bytes.len() > MAX_SVG_ASSET_BYTES {
        return Err("SVG asset exceeds 2 MiB limit".to_string());
    }
    let text = std::str::from_utf8(&bytes).map_err(|e| format!("SVG asset is not UTF-8: {e}"))?;
    parse_svg_markup_to_template(text)
}

fn spawn_svg_load_task(
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    payload: PreparedSvgJob,
) {
    let PreparedSvgJob {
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
        let res = load_and_parse_svg_uri(&uri, loader.as_ref(), cancelled_worker.as_ref());
        drop(tx.try_send(res));
        wake.wake();
        wake_spawner.wake_ui();
    })) {
        Ok(tok) => tok,
        Err(err) => {
            scope.dispose();
            apply_async_svg_result(tree_weak, node_id, req_seq, &cache_key, Err(err));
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
                    apply_async_svg_result(&weak_done, node_id, req_seq, &cache_key, res);
                    (false, true)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (true, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done.store(true, Ordering::Release);
                    slot.take();
                    drop(slot);
                    apply_async_svg_result(
                        &weak_done,
                        node_id,
                        req_seq,
                        &cache_key,
                        Err("SVG load worker disconnected".to_string()),
                    );
                    (false, false)
                }
            }
        });
    });
}

fn apply_async_svg_result(
    weak_tree: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    req_seq: u64,
    cache_key: &str,
    result: Result<SvgVectorTemplate, String>,
) {
    let Some(rc) = weak_tree.upgrade() else {
        return;
    };
    let finished_scope = {
        let mut inner = rc.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        let media = inner.ensure_media(node_id);
        if media.svg_load_request_seq != req_seq {
            return;
        }
        let sc = media.svg_load_scope.take();
        match result {
            Ok(tpl) => {
                media.svg_template = Some(tpl.clone());
                media.svg_cached = None;
                media.last_media_error = None;
                inner.style.cache_svg(cache_key.to_string(), tpl);
            }
            Err(err) => {
                media.svg_template = None;
                media.svg_cached = None;
                media.loaded_svg_src_key = None;
                crate::view_tree::media_nodes::record_media_err(&mut inner, node_id, err);
            }
        }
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

pub(crate) fn resolve_svg_asset_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    base_dir.map_or_else(|| p.to_path_buf(), |d| d.join(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_ui_types::AbortToken;
    use std::sync::{Mutex, PoisonError};

    struct StubSvgLoader;

    impl AssetLoader for StubSvgLoader {
        fn load_bytes(&self, _uri: &str) -> Result<Vec<u8>, String> {
            Ok(
                br#"<svg viewBox="0 0 24 24"><rect x="2" y="2" width="10" height="10"/></svg>"#
                    .to_vec(),
            )
        }
    }

    #[derive(Default)]
    struct RecordingSpawner {
        tasks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
        tokens: Mutex<Vec<AbortToken>>,
    }

    impl TaskSpawner for RecordingSpawner {
        fn spawn(&self, task: Box<dyn FnOnce() + Send>) {
            self.tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        }

        fn spawn_blocking(&self, task: Box<dyn FnOnce() + Send>) -> Result<AbortToken, String> {
            let token = AbortToken::passive();
            self.tokens
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(token.clone());
            self.tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
            Ok(token)
        }

        fn wake_ui(&self) {}
    }

    #[test]
    fn data_uri_svg_mounts_synchronously() {
        let mut tree = ViewTree::new();
        let n1 = tree.create_element_node(
            None,
            "svg",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_node_svg_src(
            n1,
            "data:image/svg+xml;utf8,%3Csvg%20viewBox%3D%220%200%2024%2024%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%226%22/%3E%3C/svg%3E",
        );
        let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
        let tpl1 = tree
            .inner
            .borrow()
            .media(n1)
            .and_then(|m| m.svg_template.clone())
            .expect("data uri svg template mounted");
        assert_eq!(tpl1.ops.len(), 1);
    }

    #[test]
    fn async_svg_requires_spawner_mounts_via_injected_loader_and_cancels_on_unmount() {
        krui_signals::ReactiveSession::new().enter(|| {
            let mut tree = ViewTree::new();
            let root = tree.create_element_node(
                None,
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            let n1 = tree.create_element_node(
                Some(root),
                "svg",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_asset_loader(Arc::new(StubSvgLoader));
            tree.set_node_svg_src(n1, "https://example.test/icon.svg");
            assert!(
                tree.node_media_error(n1)
                    .is_some_and(|e| e.contains("TaskSpawner"))
            );

            let spawner = Arc::new(RecordingSpawner::default());
            let spawner_trait: Arc<dyn TaskSpawner> = spawner.clone();
            tree.set_task_spawner(spawner_trait);
            tree.set_node_svg_src(n1, "https://example.test/icon.svg");

            let job1 = spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .expect("spawned svg task");
            job1();
            let _ = krui_signals::poll_async_tasks();

            let tpl = tree
                .inner
                .borrow()
                .media(n1)
                .and_then(|m| m.svg_template.clone())
                .expect("async svg template mounted");
            assert_eq!(tpl.ops.len(), 1);

            let n2 = tree.create_element_node(
                Some(root),
                "svg",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_node_svg_src(n2, "https://example.test/second.svg");
            let tok2 = spawner
                .tokens
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(1)
                .cloned()
                .expect("second abort token");
            assert!(!tok2.is_cancelled());
            assert!(tree.unmount(n2));
            assert!(tok2.is_cancelled());
        });
    }

    #[test]
    fn set_node_svg_src_in_dir_reloads_when_base_dir_changes_for_same_relative_src() {
        struct DirKeyLoader;
        impl AssetLoader for DirKeyLoader {
            fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String> {
                if uri.contains("dir_a") {
                    Ok(
                        br#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="6"/></svg>"#
                            .to_vec(),
                    )
                } else {
                    Ok(br#"<svg viewBox="0 0 24 24"><rect x="1" y="1" width="8" height="8"/><rect x="10" y="10" width="8" height="8"/></svg>"#.to_vec())
                }
            }
        }

        krui_signals::ReactiveSession::new().enter(|| {
            let mut tree = ViewTree::new();
            let n1 = tree.create_element_node(
                None,
                "svg",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            let spawner = Arc::new(RecordingSpawner::default());
            tree.set_asset_loader(Arc::new(DirKeyLoader));
            tree.set_task_spawner(spawner.clone());

            tree.set_node_svg_src_in_dir(n1, PathBuf::from("dir_a"), "icon.svg");
            let job_a = spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .expect("dir_a svg task");
            job_a();
            let _ = krui_signals::poll_async_tasks();
            let ops_a = tree
                .inner
                .borrow()
                .media(n1)
                .and_then(|m| m.svg_template.as_ref().map(|t| t.ops.len()));
            assert_eq!(ops_a, Some(1));

            tree.set_node_svg_src_in_dir(n1, PathBuf::from("dir_b"), "icon.svg");
            let job_b = spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .expect("dir_b svg task must be dispatched for changed base_dir");
            job_b();
            let _ = krui_signals::poll_async_tasks();
            let ops_b = tree
                .inner
                .borrow()
                .media(n1)
                .and_then(|m| m.svg_template.as_ref().map(|t| t.ops.len()));
            assert_eq!(ops_b, Some(2));
        });
    }

    #[test]
    fn empty_svg_src_skips_sparse_alloc_and_malformed_data_uri_skips_loader() {
        let mut tree = ViewTree::new();
        let fresh = tree.create_element_node(
            None,
            "svg",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_node_svg_src(fresh, "");
        assert!(tree.inner.borrow().media(fresh).is_none());

        let spawner = Arc::new(RecordingSpawner::default());
        tree.set_asset_loader(Arc::new(StubSvgLoader));
        tree.set_task_spawner(spawner.clone());
        tree.set_node_svg_src_in_dir(fresh, PathBuf::from("dir_a"), "data:image/png;base64,AAAA");
        assert!(
            tree.node_media_error(fresh)
                .is_some_and(|e| e.contains("data URI"))
        );
        assert!(
            spawner
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
    }
}
