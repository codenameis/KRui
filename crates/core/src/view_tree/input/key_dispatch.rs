//! Keyboard focus navigation (`Tab`/`Shift+Tab`), keydown, activation, Enter/Space, and routed key dispatch.

use crate::view_tree::controls::activate_control_node;
use crate::view_tree::focus_transition::{
    BlurChangeCallback, collect_enabled_focusable_order, transition_focus_with_origin,
};
use crate::view_tree::form_submit::invoke_post_activation_actions;
use crate::view_tree::form_submit::try_submit_enclosing_form;
use crate::view_tree::key_routing::{
    FocusState, KeyAction, KeyInfo, Mods, key_name_for_keydown, route_key_with_repeat,
    scope_prevent_default_key,
};
use crate::view_tree::node::FocusOrigin;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::text_edit::insert_clean_str_at_cursor;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::rc::Rc;

impl ViewTree {
    /// Cycles keyboard focus (`Tab` or `Shift+Tab`, Section 5) across enabled focusable controls.
    pub fn dispatch_key_tab(&mut self, shift: bool) -> Option<NodeId> {
        let (focus_cbs, new_focus) = {
            let mut inner = self.inner.borrow_mut();
            let prev_ak = inner.a11y_engine.focused_id();
            let order = collect_enabled_focusable_order(&inner);
            inner.a11y_engine.sync_focusable_order(order);
            let next_nid = if prev_ak.is_none() {
                inner.resolve_tab_target_from_anchor(shift)
            } else {
                None
            }
            .or_else(|| {
                let next_ak = if shift {
                    inner.a11y_engine.focus_previous()
                } else {
                    inner.a11y_engine.focus_next()
                };
                inner.a11y_engine.set_focus(prev_ak);
                next_ak.and_then(|id| NodeId::try_from(id).ok())
            });
            let focus_cbs =
                transition_focus_with_origin(&mut inner, next_nid, FocusOrigin::Keyboard);
            let _ = inner.interaction.set_caret_visible(true);
            inner.mark_dirty();
            (focus_cbs, next_nid)
        };
        focus_cbs.invoke();
        new_focus
    }

