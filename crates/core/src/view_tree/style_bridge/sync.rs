//! Public `ViewTree` stylesheet, media preference, class/inline-style, and Stylo element APIs.

pub(crate) use super::restyle_sync::{
    compute_dom_element_state, flush_pending_restyle, notify_children_mutation_inner,
    notify_selector_state_change, notify_single_node_selector_state, sync_node_attrs_to_stylo,
    sync_node_text_to_stylo, sync_stylo_children_for_container, sync_viewport_and_flush_restyle,
};

use crate::view_tree::dom::dom_store::{CompiledNodeSparseInit, init_sparse_for_compiled_node};
use crate::view_tree::node::{ElementNode, ElementRoleFlags, resolve_tag_semantic_role};
use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_css_engine::{CssDomMutation, CssNodeId, DomElementState, StyleSheetHandle};
use krui_signals::Effect;
use krui_style::{ColorScheme, ColorSchemePreference, CompiledStyle, ReducedMotionPreference};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

impl ViewTree {
    /// Registers an additional author CSS stylesheet and schedules a Stylo restyle pass.
    pub fn add_author_stylesheet(&mut self, css: &str) -> StyleSheetHandle {
        let mut inner = self.inner.borrow_mut();
        let handle = inner.style.add_author_stylesheet(css);
        inner.mark_dirty();
        handle
    }

    /// Registers a component-scoped stylesheet at most once per `ViewTree`.
    /// Returns `true` when inserted for the first time, or `false` if already registered.
    pub fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.style.register_scoped_stylesheet(scope_key, css) {
            inner.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Installs or replaces a runtime-managed stylesheet under `slot_key`.
    /// Returns `true` when the stylesheet content changed and triggered a restyle.
    pub fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) -> bool {
        let next_hash = hash_stylesheets(&[css]);
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_managed_stylesheet(slot_key, css, next_hash) {
            inner.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Removes a runtime-managed stylesheet installed under `slot_key`.
    /// Returns `true` when an active stylesheet was removed.
    pub fn remove_managed_stylesheet(&mut self, slot_key: &'static str) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.style.remove_managed_stylesheet(slot_key) {
            inner.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Returns `true` when `slot_key` currently has an active managed stylesheet.
    #[must_use]
    pub fn has_managed_stylesheet(&self, slot_key: &str) -> bool {
        self.inner.borrow().style.has_managed_stylesheet(slot_key)
    }

    /// Returns sorted keys of all currently active managed stylesheets.
    #[must_use]
    pub fn active_managed_stylesheet_keys(&self) -> Vec<&'static str> {
        self.inner.borrow().style.active_managed_stylesheet_keys()
    }

    /// Creates a retained HTML element node under `parent`, deriving standard semantic flags from `tag`.
    pub fn create_html_element(&mut self, parent: Option<NodeId>, tag: &'static str) -> NodeId {
        let is_button = tag.eq_ignore_ascii_case("button");
        let is_input = tag.eq_ignore_ascii_case("input")
            || tag.eq_ignore_ascii_case("textarea")
            || tag.eq_ignore_ascii_case("select");
        let is_canvas = tag.eq_ignore_ascii_case("canvas");
        let flags = ElementRoleFlags::NONE
            .with(ElementRoleFlags::BUTTON, is_button)
            .with(ElementRoleFlags::INPUT, is_input)
            .with(ElementRoleFlags::CANVAS, is_canvas);
        self.create_element_node(parent, tag, None, None, flags)
    }

    /// Replaces document stylesheets, skipping re-parsing when `sheets` are unchanged.
    pub fn set_document_stylesheets(&mut self, sheets: &[&str]) {
        let next_hash = hash_stylesheets(sheets);
        let prelude = krui_css_engine::build_effective_layer_prelude(sheets);
        let mut inner = self.inner.borrow_mut();
        if inner
            .style
            .set_document_stylesheets(sheets, next_hash, &prelude)
        {
            inner.mark_dirty();
        }
    }

    /// Replaces all author stylesheets (used during live preview hot-patching) and restyles.
    pub fn replace_author_stylesheets(&mut self, sheets: &[&str]) {
        let next_hash = hash_stylesheets(sheets);
        let prelude = krui_css_engine::build_effective_layer_prelude(sheets);
        let mut inner = self.inner.borrow_mut();
        inner
            .style
            .replace_author_stylesheets(sheets, next_hash, &prelude);
        super::restyle_sync::finish_replace_author_stylesheets(&mut inner);
    }

    /// Registers compile-time embedded `@font-face` font bytes under `path_or_key`.
    pub fn register_embedded_font(&mut self, path_or_key: &str, bytes: Arc<[u8]>) {
        let mut inner = self.inner.borrow_mut();
        inner
            .style
            .insert_embedded_font(path_or_key.to_string(), bytes);
        inner.mark_dirty();
    }

    /// Enables or disables `unstyled` document mode (HTML5 browser-UA baseline remains controllable in Stylo).
    pub fn set_unstyled(&mut self, unstyled: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.style.set_unstyled(unstyled);
        inner.mark_dirty();
    }

    /// Sets host color-scheme preference (`System`, `Light`, or `Dark`).
    pub fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_color_scheme_preference(pref) {
            inner.mark_dirty();
        }
    }

    /// Updates OS-reported dark/light color scheme (effective when preference is `System`).
    pub fn set_system_color_scheme(&mut self, scheme: ColorScheme) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_system_color_scheme(scheme) {
            inner.mark_dirty();
        }
    }

