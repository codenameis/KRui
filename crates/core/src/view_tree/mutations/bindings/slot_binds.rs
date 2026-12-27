//! Compositor fast-path paint and reactive layout slot bindings on [`ViewTree`].

use crate::view_tree::{NodeId, ViewTree};
use krui_signals::{Effect, Scope, Signal};
use krui_style::{
    Dimension, Edges, FastPathTransform, InsetEdges, LayoutStyle, PaintStyle, Transform2D,
};
use std::cell::Cell;
use std::rc::{Rc, Weak};

fn install_paint_slot_reapplier(
    tree: &ViewTree,
    node_id: NodeId,
    reapplier: Rc<dyn Fn(&mut PaintStyle)>,
) {
    tree.inner
        .borrow_mut()
        .dom
        .sparse_mut()
        .paint_slot_reappliers
        .entry(node_id)
        .or_default()
        .push(Rc::clone(&reapplier));
    let scope = Scope::current();
    if scope.id() == Scope::root().id() {
        return;
    }
    let tree_weak = Rc::downgrade(&tree.inner);
    scope.on_cleanup(move || {
        let Some(tree_rc) = tree_weak.upgrade() else {
            return;
        };
        let Ok(mut inner) = tree_rc.try_borrow_mut() else {
            return;
        };
        let removed = {
            let map = &mut inner.dom.sparse_mut().paint_slot_reappliers;
            let Some(list) = map.get_mut(&node_id) else {
                return;
            };
            let before = list.len();
            list.retain(|entry| !Rc::ptr_eq(entry, &reapplier));
            let removed = list.len() != before;
            if list.is_empty() {
                map.remove(&node_id);
            }
            removed
        };
        if removed {
            crate::view_tree::style_bridge::restyle_sync::reapply_node_style_from_stylo(
                &mut inner, node_id, false,
            );
        }
    });
}

fn install_layout_slot_reapplier(
    tree: &ViewTree,
    node_id: NodeId,
    reapplier: Rc<dyn Fn(&mut LayoutStyle)>,
) {
    tree.inner
        .borrow_mut()
        .dom
        .sparse_mut()
        .layout_slot_reappliers
        .entry(node_id)
        .or_default()
        .push(Rc::clone(&reapplier));
    let scope = Scope::current();
    if scope.id() == Scope::root().id() {
        return;
    }
    let tree_weak: Weak<_> = Rc::downgrade(&tree.inner);
    scope.on_cleanup(move || {
        let Some(tree_rc) = tree_weak.upgrade() else {
            return;
        };
        let Ok(mut inner) = tree_rc.try_borrow_mut() else {
            return;
        };
        let (removed, became_empty) = {
            let map = &mut inner.dom.sparse_mut().layout_slot_reappliers;
            let Some(list) = map.get_mut(&node_id) else {
                return;
            };
            let before = list.len();
            list.retain(|entry| !Rc::ptr_eq(entry, &reapplier));
            let removed = list.len() != before;
            let empty = list.is_empty();
            if empty {
                map.remove(&node_id);
            }
            (removed, empty)
        };
        if became_empty {
            inner.dom.sparse_mut().layout_slot_nodes.remove(&node_id);
        }
        if removed {
            crate::view_tree::style_bridge::restyle_sync::reapply_node_style_from_stylo(
                &mut inner, node_id, true,
            );
        }
    });
}

fn translate_axis_is_finite(axis: krui_style::TranslateAxis) -> bool {
    match axis {
        krui_style::TranslateAxis::Px(v) | krui_style::TranslateAxis::Percent(v) => v.is_finite(),
        krui_style::TranslateAxis::Calc { px, pct } => px.is_finite() && pct.is_finite(),
        krui_style::TranslateAxis::CalcExpr(_) => true,
    }
}

fn origin_axis_is_finite(axis: krui_style::OriginAxis) -> bool {
    match axis {
        krui_style::OriginAxis::Px(v) | krui_style::OriginAxis::Percent(v) => v.is_finite(),
        krui_style::OriginAxis::Calc { px, pct } => px.is_finite() && pct.is_finite(),
        krui_style::OriginAxis::CalcExpr(_) => true,
    }
}