    /// Attaches a typed `keydown` event listener (`Fn(KeyEvent)`) to `node_id`.
    pub fn set_on_keydown_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(krui_ui_types::KeyEvent) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_keydown_event = Some(Rc::new(callback));
        }
    }

    /// Attaches a typed `keyup` event listener (`Fn(KeyEvent)`) to `node_id`.
    pub fn set_on_keyup_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(krui_ui_types::KeyEvent) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_keyup = Some(Rc::new(callback));
        }
    }

    /// Dispatches a `keydown` event with key name `key` to the focused node and bubbles to root
    /// (stopping at active modal boundaries), or to the root/modal when unfocused (`E2`).
    pub fn dispatch_key_down(&mut self, key: &str) -> bool {
        self.dispatch_key_down_with_mods(key, Mods::NONE, false)
    }

    /// Dispatches a `keydown` event carrying modifier keys and repeat state to focused/bubbled nodes.
    pub fn dispatch_key_down_with_mods(&mut self, key: &str, mods: Mods, repeat: bool) -> bool {
        type KeyDownHandlerPair = (
            Option<Rc<dyn Fn(String)>>,
            Option<Rc<dyn Fn(krui_ui_types::KeyEvent)>>,
        );
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(key) else {
            return false;
        };
        let handlers: Vec<KeyDownHandlerPair> = {
            let inner = self.inner.borrow();
            collect_key_target_chain(&inner)
                .into_iter()
                .filter_map(|nid| {
                    let l = inner.listeners(nid)?;
                    if l.on_keydown.is_none() && l.on_keydown_event.is_none() {
                        None
                    } else {
                        Some((l.on_keydown.clone(), l.on_keydown_event.clone()))
                    }
                })
                .collect()
        };
        let mut prevented = false;
        for (legacy_cb, typed_cb) in handlers {
            let ev = krui_ui_types::KeyEvent {
                key: norm_key.clone(),
                mods,
                repeat,
            };
            let (_, flag_prevented) = scope_prevent_default_key(|| {
                batch(|| {
                    if let Some(cb) = legacy_cb {
                        cb(norm_key.clone());
                    }
                    if let Some(cb) = typed_cb {
                        cb(ev);
                    }
                })
            });
            prevented |= flag_prevented;
        }
        prevented
    }

    fn has_active_non_secret_ime_preedit(&self) -> bool {
        let is_password = self
            .with_focused_node(|n| Some(n.is_secret() || n.role == SemanticRole::PasswordInput))
            .unwrap_or(false);
        !is_password && self.has_active_ime_preedit()
    }

    /// Dispatches a `keyup` event from host input, suppressing key releases during active IME preedit.
    pub fn dispatch_routed_key_up(&mut self, key_info: &KeyInfo, mods: Mods) -> bool {
        if self.has_active_non_secret_ime_preedit() {
            return false;
        }
        let key_name = key_name_for_keydown(key_info);
        !key_name.is_empty() && self.dispatch_key_up_with_mods(&key_name, mods)
    }

    /// Dispatches a `keyup` event carrying modifier keys to the focused node and bubbles to root.
    pub fn dispatch_key_up_with_mods(&mut self, key: &str, mods: Mods) -> bool {
        if self.has_active_non_secret_ime_preedit() {
            return false;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(key) else {
            return false;
        };
        let handlers: Vec<Rc<dyn Fn(krui_ui_types::KeyEvent)>> = {
            let inner = self.inner.borrow();
            collect_key_target_chain(&inner)
                .into_iter()
                .filter_map(|nid| inner.listeners(nid).and_then(|l| l.on_keyup.clone()))
                .collect()
        };
        let mut dispatched = false;
        for handler in handlers {
            let ev = krui_ui_types::KeyEvent {
                key: norm_key.clone(),
                mods,
                repeat: false,
            };
            batch(|| handler(ev));
            dispatched = true;
        }
        dispatched
    }

    /// Activates (`Enter` / `Space`) the currently focused widget (Section 5).
    pub fn dispatch_key_activate(&mut self) -> bool {
        let (nid, ctrl_act, handler) = {
            let mut inner = self.inner.borrow_mut();
            let Some(ak_id) = inner.a11y_engine.focused_id() else {
                return false;
            };
            let Ok(nid) = NodeId::try_from(ak_id) else {
                return false;
            };
            let act = activate_control_node(&mut inner, nid);
            let click_cb = inner
                .node(nid)
                .filter(|n| !n.is_disabled())
                .and_then(|_| inner.listeners(nid)?.on_click.clone());
            (nid, act, click_cb)
        };
        let mut handled = false;
        if let Some(act) = ctrl_act {
            act.invoke();
            handled = true;
        }
        if let Some(cb) = handler {
            batch(|| cb());
            handled = true;
        }
        handled |= invoke_post_activation_actions(self, nid);
        handled
    }

    /// Handles the `Enter` key.
    pub fn dispatch_key_enter(&mut self) -> bool {
        if self.has_active_ime_preedit() {
            return false;
        }
        self.flush_stale_blur_commit_if_focus_moved();
        let (focused_nid, is_multiline, multiline_cb, is_input_focused, change_cb) =
            prepare_enter_action(&mut self.inner.borrow_mut());
        if is_multiline {
            if let Some((Some(cb), val)) = multiline_cb {
                batch(|| cb(val));
            }
            return true;
        }
        if is_input_focused {
            let mut handled = false;
            if let Some((cb, val)) = change_cb {
                batch(|| cb(val));
                handled = true;
            }
            if let Some(id) = focused_nid {
                let form_act = try_submit_enclosing_form(&mut self.inner.borrow_mut(), id);
                handled |= form_act.handled;
                form_act.invoke();
            }
            handled
        } else {
            self.dispatch_key_activate()
        }
    }

    /// Handles the `Space` key.
    pub fn dispatch_key_space(&mut self) -> bool {
        if self.has_active_ime_preedit() {
            return false;
        }
        let (is_input_focused, is_link_focused) = self
            .with_focused_node(|n| Some((n.role.is_text_editable(), n.role == SemanticRole::Link)))
            .unwrap_or((false, false));
        if is_input_focused {
            self.dispatch_key_text(" ")
        } else if is_link_focused {
            false
        } else {
            self.dispatch_key_activate()
        }
    }

    /// Routes a key event through `onkeydown` and `route_key_with_repeat`.
    pub fn dispatch_routed_key(
        &mut self,
        key_info: &KeyInfo,
        mods: Mods,
        repeat: bool,
    ) -> KeyAction {
        if self.has_active_non_secret_ime_preedit() {
            return KeyAction::None;
        }
        let key_name = key_name_for_keydown(key_info);
        if !key_name.is_empty() && self.dispatch_key_down_with_mods(&key_name, mods, repeat) {
            return KeyAction::None;
        }
        if matches!(key_info, KeyInfo::Escape) && self.exit_pointer_lock() {
            return KeyAction::None;
        }
        let (is_text_input, is_arrow_control) = self
            .with_focused_node(|n| {
                if n.is_disabled() {
                    return Some((false, false));
                }
                let is_text = n.role.is_text_editable();
                let is_arrow = matches!(
                    n.role,
                    SemanticRole::RadioButton | SemanticRole::Slider | SemanticRole::ComboBox
                );
                Some((is_text, is_arrow))
            })
            .unwrap_or((false, false));
        if is_arrow_control
            && !is_text_input
            && !mods.is_shortcut_ctrl()
            && !mods.shift()
            && let Some(action) = arrow_control_key_action(key_info)
        {
            return action;
        }
        let focused_ime_enabled = {
            let inner = self.inner.borrow();
            inner
                .a11y_engine
                .focused_id()
                .and_then(|ak| NodeId::try_from(ak).ok())
                .and_then(|nid| inner.text_edit(nid))
                .is_some_and(|e| e.ime_state.enabled)
        };
        let is_password = self
            .with_focused_node(|n| Some(n.is_secret() || n.role == SemanticRole::PasswordInput))
            .unwrap_or(false);
        let ime = if !is_password && self.has_active_ime_preedit() {
            crate::view_tree::ImeFocusMode::Composing
        } else if !is_password && focused_ime_enabled {
            crate::view_tree::ImeFocusMode::EnabledIdle
        } else {
            crate::view_tree::ImeFocusMode::Disabled
        };
        let focus_state = FocusState {
            is_input_focused: is_text_input,
            ime,
        };
        route_key_with_repeat(key_info, mods, &focus_state, repeat)
    }
}

