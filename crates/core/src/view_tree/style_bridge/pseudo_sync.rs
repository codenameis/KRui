//! Synchronizes CSS-generated `::before`, `::after`, and `::backdrop` helper DOM nodes from Stylo.

mod resolve;
use self::resolve::{alloc_pseudo_node, clear_backdrop_link, remove_pseudo_helper};
pub(crate) use self::resolve::{apply_box_meta_fields, compute_dom_element_state};
use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::keyframes_driver::sync_node_css_animations;
use crate::view_tree::layout_modes::sync_container_taffy_children;
use crate::view_tree::pointer_vars::{
    backdrop_pseudo_of, is_pseudo_before_node, is_pseudo_node, PseudoKind,
};
use crate::view_tree::semantics::sync_semantic_visibility;
use crate::view_tree::transitions::commit_node_transitions_from_style;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::{BoxMeta, CssNodeId, PseudoElementKind};
use krui_layout::LayoutNodeId as TaffyNodeId;
use krui_style::{sanitize_untrusted_text, CompiledStyle, DisplayMode, TextStyle};
use std::rc::Rc;

pub(crate) fn sync_pseudo_elements_for_node(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
) -> bool {
    let Some(host) = inner.node(host_id) else {
        return false;
    };
    if !host.alive() || host.is_anchor() || is_pseudo_node(inner, host_id) {
        return false;
    }
    let has_pseudo = inner.style.stylo().node_has_any_pseudo(host_stylo);
    let existing_backdrop = backdrop_pseudo_of(inner, host_id);
    let has_existing_flow = host.children.iter().any(|&cid| is_pseudo_node(inner, cid));
    if !has_pseudo && existing_backdrop.is_none() && !has_existing_flow {
        return false;
    }
    let children = host.children.clone();
    let existing_before = children
        .iter()
        .copied()
        .find(|&cid| is_pseudo_before_node(inner, cid));
    let existing_after = children
        .iter()
        .copied()
        .find(|&cid| is_pseudo_node(inner, cid) && !is_pseudo_before_node(inner, cid));

    let b = sync_flow_pseudo(
        inner,
        host_id,
        host_stylo,
        PseudoElementKind::Before,
        existing_before,
        true,
    );
    let a = sync_flow_pseudo(
        inner,
        host_id,
        host_stylo,
        PseudoElementKind::After,
        existing_after,
        false,
    );
    let bd = sync_backdrop_pseudo(inner, host_id, host_stylo, existing_backdrop);
    b || a || bd
}

fn sync_flow_pseudo(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
    kind: PseudoElementKind,
    existing: Option<NodeId>,
    is_before: bool,
) -> bool {
    let content = inner.style.stylo().pseudo_content(host_stylo, kind);
    let layout_opt = inner.style.stylo().pseudo_layout_style(host_stylo, kind);
    let active = content.is_some()
        && layout_opt
            .as_ref()
            .is_some_and(|l| l.display != DisplayMode::None);
    if !active {
        if let Some(pid) = existing {
            remove_pseudo_helper(inner, host_id, pid, true);
            return true;
        }
        return false;
    }
    let mut layout = layout_opt.unwrap_or_default();
    let mut paint = inner
        .style
        .stylo()
        .pseudo_paint_style(host_stylo, kind)
        .unwrap_or_default();
    let text = inner
        .style
        .stylo()
        .pseudo_text_style(host_stylo, kind)
        .map_or_else(TextStyle::default, |(t, _)| t);
    let meta = inner.style.stylo().pseudo_box_meta(host_stylo, kind);
    apply_box_meta_fields(&mut layout, &mut paint, meta);

    let style_rc = Rc::new(CompiledStyle {
        layout,
        text,
        paint,
    });
    let (pid, taffy_node, created) = match existing {
        Some(id) => {
            let tn = inner
                .node(id)
                .and_then(|n| n.taffy_node)
                .unwrap_or_else(|| inner.layout_engine.create_node(&style_rc.layout));
            (id, tn, false)
        }
        None => alloc_pseudo_node(
            inner,
            host_id,
            if is_before { "::before" } else { "::after" },
            Rc::clone(&style_rc),
            if is_before {
                PseudoKind::Before
            } else {
                PseudoKind::After
            },
        ),
    };

    let sanitized = sanitize_untrusted_text(&content.unwrap_or_default());
    apply_flow_pseudo_state(
        inner,
        FlowPseudoTarget {
            host_id,
            pid,
            taffy_node,
        },
        style_rc,
        meta,
        &sanitized,
        created,
    )
}

struct FlowPseudoTarget {
    host_id: NodeId,
    pid: NodeId,
    taffy_node: TaffyNodeId,
}

