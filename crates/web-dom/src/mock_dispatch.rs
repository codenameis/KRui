//! Inspection helpers and synthetic DOM event dispatchers for [`MockDomBackend`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::mock_backend::{MockDomBackend, MockDomNode};
use krui_ui_types::{
    KeyEvent, LongPressEvent, Mods, PinchEvent, PointerEvent, SwipeEvent, WheelEvent,
    scope_prevent_default_key, scope_prevent_default_wheel,
};

impl MockDomBackend {
    /// Returns a node snapshot by id, or `None` if removed.
    pub fn node(&self, id: DomNodeId) -> Option<&MockDomNode> {
        self.nodes.get(&id)
    }

    /// Returns ordered top-level root child ids.
    pub fn roots(&self) -> &[DomNodeId] {
        &self.roots
    }

    /// Returns live child ids of `parent`, preserving DOM insertion order.
    pub fn children_of(&self, parent: DomNodeId) -> &[DomNodeId] {
        self.nodes
            .get(&parent)
            .map(|n| n.children.as_slice())
            .unwrap_or(&[])
    }

    /// Finds the first live node having HTML attribute `id == html_id`.
    pub fn find_by_html_id(&self, html_id: &str) -> Option<DomNodeId> {
        self.nodes
            .values()
            .find(|n| n.attrs.get("id").map(String::as_str) == Some(html_id))
            .map(|n| n.id)
    }

    /// Total number of currently registered active event listeners across all nodes.
    pub fn active_listener_count(&self) -> usize {
        self.listeners.len()
    }

    /// Returns injected stylesheets as `(is_ua, css_text)` slices.
    pub fn stylesheets(&self) -> &[(bool, String)] {
        &self.stylesheets
    }