fn collect_key_target_chain(inner: &ViewTreeInner) -> Vec<NodeId> {
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    let focused_nid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok())
        .filter(|&nid| {
            modal.is_none() || crate::view_tree::semantics::is_node_within_active_modal(inner, nid)
        });
    let mut chain = Vec::new();
    if let Some(start) = focused_nid {
        let mut cur = Some(start);
        while let Some(nid) = cur {
            let Some(node) = inner.node(nid) else {
                break;
            };
            if !node.is_disabled() {
                chain.push(nid);
            }
            if modal == Some(nid) {
                break;
            }
            cur = node.parent;
        }
    } else if let Some(rid) = modal.or_else(|| inner.dom.roots().first().copied())
        && inner.node(rid).is_some_and(|n| !n.is_disabled())
    {
        chain.push(rid);
    }
    chain
}

fn arrow_control_key_action(key_info: &KeyInfo) -> Option<KeyAction> {
    match key_info {
        KeyInfo::ArrowLeft => Some(KeyAction::CursorLeft),
        KeyInfo::ArrowRight => Some(KeyAction::CursorRight),
        KeyInfo::ArrowUp => Some(KeyAction::CursorUp),
        KeyInfo::ArrowDown => Some(KeyAction::CursorDown),
        KeyInfo::Home => Some(KeyAction::CursorHome),
        KeyInfo::End => Some(KeyAction::CursorEnd),
        _ => None,
    }
}

type EnterActionPrep = (
    Option<NodeId>,
    bool,
    Option<(Option<Rc<dyn Fn(String)>>, String)>,
    bool,
    Option<BlurChangeCallback>,
);

fn prepare_enter_action(inner: &mut ViewTreeInner) -> EnterActionPrep {
    let Some(id) = inner
        .a11y_engine
        .focused_id()
        .and_then(|ak| NodeId::try_from(ak).ok())
    else {
        return (None, false, None, false, None);
    };
    let Some((role, is_disabled, cur_text)) = inner
        .node(id)
        .map(|n| (n.role, n.is_disabled(), n.text.clone()))
    else {
        return (None, false, None, false, None);
    };
    if role == SemanticRole::MultilineTextInput && !is_disabled {
        let pair = inner
            .node_edit_mut(id)
            .map(|mut ctx| insert_clean_str_at_cursor(&mut ctx, "\n"));
        sync_node_text_context(inner, id);
        let _ = inner.interaction.set_caret_visible(true);
        inner.mark_dirty();
        return (Some(id), true, pair, false, None);
    }
    let is_inp = role.is_single_line_input() && !is_disabled;
    let cb = if is_inp {
        let changed = inner
            .dom
            .sparse_mut()
            .text_edits
            .get_mut(&id)
            .is_some_and(|ed| {
                if cur_text != ed.committed_value_on_focus {
                    ed.committed_value_on_focus = cur_text.clone();
                    true
                } else {
                    false
                }
            });
        if changed {
            inner
                .listeners(id)
                .and_then(|l| l.on_change.clone())
                .map(|f| (f, cur_text))
        } else {
            None
        }
    } else {
        None
    };
    (Some(id), false, None, is_inp, cb)
}