fn apply_flow_pseudo_state(
    inner: &mut ViewTreeInner,
    target: FlowPseudoTarget,
    style: Rc<CompiledStyle>,
    meta: Option<BoxMeta>,
    sanitized: &str,
    created: bool,
) -> bool {
    let FlowPseudoTarget {
        host_id,
        pid,
        taffy_node,
    } = target;
    if !created {
        let unchanged = inner.node(pid).is_some_and(|n| {
            *n.style == *style
                && n.text == sanitized
                && meta.is_none_or(|m| {
                    n.is_visibility_hidden() == m.visibility_hidden
                        && n.is_pointer_events_none() == m.pointer_events_none
                })
        });
        if unchanged {
            return false;
        }
    }
    let prev_styles = inner
        .node(pid)
        .filter(|_| !created)
        .map(|n| (n.style.layout, n.style.text));
    let prev_node_style = inner
        .node(pid)
        .filter(|_| !created)
        .map(|n| Rc::clone(&n.style));
    let had_prev_target = inner.node(pid).is_some_and(|n| n.is_style_initialized());
    let mut text_changed = false;
    let CompiledStyle {
        layout,
        text,
        paint,
    } = *style;
    if let Some(node) = inner.node_mut(pid) {
        if let Some(m) = meta {
            node.set_visibility_hidden(m.visibility_hidden);
            node.set_pointer_events_none(m.pointer_events_none);
        }
        node.style = style;
        node.set_style_initialized(true);
        if node.text != sanitized {
            node.text = sanitized.to_string();
            node.set_text_dirty(true);
            node.cached_text_layout = None;
            node.last_shaped_key = 0;
            text_changed = true;
        }
    }
    let layout_changed = created || prev_styles.is_none_or(|(pl, _)| pl != layout);
    let text_style_changed = created || prev_styles.is_none_or(|(_, pt)| pt != text);
    let host_flow_changed = created
        || prev_styles
            .is_some_and(|(pl, _)| (pl.position, pl.display) != (layout.position, layout.display));
    if layout_changed {
        inner.layout_engine.set_layout_style(taffy_node, &layout);
    }
    if text_changed || text_style_changed || layout_changed {
        sync_node_text_context(inner, pid);
    }
    sync_semantic_visibility(inner, pid);
    if host_flow_changed {
        sync_node_text_context(inner, host_id);
    }
    if created {
        sync_container_taffy_children(inner, Some(host_id));
        inner.dom.sync_last_target_style(pid);
    } else if had_prev_target {
        commit_node_transitions_from_style(inner, pid, prev_node_style.as_deref());
    }
    sync_node_css_animations(inner, pid, paint.animations);
    inner.sync_node_stacking_counters(pid);
    inner.mark_node_structure_dirty(host_id);
    true
}

fn sync_backdrop_pseudo(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
    existing: Option<NodeId>,
) -> bool {
    let is_top_layer_candidate = crate::view_tree::stacking::is_top_layer_node(inner, host_id);
    if !is_top_layer_candidate {
        if let Some(bd_id) = existing {
            clear_backdrop_link(inner, host_id);
            remove_pseudo_helper(inner, host_id, bd_id, false);
            return true;
        }
        return false;
    }
    let paint_opt = inner
        .style
        .stylo()
        .pseudo_paint_style(host_stylo, PseudoElementKind::Backdrop);
    let meta = inner
        .style
        .stylo()
        .pseudo_box_meta(host_stylo, PseudoElementKind::Backdrop);
    let visible = paint_opt.is_some_and(|p| {
        meta.is_none_or(|m| m.display != DisplayMode::None) && p.has_visible_backdrop()
    });
    if !visible {
        if let Some(bd_id) = existing {
            clear_backdrop_link(inner, host_id);
            remove_pseudo_helper(inner, host_id, bd_id, false);
            return true;
        }
        return false;
    }
    let paint = paint_opt.unwrap_or_default();
    let style = Rc::new(CompiledStyle {
        layout: Default::default(),
        text: Default::default(),
        paint,
    });
    let (bd_id, _, created) = match existing {
        Some(id) => (id, inner.node(id).and_then(|n| n.taffy_node), false),
        None => {
            let (id, tn, c) = alloc_pseudo_node(
                inner,
                host_id,
                "::backdrop",
                Rc::clone(&style),
                PseudoKind::Backdrop,
            );
            inner.ensure_pseudo_pointer(host_id).backdrop_pseudo = Some(id);
            (id, Some(tn), c)
        }
    };
    let prev_style = inner
        .node(bd_id)
        .filter(|_| !created)
        .map(|n| Rc::clone(&n.style));
    if let Some(node) = inner.node_mut(bd_id) {
        node.style = style;
        node.set_style_initialized(true);
    }
    sync_semantic_visibility(inner, bd_id);
    if created {
        inner.dom.sync_last_target_style(bd_id);
    } else {
        commit_node_transitions_from_style(inner, bd_id, prev_style.as_deref());
    }
    inner.sync_node_stacking_counters(bd_id);
    inner.mark_node_structure_dirty(bd_id);
    true
}
