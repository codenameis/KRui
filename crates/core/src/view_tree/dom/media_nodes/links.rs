//! Hyperlink (`<a href="...">`) binding, focusability, and post-activation form/link actions.

use crate::view_tree::form_submit::trigger_button_form_action;
use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::{batch, Effect};
use krui_style::sanitize_untrusted_text;
use std::rc::Rc;

fn promote_node_to_focusable_link(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    let Some(node) = inner.node_mut(node_id) else {
        return false;
    };
    if matches!(
        node.role,
        SemanticRole::GenericContainer | SemanticRole::Label
    ) {
        node.role = SemanticRole::Link;
    }
    if node.role.is_focusable() {
        inner
            .a11y_engine
            .register_focusable(A11yId::from(node_id).0);
    }
    true
}

impl ViewTree {
    /// Sets the `href` target on an `<a href="...">` hyperlink node and registers it as focusable.
    pub fn set_link_href(&mut self, node_id: NodeId, href: impl Into<String>) {
        let clean = sanitize_untrusted_text(&href.into());
        let mut inner = self.inner.borrow_mut();
        if !promote_node_to_focusable_link(&mut inner, node_id) {
            return;
        }
        inner.ensure_media(node_id).link_href = Some(clean);
        inner.mark_dirty();
    }

    /// Returns the hyperlink `href` configured on `node_id`, if any.
    pub fn link_href(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        inner.media(node_id).and_then(|m| m.link_href.clone())
    }

    /// Registers a host callback invoked whenever an `<a href="...">` link is activated.
    pub fn set_on_link_activate(&mut self, handler: impl Fn(String) + 'static) {
        self.inner.borrow_mut().dom.sparse_mut().on_link_activate = Some(Rc::new(handler));
    }

    /// Returns the most recently activated `<a href="...">` URL on this `ViewTree`, if any.
    pub fn last_activated_link(&self) -> Option<String> {
        self.inner.borrow().dom.sparse().last_activated_link.clone()
    }

    /// Binds a reactive `href` expression (`<a href={expr}>`) directly to `node_id`.
    pub fn bind_dynamic_link_href(
        &mut self,
        node_id: NodeId,
        getter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_link_href_rc(node_id, Rc::new(getter));
    }

    fn bind_dynamic_link_href_rc(&mut self, node_id: NodeId, getter: Rc<dyn Fn() -> String>) {
        if !promote_node_to_focusable_link(&mut self.inner.borrow_mut(), node_id) {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let next_href = sanitize_untrusted_text(&getter());
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                if inner.node(node_id).is_some() {
                    inner.ensure_media(node_id).link_href = Some(next_href);
                }
            }
        });
        self.attach_effect(node_id, effect);
    }
}

/// Runs enclosing `<form>`, `<details>`/`<summary>`, `[popovertarget]`, and `<a href>` actions after activation.
pub(crate) fn invoke_post_activation_actions(tree: &ViewTree, node_id: NodeId) -> bool {
    let (sem_handled, sem_blur, form_act, link_act) = {
        let mut inner = tree.inner.borrow_mut();
        let (sem_handled, sem_blur) =
            crate::view_tree::semantics::handle_semantic_post_click(&mut inner, node_id);
        let max_depth = inner.dom.nodes().len();
        let mut btn_target = None;
        let mut href = None;
        let mut cur = Some(node_id);
        for _ in 0..max_depth {
            let Some(cid) = cur else {
                break;
            };
            let Some(node) = inner.node(cid) else {
                break;
            };
            if node.is_disabled() {
                btn_target = None;
                href = None;
                break;
            }
            if btn_target.is_none() && (node._tag == "button" || node.role == SemanticRole::Button)
            {
                btn_target = Some(cid);
            }
            if href.is_none() {
                href = inner
                    .media(cid)
                    .and_then(|m| m.link_href.clone())
                    .filter(|u| !u.is_empty());
            }
            if btn_target.is_some() && href.is_some() {
                break;
            }
            cur = node.parent;
        }
        let form_act = btn_target
            .map(|bid| trigger_button_form_action(&mut inner, bid))
            .unwrap_or_default();
        let link_act = href.map(|url| {
            inner.dom.sparse_mut().last_activated_link = Some(url.clone());
            (url, inner.dom.sparse().on_link_activate.clone())
        });
        (sem_handled, sem_blur, form_act, link_act)
    };
    if let Some(cbs) = sem_blur {
        cbs.invoke();
    }
    let mut handled = sem_handled || form_act.handled;
    form_act.invoke();
    if let Some((url, maybe_cb)) = link_act {
        handled = true;
        if let Some(cb) = maybe_cb {
            batch(|| cb(url));
        }
    }
    handled
}
