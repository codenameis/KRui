//! Pseudo-element linkage (`::before`/`::after`), runtime HTML attributes, custom tags,
//! pointerdown local coordinate latching (`--krui-pointer-x/y/xp/yp`), hover tracking
//! (`--krui-hover-x/y`), and `ResolvedRadialGradient` resolution.

mod sync;
pub(crate) use self::sync::{
    latch_pointer_down_ancestors, resolve_conic_gradient_for_node,
    resolve_radial_gradient_for_node, sync_effective_inline_style, update_hover_pointer_coords,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::PaintStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PseudoKind {
    Before,
    After,
    Backdrop,
}

/// Sparse per-node pseudo-element, custom-tag, HTML attribute, and pointer-variable state.
#[derive(Clone, Debug, Default)]
pub(crate) struct PointerAndPseudoData {
    pub(crate) pseudo_host: Option<NodeId>,
    pub(crate) pseudo_kind: Option<PseudoKind>,
    pub(crate) backdrop_pseudo: Option<NodeId>,
    pub(crate) popover_open: bool,
    pub(crate) custom_tag: Option<String>,
    pub(crate) author_inline_style: Option<String>,
    pub(crate) css_vars: Vec<(String, String)>,
    pub(crate) latched_pointer_xy: Option<(f32, f32)>,
    pub(crate) hover_pointer_xy: Option<(f32, f32)>,
    pub(crate) attrs: Vec<(String, String)>,
}

impl ViewTree {
    /// Stores the original lowercase/custom tag name (`HtmlTag::Custom`) for runtime CSS matching.
    pub fn set_custom_tag(&mut self, node_id: NodeId, custom_tag: impl Into<String>) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        inner.ensure_pseudo_pointer(node_id).custom_tag = Some(custom_tag.into());
        crate::view_tree::sync::sync_node_attrs_to_stylo(&mut inner, node_id);
    }

    /// Sets or updates a single CSS custom property (`--name: value`) on `node_id` without
    /// clobbering other inline styles or custom properties.
    pub fn set_css_var(&mut self, node_id: NodeId, name: &str, value: &str) {
        if !is_valid_custom_prop_name(name) || has_css_decl_injection(value) {
            return;
        }
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        let changed = {
            let entry = inner.ensure_pseudo_pointer(node_id);
            if let Some((_, existing)) = entry.css_vars.iter_mut().find(|(k, _)| k == name) {
                if existing == value {
                    false
                } else {
                    existing.clear();
                    existing.push_str(value);
                    true
                }
            } else {
                entry.css_vars.push((name.to_string(), value.to_string()));
                true
            }
        };
        if changed {
            sync_effective_inline_style(&mut inner, node_id);
        }
    }

    /// Returns the active CSS class list attached to `node_id`.
    #[must_use]
    pub fn node_classes(&self, node_id: NodeId) -> Vec<String> {
        let inner = self.inner.borrow();
        let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
            return Vec::new();
        };
        inner.style.stylo().element_classes(stylo_id)
    }

    /// Returns `true` when `node_id` is currently marked disabled.
    #[must_use]
    pub fn node_is_disabled(&self, node_id: NodeId) -> bool {
        self.inner
            .borrow()
            .node(node_id)
            .is_some_and(|n| n.is_disabled())
    }

    /// Returns all live element nodes currently carrying CSS class `class_name` in DOM tree order.
    #[must_use]
    pub fn find_nodes_by_class(&self, class_name: &str) -> Vec<NodeId> {
        let inner = self.inner.borrow();
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = inner.dom.roots().iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(n) = inner.node(id) else {
                continue;
            };
            if !n.alive() {
                continue;
            }
            if !n.is_anchor()
                && n.stylo_node.is_some_and(|sid| {
                    inner
                        .style
                        .stylo()
                        .element_classes(sid)
                        .iter()
                        .any(|c| c == class_name)
                })
            {
                out.push(n.id);
            }
            for &child in n.children.iter().rev() {
                stack.push(child);
            }
        }
        out
    }

    /// Returns `true` when a stylesheet with `scope_key` has been registered on this tree.
    #[must_use]
    pub fn has_scoped_stylesheet(&self, scope_key: &str) -> bool {
        self.inner.borrow().style.has_scoped_stylesheet(scope_key)
    }

    /// Links a leading `::before` `pseudo_id` to its owner element `host_id`.
    pub fn mark_pseudo_before(&mut self, pseudo_id: NodeId, host_id: NodeId) {
        {
            let mut inner = self.inner.borrow_mut();
            if inner.node(pseudo_id).is_some() {
                inner.ensure_pseudo_pointer(pseudo_id).pseudo_kind = Some(PseudoKind::Before);
            }
        }
        self.mark_pseudo_element(pseudo_id, host_id);
    }

    /// Links `pseudo_id` (`::before` or `::after`) to its owner element `host_id`.
    pub fn mark_pseudo_element(&mut self, pseudo_id: NodeId, host_id: NodeId) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(pseudo_id).is_none() || inner.node(host_id).is_none() {
            return;
        }
        {
            let entry = inner.ensure_pseudo_pointer(pseudo_id);
            entry.pseudo_kind.get_or_insert(PseudoKind::After);
            entry.pseudo_host = Some(host_id);
        }
        inner.mark_dirty();
    }

    /// Links `backdrop_id` (`::backdrop`) to its host `<dialog>` or `[popover]` without layout impact.
    pub fn mark_backdrop_pseudo(&mut self, backdrop_id: NodeId, host_id: NodeId) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(backdrop_id).is_none() || inner.node(host_id).is_none() {
            return;
        }
        {
            let entry = inner.ensure_pseudo_pointer(backdrop_id);
            entry.pseudo_kind = Some(PseudoKind::Backdrop);
            entry.pseudo_host = Some(host_id);
        }
        inner.ensure_pseudo_pointer(host_id).backdrop_pseudo = Some(backdrop_id);
        crate::view_tree::semantics::sync_semantic_visibility(&mut inner, backdrop_id);
        inner.mark_dirty();
    }

    /// Configures simulated pointer hardware capabilities for `@media (hover: ...)` and `(pointer: ...)`.
    pub fn set_pointer_capabilities(&mut self, kind: krui_css_engine::PointerKind) {
        let mut inner = self.inner.borrow_mut();
        inner.style.stylo_mut().set_pointer(kind);
        inner.style.mark_stylo_dirty();
        inner.mark_dirty();
    }
}

