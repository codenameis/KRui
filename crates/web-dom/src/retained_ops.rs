//! Retained tree primitives bridging `ui::RetainedTreeBridge` onto `krui_web::WebDomTree`.

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;

impl WebDomTree {
    /// Registers a scoped stylesheet once per unique `scope_key`, returning `true` when inserted.
    pub fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) -> bool {
        let mut guard = self.inner.borrow_mut();
        if !guard.registered_scopes.insert(scope_key) {
            return false;
        }
        guard.backend.inject_stylesheet(css, false);
        true
    }

    /// Creates a retained HTML or SVG element under `parent` and records form-value control semantics.
    pub fn create_html_element(&mut self, parent: Option<DomNodeId>, tag: &str) -> DomNodeId {
        let is_value_control = matches!(tag, "input" | "textarea" | "select");
        let is_svg = tag == "svg"
            || parent.is_some_and(|pid| {
                self.inner
                    .borrow()
                    .nodes
                    .get(&pid)
                    .is_some_and(|m| m.kind == crate::tree::DomNodeKind::Svg)
            });
        let id = {
            let mut guard = self.inner.borrow_mut();
            let id = if is_svg {
                guard.backend.create_svg_element(tag)
            } else {
                guard.backend.create_element(tag)
            };
            guard.backend.append_child(parent, id);
            id
        };
        self.record_created_node(id, parent, is_value_control, None);
        if is_svg {
            if let Some(meta) = self.inner.borrow_mut().nodes.get_mut(&id) {
                meta.kind = crate::tree::DomNodeKind::Svg;
            }
        }
        id
    }

    /// Creates a zero-box comment anchor under `parent` for `<template if>` / `<template each>`.
    pub fn create_anchor_node(&mut self, parent: Option<DomNodeId>) -> DomNodeId {
        let id = {
            let mut guard = self.inner.borrow_mut();
            let id = guard.backend.create_comment("anchor");
            guard.backend.append_child(parent, id);
            id
        };
        self.record_created_node(id, parent, false, None);
        id
    }

    /// Removes an HTML attribute from `id` and syncs live IDL properties (`value`, `checked`, `disabled`, `id`).
    pub fn remove_node_attr(&mut self, id: DomNodeId, name: &str) {
        let low = name.to_ascii_lowercase();
        let (prev_id, slots) = {
            let mut guard = self.inner.borrow_mut();
            let mut keep_attr = false;
            match low.as_str() {
                "value" => guard.backend.set_input_value(id, ""),
                "checked" => guard.backend.set_checked(id, false),
                "disabled" => guard.backend.set_disabled(id, false),
                "class" => {
                    if let Some(m) = guard.nodes.get_mut(&id) {
                        m.static_classes.clear();
                    }
                    keep_attr = crate::bindings::sync_node_classes_locked(&mut guard, id);
                }
                _ => {}
            }
            if !keep_attr {
                guard.backend.remove_attr(id, &low);
            }
            let prev = if low == "id" {
                guard.nodes.get_mut(&id).and_then(|m| m.html_id.take())
            } else {
                None
            };
            (prev, std::rc::Rc::clone(&guard.slots))
        };
        if prev_id.is_some() {
            crate::slots::notify_slot_unmounting(&slots, id);
        }
    }

    /// Sets or updates a CSS custom property (`--name`) on `id`.
    pub fn set_css_var(&mut self, id: DomNodeId, name: &str, value: &str) {
        let is_bad_unicode = |c: char| {
            matches!(
                c,
                '\u{00AD}'
                    | '\u{0600}'..='\u{0605}'
                    | '\u{061C}'
                    | '\u{06DD}'
                    | '\u{070F}'
                    | '\u{0890}'..='\u{0891}'
                    | '\u{08E2}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202F}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
                    | '\u{E0001}'
                    | '\u{E0020}'..='\u{E007F}'
            )
        };
        let unbalanced = {
            let mut stack = Vec::new();
            let mut bad = false;
            for b in value.bytes() {
                match b {
                    b'(' | b'[' => stack.push(b),
                    b')' if stack.pop() != Some(b'(') => bad = true,
                    b']' if stack.pop() != Some(b'[') => bad = true,
                    _ => {}
                }
            }
            bad || !stack.is_empty()
        };
        let Some(rest) = name.strip_prefix("--") else {
            return;
        };
        let valid_name = !rest.is_empty()
            && rest.chars().all(|c| {
                c.is_alphanumeric()
                    || matches!(c, '-' | '_')
                    || (!c.is_ascii()
                        && !c.is_whitespace()
                        && !c.is_control()
                        && !is_bad_unicode(c))
            });
        let safe_value = !value.contains("/*")
            && !crate::svg_attr_policy::contains_unsafe_css_func(value)
            && !unbalanced
            && !value.chars().any(|c| {
                matches!(c, ';' | '{' | '}' | '\\' | '"' | '\'')
                    || c.is_control()
                    || is_bad_unicode(c)
            });
        if valid_name && safe_value {
            self.inner
                .borrow_mut()
                .backend
                .set_style_property(id, name, value);
        }
    }

    /// Places `nodes` in order immediately before `anchor` under `parent`.
    pub fn place_dom_nodes_before_anchor(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        nodes: &[DomNodeId],
    ) {
        self.place_nodes_before_anchor(parent, anchor, nodes);
    }

    /// Unmounts `id` and its entire retained subtree.
    pub fn unmount_dom_node(&mut self, id: DomNodeId) {
        self.remove_subtree(id);
    }
}
