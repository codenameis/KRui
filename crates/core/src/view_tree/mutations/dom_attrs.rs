//! Runtime HTML attribute storage and semantic synchronization into `ViewTree` domain state.

mod sync;
use self::sync::{
    sync_img_src_attr, sync_range_bounds_from_attrs, sync_type_attr, sync_value_attr,
};
pub(crate) use crate::view_tree::node::attr_bool_enabled;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::Effect;
use krui_style::sanitize_untrusted_text;
use std::rc::Rc;

#[derive(Default)]
pub(crate) enum AttrDeferredCallbacks {
    #[default]
    None,
    Focus(crate::view_tree::focus_transition::FocusTransitionCallbacks),
    Radio(Vec<crate::view_tree::controls::CheckedCallback>),
    LoadImageSrc(NodeId, String),
    LoadSvgSrc(NodeId, String),
    DisposeScope(krui_signals::Scope),
}

impl AttrDeferredCallbacks {
    fn merge_focus(
        self,
        cbs: crate::view_tree::focus_transition::FocusTransitionCallbacks,
    ) -> Self {
        match self {
            Self::None => Self::Focus(cbs),
            Self::Focus(prev) => Self::Focus(prev.merge(cbs)),
            other => other,
        }
    }

    pub(crate) fn invoke_with_tree(self, inner_rc: &Rc<std::cell::RefCell<ViewTreeInner>>) {
        match self {
            Self::LoadImageSrc(nid, src) => {
                crate::view_tree::media_nodes::schedule_image_src_load(inner_rc, nid, &src);
            }
            Self::LoadSvgSrc(nid, src) => {
                crate::view_tree::mutations::svg_loader::schedule_svg_src_load(inner_rc, nid, &src);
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
            Self::DisposeScope(scope) => scope.dispose(),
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
        self.drain_deferred_disposals();
    }

    /// Removes an HTML attribute from `node_id` and synchronizes semantics.
    pub fn remove_node_attr(&mut self, node_id: NodeId, name: &str) {
        let deferred = {
            let mut inner = self.inner.borrow_mut();
            set_node_attr_inner(&mut inner, node_id, name, None)
        };
        deferred.invoke_with_tree(&self.inner);
        self.drain_deferred_disposals();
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
        self.attach_effect(node_id, effect);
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
        if key == "open"
            && !attr_bool_enabled(new_val_clone.as_deref())
            && inner.node(node_id).is_some_and(|n| n._tag == "dialog")
        {
            if let Some(cbs) =
                crate::view_tree::controls::semantics::close_descendant_popovers(inner, node_id)
            {
                deferred = deferred.merge_focus(cbs);
            }
            let _ = crate::view_tree::node::upsert_raw_node_attr(inner, node_id, "modal", None);
        }
        if is_semantic_vis_attr {
            crate::view_tree::semantics::sync_semantic_visibility(inner, node_id);
            if let Some(cbs) =
                crate::view_tree::controls::semantics::blur_focus_if_semantically_hidden(inner)
            {
                deferred = deferred.merge_focus(cbs);
            }
        }
        if matches!(key.as_str(), "open" | "modal" | "hidden" | "popover") {
            inner.dirty.mark_a11y_dirty();
            if matches!(deferred, AttrDeferredCallbacks::None)
                && let Some(cbs) =
                    crate::view_tree::controls::semantics::blur_focus_if_outside_active_modal(inner)
            {
                deferred = AttrDeferredCallbacks::Focus(cbs);
            }
        }
        crate::view_tree::sync::sync_node_attrs_to_stylo(inner, node_id);
        crate::view_tree::sync::notify_selector_state_change(inner, node_id);
        if is_semantic_vis_attr {
            inner.mark_dirty();
        } else {
            inner.mark_restyle_pending();
        }
    } else if key == "value"
        && new_val_clone.is_some()
        && let Some(tag) = inner.node(node_id).map(|n| n._tag)
    {
        sync::sync_value_attr(inner, node_id, tag, new_val_clone.as_deref().unwrap_or(""));
    } else if key == "src"
        && let Some(src) = new_val_clone.as_deref().map(str::trim)
        && krui_ui_types::is_data_uri(src)
        && let Some(tag) = inner.node(node_id).map(|n| n._tag)
    {
        if tag == "img"
            && inner
                .media(node_id)
                .is_none_or(|m| m.loaded_src_key.as_deref() != Some(src))
        {
            deferred = sync::sync_img_src_attr(inner, node_id, Some(src));
        } else if tag == "svg"
            && inner
                .media(node_id)
                .is_none_or(|m| m.loaded_svg_src_key.as_deref() != Some(src))
        {
            deferred = AttrDeferredCallbacks::LoadSvgSrc(node_id, src.to_string());
        }
    }
    deferred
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
                Some(clean) if !clean.is_empty() => {
                    inner.dom.sparse_mut().aria_labels.insert(node_id, clean);
                }
                _ => {
                    inner.dom.sparse_mut().aria_labels.remove(&node_id);
                }
            }
            inner.dirty.mark_a11y_dirty();
            true
        }
        "title" => {
            let clean = value.map(sanitize_untrusted_text).filter(|s| !s.is_empty());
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
        "style" => {
            crate::view_tree::sync::set_inline_style_inner(inner, node_id, value.unwrap_or(""));
        }
        "value" => sync_value_attr(inner, node_id, tag, value.unwrap_or("")),
        "checked" => {
            let checked = attr_bool_enabled(value);
            if let Some(role) = inner.node(node_id).map(|n| n.role) {
                crate::view_tree::controls::forms::record_initial_checked(
                    inner, node_id, role, checked,
                );
            }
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
                let _ =
                    crate::view_tree::controls::forms::sync_checkbox_checked_text(node, checked);
            }
            crate::view_tree::style_bridge::semantic_visibility::refresh_control_validity_if_needed(
                inner, node_id,
            );
            inner.mark_node_structure_dirty(node_id);
            crate::view_tree::sync::notify_selector_state_change(inner, node_id);
        }
        "disabled" => {
            let disabled = attr_bool_enabled(value);
            return crate::view_tree::focus_transition::apply_disabled_state_change(
                inner, node_id, disabled,
            )
            .map_or(AttrDeferredCallbacks::None, AttrDeferredCallbacks::Focus);
        }
        "required" => inner.ensure_control(node_id).is_required = attr_bool_enabled(value),
        "tabindex" => {
            let parsed = value.and_then(|s| s.trim().parse::<i32>().ok());
            inner.ensure_control(node_id).tabindex = parsed;
            let ak_id = A11yId::from(node_id).0;
            if parsed.is_some() {
                inner.a11y_engine.register_focusable(ak_id);
            } else if !inner.node(node_id).is_some_and(|n| n.role.is_focusable())
                && !inner
                    .listeners(node_id)
                    .is_some_and(|l| l.on_focus.is_some() || l.on_blur.is_some())
            {
                let blur = (inner.a11y_engine.focused_id() == Some(ak_id))
                    .then(|| crate::view_tree::focus_transition::transition_focus(inner, None));
                inner.a11y_engine.unregister_focusable(ak_id);
                inner.dirty.mark_a11y_dirty();
                return blur.map_or(AttrDeferredCallbacks::None, AttrDeferredCallbacks::Focus);
            }
            inner.dirty.mark_a11y_dirty();
        }
        "name" => inner.ensure_control(node_id).control_name = value.map(|s| s.trim().to_string()),
        "for" => inner.ensure_control(node_id).label_for = value.map(|s| s.trim().to_string()),
        "popover" if value.is_none() => {
            let (_, blur) = crate::view_tree::controls::semantics::set_popover_open_state(
                inner, node_id, false,
            );
            return blur.map_or(AttrDeferredCallbacks::None, AttrDeferredCallbacks::Focus);
        }
        "href" => return sync_href_attr(inner, node_id, value),
        "type" => sync_type_attr(inner, node_id, tag, value),
        "min" | "max" | "step" if tag == "input" => sync_range_bounds_from_attrs(inner, node_id),
        "src" if tag == "img" => return sync_img_src_attr(inner, node_id, value),
        "src" if tag == "svg" => {
            if let Some(src) = value.map(str::trim).filter(|s| !s.is_empty()) {
                return AttrDeferredCallbacks::LoadSvgSrc(node_id, src.to_string());
            }
            let prev = crate::view_tree::media_nodes::cancel_svg_load(inner, node_id);
            let media = inner.ensure_media(node_id);
            media.svg_template = None;
            media.svg_cached = None;
            inner.mark_node_structure_dirty(node_id);
            if let Some(scope) = prev {
                return AttrDeferredCallbacks::DisposeScope(scope);
            }
        }
        _ => {}
    }
    AttrDeferredCallbacks::None
}

