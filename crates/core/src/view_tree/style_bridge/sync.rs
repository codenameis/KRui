//! Public `ViewTree` stylesheet, media preference, class/inline-style, and Stylo element APIs.

pub(crate) use super::restyle_sync::{
    compute_dom_element_state, flush_pending_restyle, notify_children_mutation_inner,
    notify_selector_state_change, notify_single_node_selector_state, sync_node_attrs_to_stylo,
    sync_node_text_to_stylo, sync_stylo_children_for_container, sync_viewport_and_flush_restyle,
};

use crate::view_tree::node::{resolve_tag_semantic_role, ElementNode};
use crate::view_tree::sparse_tables::{
    attach_compiled_node_to_parent, init_sparse_for_compiled_node, CompiledNodeSparseInit,
};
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
        inner.style.content_visibility_mut().clear();
        inner.dom.clear_transitions();
        inner.dirty.clear_paint_slots();
        let (vw, vh) = inner.style.last_viewport();
        let _ = sync_viewport_and_flush_restyle(&mut inner, vw, vh);
        if inner.style.stylo().has_container_queries()
            || inner.style.stylo().has_size_containers()
            || inner.style.has_content_visibility_auto()
        {
            let taffy_nodes: Vec<_> = inner
                .dom
                .nodes()
                .iter()
                .filter(|n| n.alive())
                .filter_map(|n| n.taffy_node)
                .collect();
            for tn in taffy_nodes {
                inner.layout_engine.mark_dirty(tn);
            }
        }
        inner.mark_dirty();
    }

    /// Registers compile-time embedded `@font-face` font bytes under `path_or_key`.
    pub fn register_embedded_font(&mut self, path_or_key: &str, bytes: Arc<[u8]>) {
        let mut inner = self.inner.borrow_mut();
        inner
            .style
            .insert_embedded_font(path_or_key.to_string(), bytes);
        inner.mark_dirty();
    }

    /// Records `unstyled` document mode (HTML5 browser-UA baseline remains enabled in Stylo).
    pub fn set_unstyled(&mut self, _unstyled: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.style.set_unstyled();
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
    }

    /// Parses and applies an inline `style="..."` declaration string to `node_id`.
    pub fn set_inline_style(&mut self, node_id: NodeId, css: &str) {
        set_inline_style_inner(&mut self.inner.borrow_mut(), node_id, css);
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
        self.inner.borrow_mut().push_effect(node_id, eff);
    }

    /// Returns the count of live Stylo DOM node slots (for screen-switch leak diagnostics).
    pub fn stylo_node_count(&self) -> usize {
        self.inner.borrow().style.stylo().active_slot_count()
    }

    /// Returns the live resolved [`CompiledStyle`] snapshot for `node_id`.
    pub fn node_computed_style(&self, node_id: NodeId) -> Option<CompiledStyle> {
        let mut inner = self.inner.borrow_mut();
        flush_pending_restyle(&mut inner);
        inner.node(node_id).map(|n| *n.style)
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
        sync_viewport_and_flush_restyle(&mut self.inner.borrow_mut(), width, height)
    }

    /// Flushes any pending Stylo cascade/restyle updates immediately at the current viewport.
    pub fn restyle_now(&mut self) {
        let mut inner = self.inner.borrow_mut();
        let (vw, vh) = inner.style.last_viewport();
        let _ = sync_viewport_and_flush_restyle(&mut inner, vw, vh);
    }

    pub(crate) fn notify_children_selector_mutation(&mut self, parent: Option<NodeId>) {
        notify_children_mutation_inner(&mut self.inner.borrow_mut(), parent);
    }

    /// Creates a Stylo-backed retained DOM element attached under `parent` (or document `body`).
    #[expect(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "Public DOM builder entry point takes independent static HTML tag role flags"
    )]
    pub fn create_element_node(
        &mut self,
        parent: Option<NodeId>,
        tag: &'static str,
        element_id: Option<String>,
        aria_label: Option<String>,
        is_button: bool,
        is_input: bool,
        is_canvas: bool,
        is_secret: bool,
    ) -> NodeId {
        let role = resolve_tag_semantic_role(tag, is_button, is_input, is_canvas, is_secret);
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
            let mut retained = ElementNode::new_element(
                node_id,
                parent,
                tag,
                element_id,
                role,
                is_secret,
                taffy_node,
                default_style,
            );
            retained.stylo_node = Some(stylo_id);
            retained
        });
        if let Some(label) = aria_label {
            inner.dom.set_aria_label(node_id, label);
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
        attach_compiled_node_to_parent(&mut inner, parent, node_id, taffy_node);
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
        if !pnode.is_anchor() {
            if let Some(sid) = pnode.stylo_node {
                return sid;
            }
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

pub(crate) fn toggle_element_class_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    class_name: &str,
    enabled: bool,
) {
    let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
        return;
    };
    if inner
        .style
        .stylo_mut()
        .toggle_element_class(stylo_id, class_name, enabled)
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
        if let Some(entry) = inner.dom.pseudo_pointer_mut(node_id) {
            entry.author_inline_style = None;
            crate::view_tree::pointer_vars::sync_effective_inline_style(inner, node_id);
        } else {
            inner
                .style
                .stylo_mut()
                .apply_mutation(CssDomMutation::SetInlineStyle {
                    node: stylo_id,
                    css: String::new(),
                });
            inner.mark_restyle_pending();
        }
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
