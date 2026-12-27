//! Reactive paint-slot and layout-style CSS property bindings for [`WebDomTree`].

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_signals::{Effect, Signal};
use krui_style::{Dimension, FastPathTransform, LayoutStyle, PaintStyle};

impl WebDomTree {
    /// Reactively binds a `PaintStyle` slot directly to a [`Signal`].
    pub fn bind_paint<T: Copy + Default + 'static>(
        &mut self,
        id: DomNodeId,
        sig: Signal<T>,
        apply: fn(&mut PaintStyle, T),
    ) {
        self.bind_paint_eval(id, move || sig.get(), apply);
    }

    /// Evaluates `PaintStyle` mutations produced by fast-path style bindings onto CSS properties.
    pub fn bind_paint_eval<T: Copy + 'static>(
        &mut self,
        id: DomNodeId,
        eval: impl Fn() -> T + 'static,
        apply: fn(&mut PaintStyle, T),
    ) {
        let tree = self.clone();
        let wrote_mask = std::cell::Cell::new(0_u8);
        let last_opacity = std::cell::Cell::new(1.0_f32);
        let last_tf = std::cell::Cell::new(FastPathTransform::default());
        let base = PaintStyle::default();
        let eff = Effect::new(move || {
            let val = eval();
            if !tree.has_node(id) {
                return;
            }
            let mut ps = base;
            apply(&mut ps, val);
            let mut mask = wrote_mask.get();
            if finite_transform_differs(ps.transform, base.transform) {
                mask |= 1;
            }
            if ps.opacity.is_finite() && (ps.opacity - base.opacity).abs() > 1e-6 {
                mask |= 2;
            }
            wrote_mask.set(mask);
            let mut guard = tree.inner.borrow_mut();
            if (mask & 1) != 0 {
                let mut cur = last_tf.get();
                let tr = ps.transform;
                if tr.translate_x.is_finite() {
                    cur.translate_x = tr.translate_x;
                }
                if tr.translate_y.is_finite() {
                    cur.translate_y = tr.translate_y;
                }
                if tr.rotate_deg.is_finite() {
                    cur.rotate_deg = tr.rotate_deg;
                }
                if tr.scale_x.is_finite() {
                    cur.scale_x = tr.scale_x;
                }
                if tr.scale_y.is_finite() {
                    cur.scale_y = tr.scale_y;
                }
                last_tf.set(cur);
                let tf = format!(
                    "translate({:.3}px, {:.3}px) rotate({:.3}deg) scale({:.4}, {:.4})",
                    cur.translate_x, cur.translate_y, cur.rotate_deg, cur.scale_x, cur.scale_y
                );
                guard.backend.set_style_property(id, "transform", &tf);
            }
            if (mask & 2) != 0 {
                if ps.opacity.is_finite() {
                    last_opacity.set(ps.opacity.clamp(0.0, 1.0));
                }
                let op = last_opacity.get();
                guard
                    .backend
                    .set_style_property(id, "opacity", &format!("{op:.4}"));
            }
        });
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `translate` X coordinate without resetting Y.
    pub fn bind_paint_translate_x(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || update_translate_axis(&tree, id, 0, sig.get()));
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `translate` Y coordinate without resetting X/Z.
    pub fn bind_paint_translate_y(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || update_translate_axis(&tree, id, 1, sig.get()));
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `translate` Z coordinate without resetting X/Y.
    pub fn bind_paint_translate_z(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || update_translate_axis(&tree, id, 2, sig.get()));
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `scale` X axis without resetting Y.
    pub fn bind_paint_scale_x(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || update_scale_axes(&tree, id, Some(sig.get()), None));
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `scale` Y axis without resetting X.
    pub fn bind_paint_scale_y(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || update_scale_axes(&tree, id, None, Some(sig.get())));
        self.track_node_effect(id, eff);
    }

    /// Reactively binds uniform CSS `scale`.
    pub fn bind_paint_scale_uniform(&mut self, id: DomNodeId, sig: Signal<f32>) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let v = sig.get();
            update_scale_axes(&tree, id, Some(v), Some(v));
        });
        self.track_node_effect(id, eff);
    }

    /// Reactively binds CSS `rotate`.
    pub fn bind_paint_rotate_deg(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "rotate", |v| format!("{v:.3}deg"), move || sig.get());
    }

    /// Reactively binds CSS `opacity`.
    pub fn bind_paint_opacity(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "opacity", |v| format!("{v:.4}"), move || sig.get());
    }

    /// Reactively binds a composite [`FastPathTransform`] onto CSS `transform`.
    pub fn bind_paint_fast_transform(&mut self, id: DomNodeId, sig: Signal<FastPathTransform>) {
        let tree = self.clone();
        let last = std::cell::Cell::new(FastPathTransform::default());
        let has_valid = std::cell::Cell::new(false);
        let eff = Effect::new(move || {
            let t = sig.get();
            if !tree.has_node(id) {
                return;
            }
            let mut cur = last.get();
            let mut any = false;
            for (dst, src) in [
                (&mut cur.translate_x, t.translate_x),
                (&mut cur.translate_y, t.translate_y),
                (&mut cur.rotate_deg, t.rotate_deg),
                (&mut cur.scale_x, t.scale_x),
                (&mut cur.scale_y, t.scale_y),
            ] {
                if src.is_finite() {
                    *dst = src;
                    any = true;
                }
            }
            if any {
                has_valid.set(true);
            }
            if !has_valid.get() {
                return;
            }
            last.set(cur);
            let css = format!(
                "translate({:.3}px, {:.3}px) rotate({:.3}deg) scale({:.4}, {:.4})",
                cur.translate_x, cur.translate_y, cur.rotate_deg, cur.scale_x, cur.scale_y
            );
            let mut guard = tree.inner.borrow_mut();
            guard.backend.set_style_property(id, "transform", &css);
        });
        self.track_node_effect(id, eff);
    }

    /// Reactively applies scalar layout style mutations onto browser inline CSS properties.
    pub fn bind_layout_eval(
        &mut self,
        id: DomNodeId,
        eval: impl Fn() -> f32 + 'static,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        let tree = self.clone();
        let state = std::cell::Cell::new(LayoutEvalState::default());
        let eff = Effect::new(move || {
            let val = eval();
            if !tree.has_node(id) {
                return;
            }
            let mut ls = LayoutStyle::default();
            mutate(&mut ls, val);
            let next = apply_layout_diff_to_css(&tree, id, &ls, state.get());
            state.set(next);
        });
        self.track_node_effect(id, eff);
    }

    /// Reactively binds `width: {v}px`.
    pub fn bind_layout_width_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "width", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `height: {v}px`.
    pub fn bind_layout_height_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "height", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `top: {v}px`.
    pub fn bind_layout_top_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "top", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `left: {v}px`.
    pub fn bind_layout_left_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "left", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `right: {v}px`.
    pub fn bind_layout_right_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "right", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `bottom: {v}px`.
    pub fn bind_layout_bottom_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "bottom", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `margin: {v}px`.
    pub fn bind_layout_margin_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "margin", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `padding: {v}px`.
    pub fn bind_layout_padding_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "padding", |v| format!("{v:.2}px"), move || sig.get());
    }

    /// Reactively binds `gap: {v}px`.
    pub fn bind_layout_gap_px(&mut self, id: DomNodeId, sig: Signal<f32>) {
        self.bind_css_prop_f32(id, "gap", |v| format!("{v:.2}px"), move || sig.get());
    }

    fn bind_css_prop_f32(
        &mut self,
        id: DomNodeId,
        prop: &'static str,
        fmt: fn(f32) -> String,
        val_fn: impl Fn() -> f32 + 'static,
    ) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let v = val_fn();
            if !v.is_finite() || !tree.has_node(id) {
                return;
            }
            tree.inner
                .borrow_mut()
                .backend
                .set_style_property(id, prop, &fmt(v));
        });
        self.track_node_effect(id, eff);
    }
}

