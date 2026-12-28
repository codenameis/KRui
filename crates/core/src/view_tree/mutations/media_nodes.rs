//! Retained media (`<img>`, `<svg>`, `ExternalTexture`) and `<a href>` link state for `ViewTree`.

mod image_load;
mod links;

use crate::view_tree::dom::dom_store::components::BytesImageCacheKey;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use image_load::{MAX_IMAGE_FILE_BYTES, schedule_dynamic_image_load};
pub(crate) use image_load::{
    cancel_pending_image_load as cancel_img_load, cancel_pending_svg_load as cancel_svg_load,
};
use krui_signals::{Effect, Scope};
use krui_ui_types::{DecodedImage, ExternalTextureId, ImageSource, SvgVectorTemplate};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) fn clear_media_visuals(inner: &mut ViewTreeInner, node_id: NodeId) {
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

    /// Decodes encoded PNG/JPEG/WebP bytes and binds the resulting image to `node_id`.
    pub fn set_node_image_bytes(
        &mut self,
        node_id: NodeId,
        encoded_bytes: &[u8],
    ) -> Result<(), String> {
        if self.inner.borrow().node(node_id).is_none() {
            return Err("Node is no longer alive".to_string());
        }
        let key = BytesImageCacheKey::from_bytes(encoded_bytes);
        let cached = self.inner.borrow().style.image_dedup().get_bytes_hit(&key);
        if let Some(cached) = cached {
            self.set_node_decoded_image(node_id, cached);
            return Ok(());
        }
        let decoded = match DecodedImage::from_encoded_bytes(encoded_bytes) {
            Ok(img) => img,
            Err(err) => {
                self.clear_node_image_source(node_id);
                record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
                return Err(err);
            }
        };
        self.inner
            .borrow_mut()
            .style
            .image_dedup_mut()
            .insert_bytes(key, &decoded);
        self.set_node_decoded_image(node_id, decoded);
        Ok(())
    }

    /// Loads and decodes a raster image from `path` via the host-injected [`krui_ui_types::AssetLoader`].
    pub fn set_node_image_file(
        &mut self,
        node_id: NodeId,
        path: impl AsRef<Path>,
    ) -> Result<(), String> {
        if self.inner.borrow().node(node_id).is_none() {
            return Err("Node is no longer alive".to_string());
        }
        let path_ref = path.as_ref();
        let Some(path_str) = path_ref.to_str() else {
            let err = format!("Image path `{}` is not valid UTF-8", path_ref.display());
            self.clear_node_image_source(node_id);
            record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
            return Err(err);
        };
        if krui_ui_types::is_remote_url(path_str) {
            let err = format!("Remote image URL `{path_str}` cannot be opened as a local file");
            self.clear_node_image_source(node_id);
            record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
            return Err(err);
        }
        let cached = self
            .inner
            .borrow()
            .style
            .image_dedup()
            .get_live_by_uri(path_str);
        let decoded = match cached {
            Some(img) => img,
            None => {
                let Some(loader) = self.inner.borrow().style.asset_loader() else {
                    let err = format!("Local image path `{path_str}` requires an AssetLoader");
                    self.clear_node_image_source(node_id);
                    record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
                    return Err(err);
                };
                let bytes = match loader.load_bytes(path_str) {
                    Ok(b) if b.len() <= MAX_IMAGE_FILE_BYTES => b,
                    Ok(b) => {
                        let err = format!(
                            "Image `{path_str}` ({} bytes) exceeds {} MiB limit",
                            b.len(),
                            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
                        );
                        self.clear_node_image_source(node_id);
                        record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
                        return Err(err);
                    }
                    Err(err) => {
                        self.clear_node_image_source(node_id);
                        record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
                        return Err(err);
                    }
                };
                match DecodedImage::from_encoded_bytes(&bytes) {
                    Ok(img) => self
                        .inner
                        .borrow_mut()
                        .style
                        .image_dedup_mut()
                        .intern_uri(path_str.to_owned(), img),
                    Err(err) => {
                        self.clear_node_image_source(node_id);
                        record_media_err(&mut self.inner.borrow_mut(), node_id, err.clone());
                        return Err(err);
                    }
                }
            }
        };
        self.set_node_decoded_image(node_id, decoded);
        if let Some(m) = self
            .inner
            .borrow_mut()
            .dom
            .sparse_mut()
            .media
            .get_mut(&node_id)
        {
            m.host_mounted_image = false;
        }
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

    fn clear_node_image_source(&mut self, node_id: NodeId) {
        let prev_scope = {
            let mut inner = self.inner.borrow_mut();
            let prev_scope = cancel_img_load(&mut inner, node_id);
            if let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) {
                media.image_source = None;
                media.svg_template = None;
                media.svg_cached = None;
                media.host_mounted_image = false;
            }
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
