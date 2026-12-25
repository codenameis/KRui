//! Inspection helpers and synthetic DOM event dispatchers for [`MockDomBackend`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::mock_backend::{MockDomBackend, MockDomNode};
use krui_ui_types::{
    scope_prevent_default_key, scope_prevent_default_wheel, LongPressEvent, PinchEvent,
    PointerEvent, SwipeEvent, WheelEvent,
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

    /// Dispatches a text `input` event on `id`, skipping callbacks if IME composing is active.
    pub fn dispatch_input(&mut self, id: DomNodeId, text: &str) {
        let is_composing = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.ime_state == crate::mock_backend::MockImeState::Composing);
        if let Some(node) = self.nodes.get_mut(&id) {
            node.value = text.to_string();
        }
        if is_composing {
            return;
        }
        self.fire_text_handlers(id, DomEventKind::Input, text);
    }

    /// Simulates IME `compositionstart` -> intermediate `input` (suppressed) -> `compositionend`.
    pub fn dispatch_ime_composition_input(
        &mut self,
        id: DomNodeId,
        preedit: &str,
        committed: &str,
    ) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.ime_state = crate::mock_backend::MockImeState::Composing;
            node.value = preedit.to_string();
        }
        self.dispatch_input(id, preedit);
        if let Some(node) = self.nodes.get_mut(&id) {
            node.ime_state = crate::mock_backend::MockImeState::Idle;
            node.value = committed.to_string();
        }
        self.fire_text_handlers(id, DomEventKind::Input, committed);
    }

    /// Dispatches a `keydown` event on `id`, returning `true` if `prevent_default_key()` fired.
    pub fn dispatch_keydown(&self, id: DomNodeId, key: &str) -> bool {
        let handlers: Vec<_> = self
            .listeners
            .iter()
            .filter(|((nid, _), (k, _))| *nid == id && *k == DomEventKind::KeyDown)
            .map(|(_, (_, cb))| cb.clone())
            .collect();
        let mut prevented = false;
        for cb in handlers {
            if let DomEventCallback::Text(f) = cb {
                let (_, flag_prevented) = scope_prevent_default_key(|| f(key.to_string()));
                if flag_prevented {
                    prevented = true;
                }
            }
        }
        prevented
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
            if let DomEventCallback::Swipe(f) = cb {
                if f(ev) {
                    consumed = true;
                }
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
            if let DomEventCallback::Pinch(f) = cb {
                if f(ev) {
                    consumed = true;
                }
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
            if let DomEventCallback::LongPress(f) = cb {
                if f(ev) {
                    consumed = true;
                }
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