    /// Returns the currently effective `prefers-color-scheme` value (`Light` or `Dark`).
    pub fn effective_color_scheme(&self) -> ColorScheme {
        self.inner.borrow().style.effective_color_scheme()
    }

    /// Enables or disables automatic viewport quarantine for large scrollable containers (default ON).
    pub fn set_auto_quarantine_enabled(&mut self, enabled: bool) {
        let mut inner = self.inner.borrow_mut();
        crate::view_tree::style_bridge::viewport_quarantine::set_auto_quarantine_enabled(
            &mut inner, enabled,
        );
    }

    /// Returns `true` when automatic viewport quarantine is active for this `ViewTree`.
    #[must_use]
    pub fn auto_quarantine_enabled(&self) -> bool {
        self.inner.borrow().style.auto_quarantine().is_enabled()
    }

    /// Sets host `prefers-reduced-motion` policy (`System`, `Reduce`, or `NoPreference`).
    pub fn set_reduced_motion_preference(&mut self, pref: ReducedMotionPreference) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_reduced_motion_preference(pref) {
            inner.mark_dirty();
        }
    }

    /// Updates OS-reported reduced-motion flag (active when policy is `System`).
    pub fn set_os_reduced_motion(&mut self, reduced: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_os_reduced_motion(reduced) {
            inner.mark_dirty();
        }
    }

    /// Returns the resolved `prefers-reduced-motion` flag for animations/transitions.
    pub fn effective_reduced_motion(&self) -> bool {
        self.inner.borrow().style.effective_reduced_motion()
    }

    /// Replaces CSS class names on `node_id` and notifies Stylo only when classes changed.
    pub fn set_element_classes(&mut self, node_id: NodeId, classes: &[&str]) {
        set_element_classes_inner(&mut self.inner.borrow_mut(), node_id, classes);
        self.drain_deferred_disposals();
    }

    /// Parses and applies an inline `style="..."` declaration string to `node_id`.
    pub fn set_inline_style(&mut self, node_id: NodeId, css: &str) {
        set_inline_style_inner(&mut self.inner.borrow_mut(), node_id, css);
        self.drain_deferred_disposals();
    }

    /// Binds a reactive inline `style="..."` formatter closure to `node_id`.
    pub fn bind_dynamic_inline_style(
        &mut self,
        node_id: NodeId,
        formatter: impl Fn() -> String + 'static,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let prev = Rc::new(RefCell::new(None::<String>));
        let eff = Effect::new(move || {
            let next = formatter();
            let changed = prev.borrow().as_deref() != Some(next.as_str());
            if !changed {
                return;
            }
            *prev.borrow_mut() = Some(next.clone());
            if let Some(rc) = tree_weak.upgrade() {
                set_inline_style_inner(&mut rc.borrow_mut(), node_id, &next);
            }
        });
        self.attach_effect(node_id, eff);
    }

    /// Returns the count of live Stylo DOM node slots (for screen-switch leak diagnostics).
    pub fn stylo_node_count(&self) -> usize {
        self.inner.borrow().style.stylo().active_slot_count()
    }

    /// Returns the live resolved [`CompiledStyle`] snapshot for `node_id` without mutating state.
    pub fn node_computed_style(&self, node_id: NodeId) -> Option<CompiledStyle> {
        self.inner.borrow().node(node_id).map(|n| *n.style)
    }

    /// Drains accumulated non-fatal CSS parse diagnostics reported during stylesheet loads.
    pub fn take_style_diagnostics(&self) -> Vec<String> {
        self.inner
            .borrow()
            .style
            .stylo()
            .take_diagnostics()
            .into_iter()
            .map(|d| format!("{}:{}: {}", d.line, d.column, d.message))
            .collect()
    }

    /// Updates viewport dimensions for `@media` / viewport unit evaluation and flushes restyles.
    pub fn sync_viewport_and_media(&mut self, width: f32, height: f32) -> bool {
        let changed = sync_viewport_and_flush_restyle(&mut self.inner.borrow_mut(), width, height);
        self.drain_deferred_disposals();
        changed
    }

    /// Flushes any pending Stylo cascade/restyle updates immediately at the current viewport.
    pub fn restyle_now(&mut self) {
        {
            let mut inner = self.inner.borrow_mut();
            let (vw, vh) = inner.style.last_viewport();
            let _ = sync_viewport_and_flush_restyle(&mut inner, vw, vh);
        }
        self.drain_deferred_disposals();
    }

    pub(crate) fn notify_children_selector_mutation(&mut self, parent: Option<NodeId>) {
        notify_children_mutation_inner(&mut self.inner.borrow_mut(), parent);
    }

    /// Creates a Stylo-backed retained DOM element attached under `parent` (or document `body`).
    pub fn create_element_node(
        &mut self,
        parent: Option<NodeId>,
        tag: &'static str,
        element_id: Option<String>,
        aria_label: Option<String>,
        flags: ElementRoleFlags,
    ) -> NodeId {
        let role = resolve_tag_semantic_role(tag, flags);
        let is_secret = flags.is_secret();
        let is_canvas = flags.is_canvas();
        let mut inner = self.inner.borrow_mut();
        let stylo_id = inner.style.stylo_mut().alloc_element(tag);
        let stylo_parent = resolve_stylo_parent(&inner, parent);
        inner
            .style
            .stylo_mut()
            .apply_mutation(CssDomMutation::AppendChild {
                parent: stylo_parent,
                child: stylo_id,
            });
        if let Some(id_val) = element_id.as_deref() {
            inner
                .style
                .stylo_mut()
                .apply_mutation(CssDomMutation::SetId {
                    node: stylo_id,
                    id: Some(id_val.to_string()),
                });
        }
        let taffy_node = inner.layout_engine.create_stylo_node(stylo_id);
        let default_style = crate::view_tree::node::default_compiled_style();
        let node_id = inner.dom.alloc_node(|node_id| {
            let mut retained = ElementNode::new_element(crate::view_tree::node::ElementNodeInit {
                id: node_id,
                parent,
                tag,
                element_id,
                role,
                is_secret,
                taffy_node,
                style: default_style,
            });
            retained.stylo_node = Some(stylo_id);
            retained
        });
        if let Some(label) = aria_label {
            inner.dom.sparse_mut().aria_labels.insert(node_id, label);
        }
        if role.is_focusable() {
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        inner.style.register_stylo_node(stylo_id, node_id);
        init_sparse_for_compiled_node(
            &mut inner,
            node_id,
            CompiledNodeSparseInit {
                role,
                input_kind: is_secret.then_some(crate::view_tree::InputKind::Password),
                is_canvas,
                is_scroll: false,
            },
        );
        if !attach_compiled_node_to_parent(&mut inner, parent, node_id, taffy_node) {
            drop(inner);
            self.drain_deferred_disposals();
            return node_id;
        }
        let init_state = compute_dom_element_state(&inner, node_id);
        if init_state != DomElementState::EMPTY {
            if let Some(node) = inner.node_mut(node_id) {
                node.last_stylo_state = init_state;
            }
            inner
                .style
                .stylo_mut()
                .apply_mutation(CssDomMutation::SetState {
                    node: stylo_id,
                    state: init_state,
                });
        }
        inner.sync_node_stacking_counters(node_id);
        inner.dirty.push_unseeded_transition_node(node_id);
        inner.style.mark_stylo_dirty();
        inner.mark_node_structure_dirty(node_id);
        node_id
    }
}

