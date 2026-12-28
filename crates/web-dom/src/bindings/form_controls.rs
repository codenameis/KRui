//! Form control state, listener, role, and metadata bindings on [`WebDomTree`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::tree::WebDomTree;
use krui_signals::Effect;
use krui_ui_types::{ButtonKind, InputKind};

impl WebDomTree {
    /// Sets static `disabled` state on `id`.
    pub fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        self.inner.borrow_mut().backend.set_disabled(id, disabled);
    }

    /// Reactively binds `disabled` state on `id`.
    pub fn bind_disabled(&mut self, id: DomNodeId, val_fn: impl Fn() -> bool + 'static) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let dis = val_fn();
            if !tree.has_node(id) {
                return;
            }
            tree.inner.borrow_mut().backend.set_disabled(id, dis);
        });
        self.track_node_effect(id, eff);
    }

    /// Sets static `required` attribute on `id`.
    pub fn set_required(&mut self, id: DomNodeId, required: bool) {
        let mut guard = self.inner.borrow_mut();
        if required {
            guard.backend.set_attr(id, "required", "true");
        } else {
            guard.backend.remove_attr(id, "required");
        }
    }

    /// Reactively binds `required` attribute on `id`.
    pub fn bind_required(&mut self, id: DomNodeId, val_fn: impl Fn() -> bool + 'static) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let req = val_fn();
            if !tree.has_node(id) {
                return;
            }
            let mut tree_mut = tree.clone();
            tree_mut.set_required(id, req);
        });
        self.track_node_effect(id, eff);
    }

    /// Sets `.checked` state on checkbox/radio `id`.
    pub fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        self.inner.borrow_mut().backend.set_checked(id, checked);
    }

    /// Reactively binds `.checked` state on checkbox/radio `id`.
    pub fn bind_checked(&mut self, id: DomNodeId, val_fn: impl Fn() -> bool + 'static) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let chk = val_fn();
            if !tree.has_node(id) {
                return;
            }
            tree.inner.borrow_mut().backend.set_checked(id, chk);
        });
        self.track_node_effect(id, eff);
    }

    /// Binds a `change` listener reporting `.checked` boolean updates.
    pub fn set_on_checked_change(&mut self, id: DomNodeId, handler: impl Fn(bool) + 'static) {
        let session = self.inner.borrow().session.clone();
        let cb = std::rc::Rc::new(handler);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Change,
            DomEventCallback::Bool(std::rc::Rc::new(move |checked| {
                let f = std::rc::Rc::clone(&cb);
                session.enter(move || f(checked));
            })),
        );
    }

    /// Sets `<label for="...">` attribute on `id`.
    pub fn set_label_for(&mut self, id: DomNodeId, target: &str) {
        self.set_node_attr(id, "for", target);
    }

    /// Sets `name="..."` form control attribute on `id`.
    pub fn set_control_name(&mut self, id: DomNodeId, name: &str) {
        self.set_node_attr(id, "name", name);
    }

    /// Configures `<button type="...">` on `id`.
    pub fn set_button_kind(&mut self, id: DomNodeId, kind: ButtonKind) {
        let t = match kind {
            ButtonKind::Auto => return,
            ButtonKind::Button => "button",
            ButtonKind::Submit => "submit",
            ButtonKind::Reset => "reset",
        };
        self.set_node_attr(id, "type", t);
    }

    /// Marks checkbox semantics (`type="checkbox"`) on `id`.
    pub fn set_checkbox_role(&mut self, id: DomNodeId) {
        self.set_node_attr(id, "type", "checkbox");
    }

    /// Marks radio semantics (`type="radio"`) on `id`.
    pub fn set_radio_role(&mut self, id: DomNodeId) {
        self.set_node_attr(id, "type", "radio");
    }

    /// Configures `<input type="range" min max step>` bounds on `id`.
    pub fn set_range_bounds(&mut self, id: DomNodeId, min: f32, max: f32, step: f32) {
        let mut guard = self.inner.borrow_mut();
        guard.backend.set_attr(id, "type", "range");
        for (k, v) in [("min", min), ("max", max), ("step", step)] {
            if v.is_finite() {
                guard.backend.set_attr(id, k, &v.to_string());
            } else {
                guard.backend.remove_attr(id, k);
            }
        }
    }

    /// Configures `<input type="...">` on `id`.
    pub fn set_input_kind(&mut self, id: DomNodeId, kind: InputKind) {
        let t = match kind {
            InputKind::Text => "text",
            InputKind::Password => "password",
            InputKind::Number => "number",
            InputKind::Email => "email",
            InputKind::Search => "search",
            _ => "text",
        };
        self.set_node_attr(id, "type", t);
    }

    /// Records non-standard tag metadata via `data-krui-tag` on `id`.
    pub fn set_custom_tag(&mut self, id: DomNodeId, tag: impl Into<String>) {
        self.set_node_attr(id, "data-krui-tag", tag);
    }
}