#[derive(Clone, Copy, Default)]
struct LayoutEvalState {
    mask: u16,
    gap: f32,
    margin: [f32; 4],
    padding: [f32; 4],
}

fn sync_dim_px_prop(
    b: &mut dyn crate::backend::DomBackend,
    id: DomNodeId,
    (prop, bit): (&str, u16),
    dim: Dimension,
    mask: &mut u16,
) {
    if let Dimension::Px(v) = dim {
        if v.is_finite() {
            *mask |= bit;
            b.set_style_property(id, prop, &format!("{v:.2}px"));
        }
    } else if let Dimension::Percent(p) = dim {
        if p.is_finite() {
            *mask |= bit;
            b.set_style_property(id, prop, &format!("{p:.2}%"));
        }
    } else if (*mask & bit) != 0 {
        *mask &= !bit;
        b.set_style_property(id, prop, "");
    }
}

fn finite_transform_differs(a: krui_style::Transform2D, b: krui_style::Transform2D) -> bool {
    (a.translate_x.is_finite() && a.translate_x != b.translate_x)
        || (a.translate_y.is_finite() && a.translate_y != b.translate_y)
        || (a.rotate_deg.is_finite() && a.rotate_deg != b.rotate_deg)
        || (a.scale_x.is_finite() && a.scale_x != b.scale_x)
        || (a.scale_y.is_finite() && a.scale_y != b.scale_y)
}

fn edges_differ_finite(a: krui_style::Edges, b: krui_style::Edges) -> bool {
    [
        (a.top, b.top),
        (a.right, b.right),
        (a.bottom, b.bottom),
        (a.left, b.left),
    ]
    .into_iter()
    .any(|(x, y)| x.is_finite() && x != y)
}

