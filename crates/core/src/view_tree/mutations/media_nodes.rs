//! Retained media (`<img>`, `<svg>`, `ExternalTexture`) and `<a href>` link state for `ViewTree`.

mod image_load;

use crate::view_tree::dom::dom_store::components::BytesImageCacheKey;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use image_load::schedule_dynamic_image_load;
pub(crate) use image_load::{
    MAX_IMAGE_FILE_BYTES, cancel_pending_image_load as cancel_img_load,
    cancel_pending_svg_load as cancel_svg_load, is_oversized_data_uri,
};
use krui_a11y::SemanticRole;
use krui_signals::{Effect, Scope};
use krui_style::sanitize_untrusted_text;
use krui_ui_types::{DecodedImage, ExternalTextureId, ImageSource, SvgVectorTemplate};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) fn clear_media_visuals(inner: &mut ViewTreeInner, node_id: NodeId) {
    if inner.node(node_id).is_none() {
        return;
    }
    let media = inner.ensure_media(node_id);
    media.image_source = None;
    media.svg_template = None;
    media.svg_cached = None;
    media.host_mounted_image = false;
}

pub(crate) fn record_media_err(inner: &mut ViewTreeInner, node_id: NodeId, err: String) {
    if let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) {
        media.last_media_error = Some(err.clone());
    } else if inner.node(node_id).is_some() {
        inner.ensure_media(node_id).last_media_error = Some(err.clone());
    }
    inner.style.push_media_diagnostic(err);
}

fn promote_node_to_focusable_link(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    let Some(node) = inner.node_mut(node_id) else {
        return false;
    };
    if matches!(
        node.role,
        SemanticRole::GenericContainer | SemanticRole::Label
    ) {
        node.role = SemanticRole::Link;
    }
    if node.role.is_focusable() {
        inner
            .a11y_engine
            .register_focusable(A11yId::from(node_id).0);
    }
    true
}

impl ViewTree {
    /// Sets the `href` target on an `<a href="...">` hyperlink node and registers it as focusable.
    pub fn set_link_href(&mut self, node_id: NodeId, href: impl Into<String>) {
        let clean = sanitize_untrusted_text(&href.into());
        let mut inner = self.inner.borrow_mut();
        if !promote_node_to_focusable_link(&mut inner, node_id) {
            return;
        }
        inner.ensure_media(node_id).link_href = Some(clean);
        inner.mark_dirty();
    }

    /// Returns the hyperlink `href` configured on `node_id`, if any.
    pub fn link_href(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        inner.media(node_id).and_then(|m| m.link_href.clone())
    }

    /// Registers a host callback invoked whenever an `<a href="...">` link is activated.
    pub fn set_on_link_activate(&mut self, handler: impl Fn(String) + 'static) {
        self.inner.borrow_mut().dom.sparse_mut().on_link_activate = Some(Rc::new(handler));
    }

    /// Returns the most recently activated `<a href="...">` URL on this `ViewTree`, if any.
    pub fn last_activated_link(&self) -> Option<String> {
        self.inner.borrow().dom.sparse().last_activated_link.clone()
    }

    /// Binds a reactive `href` expression (`<a href={expr}>`) directly to `node_id`.
    pub fn bind_dynamic_link_href(
        &mut self,
        node_id: NodeId,
        getter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_link_href_rc(node_id, Rc::new(getter));
    }

    fn bind_dynamic_link_href_rc(&mut self, node_id: NodeId, getter: Rc<dyn Fn() -> String>) {
        if !promote_node_to_focusable_link(&mut self.inner.borrow_mut(), node_id) {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let next_href = sanitize_untrusted_text(&getter());
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                if inner.node(node_id).is_some() {
                    inner.ensure_media(node_id).link_href = Some(next_href);
                }
            }
        });
        self.attach_effect(node_id, effect);
    }
}

#[inline]
fn dispose_opt_scope(scope: Option<Scope>) {
    if let Some(s) = scope {
        s.dispose();
    }
}

impl ViewTree {
    /// Attaches a pre-decoded RGBA8 image (`<img>`) to `node_id` and marks layout + paint dirty.
    pub fn set_node_decoded_image(&mut self, node_id: NodeId, image: DecodedImage) {
        let prev_scope = {
            let mut inner = self.inner.borrow_mut();
            if inner.node(node_id).is_none() {
                return;
            }
            let prev_scope = cancel_img_load(&mut inner, node_id);
            let media = inner.ensure_media(node_id);
            media.image_source = Some(ImageSource::Decoded(image));
            media.svg_template = None;
            media.svg_cached = None;
            media.host_mounted_image = true;
            if let Some(n) = inner.node_mut(node_id) {
                n.set_text_dirty(true);
            }
            sync_node_text_context(&mut inner, node_id);
            inner.mark_dirty();
            prev_scope
        };
        dispose_opt_scope(prev_scope);
    }