fn sync_href_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    value: Option<&str>,
) -> AttrDeferredCallbacks {
    inner.ensure_media(node_id).link_href = value.map(str::to_string);
    if value.is_none() {
        if let Some(node) = inner
            .node_mut(node_id)
            .filter(|n| n.role == SemanticRole::Link && n._tag != "button")
        {
            node.role = SemanticRole::GenericContainer;
        }
        let still_focusable = inner.node(node_id).is_some_and(|n| n.role.is_focusable())
            || inner.control(node_id).is_some_and(|c| c.tabindex.is_some())
            || inner
                .listeners(node_id)
                .is_some_and(|l| l.on_focus.is_some() || l.on_blur.is_some());
        if !still_focusable {
            let ak_id = A11yId::from(node_id).0;
            let blur = (inner.a11y_engine.focused_id() == Some(ak_id))
                .then(|| crate::view_tree::focus_transition::transition_focus(inner, None));
            inner.a11y_engine.unregister_focusable(ak_id);
            inner.dirty.mark_a11y_dirty();
            return blur.map_or(AttrDeferredCallbacks::None, AttrDeferredCallbacks::Focus);
        }
        inner.dirty.mark_a11y_dirty();
        return AttrDeferredCallbacks::None;
    }
    if let Some(node) = inner.node_mut(node_id)
        && matches!(
            node.role,
            SemanticRole::GenericContainer | SemanticRole::Label
        )
    {
        node.role = SemanticRole::Link;
    }
    inner
        .a11y_engine
        .register_focusable(A11yId::from(node_id).0);
    inner.dirty.mark_a11y_dirty();
    AttrDeferredCallbacks::None
}

