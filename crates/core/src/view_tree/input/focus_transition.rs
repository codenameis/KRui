//! Focus transition callbacks (`auto-commit -> onchange -> onblur -> onfocus`),
//! `FocusOrigin` tracking, enabled tab-order collection, and disabled-node focus cleanup.

use crate::view_tree::events::{mark_focus_entered, take_pending_blur_change, BlurChangeCallback};
use crate::view_tree::node::FocusOrigin;
use crate::view_tree::select_popup::close_select_popup;
use crate::view_tree::text_edit::{auto_commit_ime_on_blur, InputCallbackPair};
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_signals::batch;
use krui_style::DisplayMode;
use std::rc::Rc;

/// Deferred callbacks produced by a focus transition (`old_focus -> new_focus`).
#[derive(Default)]
pub(crate) struct FocusTransitionCallbacks {
    pub(crate) ime_blur_input: Option<InputCallbackPair>,
    pub(crate) blur_change: Option<BlurChangeCallback>,
    pub(crate) on_blur: Option<Rc<dyn Fn()>>,
    pub(crate) on_focus: Option<Rc<dyn Fn()>>,
}

impl FocusTransitionCallbacks {
    /// Invokes pending transition callbacks in `on_input(preedit) -> on_change -> on_blur -> on_focus` order.
    pub(crate) fn invoke(self) {
        if let Some((Some(on_input), val)) = self.ime_blur_input {
            batch(|| on_input(val));
        }
        if let Some((cb, val)) = self.blur_change {
            batch(|| cb(val));
        }
        if let Some(blur_cb) = self.on_blur {
            batch(|| blur_cb());
        }
        if let Some(focus_cb) = self.on_focus {
            batch(|| focus_cb());
        }
    }
}

/// Transitions keyboard/accessibility focus to `new_focus` using programmatic focus origin.
pub(crate) fn transition_focus(
    inner: &mut ViewTreeInner,
    new_focus: Option<NodeId>,
) -> FocusTransitionCallbacks {
    transition_focus_with_origin(inner, new_focus, FocusOrigin::Programmatic)
}

/// Transitions keyboard/accessibility focus with explicit `origin` (`Pointer`, `Keyboard`, `Programmatic`).
pub(crate) fn transition_focus_with_origin(
    inner: &mut ViewTreeInner,
    new_focus: Option<NodeId>,
    origin: FocusOrigin,
) -> FocusTransitionCallbacks {
    let old_focus = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok());
    if old_focus != new_focus
        && inner
            .interaction
            .select_popup()
            .is_some_and(|p| Some(p.select_id) != new_focus)
    {
        close_select_popup(inner);
    }
    inner
        .a11y_engine
        .set_focus(new_focus.map(|id| A11yId::from(id).0));
    inner.sync_focus_origin_and_selection(new_focus, origin);
    let ime_blur_input = auto_commit_ime_on_blur(inner, old_focus, new_focus);
    let blur_change = take_pending_blur_change(inner, old_focus, new_focus);
    let (on_blur, on_focus) = collect_focus_listeners(inner, old_focus, new_focus);
    if old_focus != new_focus {
        inner.dirty.mark_a11y_dirty();
        if let Some(old_id) = old_focus {
            crate::view_tree::transitions::commit_node_transitions_from_style(inner, old_id, None);
            crate::view_tree::sync::notify_selector_state_change(inner, old_id);
        }
        if let Some(new_id) = new_focus {
            crate::view_tree::transitions::commit_node_transitions_from_style(inner, new_id, None);
            crate::view_tree::sync::notify_selector_state_change(inner, new_id);
        }
    }
    FocusTransitionCallbacks {
        ime_blur_input,
        blur_change,
        on_blur,
        on_focus,
    }
}

type FocusListenerPair = (Option<Rc<dyn Fn()>>, Option<Rc<dyn Fn()>>);