    /// Schedules decoding of encoded PNG/JPEG/WebP bytes via the cold lane (zero sync decode on
    /// hot path; cache hits bind immediately). Call `run_cold` outside the frame to apply misses.
    pub fn set_node_image_bytes(
        &mut self,
        node_id: NodeId,
        encoded_bytes: &[u8],
    ) -> Result<(), String> {
        if encoded_bytes.len() > MAX_IMAGE_FILE_BYTES {
            return Err(format!(
                "Image bytes exceed {} MiB limit",
                MAX_IMAGE_FILE_BYTES / (1024 * 1024)
            ));
        }
        let key = BytesImageCacheKey::from_bytes(encoded_bytes);
        let cached = {
            let inner = self.inner.borrow();
            if inner.node(node_id).is_none() {
                return Err("Node is no longer alive".to_string());
            }
            inner.style.image_dedup().get_bytes_hit(&key)
        };
        if let Some(cached) = cached {
            self.set_node_decoded_image(node_id, cached);
            return Ok(());
        }
        let prev_scope = {
            let mut inner = self.inner.borrow_mut();
            let prev_scope = cancel_img_load(&mut inner, node_id);
            let media = inner.ensure_media(node_id);
            let req_seq = media.load_request_seq;
            inner.enqueue_cold(
                crate::view_tree::cold_queue::ColdKey::ImageBytes(key),
                crate::view_tree::cold_queue::ColdPriority::Visible,
                crate::view_tree::cold_queue::ColdPayload::ImageBytes {
                    targets: vec![crate::view_tree::cold_queue::ColdMediaTarget {
                        node_id,
                        req_seq,
                        seq_kind: crate::view_tree::cold_queue::MediaSeqKind::ImageLoad,
                        cancelled: None,
                    }],
                    key,
                    bytes: encoded_bytes.to_vec(),
                },
            );
            prev_scope
        };
        dispose_opt_scope(prev_scope);
        Ok(())
    }

    /// Binds a reactive image file path (`<img src={expr}>`) directly to `node_id`.
    pub fn bind_dynamic_image_src(
        &mut self,
        node_id: NodeId,
        getter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_image_src_rc(node_id, None, Rc::new(getter));
    }

    /// Binds a reactive image file path with an explicit base directory for relative assets.
    pub fn bind_dynamic_image_src_in_dir(
        &mut self,
        node_id: NodeId,
        base_dir: PathBuf,
        getter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_image_src_rc(node_id, Some(base_dir), Rc::new(getter));
    }

    fn bind_dynamic_image_src_rc(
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
            let resolved = resolve_asset_path(&trimmed, base_dir.as_deref());
            schedule_dynamic_image_load(&rc, &tree_weak, node_id, trimmed, resolved);
        });
        self.attach_effect(node_id, effect);
    }

    /// Mounts a host-owned external GPU texture slot (`ExternalTexture`) onto `node_id`.
    pub fn mount_external_texture(
        &mut self,
        node_id: NodeId,
        id: ExternalTextureId,
        width: u32,
        height: u32,
    ) {
        let next = ImageSource::External { id, width, height };
        let prev_scope = {
            let mut inner = self.inner.borrow_mut();
            if inner.node(node_id).is_none() {
                return;
            }
            if inner
                .media(node_id)
                .is_some_and(|m| m.host_mounted_image && m.image_source.as_ref() == Some(&next))
            {
                return;
            }
            let prev_scope = cancel_img_load(&mut inner, node_id);
            let media = inner.ensure_media(node_id);
            media.image_source = Some(next);
            media.svg_template = None;
            media.svg_cached = None;
            media.host_mounted_image = true;
            inner.mark_dirty();
            prev_scope
        };
        dispose_opt_scope(prev_scope);
    }

    /// Attaches a compiled vector `<svg>` template to `node_id`.
    pub fn set_node_svg_template(&mut self, node_id: NodeId, template: SvgVectorTemplate) {
        let prev_scope = {
            let mut inner = self.inner.borrow_mut();
            if inner.node(node_id).is_none() {
                return;
            }
            let prev_scope = cancel_svg_load(&mut inner, node_id);
            let media = inner.ensure_media(node_id);
            media.svg_template = Some(template);
            media.svg_cached = None;
            if let Some(n) = inner.node_mut(node_id) {
                n.set_text_dirty(true);
            }
            sync_node_text_context(&mut inner, node_id);
            inner.mark_dirty();
            prev_scope
        };
        dispose_opt_scope(prev_scope);
    }
}

pub(crate) fn schedule_image_src_load(
    rc: &Rc<std::cell::RefCell<ViewTreeInner>>,
    node_id: NodeId,
    raw_src: &str,
) {
    let trimmed = raw_src.trim().to_string();
    let resolved = resolve_asset_path(&trimmed, None);
    let tree_weak = Rc::downgrade(rc);
    image_load::schedule_dynamic_image_load(rc, &tree_weak, node_id, trimmed, resolved);
}

fn resolve_asset_path(raw: &str, base_dir: Option<&Path>) -> std::path::PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() || base_dir.is_none() {
        p.to_path_buf()
    } else if let Some(dir) = base_dir {
        dir.join(p)
    } else {
        p.to_path_buf()
    }
}