#[cfg(test)]
mod tests {
    use crate::view_tree::{ColdPriority, ElementRoleFlags, ViewTree};
    use krui_host_api::ColdBudget;

    #[test]
    fn data_uri_src_attr_retries_after_cold_queue_eviction() {
        let mut tree = ViewTree::new();
        let img = tree.create_element_node(None, "img", None, None, ElementRoleFlags::NONE);
        let svg = tree.create_element_node(None, "svg", None, None, ElementRoleFlags::NONE);
        let svg_uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12'><rect width='12' height='12' fill='red'/></svg>";
        tree.set_node_attr(img, "src", svg_uri);
        tree.set_node_attr(svg, "src", svg_uri);
        for i in 0..260 {
            tree.request_cold_font(&format!("EvictAttrFont{i}"), ColdPriority::Visible);
        }
        assert!(tree.cold_queue_stats().dropped_evictions >= 1);
        let drained = tree.run_cold(ColdBudget {
            font_loads: 300,
            ..ColdBudget::default()
        });
        assert!(!drained.has_pending);
        tree.set_node_attr(img, "src", svg_uri);
        tree.set_node_attr(svg, "src", svg_uri);
        let retried = tree.run_cold(ColdBudget {
            decode_applies: 2,
            ..ColdBudget::default()
        });
        assert_eq!(retried.decodes_applied, 1);
        let inner = tree.inner.borrow();
        assert!(
            inner
                .media(img)
                .and_then(|m| m.svg_template.as_ref())
                .is_some()
        );
        assert!(
            inner
                .media(svg)
                .and_then(|m| m.svg_template.as_ref())
                .is_some()
        );
    }

    #[test]
    fn removing_or_invalidating_tabindex_unregisters_and_blurs_focus() {
        use crate::view_tree::A11yId;
        use crate::view_tree::focus_transition::transition_focus;

        let mut tree = ViewTree::new();
        let div = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let ak_id = A11yId::from(div).0;
        tree.set_node_attr(div, "tabindex", "0");
        assert_eq!(
            tree.inner.borrow_mut().a11y_engine.focus_next(),
            Some(ak_id)
        );
        transition_focus(&mut tree.inner.borrow_mut(), Some(div)).invoke();
        assert_eq!(tree.focused_node_id(), Some(div));

        tree.remove_node_attr(div, "tabindex");
        assert_eq!(tree.focused_node_id(), None);
        assert_eq!(tree.inner.borrow_mut().a11y_engine.focus_next(), None);

        tree.set_node_attr(div, "tabindex", "0");
        transition_focus(&mut tree.inner.borrow_mut(), Some(div)).invoke();
        assert_eq!(tree.focused_node_id(), Some(div));
        tree.set_node_attr(div, "tabindex", "abc");
        assert_eq!(tree.focused_node_id(), None);
        assert_eq!(tree.inner.borrow_mut().a11y_engine.focus_next(), None);
    }
}
