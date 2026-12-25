//! Runtime local, `data:`, and remote `AssetLoader` `<svg src="...">` resolution for `ViewTree`.

use crate::media::SvgVectorTemplate;
use crate::view_tree::grapheme::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use krui_signals::{spawn_tokio_task, try_tokio_handle};
use krui_signals::{Effect, Scope};
#[cfg(not(target_arch = "wasm32"))]
use krui_ui_types::MAX_SVG_ASSET_BYTES;
use krui_ui_types::{
    decode_svg_data_uri, is_remote_url, parse_svg_markup_to_template, AssetLoader,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;

impl ViewTree {
    /// Registers a host-provided [`AssetLoader`] for remote `http(s)://` SVG and media URIs.
    pub fn set_asset_loader(&mut self, loader: Arc<dyn AssetLoader>) {
        self.inner.borrow_mut().style.set_asset_loader(loader);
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
        self.inner.borrow_mut().push_effect(node_id, effect);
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
    if let Some((scope, req_seq, target, loader)) = job {
        spawn_svg_load_task(tree_weak, scope, node_id, req_seq, target, loader);
    }
}

enum SvgFetchTarget {
    Remote(String),
    Local(PathBuf),
}

type PreparedSvgJob = (Scope, u64, SvgFetchTarget, Option<Arc<dyn AssetLoader>>);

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
    let cache_key = svg_cache_key(trimmed, base_dir);
    let cached = inner.style.cached_svg(&cache_key);
    let loader = inner.style.asset_loader();
    let media = inner.ensure_media(node_id);
    if media.loaded_svg_src_key.as_deref() == Some(trimmed) {
        return (None, None, None);
    }
    let prev_scope = media.svg_load_scope.take();
    media.svg_load_request_seq = media.svg_load_request_seq.wrapping_add(1);
    let req_seq = media.svg_load_request_seq;
    media.loaded_svg_src_key = Some(trimmed.to_string());

    if trimmed.is_empty() {
        return (prev_scope, Some(None), None);
    }
    if let Some(hit) = cached {
        return (prev_scope, Some(Some(hit)), None);
    }
    if let Some(xml) = decode_svg_data_uri(trimmed) {
        let parsed = parse_svg_markup_to_template(&xml).ok();
        if let Some(ref tpl) = parsed {
            inner.style.cache_svg(cache_key, tpl.clone());
        } else {
            media.loaded_svg_src_key = None;
        }
        return (prev_scope, Some(parsed), None);
    }
    let target = if is_remote_url(trimmed) {
        if loader.is_none() {
            media.loaded_svg_src_key = None;
            return (prev_scope, Some(None), None);
        }
        SvgFetchTarget::Remote(trimmed.to_string())
    } else {
        SvgFetchTarget::Local(resolve_svg_asset_path(trimmed, base_dir))
    };
    let scope = Scope::new();
    media.svg_load_scope = Some(scope);
    (prev_scope, None, Some((scope, req_seq, target, loader)))
}

fn svg_cache_key(trimmed: &str, base_dir: Option<&Path>) -> String {
    if is_remote_url(trimmed) || decode_svg_data_uri(trimmed).is_some() {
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

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn spawn_svg_load_task(
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    target: SvgFetchTarget,
    loader: Option<Arc<dyn AssetLoader>>,
) {
    let cache_key = match &target {
        SvgFetchTarget::Remote(url) => url.clone(),
        SvgFetchTarget::Local(p) => p.to_string_lossy().into_owned(),
    };
    let weak_done = tree_weak.clone();
    load_scope.run(move || {
        let _handle = spawn_tokio_task(
            async move {
                let handle = try_tokio_handle().ok()?;
                handle
                    .spawn_blocking(move || load_and_parse_svg_target(target, loader.as_deref()))
                    .await
                    .ok()
                    .flatten()
            },
            move |tpl_opt| {
                apply_async_svg_result(&weak_done, node_id, req_seq, &cache_key, tpl_opt);
            },
        );
    });
}

#[cfg(all(not(feature = "tokio"), not(target_arch = "wasm32")))]
fn spawn_svg_load_task(
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    load_scope: Scope,
    node_id: NodeId,
    req_seq: u64,
    target: SvgFetchTarget,
    loader: Option<Arc<dyn AssetLoader>>,
) {
    let cache_key = match &target {
        SvgFetchTarget::Remote(url) => url.clone(),
        SvgFetchTarget::Local(p) => p.to_string_lossy().into_owned(),
    };
    let wake = krui_signals::current_wake_handle();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("krui-asset-load".to_string())
        .spawn(move || {
            let tpl = load_and_parse_svg_target(target, loader.as_deref());
            drop(tx.try_send(tpl));
            wake.wake();
        });
    if spawned.is_err() {
        load_scope.dispose();
        apply_async_svg_result(tree_weak, node_id, req_seq, &cache_key, None);
        return;
    }
    let weak_done = tree_weak.clone();
    let rx_cell = RefCell::new(Some(rx));
    load_scope.run(move || {
        krui_signals::register_async_poller_with_retention(move || {
            let Ok(mut slot) = rx_cell.try_borrow_mut() else {
                return (true, false);
            };
            let Some(rx_ref) = slot.as_ref() else {
                return (false, false);
            };
            match rx_ref.try_recv() {
                Ok(tpl_opt) => {
                    slot.take();
                    drop(slot);
                    apply_async_svg_result(&weak_done, node_id, req_seq, &cache_key, tpl_opt);
                    (false, true)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (true, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    slot.take();
                    drop(slot);
                    apply_async_svg_result(&weak_done, node_id, req_seq, &cache_key, None);
                    (false, false)
                }
            }
        });
    });
}

#[cfg(target_arch = "wasm32")]
fn spawn_svg_load_task(
    _tree_weak: &Weak<RefCell<ViewTreeInner>>,
    load_scope: Scope,
    _node_id: NodeId,
    _req_seq: u64,
    target: SvgFetchTarget,
    _loader: Option<Arc<dyn AssetLoader>>,
) {
    match target {
        SvgFetchTarget::Remote(_url) => {}
        SvgFetchTarget::Local(_path) => {}
    }
    load_scope.dispose();
}

#[cfg(not(target_arch = "wasm32"))]
fn load_and_parse_svg_target(
    target: SvgFetchTarget,
    loader: Option<&dyn AssetLoader>,
) -> Option<SvgVectorTemplate> {
    let bytes = match target {
        SvgFetchTarget::Remote(url) => loader?.load_bytes(&url).ok()?,
        SvgFetchTarget::Local(path) => read_bounded_svg_file(&path).ok()?,
    };
    if bytes.len() > MAX_SVG_ASSET_BYTES {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    parse_svg_markup_to_template(text).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_bounded_svg_file(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("SVG path is not a regular file".to_string());
    }
    if meta.len() > MAX_SVG_ASSET_BYTES as u64 {
        return Err("SVG file exceeds 2 MiB limit".to_string());
    }
    let mut buf = Vec::new();
    file.take((MAX_SVG_ASSET_BYTES as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > MAX_SVG_ASSET_BYTES {
        return Err("SVG file exceeds 2 MiB limit".to_string());
    }
    Ok(buf)
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_async_svg_result(
    weak_tree: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    req_seq: u64,
    cache_key: &str,
    tpl_opt: Option<SvgVectorTemplate>,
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
        media.svg_template = tpl_opt.clone();
        media.svg_cached = None;
        if let Some(tpl) = tpl_opt {
            inner.style.cache_svg(cache_key.to_string(), tpl);
        } else {
            media.loaded_svg_src_key = None;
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
        let tpl1 = tree
            .inner
            .borrow()
            .media(n1)
            .and_then(|m| m.svg_template.clone())
            .expect("data uri svg template mounted");
        assert_eq!(tpl1.ops.len(), 1);
    }
}