fn resolve_stylo_parent(inner: &ViewTreeInner, mut cur: Option<NodeId>) -> CssNodeId {
    while let Some(pid) = cur {
        let Some(pnode) = inner.node(pid) else {
            break;
        };
        if !pnode.is_anchor()
            && let Some(sid) = pnode.stylo_node
        {
            return sid;
        }
        cur = pnode.parent;
    }
    inner.style.stylo_body_root()
}

pub(crate) fn set_element_classes_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    classes: &[&str],
) {
    let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
        return;
    };
    if inner
        .style
        .stylo_mut()
        .set_element_classes_if_changed(stylo_id, classes)
    {
        inner.mark_restyle_pending();
    }
}

pub(crate) fn set_inline_style_inner(inner: &mut ViewTreeInner, node_id: NodeId, css: &str) {
    let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
        return;
    };
    let trimmed = css.trim();
    if trimmed.is_empty() {
        let Some(entry) = inner.dom.sparse().pseudo_pointer.get(&node_id) else {
            if inner
                .style
                .stylo_mut()
                .set_inline_style_if_changed(stylo_id, String::new())
            {
                inner.mark_restyle_pending();
            }
            return;
        };
        if entry.author_inline_style.is_none() {
            return;
        }
        if let Some(entry_mut) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&node_id) {
            entry_mut.author_inline_style = None;
        }
        crate::view_tree::pointer_vars::sync_effective_inline_style(inner, node_id);
        return;
    }
    if inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&node_id)
        .and_then(|e| e.author_inline_style.as_deref())
        == Some(css)
    {
        return;
    }
    inner.ensure_pseudo_pointer(node_id).author_inline_style = Some(css.to_string());
    crate::view_tree::pointer_vars::sync_effective_inline_style(inner, node_id);
}

