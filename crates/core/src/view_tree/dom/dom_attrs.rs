//! Runtime HTML attribute storage and semantic synchronization into `ViewTree` domain state.

mod sync;
pub(crate) use self::sync::apply_input_kind_transition;
use self::sync::{
    sync_img_src_attr, sync_range_bounds_from_attrs, sync_type_attr, sync_value_attr,
};
use crate::view_tree::grapheme::sync_node_text_context;
use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::Effect;
use krui_style::sanitize_untrusted_text;
use std::rc::Rc;

#[derive(Default)]
pub(crate) enum AttrDeferredCallbacks {
    #[default]
    None,
    Focus(crate::view_tree::focus_pointer::FocusTransitionCallbacks),
    Radio(Vec<crate::view_tree::controls::CheckedCallback>),
    LoadImageSrc(NodeId, String),
    LoadSvgSrc(NodeId, String),
}

impl AttrDeferredCallbacks {
    pub(crate) fn invoke_with_tree(self, inner_rc: &Rc<std::cell::RefCell<ViewTreeInner>>) {
        match self {
            Self::LoadImageSrc(nid, src) => {
                crate::view_tree::media_nodes::schedule_image_src_load(inner_rc, nid, &src);
            }
            Self::LoadSvgSrc(nid, src) => {
                crate::view_tree::dom::svg_loader::schedule_svg_src_load(inner_rc, nid, &src);
            }
            other => other.invoke(),
        }
    }

    pub(crate) fn invoke(self) {
        match self {
            Self::None | Self::LoadImageSrc(..) | Self::LoadSvgSrc(..) => {}
            Self::Focus(cbs) => cbs.invoke(),
            Self::Radio(cbs) => krui_signals::batch(|| {
                for (cb, val) in cbs {
                    cb(val);
                }
            }),
        }
    }
}

impl ViewTree {
    /// Sets or updates a static/runtime HTML attribute on `node_id` and synchronizes semantics.
    pub fn set_node_attr(
        &mut self,
        node_id: NodeId,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        let deferred = {
            let mut inner = self.inner.borrow_mut();
            set_node_attr_inner(&mut inner, node_id, &name.into(), Some(value.into()))
        };
        deferred.invoke_with_tree(&self.inner);
    }

    /// Removes an HTML attribute from `node_id` and synchronizes semantics.
    pub fn remove_node_attr(&mut self, node_id: NodeId, name: &str) {
        let deferred = {
            let mut inner = self.inner.borrow_mut();
            set_node_attr_inner(&mut inner, node_id, name, None)
        };
        deferred.invoke_with_tree(&self.inner);
    }

    /// Returns the stored runtime attribute value for `name` on `node_id`, if present.
    #[must_use]
    pub fn node_attr(&self, node_id: NodeId, name: &str) -> Option<String> {
        let key = name.to_ascii_lowercase();
        let inner = self.inner.borrow();
        inner
            .dom
            .sparse()
            .pseudo_pointer
            .get(&node_id)?
            .attrs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }

    /// Reactively binds a dynamic HTML attribute expression (`open`, `data-*`, `aria-*`) onto `node_id`.
    pub fn bind_dynamic_attr(
        &mut self,
        node_id: NodeId,
        name: impl Into<String>,
        eval: impl Fn() -> Option<String> + 'static,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let attr_name = name.into();
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let next_val = eval();
            if let Some(rc) = tree_weak.upgrade() {
                let deferred = {
                    let mut inner = rc.borrow_mut();
                    set_node_attr_inner(&mut inner, node_id, &attr_name, next_val)
                };
                deferred.invoke_with_tree(&rc);
            }
        });
        self.inner.borrow_mut().push_effect(node_id, effect);
    }
}

pub(crate) fn set_node_attr_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    name: &str,
    value: Option<String>,
) -> AttrDeferredCallbacks {
    let key = name.to_ascii_lowercase();
    let is_semantic_vis_attr = matches!(key.as_str(), "hidden" | "popover" | "open");
    let new_val_clone = value.clone();
    let changed = crate::view_tree::node::upsert_raw_node_attr(inner, node_id, &key, value);
    let mut deferred = AttrDeferredCallbacks::None;
    if changed {
        deferred = sync_semantic_dom_attr(inner, node_id, &key, new_val_clone.as_deref());
        if is_semantic_vis_attr {
            crate::view_tree::semantics::sync_semantic_visibility(inner, node_id);
        }
        crate::view_tree::sync::sync_node_attrs_to_stylo(inner, node_id);
        crate::view_tree::sync::notify_selector_state_change(inner, node_id);
        if is_semantic_vis_attr {
            inner.mark_dirty();
        } else {
            inner.mark_restyle_pending();
        }
    }
    deferred
}

fn attr_bool_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| !matches!(raw.trim().to_ascii_lowercase().as_str(), "false" | "0"))
}