    /// Returns currently mounted managed stylesheets keyed by slot name.
    pub fn managed_stylesheets(&self) -> &std::collections::BTreeMap<&'static str, String> {
        &self.managed_stylesheets
    }

    /// Returns the most recent submitted 2D [`CanvasCommand`] slice for `id`.
    pub fn canvas_commands(&self, id: DomNodeId) -> Option<&[krui_ui_types::CanvasCommand]> {
        self.nodes.get(&id).map(|n| n.canvas_commands.as_slice())
    }

    /// Returns registered embedded font keys.
    pub fn font_keys(&self) -> Vec<&str> {
        self.fonts.keys().map(String::as_str).collect()
    }

    /// Returns registered `click` handlers on `id` so tests can invoke them without holding tree borrows.
    pub fn click_handlers(&self, id: DomNodeId) -> Vec<std::rc::Rc<dyn Fn()>> {
        self.listeners
            .iter()
            .filter(|((nid, _), (kind, _))| {
                *nid == id && matches!(*kind, DomEventKind::Click | DomEventKind::ClickStop)
            })
            .filter_map(|(_, (_, cb))| match cb {
                DomEventCallback::Notify(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// Returns registered `blur` handlers on `id` for tombstone/re-entrancy testing (`T7`).
    pub fn blur_handlers(&self, id: DomNodeId) -> Vec<std::rc::Rc<dyn Fn()>> {
        self.listeners
            .iter()
            .filter(|((nid, _), (kind, _))| *nid == id && *kind == DomEventKind::Blur)
            .filter_map(|(_, (_, cb))| match cb {
                DomEventCallback::Notify(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// Returns registered `pointer*` handlers on `id`.
    pub fn pointer_handlers(
        &self,
        id: DomNodeId,
        kind: DomEventKind,
    ) -> Vec<std::rc::Rc<dyn Fn(PointerEvent)>> {
        self.listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == kind)
            .filter_map(|(_, (_, cb))| match cb {
                DomEventCallback::Pointer(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// Returns registered `input` handlers on `id`.
    pub fn input_handlers(&self, id: DomNodeId) -> Vec<std::rc::Rc<dyn Fn(String)>> {
        self.listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::Input)
            .filter_map(|(_, (_, cb))| match cb {
                DomEventCallback::Text(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// Dispatches a synthetic `click` event on `id` unless `id` is disabled.
    pub fn dispatch_click(&self, id: DomNodeId) {
        if self.nodes.get(&id).is_some_and(|n| n.disabled) {
            return;
        }
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (kind, _))| {
                *nid == id && matches!(*kind, DomEventKind::Click | DomEventKind::ClickStop)
            })
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        for cb in handlers {
            if let DomEventCallback::Notify(f) = cb {
                f();
            }
        }
    }

    /// Dispatches a bubbling synthetic `click` event starting at `id`, stopping at `ClickStop`.
    pub fn dispatch_click_bubbling(&self, id: DomNodeId) {
        if self.nodes.get(&id).is_some_and(|n| n.disabled) {
            return;
        }
        let mut cursor = Some(id);
        while let Some(cur) = cursor {
            let mut stopped = false;
            let handlers: Vec<_> = self
                .listeners
                .iter()
                .filter(|((nid, _), (kind, _))| {
                    *nid == cur && matches!(*kind, DomEventKind::Click | DomEventKind::ClickStop)
                })
                .map(|(_, (kind, cb))| (*kind, cb.clone()))
                .collect();
            for (kind, cb) in handlers {
                if kind == DomEventKind::ClickStop {
                    stopped = true;
                }
                if let DomEventCallback::Notify(f) = cb {
                    f();
                }
            }
            if stopped {
                break;
            }
            cursor = self.nodes.get(&cur).and_then(|n| n.parent);
        }
    }

    /// Dispatches a text `input` event on `id`, skipping callbacks if IME composing is active
    /// and suppressing Safari/Firefox duplicate `input` right after `compositionend` (`E8`).
    pub fn dispatch_input(&mut self, id: DomNodeId, text: &str) {
        let (is_composing, sup_dup) = self.nodes.get_mut(&id).map_or((false, false), |n| {
            let comp = n.ime_state == crate::mock_backend::MockImeState::Composing;
            let dup = if n.ime_state == crate::mock_backend::MockImeState::JustEnded {
                n.ime_state = crate::mock_backend::MockImeState::Idle;
                true
            } else {
                false
            };
            n.value = text.to_string();
            (comp, dup)
        });
        if is_composing || sup_dup {
            return;
        }
        self.fire_text_handlers(id, DomEventKind::Input, text);
    }

    /// Dispatches a checkbox/radio `input` + `change` toggle using `"true"`/`"false"` payloads (`E3`).
    pub fn dispatch_checked_input(&mut self, id: DomNodeId, checked: bool) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.checked = checked;
        }
        let payload = if checked { "true" } else { "false" };
        self.fire_text_handlers(id, DomEventKind::Input, payload);
        self.fire_text_handlers(id, DomEventKind::Change, payload);
    }

    /// Dispatches a `change` event on `id` with `value`.
    pub fn dispatch_change(&mut self, id: DomNodeId, value: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.value = value.to_string();
        }
        self.fire_text_handlers(id, DomEventKind::Change, value);
    }

    /// Dispatches a `<form>` `submit` event on `form_id`.
    pub fn dispatch_submit(&self, form_id: DomNodeId) {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == form_id && *k == DomEventKind::Submit)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        for cb in handlers {
            if let DomEventCallback::Notify(f) = cb {
                f();
            }
        }
    }

    /// Simulates `<form @reset>`: restores descendant controls to initial values/checked then fires `Reset` (`E5`).
    pub fn dispatch_reset(&mut self, form_id: DomNodeId) {
        let mut stack = vec![form_id];
        while let Some(nid) = stack.pop() {
            if let Some(node) = self.nodes.get_mut(&nid) {
                if let Some(init_v) = node.initial_value.clone() {
                    node.value = init_v;
                }
                if let Some(init_c) = node.initial_checked {
                    node.checked = init_c;
                }
                stack.extend(node.children.iter().copied());
            }
        }
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == form_id && *k == DomEventKind::Reset)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        for cb in handlers {
            if let DomEventCallback::Notify(f) = cb {
                f();
            }
        }
    }

    /// Simulates IME `compositionstart` -> intermediate `input` (suppressed) -> `compositionend`.
    /// Suppresses `@input` if cancelled (value unchanged from `compositionstart`) and applies any
    /// stashed programmatic `pending_value` after composition ends (`E8`).
    pub fn dispatch_ime_composition_input(
        &mut self,
        id: DomNodeId,
        preedit: &str,
        committed: &str,
    ) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.ime_state = crate::mock_backend::MockImeState::Composing;
            node.comp_start_value = Some(node.value.clone());
            node.value = preedit.to_string();
        }
        self.dispatch_input(id, preedit);
        let emit_value = if let Some(node) = self.nodes.get_mut(&id) {
            node.ime_state = crate::mock_backend::MockImeState::JustEnded;
            let start = node.comp_start_value.take();
            if let Some(pending) = node.pending_value.take() {
                node.value = pending;
                None
            } else {
                node.value = committed.to_string();
                (start.as_deref() != Some(committed)).then(|| committed.to_string())
            }
        } else {
            None
        };
        if let Some(val) = emit_value {
            self.fire_text_handlers(id, DomEventKind::Input, &val);
        }
    }

    /// Sets active IME composition state on `id` for deterministic keydown/keyup parity tests.
    pub fn set_ime_composing(&mut self, id: DomNodeId, composing: bool) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.ime_state = if composing {
                crate::mock_backend::MockImeState::Composing
            } else {
                crate::mock_backend::MockImeState::Idle
            };
        }
    }

    /// Dispatches a `keydown` event on `id`, normalizing key names (`E1`) and bubbling to root (`E2`).
    pub fn dispatch_keydown(&self, id: DomNodeId, key: &str) -> bool {
        self.dispatch_keydown_with_mods(id, key, Mods::NONE, false)
    }

    /// Dispatches a `keydown` event carrying modifier keys and repeat status on `id`.
    pub fn dispatch_keydown_with_mods(
        &self,
        id: DomNodeId,
        key: &str,
        mods: Mods,
        repeat: bool,
    ) -> bool {
        let is_composing = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.ime_state == crate::mock_backend::MockImeState::Composing);
        let just_ended = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.ime_state == crate::mock_backend::MockImeState::JustEnded);
        if is_composing || (just_ended && key == "Enter") {
            return false;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(key) else {
            return false;
        };
        let mut prevented = false;
        let mut cursor = Some(id);
        while let Some(cur) = cursor {
            if self.nodes.get(&cur).is_some_and(|n| n.disabled) {
                cursor = self.nodes.get(&cur).and_then(|n| n.parent);
                continue;
            }
            let handlers: Vec<_> = self
                .listeners
                .iter()
                .filter(|((nid, _), (k, _))| *nid == cur && *k == DomEventKind::KeyDown)
                .map(|(_, (_, cb))| cb.clone())
                .collect();
            for cb in handlers {
                match cb {
                    DomEventCallback::Text(f) => {
                        let (_, flag_prevented) = scope_prevent_default_key(|| f(norm_key.clone()));
                        if flag_prevented {
                            prevented = true;
                        }
                    }
                    DomEventCallback::Key(f) => {
                        let ev = KeyEvent {
                            key: norm_key.clone(),
                            mods,
                            repeat,
                        };
                        let (_, flag_prevented) = scope_prevent_default_key(|| f(ev));
                        if flag_prevented {
                            prevented = true;
                        }
                    }
                    _ => {}
                }
            }
            cursor = self.nodes.get(&cur).and_then(|n| n.parent);
        }
        prevented
    }

    /// Dispatches a `keyup` event carrying modifier keys along `id` and its ancestors,
    /// suppressing releases while IME composition is active cleanly (`@keyup` parity).
    pub fn dispatch_keyup(&self, id: DomNodeId, key: &str, mods: Mods) -> bool {
        let is_composing = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.ime_state == crate::mock_backend::MockImeState::Composing);
        if is_composing {
            return false;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(key) else {
            return false;
        };
        let mut dispatched = false;
        let mut cursor = Some(id);
        while let Some(cur) = cursor {
            if self.nodes.get(&cur).is_some_and(|n| n.disabled) {
                cursor = self.nodes.get(&cur).and_then(|n| n.parent);
                continue;
            }
            let handlers: Vec<_> = self
                .listeners
                .iter()
                .filter(|((nid, _), (k, _))| *nid == cur && *k == DomEventKind::KeyUp)
                .map(|(_, (_, cb))| cb.clone())
                .collect();
            for cb in handlers {
                if let DomEventCallback::Key(f) = cb {
                    f(KeyEvent {
                        key: norm_key.clone(),
                        mods,
                        repeat: false,
                    });
                    dispatched = true;
                }
            }
            cursor = self.nodes.get(&cur).and_then(|n| n.parent);
        }
        dispatched
    }

    /// Dispatches an unfocused root `keydown` event symmetrically with Native (`E2`).
    pub fn dispatch_unfocused_keydown(&self, key: &str) -> bool {
        let Some(&root_id) = self.roots.first() else {
            return false;
        };
        self.dispatch_keydown(root_id, key)
    }

    /// Dispatches an unfocused root `keyup` event symmetrically with Native & Browser DOM.
    pub fn dispatch_unfocused_keyup(&self, key: &str, mods: Mods) -> bool {
        let Some(&root_id) = self.roots.first() else {
            return false;
        };
        self.dispatch_keyup(root_id, key, mods)
    }

    /// Dispatches a `pointerdown` / `pointermove` / `pointerup` event on `id`.
    pub fn dispatch_pointer(&self, id: DomNodeId, kind: DomEventKind, ev: PointerEvent) {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == kind)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        for cb in handlers {
            if let DomEventCallback::Pointer(f) = cb {
                f(ev);
            }
        }
    }

    /// Dispatches a `wheel` event on `id` (`delta_y > 0` = scroll/wheel UP).
    pub fn dispatch_wheel(&self, id: DomNodeId, ev: WheelEvent) -> bool {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::Wheel)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        let mut prevented = false;
        for cb in handlers {
            if let DomEventCallback::Wheel(f) = cb {
                let (ret, flag_prevented) = scope_prevent_default_wheel(|| f(ev));
                if ret || flag_prevented {
                    prevented = true;
                }
            }
        }
        prevented
    }

    /// Dispatches a synthetic `onswipe` event on `id`.
    pub fn dispatch_swipe(&self, id: DomNodeId, ev: SwipeEvent) -> bool {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::Swipe)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        let mut consumed = false;
        for cb in handlers {
            if let DomEventCallback::Swipe(f) = cb
                && f(ev)
            {
                consumed = true;
            }
        }
        consumed
    }

    /// Dispatches a synthetic `onpinch` event on `id`.
    pub fn dispatch_pinch(&self, id: DomNodeId, ev: PinchEvent) -> bool {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::Pinch)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        let mut consumed = false;
        for cb in handlers {
            if let DomEventCallback::Pinch(f) = cb
                && f(ev)
            {
                consumed = true;
            }
        }
        consumed
    }

    /// Dispatches a synthetic `onlongpress` event on `id`.
    pub fn dispatch_long_press(&self, id: DomNodeId, ev: LongPressEvent) -> bool {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::LongPress)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        let mut consumed = false;
        for cb in handlers {
            if let DomEventCallback::LongPress(f) = cb
                && f(ev)
            {
                consumed = true;
            }
        }
        consumed
    }

    fn fire_text_handlers(&self, id: DomNodeId, kind: DomEventKind, payload: &str) {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == kind)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        for cb in handlers {
            if let DomEventCallback::Text(f) = cb {
                f(payload.to_string());
            }
        }
    }
}