fn apply_layout_diff_to_css(
    tree: &WebDomTree,
    id: DomNodeId,
    ls: &LayoutStyle,
    mut st: LayoutEvalState,
) -> LayoutEvalState {
    let base = LayoutStyle::default();
    if ls.gap.is_finite() && ls.gap != base.gap {
        st.mask |= 1;
    }
    if edges_differ_finite(ls.margin, base.margin) {
        st.mask |= 2;
    }
    if edges_differ_finite(ls.padding, base.padding) {
        st.mask |= 4;
    }
    let mut guard = tree.inner.borrow_mut();
    let b = guard.backend.as_mut();
    for (spec, dim) in [
        (("width", 1_u16 << 3), ls.width),
        (("height", 1_u16 << 4), ls.height),
        (("top", 1_u16 << 5), ls.inset.top),
        (("right", 1_u16 << 6), ls.inset.right),
        (("bottom", 1_u16 << 7), ls.inset.bottom),
        (("left", 1_u16 << 8), ls.inset.left),
    ] {
        sync_dim_px_prop(b, id, spec, dim, &mut st.mask);
    }
    if (st.mask & 1) != 0 {
        if ls.gap.is_finite() {
            st.gap = ls.gap;
        }
        b.set_style_property(id, "gap", &format!("{:.2}px", st.gap));
    }
    if (st.mask & 2) != 0 {
        for (dst, v) in st.margin.iter_mut().zip([
            ls.margin.top,
            ls.margin.right,
            ls.margin.bottom,
            ls.margin.left,
        ]) {
            if v.is_finite() {
                *dst = v;
            }
        }
        let [t, r, bo, l] = st.margin;
        b.set_style_property(
            id,
            "margin",
            &format!("{t:.2}px {r:.2}px {bo:.2}px {l:.2}px"),
        );
    }
    if (st.mask & 4) != 0 {
        for (dst, v) in st.padding.iter_mut().zip([
            ls.padding.top,
            ls.padding.right,
            ls.padding.bottom,
            ls.padding.left,
        ]) {
            if v.is_finite() {
                *dst = v;
            }
        }
        let [t, r, bo, l] = st.padding;
        b.set_style_property(
            id,
            "padding",
            &format!("{t:.2}px {r:.2}px {bo:.2}px {l:.2}px"),
        );
    }
    st
}

fn update_translate_axis(tree: &WebDomTree, id: DomNodeId, axis: usize, val: f32) {
    if !val.is_finite() {
        return;
    }
    let mut guard = tree.inner.borrow_mut();
    let Some(meta) = guard.nodes.get_mut(&id) else {
        return;
    };
    meta.paint_translate[axis] = val;
    let [tx, ty, tz] = meta.paint_translate;
    let css = if tz.abs() > 1e-6 {
        format!("{tx:.2}px {ty:.2}px {tz:.2}px")
    } else {
        format!("{tx:.2}px {ty:.2}px")
    };
    guard.backend.set_style_property(id, "translate", &css);
}

fn update_scale_axes(tree: &WebDomTree, id: DomNodeId, sx: Option<f32>, sy: Option<f32>) {
    if sx.is_none_or(|v| !v.is_finite()) && sy.is_none_or(|v| !v.is_finite()) {
        return;
    }
    let mut guard = tree.inner.borrow_mut();
    let Some(meta) = guard.nodes.get_mut(&id) else {
        return;
    };
    if let Some(x) = sx.filter(|v| v.is_finite()) {
        meta.paint_scale[0] = x;
    }
    if let Some(y) = sy.filter(|v| v.is_finite()) {
        meta.paint_scale[1] = y;
    }
    let [cx, cy] = meta.paint_scale;
    guard
        .backend
        .set_style_property(id, "scale", &format!("{cx:.4} {cy:.4}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockDomBackend;
    use krui_signals::ReactiveSession;

    #[test]
    fn translate_x_and_y_bindings_compose_without_clobbering_each_other() {
        let session = ReactiveSession::new();
        session.enter(|| {
            let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
            let div = tree.with_backend_mut(|b| b.create_element("div"));
            tree.record_created_node(div, None, false, None);
            let sig_x = Signal::new(120.0_f32);
            let sig_y = Signal::new(45.0_f32);
            tree.bind_paint_translate_x(div, sig_x);
            tree.bind_paint_translate_y(div, sig_y);
            sig_x.set(240.0);
            sig_y.set(80.0);
            tree.with_backend_ref(|b| {
                let mock = b
                    .as_any()
                    .and_then(|a| a.downcast_ref::<MockDomBackend>())
                    .expect("mock backend");
                let prop = mock
                    .node(div)
                    .expect("node exists")
                    .style_props
                    .get("translate")
                    .cloned();
                assert_eq!(prop.as_deref(), Some("240.00px 80.00px"));
            });
        });
    }
}