pub(super) fn stored_attr_f32(
    inner: &ViewTreeInner,
    node_id: NodeId,
    attr_name: &str,
) -> Option<f32> {
    inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&node_id)?
        .attrs
        .iter()
        .find(|(k, _)| k == attr_name)
        .and_then(|(_, v)| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

fn sync_semantic_dom_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    key: &str,
    value: Option<&str>,
) -> AttrDeferredCallbacks {
    let Some(tag) = inner.node(node_id).map(|n| n._tag) else {
        return AttrDeferredCallbacks::None;
    };
    if sync_identity_or_label_attr(inner, node_id, key, value) {
        return AttrDeferredCallbacks::None;
    }
    sync_control_or_media_attr(inner, node_id, tag, key, value)
}

fn sync_identity_or_label_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    key: &str,
    value: Option<&str>,
) -> bool {
    match key {
        "id" => {
            if let Some(node) = inner.node_mut(node_id) {
                node.element_id = value
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string().into_boxed_str());
            }
            inner.dirty.mark_a11y_dirty();
            true
        }
        "aria-label" => {
            match value.map(sanitize_untrusted_text) {
                Some(clean) if !clean.is_empty() => inner.dom.set_aria_label(node_id, clean),
                _ => {
                    inner.dom.sparse_mut().aria_labels.remove(&node_id);
                }
            }
            inner.dirty.mark_a11y_dirty();
            true
        }
        "title" => {
            let clean = value.map(sanitize_untrusted_text).filter(|s| !s.is_empty());
            if let Some(ref text) = clean {
                if !inner.dom.sparse().aria_labels.contains_key(&node_id) {
                    inner.dom.set_aria_label(node_id, text.clone());
                }
            }
            inner.ensure_control(node_id).title = clean;
            inner.dirty.mark_a11y_dirty();
            true
        }
        "placeholder" => {
            inner.ensure_text_edit(node_id).placeholder =
                value.map(sanitize_untrusted_text).unwrap_or_default();
            if let Some(node) = inner.node_mut(node_id) {
                node.set_text_dirty(true);
            }
            sync_node_text_context(inner, node_id);
            inner.mark_node_structure_dirty(node_id);
            true
        }
        _ => false,
    }
}

fn sync_control_or_media_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    tag: &str,
    key: &str,
    value: Option<&str>,
) -> AttrDeferredCallbacks {
    match key {
        "class" => {
            let classes: Vec<&str> = value
                .map(|s| s.split_whitespace().collect())
                .unwrap_or_default();
            crate::view_tree::sync::set_element_classes_inner(inner, node_id, &classes);
        }
        "value" => sync_value_attr(inner, node_id, tag, value.unwrap_or("")),
        "checked" => {
            let checked = attr_bool_enabled(value);
            let is_radio = inner
                .node(node_id)
                .is_some_and(|n| n.role == SemanticRole::RadioButton);
            if is_radio && checked {
                return AttrDeferredCallbacks::Radio(
                    crate::view_tree::controls::select_radio_in_group(inner, node_id),
                );
            }
            if let Some(node) = inner.node_mut(node_id) {
                node.set_checked(checked);
            }
            inner.mark_node_structure_dirty(node_id);
            crate::view_tree::sync::notify_selector_state_change(inner, node_id);
        }
        "disabled" => {
            let disabled = attr_bool_enabled(value);
            return crate::view_tree::focus_pointer::apply_disabled_state_change(
                inner, node_id, disabled,
            )
            .map_or(AttrDeferredCallbacks::None, AttrDeferredCallbacks::Focus);
        }
        "required" => inner.ensure_control(node_id).is_required = attr_bool_enabled(value),
        "name" => inner.ensure_control(node_id).control_name = value.map(|s| s.trim().to_string()),
        "for" => inner.ensure_control(node_id).label_for = value.map(|s| s.trim().to_string()),
        "href" => sync_href_attr(inner, node_id, value),
        "type" => sync_type_attr(inner, node_id, tag, value),
        "min" | "max" | "step" if tag == "input" => sync_range_bounds_from_attrs(inner, node_id),
        "src" if tag == "img" => return sync_img_src_attr(inner, node_id, value),
        "src" if tag == "svg" => {
            if let Some(src) = value.map(str::trim).filter(|s| !s.is_empty()) {
                return AttrDeferredCallbacks::LoadSvgSrc(node_id, src.to_string());
            }
            let media = inner.ensure_media(node_id);
            media.svg_template = None;
            media.loaded_svg_src_key = None;
            inner.mark_node_structure_dirty(node_id);
        }
        _ => {}
    }
    AttrDeferredCallbacks::None
}

fn sync_href_attr(inner: &mut ViewTreeInner, node_id: NodeId, value: Option<&str>) {
    inner.ensure_media(node_id).link_href = value.map(str::to_string);
    if value.is_none() {
        return;
    }
    if let Some(node) = inner.node_mut(node_id) {
        if matches!(
            node.role,
            SemanticRole::GenericContainer | SemanticRole::Label
        ) {
            node.role = SemanticRole::Link;
        }
    }
    inner
        .a11y_engine
        .register_focusable(A11yId::from(node_id).0);
}