fn collect_focus_listeners(
    inner: &mut ViewTreeInner,
    old_focus: Option<NodeId>,
    new_focus: Option<NodeId>,
) -> FocusListenerPair {
    if old_focus == new_focus {
        return (None, None);
    }
    mark_focus_entered(inner, new_focus);
    let blur_cb = old_focus
        .filter(|&id| inner.node(id).is_some())
        .and_then(|id| inner.listeners(id)?.on_blur.clone());
    let focus_cb = new_focus
        .filter(|&id| inner.node(id).is_some())
        .and_then(|id| inner.listeners(id)?.on_focus.clone());
    (blur_cb, focus_cb)
}

/// Collects live, visible, non-disabled focusable node IDs (`A11yId`) in pre-order document traversal.
pub(crate) fn collect_enabled_focusable_order(inner: &ViewTreeInner) -> Vec<u64> {
    let mut order = Vec::new();
    let mut topmost_modal = None;
    for &root_id in inner.dom.roots() {
        crate::view_tree::controls::semantics::find_last_visible_modal_dialog(
            inner,
            root_id,
            &mut topmost_modal,
        );
    }
    if let Some(dlg_id) = topmost_modal {
        collect_focusable_subtree(inner, dlg_id, &mut order);
        return order;
    }
    for &root_id in inner.dom.roots() {
        collect_focusable_subtree(inner, root_id, &mut order);
    }
    order
}

fn collect_focusable_subtree(inner: &ViewTreeInner, node_id: NodeId, out: &mut Vec<u64>) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor()
        || n.style.layout.display == DisplayMode::None
        || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, node_id)
        || (n.is_pointer_events_none() && n.style.paint.opacity <= 0.0)
    {
        return;
    }
    if !n.is_visibility_hidden() && !n.is_disabled() && n.role.is_focusable() {
        out.push(A11yId::from(node_id).0);
    }
    for &child_id in &n.children {
        collect_focusable_subtree(inner, child_id, out);
    }
}

/// Applies a static or reactive `disabled` state change to `node_id`.
pub(crate) fn apply_disabled_state_change(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    disabled: bool,
) -> Option<FocusTransitionCallbacks> {
    let changed = inner.node_mut(node_id).is_some_and(|node| {
        if node.is_disabled() != disabled {
            node.set_disabled(disabled);
            true
        } else {
            false
        }
    });
    if !changed {
        return None;
    }
    inner.mark_dirty();
    crate::view_tree::sync::notify_selector_state_change(inner, node_id);
    if !disabled {
        return None;
    }
    if let Some(ed) = inner.dom.text_edit_mut(node_id) {
        ed.selection_anchor_char_idx = None;
    }
    if inner
        .interaction
        .select_popup()
        .is_some_and(|p| p.select_id == node_id)
    {
        close_select_popup(inner);
    }
    if inner.a11y_engine.focused_id() == Some(A11yId::from(node_id).0) {
        let cbs = transition_focus(inner, None);
        inner.interaction.release_disabled_node(node_id);
        Some(cbs)
    } else {
        inner.interaction.release_disabled_node(node_id);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::{ElementAttrs, ElementRoleFlags, ViewTree};
    use krui_style::CompiledStyle;

    #[test]
    fn hidden_ancestor_modal_dialog_does_not_trap_tab_focus() {
        let mut tree = ViewTree::new();
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::NONE,
        );
        let page_btn = tree.create_compiled_node(
            Some(root),
            "button",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::BUTTON,
        );
        let hidden_wrap = tree.create_compiled_node(
            Some(root),
            "div",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::NONE,
        );
        tree.set_node_attr(hidden_wrap, "hidden", "");
        let dlg = tree.create_compiled_node(
            Some(hidden_wrap),
            "dialog",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::NONE,
        );
        tree.set_node_attr(dlg, "open", "");
        tree.set_node_attr(dlg, "modal", "");
        let _dlg_btn = tree.create_compiled_node(
            Some(dlg),
            "button",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::BUTTON,
        );
        let order = collect_enabled_focusable_order(&tree.inner.borrow());
        assert_eq!(order, vec![A11yId::from(page_btn).0]);
    }
}