fn hash_stylesheets(sheets: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sheets.len().hash(&mut h);
    for s in sheets {
        s.hash(&mut h);
    }
    h.finish()
}

pub(crate) fn attach_compiled_node_to_parent(
    inner: &mut ViewTreeInner,
    parent: Option<NodeId>,
    node_id: NodeId,
    taffy_node: krui_css_engine::layout::LayoutNodeId,
) -> bool {
    if let Some(pid) = parent {
        if inner.node(pid).and_then(|p| p.taffy_node).is_some() {
            if let Some(pnode) = inner.node_mut(pid) {
                pnode.children.push(node_id);
            }
            crate::view_tree::layout_modes::sync_after_dom_attach(
                inner,
                Some(pid),
                node_id,
                taffy_node,
            );
            inner.style.auto_quarantine_mut().mark_needs_rescan();
            true
        } else {
            inner
                .a11y_engine
                .unregister_focusable(A11yId::from(node_id).0);
            let idx = node_id.index as usize;
            inner.dec_stacking_counters_before_unmount(idx);
            let (orphan_sn, orphan_ts) = inner.dom.release_orphan_slot(node_id);
            inner.style.dispose_stylo_subtrees(orphan_sn, orphan_ts);
            inner.layout_engine.remove_node(taffy_node);
            false
        }
    } else {
        inner.dom.push_root(node_id);
        crate::view_tree::layout_modes::sync_after_dom_attach(inner, None, node_id, taffy_node);
        inner.style.auto_quarantine_mut().mark_needs_rescan();
        true
    }
}
