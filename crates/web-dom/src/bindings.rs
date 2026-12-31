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
}
