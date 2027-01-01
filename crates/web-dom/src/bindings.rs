//! Retained DOM text, class, and attribute synchronization on [`WebDomTree`].

mod attr_safety;

pub(crate) use self::attr_safety::is_safe_html_attr;
use crate::backend::DomNodeId;
use crate::tree::WebDomTree;

pub(crate) fn sync_node_classes_locked(
    guard: &mut crate::tree::WebDomInner,
    id: DomNodeId,
) -> bool {
    let mut merged: Vec<String> = Vec::new();
    if let Some(meta) = guard.nodes.get(&id) {
        for tok in meta.static_classes.iter().chain(
            meta.dynamic_classes
                .iter()
                .flat_map(|(_, toks)| toks.iter()),
        ) {
            if !merged.iter().any(|existing| existing == tok) {
                merged.push(tok.clone());
            }
        }
    }
    let refs: Vec<&str> = merged.iter().map(String::as_str).collect();
    guard.backend.set_classes(id, &refs);
    !merged.is_empty()
}

impl WebDomTree {
    pub(crate) fn has_node(&self, id: DomNodeId) -> bool {
        self.inner.borrow().nodes.contains_key(&id)
    }

    /// Sets static text or input `.value` depending on whether `id` is a form value control.
    pub fn set_static_text(&mut self, id: DomNodeId, text: &str) {
        self.with_inner_unborrowed(|guard| {
            let Some(meta) = guard.nodes.get(&id) else {
                return;
            };
            if meta.kind == crate::tree::DomNodeKind::ValueControl {
                guard.backend.set_input_value(id, text);
            } else {
                guard.backend.set_text(id, text);
            }
        });
    }

    /// Sets static CSS classes on `id`.
    pub fn set_element_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        if !self.has_node(id) {
            return;
        }
        self.with_inner_unborrowed(|guard| {
            if let Some(meta) = guard.nodes.get_mut(&id) {
                meta.static_classes = classes.iter().map(|s| (*s).to_string()).collect();
            }
            let _ = sync_node_classes_locked(guard, id);
        });
    }

    /// Sets static `disabled` state on `id`.
    pub fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        self.run_backend_unborrowed(|backend| backend.set_disabled(id, disabled));
    }

    /// Sets or updates a static HTML attribute on `id`, syncing live IDL properties
    /// (`value`, `checked`, `disabled`).
    pub fn set_node_attr(
        &mut self,
        id: DomNodeId,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        if !self.has_node(id) {
            return;
        }
        let name = name.into().to_ascii_lowercase();
        let value = value.into();
        let is_svg_node = self
            .inner
            .borrow()
            .nodes
            .get(&id)
            .is_some_and(|m| m.kind == crate::tree::DomNodeKind::Svg);
        if is_svg_node && name == "src" {
            self.run_backend_unborrowed(|backend| backend.set_svg_src(id, &value));
            return;
        }
        if !is_safe_html_attr(&name, &value) {
            self.remove_node_attr(id, &name);
            return;
        }
        let bool_enabled = !matches!(value.trim().to_ascii_lowercase().as_str(), "false" | "0");
        self.with_inner_unborrowed(|guard| {
            let mut skip_set_attr = false;
            match name.as_str() {
                "value" => guard.backend.set_input_value(id, &value),
                "checked" => {
                    guard.backend.set_checked(id, bool_enabled);
                    skip_set_attr = !bool_enabled;
                }
                "disabled" => {
                    guard.backend.set_disabled(id, bool_enabled);
                    skip_set_attr = !bool_enabled;
                }
                "required" => skip_set_attr = !bool_enabled,
                "class" => {
                    let tokens: Vec<String> =
                        value.split_whitespace().map(str::to_string).collect();
                    if let Some(m) = guard.nodes.get_mut(&id) {
                        m.static_classes = tokens;
                    }
                    let _ = sync_node_classes_locked(guard, id);
                    skip_set_attr = true;
                }
                _ => {}
            }
            if !skip_set_attr {
                guard.backend.set_attr(id, &name, &value);
            } else if name != "class" {
                guard.backend.remove_attr(id, &name);
            }
            if name == "id"
                && let Some(m) = guard.nodes.get_mut(&id)
            {
                m.html_id = Some(value);
            }
        });
    }

    /// Sets static inline `style="..."` CSS declaration text on `id`.
    pub fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        let safe = if self::attr_safety::is_safe_inline_style(css_text) {
            css_text
        } else {
            ""
        };
        self.run_backend_unborrowed(|backend| backend.set_inline_style(id, safe));
    }

    /// Registers a scoped stylesheet once per unique `scope_key`, returning `true` when inserted.
    pub fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) -> bool {
        if !self.inner.borrow_mut().registered_scopes.insert(scope_key) {
            return false;
        }
        self.run_backend_unborrowed(|backend| backend.inject_stylesheet(css, false));
        true
    }

    /// Creates a retained HTML or SVG element under `parent` and records form-value control semantics.
    pub fn create_html_element(&mut self, parent: Option<DomNodeId>, tag: &str) -> DomNodeId {
        let kind = if matches!(tag, "input" | "textarea" | "select") {
            crate::tree::DomNodeKind::ValueControl
        } else {
            crate::tree::DomNodeKind::Html
        };
        self.with_inner_unborrowed(|guard| {
            let is_svg = tag == "svg"
                || parent.is_some_and(|pid| {
                    guard
                        .nodes
                        .get(&pid)
                        .is_some_and(|m| m.kind == crate::tree::DomNodeKind::Svg)
                });
            let id = if is_svg {
                guard.backend.create_svg_element(tag)
            } else {
                guard.backend.create_element(tag)
            };
            let node_kind = if is_svg {
                crate::tree::DomNodeKind::Svg
            } else {
                kind
            };
            crate::tree::record_created_node_locked(guard, id, parent, node_kind, None);
            guard.backend.append_child(parent, id);
            id
        })
    }

    /// Creates a zero-box comment anchor under `parent` for `<template if>` / `<template each>`.
    pub fn create_anchor_node(&mut self, parent: Option<DomNodeId>) -> DomNodeId {
        self.with_inner_unborrowed(|guard| {
            let id = guard.backend.create_comment("anchor");
            crate::tree::record_created_node_locked(
                guard,
                id,
                parent,
                crate::tree::DomNodeKind::Html,
                None,
            );
            guard.backend.append_child(parent, id);
            id
        })
    }

    /// Removes an HTML attribute from `id` and syncs live IDL properties (`value`, `checked`, `disabled`, `id`).
    pub fn remove_node_attr(&mut self, id: DomNodeId, name: &str) {
        let low = name.to_ascii_lowercase();
        self.with_inner_unborrowed(|guard| {
            let mut keep_attr = false;
            match low.as_str() {
                "value" => guard.backend.set_input_value(id, ""),
                "checked" => guard.backend.set_checked(id, false),
                "disabled" => guard.backend.set_disabled(id, false),
                "class" => {
                    if let Some(m) = guard.nodes.get_mut(&id) {
                        m.static_classes.clear();
                    }
                    keep_attr = sync_node_classes_locked(guard, id);
                }
                _ => {}
            }
            if !keep_attr {
                guard.backend.remove_attr(id, &low);
            }
            if low == "id"
                && let Some(m) = guard.nodes.get_mut(&id)
            {
                m.html_id = None;
            }
        });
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
            self.run_backend_unborrowed(|backend| backend.set_style_property(id, name, value));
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