#[inline]
pub(crate) fn is_pseudo_node(inner: &ViewTreeInner, id: NodeId) -> bool {
    inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&id)
        .is_some_and(|e| e.pseudo_kind.is_some())
}

#[inline]
pub(crate) fn is_pseudo_before_node(inner: &ViewTreeInner, id: NodeId) -> bool {
    inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&id)
        .is_some_and(|e| e.pseudo_kind == Some(PseudoKind::Before))
}

#[inline]
pub(crate) fn backdrop_pseudo_of(inner: &ViewTreeInner, host_id: NodeId) -> Option<NodeId> {
    inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&host_id)?
        .backdrop_pseudo
}

#[inline]
pub(crate) fn pseudo_host_of(inner: &ViewTreeInner, id: NodeId) -> Option<NodeId> {
    inner.dom.sparse().pseudo_pointer.get(&id)?.pseudo_host
}

fn paint_uses_latched_pointer(p: &PaintStyle) -> bool {
    p.radial_gradient
        .as_ref()
        .is_some_and(|g| g.uses_latched_pointer())
        || p.conic_gradient
            .as_ref()
            .is_some_and(|g| g.uses_latched_pointer())
        || p.bg_position
            .is_some_and(|(x, y)| x.uses_latched_pointer() || y.uses_latched_pointer())
}

fn paint_uses_hover_pointer(p: &PaintStyle) -> bool {
    p.radial_gradient
        .as_ref()
        .is_some_and(|g| g.uses_hover_pointer())
        || p.conic_gradient
            .as_ref()
            .is_some_and(|g| g.uses_hover_pointer())
        || p.bg_position
            .is_some_and(|(x, y)| x.uses_hover_pointer() || y.uses_hover_pointer())
}