fn paint_slot_is_finite(paint: &PaintStyle) -> bool {
    let st = &paint.standalone_transform;
    let f = &paint.filter;
    let cr = &paint.corner_radii;
    [
        paint.opacity,
        paint.border_radius,
        paint.border_width,
        paint.raw_border_width,
        paint.outline_width,
        paint.outline_offset,
        paint.backdrop_blur_px,
        paint.placeholder_opacity,
        cr.top_left,
        cr.top_right,
        cr.bottom_right,
        cr.bottom_left,
        paint.transform.translate_x,
        paint.transform.translate_y,
        paint.transform.translate_z,
        paint.transform.scale_x,
        paint.transform.scale_y,
        paint.transform.rotate_deg,
        f.invert,
        f.grayscale,
        f.brightness,
        f.contrast,
        f.saturate,
        f.sepia,
        f.opacity,
        f.blur_px,
        st.rotate_deg,
        st.scale_x,
        st.scale_y,
    ]
    .into_iter()
    .all(f32::is_finite)
        && paint.border_bottom_override.is_none_or(f32::is_finite)
        && paint
            .bg_size_scale
            .is_none_or(|(x, y)| x.is_finite() && y.is_finite())
        && st.perspective_px.is_none_or(f32::is_finite)
        && translate_axis_is_finite(st.translate_x)
        && translate_axis_is_finite(st.translate_y)
        && origin_axis_is_finite(st.origin_x)
        && origin_axis_is_finite(st.origin_y)
        && origin_axis_is_finite(st.perspective_origin_x)
        && origin_axis_is_finite(st.perspective_origin_y)
}

