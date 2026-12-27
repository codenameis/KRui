//! Reactive DOM text, class, attribute, and form-control property bindings.

mod attr_safety;
mod form_controls;
mod rich_spans;

pub(crate) use self::attr_safety::is_safe_html_attr;
use self::attr_safety::is_safe_inline_style;
use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_signals::Effect;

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

    pub(crate) fn track_node_effect(&self, id: DomNodeId, eff: Effect) {
        let dispose_now = {
            let mut guard = self.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                meta.effects.push(eff);
                return;
            }
            eff
        };
        dispose_now.dispose();
    }

    /// Sets static text or input `.value` depending on whether `id` is a form value control.
    pub fn set_static_text(&mut self, id: DomNodeId, text: &str) {
        let mut guard = self.inner.borrow_mut();
        let Some(meta) = guard.nodes.get(&id) else {
            return;
        };
        if meta.kind == crate::tree::DomNodeKind::ValueControl {
            guard.backend.set_input_value(id, text);
        } else {
            guard.backend.set_text(id, text);
        }
    }

    /// Reactively binds computed text or form `.value` updates to `id`.
    pub fn bind_dynamic_text(&mut self, id: DomNodeId, text_fn: impl Fn() -> String + 'static) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next = text_fn();
            if !tree.has_node(id) {
                return;
            }
            let mut tree_mut = tree.clone();
            tree_mut.set_static_text(id, &next);
        });
        self.track_node_effect(id, eff);
    }

    /// Sets static CSS classes on `id`.
    pub fn set_element_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        if !self.has_node(id) {
            return;
        }
        let mut guard = self.inner.borrow_mut();
        if let Some(meta) = guard.nodes.get_mut(&id) {
            meta.static_classes = classes.iter().map(|s| (*s).to_string()).collect();
        }
        let _ = sync_node_classes_locked(&mut guard, id);
    }

    /// Reactively toggles CSS class tokens produced by `class_fn` while preserving static classes.
    pub fn bind_dynamic_class(&mut self, id: DomNodeId, class_fn: impl Fn() -> String + 'static) {
        let slot_id = {
            let mut guard = self.inner.borrow_mut();
            let Some(meta) = guard.nodes.get_mut(&id) else {
                return;
            };
            meta.next_dyn_class_id = meta.next_dyn_class_id.wrapping_add(1);
            let sid = meta.next_dyn_class_id;
            meta.dynamic_classes.push((sid, Vec::new()));
            sid
        };
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next_raw = class_fn();
            if !tree.has_node(id) {
                return;
            }
            let next: Vec<String> = next_raw.split_whitespace().map(str::to_string).collect();
            let mut guard = tree.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                if let Some((_, toks)) =
                    meta.dynamic_classes.iter_mut().find(|(s, _)| *s == slot_id)
                {
                    *toks = next;
                } else {
                    meta.dynamic_classes.push((slot_id, next));
                }
            }
            let _ = sync_node_classes_locked(&mut guard, id);
        });
        self.track_node_effect(id, eff);
    }

    /// Sets or updates a static HTML attribute on `id`, syncing live IDL properties
    /// (`value`, `checked`, `disabled`) and `SlotHostRegistry` (`id`).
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
        if !is_safe_html_attr(&name, &value) {
            self.remove_node_attr(id, &name);
            return;
        }
        let bool_enabled = !matches!(value.trim().to_ascii_lowercase().as_str(), "false" | "0");
        let (prev_id, slots) = {
            let mut guard = self.inner.borrow_mut();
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
                    let _ = sync_node_classes_locked(&mut guard, id);
                    skip_set_attr = true;
                }
                _ => {}
            }
            if !skip_set_attr {
                guard.backend.set_attr(id, &name, &value);
            } else if name != "class" {
                guard.backend.remove_attr(id, &name);
            }
            let prev = if name == "id" {
                guard
                    .nodes
                    .get_mut(&id)
                    .and_then(|m| m.html_id.replace(value.clone()))
            } else {
                None
            };
            (prev, std::rc::Rc::clone(&guard.slots))
        };
        if name == "id" && prev_id.as_deref() != Some(value.as_str()) {
            if prev_id.is_some() {
                crate::slots::notify_slot_unmounting(&slots, id);
            }
            if !value.is_empty() {
                crate::slots::notify_slot_mounted(&slots, id, &value);
            }
        }
    }

    /// Reactively binds an optional HTML attribute `name` (`Some(v)` sets, `None` removes).
    pub fn bind_dynamic_attr(
        &mut self,
        id: DomNodeId,
        name: impl Into<String>,
        val_fn: impl Fn() -> Option<String> + 'static,
    ) {
        let name = name.into();
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next = val_fn();
            if !tree.has_node(id) {
                return;
            }
            let mut tree_mut = tree.clone();
            match next {
                Some(v) => tree_mut.set_node_attr(id, name.clone(), v),
                None => tree_mut.remove_node_attr(id, &name),
            }
        });
        self.track_node_effect(id, eff);
    }

    /// Sets static inline `style="..."` CSS declaration text on `id`.
    pub fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        let safe = if is_safe_inline_style(css_text) {
            css_text
        } else {
            ""
        };
        self.inner.borrow_mut().backend.set_inline_style(id, safe);
    }

    /// Reactively updates inline `style="..."` CSS declaration text on `id`.
    pub fn bind_dynamic_inline_style(
        &mut self,
        id: DomNodeId,
        style_fn: impl Fn() -> String + 'static,
    ) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next = style_fn();
            if !tree.has_node(id) {
                return;
            }
            let safe = if is_safe_inline_style(&next) {
                next.as_str()
            } else {
                ""
            };
            tree.inner.borrow_mut().backend.set_inline_style(id, safe);
        });
        self.track_node_effect(id, eff);
    }

    /// Sets static `placeholder` attribute on `id`.
    pub fn set_placeholder(&mut self, id: DomNodeId, text: &str) {
        self.set_node_attr(id, "placeholder", text);
    }

    /// Reactively binds `placeholder` attribute on `id`.
    pub fn bind_dynamic_placeholder(
        &mut self,
        id: DomNodeId,
        val_fn: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_attr(id, "placeholder", move || Some(val_fn()));
    }

    /// Sets static `aria-label` attribute on `id`.
    pub fn set_aria_label(&mut self, id: DomNodeId, text: &str) {
        self.set_node_attr(id, "aria-label", text);
    }

    /// Reactively binds `aria-label` attribute on `id`.
    pub fn bind_dynamic_aria_label(
        &mut self,
        id: DomNodeId,
        val_fn: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_attr(id, "aria-label", move || Some(val_fn()));
    }

    /// Sets static `title` tooltip attribute on `id`.
    pub fn set_title(&mut self, id: DomNodeId, text: &str) {
        self.set_node_attr(id, "title", text);
    }

    /// Reactively binds `title` tooltip attribute on `id`.
    pub fn bind_dynamic_title(&mut self, id: DomNodeId, val_fn: impl Fn() -> String + 'static) {
        self.bind_dynamic_attr(id, "title", move || Some(val_fn()));
    }

    /// Sets static `<a href="...">` destination on `id`.
    pub fn set_link_href(&mut self, id: DomNodeId, href: impl Into<String>) {
        self.set_node_attr(id, "href", href);
    }

    /// Reactively binds `<a href="...">` destination on `id`.
    pub fn bind_dynamic_link_href(&mut self, id: DomNodeId, val_fn: impl Fn() -> String + 'static) {
        self.bind_dynamic_attr(id, "href", move || Some(val_fn()));
    }

    /// Appends a single static `<option>` entry inside `<select>` `id`.
    pub fn add_select_option(&mut self, id: DomNodeId, value: &str, label: &str, selected: bool) {
        if !self.has_node(id) {
            return;
        }
        let mut guard = self.inner.borrow_mut();
        let opt_id = guard.backend.create_element("option");
        guard.backend.set_attr(opt_id, "value", value);
        guard.backend.set_text(opt_id, label);
        if selected {
            guard.backend.set_attr(opt_id, "selected", "true");
        }
        guard.backend.append_child(Some(id), opt_id);
        drop(guard);
        self.record_created_node(opt_id, Some(id), false, None);
    }

    /// Reactively binds `<option>` children inside `<select>` `id`.
    pub fn bind_select_options(
        &mut self,
        id: DomNodeId,
        opts_fn: impl Fn() -> Vec<(String, String, bool)> + 'static,
    ) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next = opts_fn();
            if !tree.has_node(id) {
                return;
            }
            let prev_children: Vec<DomNodeId> = tree
                .inner
                .borrow()
                .nodes
                .get(&id)
                .map(|m| m.children.clone())
                .unwrap_or_default();
            if !prev_children.is_empty() {
                tree.clone().remove_subtrees_batch(&prev_children);
            }
            tree.inner
                .borrow_mut()
                .backend
                .set_select_options(id, &next);
        });
        self.track_node_effect(id, eff);
    }
}