fn node_or_pseudo_uses_pointer(
    inner: &ViewTreeInner,
    cid: NodeId,
    pred: fn(&PaintStyle) -> bool,
) -> bool {
    let Some(n) = inner.node(cid) else {
        return false;
    };
    pred(&n.style.paint)
        || n.children.iter().any(|&pid| {
            is_pseudo_node(inner, pid) && inner.node(pid).is_some_and(|pn| pred(&pn.style.paint))
        })
}

pub(crate) fn node_or_pseudo_uses_latched_pointer(inner: &ViewTreeInner, cid: NodeId) -> bool {
    node_or_pseudo_uses_pointer(inner, cid, paint_uses_latched_pointer)
}

pub(crate) fn node_or_pseudo_uses_hover_pointer(inner: &ViewTreeInner, cid: NodeId) -> bool {
    node_or_pseudo_uses_pointer(inner, cid, paint_uses_hover_pointer)
}

fn is_disallowed_unicode_format(c: char) -> bool {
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
}

fn has_unbalanced_css_delimiters(value: &str) -> bool {
    let mut stack = Vec::new();
    for b in value.bytes() {
        match b {
            b'(' | b'[' => stack.push(b),
            b')' if stack.pop() != Some(b'(') => return true,
            b']' if stack.pop() != Some(b'[') => return true,
            _ => {}
        }
    }
    !stack.is_empty()
}

pub(super) fn is_valid_custom_prop_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--") else {
        return false;
    };
    !rest.is_empty()
        && rest.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(c, '-' | '_')
                || (!c.is_ascii()
                    && !c.is_whitespace()
                    && !c.is_control()
                    && !is_disallowed_unicode_format(c))
        })
}

pub(super) fn has_css_decl_injection(value: &str) -> bool {
    value.contains("/*")
        || has_unbalanced_css_delimiters(value)
        || value.chars().any(|c| {
            matches!(c, ';' | '{' | '}' | '\\' | '"' | '\'')
                || c.is_control()
                || is_disallowed_unicode_format(c)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::{ElementAttrs, ElementRoleFlags};
    use krui_style::CompiledStyle;

    #[test]
    fn set_css_var_rejects_injection_and_invalid_names() {
        let mut tree = ViewTree::new();
        let node = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::NONE,
        );
        tree.set_css_var(node, "--ok", "12px");
        tree.set_css_var(node, "--calc", "calc(10px + 2px)");
        tree.set_css_var(node, "--grid", "[a] 10px");
        tree.set_css_var(node, "--bad-open-fn", "var(--x");
        tree.set_css_var(node, "--bad-open-url", "url(https://ex.com");
        tree.set_css_var(node, "--bad-open-brk", "[");
        tree.set_css_var(node, "--bad-misnest", "([)]");
        tree.set_css_var(node, "--bad", "1; color: red");
        tree.set_css_var(node, "--bad-brace", "1}");
        tree.set_css_var(node, "--bad-nl", "1\ncolor: red");
        tree.set_css_var(node, "--bad-bs", "foo\\");
        tree.set_css_var(node, "--bad-cmt", "/*comment");
        tree.set_css_var(node, "--bad-dq", "\"");
        tree.set_css_var(node, "--bad-sq", "'");
        tree.set_css_var(node, "--bad-ff", "1\u{000C}px");
        tree.set_css_var(node, "--bad-cf-val", "1\u{200B}px");
        tree.set_css_var(node, "--bad\u{00A0}sp", "10px");
        tree.set_css_var(node, "--bad\u{2028}ls", "10px");
        tree.set_css_var(node, "--bad\u{2060}wj", "10px");
        tree.set_css_var(node, "--bad\u{FEFF}bom", "10px");
        tree.set_css_var(node, "not-custom", "10px");
        tree.set_css_var(node, "--", "10px");
        let inner = tree.inner.borrow();
        let vars = &inner
            .dom
            .sparse()
            .pseudo_pointer
            .get(&node)
            .expect("pseudo pointer entry")
            .css_vars;
        assert_eq!(
            vars,
            &[
                ("--ok".to_string(), "12px".to_string()),
                ("--calc".to_string(), "calc(10px + 2px)".to_string()),
                ("--grid".to_string(), "[a] 10px".to_string()),
            ]
        );
    }
}