impl ViewTree {
    /// Generic compositor fast-path binding that updates a `PaintStyle` slot without triggering Taffy layout.
    pub fn bind_paint<T: Copy + Default + 'static>(
        &mut self,
        node_id: NodeId,
        sig: Signal<T>,
        apply: fn(&mut PaintStyle, T),
    ) {
        self.bind_paint_eval(node_id, move || sig.get(), apply);
    }

    /// Closure-based compositor fast-path binding that updates a `PaintStyle` slot without triggering Taffy layout.
    pub fn bind_paint_eval<T: Copy + 'static>(
        &mut self,
        node_id: NodeId,
        eval: impl Fn() -> T + 'static,
        apply: fn(&mut PaintStyle, T),
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let last_val = Rc::new(Cell::new(None::<T>));
        let last_reapply = Rc::clone(&last_val);
        let reapplier: Rc<dyn Fn(&mut PaintStyle)> = Rc::new(move |paint| {
            if let Some(v) = last_reapply.get() {
                let mut candidate = *paint;
                apply(&mut candidate, v);
                if paint_slot_is_finite(&candidate) {
                    *paint = candidate;
                }
            }
        });
        install_paint_slot_reapplier(self, node_id, reapplier);
        let effect = Effect::new(move || {
            let v = eval();
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                let Some(node) = inner.node(node_id) else {
                    return;
                };
                let mut candidate = node.style.paint;
                apply(&mut candidate, v);
                if !paint_slot_is_finite(&candidate) {
                    return;
                }
                last_val.set(Some(v));
                if candidate == node.style.paint {
                    return;
                }
                let unbounded = if let Some(node) = inner.node_mut(node_id) {
                    Rc::make_mut(&mut node.style).paint = candidate;
                    candidate.has_non_identity_transform()
                        || candidate.standalone_transform.perspective_px.is_some()
                        || candidate.standalone_transform.preserve_3d
                } else {
                    false
                };
                if unbounded {
                    inner.mark_unbounded_visual_upward(node_id);
                }
                inner.mark_node_paint_only_dirty(node_id);
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Binds `transform.translate_x` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_x(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_x = v);
    }

    /// Binds `transform.translate_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_y(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_y = v);
    }

    /// Binds `transform.translate_z` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_z(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_z = v);
    }

    /// Binds `transform.scale_x` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_x(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.scale_x = v);
    }

    /// Binds `transform.scale_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_y(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.scale_y = v);
    }

    /// Binds uniform `transform.scale_x` and `transform.scale_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_uniform(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| {
            p.transform.scale_x = v;
            p.transform.scale_y = v;
        });
    }

    /// Binds `transform.rotate_deg` to `sig` on the compositor fast-path.
    pub fn bind_paint_rotate_deg(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.rotate_deg = v);
    }

    /// Binds `opacity` (`0.0..=1.0`) to `sig` on the compositor fast-path.
    pub fn bind_paint_opacity(&mut self, node_id: NodeId, sig: Signal<f32>) {
        // [Domain Why]: Leave non-finite values untouched so `paint_slot_is_finite` rejects them
        // instead of leaving `candidate` finite and overwriting `last_val`.
        self.bind_paint(node_id, sig, |p, v| {
            p.opacity = if v.is_finite() { v.clamp(0.0, 1.0) } else { v };
        });
    }

    /// Binds a full `FastPathTransform` to `sig` on the compositor fast-path.
    pub fn bind_paint_fast_transform(&mut self, node_id: NodeId, sig: Signal<FastPathTransform>) {
        self.bind_paint(node_id, sig, |p, ft| {
            p.transform = Transform2D::from_fast_path(
                ft.translate_x,
                ft.translate_y,
                ft.scale_x,
                ft.scale_y,
                ft.rotate_deg,
            );
        });
    }

    /// Binds `width` in pixels to `sig`.
    pub fn bind_layout_width_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.width = Dimension::Px(v.max(0.0)));
    }

    /// Binds `height` in pixels to `sig`.
    pub fn bind_layout_height_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.height = Dimension::Px(v.max(0.0)));
    }

    /// Binds `top` inset in pixels to `sig`.
    pub fn bind_layout_top_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.top = Dimension::Px(v));
    }

    /// Binds `left` inset in pixels to `sig`.
    pub fn bind_layout_left_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.left = Dimension::Px(v));
    }

    /// Binds `right` inset in pixels to `sig`.
    pub fn bind_layout_right_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.right = Dimension::Px(v));
    }

    /// Binds `bottom` inset in pixels to `sig`.
    pub fn bind_layout_bottom_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.bottom = Dimension::Px(v));
    }

    /// Binds uniform `margin` in pixels to `sig`.
    pub fn bind_layout_margin_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| {
            l.set_margin_all(InsetEdges::from_px_edges(Edges::all(v)));
        });
    }

    /// Binds uniform `padding` in pixels to `sig`.
    pub fn bind_layout_padding_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| {
            l.set_padding_all(InsetEdges::from_px_edges(Edges::all(v.max(0.0))));
        });
    }

    /// Binds flex `gap` in pixels to `sig`.
    pub fn bind_layout_gap_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| {
            l.gap = v.max(0.0);
            l.row_gap = None;
            l.column_gap = None;
        });
    }

    fn bind_layout_mutation(
        &mut self,
        node_id: NodeId,
        sig: Signal<f32>,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        self.bind_layout_eval(node_id, move || sig.get(), mutate);
    }

    /// Closure-based reactive layout slot binding that updates `LayoutStyle` and marks the Taffy node dirty.
    pub fn bind_layout_eval(
        &mut self,
        node_id: NodeId,
        eval: impl Fn() -> f32 + 'static,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let last_val: Rc<Cell<Option<f32>>> = Rc::new(Cell::new(None));
        let last_val_reapply = Rc::clone(&last_val);
        let reapplier: Rc<dyn Fn(&mut LayoutStyle)> = Rc::new(move |l: &mut LayoutStyle| {
            if let Some(v) = last_val_reapply.get() {
                mutate(l, v);
            }
        });
        install_layout_slot_reapplier(self, node_id, reapplier);
        let effect = Effect::new(move || {
            let v = eval();
            if !v.is_finite() {
                return;
            }
            last_val.set(Some(v));
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                let Some((candidate, prev_style, unchanged)) = inner.node(node_id).map(|node| {
                    let mut candidate = node.style.layout;
                    mutate(&mut candidate, v);
                    (
                        candidate,
                        Rc::clone(&node.style),
                        candidate == node.style.layout,
                    )
                }) else {
                    return;
                };
                inner.dom.sparse_mut().layout_slot_nodes.insert(node_id);
                if unchanged {
                    return;
                }
                let prev_style = Some(prev_style);
                let maybe_update = inner.node_mut(node_id).map(|node| {
                    Rc::make_mut(&mut node.style).layout = candidate;
                    (
                        node.style.paint.transition,
                        candidate,
                        node.style.text.font_size,
                        node.taffy_node,
                    )
                });
                if let Some((spec, raw_lay, raw_fs, taffy_opt)) = maybe_update {
                    let eff = crate::view_tree::transitions_layout::commit_node_layout_transition(
                        &mut inner,
                        node_id,
                        spec,
                        raw_lay,
                        raw_fs,
                        prev_style.as_deref(),
                    );
                    inner.dom.sync_last_target_style(node_id);
                    if let Some((eff_lay, eff_fs)) = eff {
                        crate::view_tree::transitions_layout::apply_effective_node_layout_to_taffy(
                            &mut inner, node_id, eff_lay, eff_fs,
                        );
                    } else if let Some(taffy_node) = taffy_opt {
                        crate::view_tree::semantics::set_effective_taffy_layout(
                            &mut inner, node_id, taffy_node, raw_lay,
                        );
                    }
                    inner.mark_node_structure_dirty(node_id);
                }
            }
        });
        self.attach_effect(node_id, effect);
    }
}
