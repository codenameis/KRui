//! Reactive paint-slot and layout-style CSS property bindings for [`WebDomTree`].

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_signals::{Effect, FastPathTransform, Signal};
use krui_style::{Dimension, Edges, LayoutStyle, PaintStyle};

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
        let eff = Effect::new(move || {
            let val = eval();
            if !tree.has_node(id) {
                return;
            }
            let mut ps = PaintStyle::default();
            apply(&mut ps, val);
            let mut guard = tree.inner.borrow_mut();
            let tr = ps.transform;
            let tf = format!(
                "translate({:.3}px, {:.3}px) rotate({:.3}deg) scale({:.4}, {:.4})",
                tr.translate_x, tr.translate_y, tr.rotate_deg, tr.scale_x, tr.scale_y
            );
            guard.backend.set_style_property(id, "transform", &tf);
            guard
                .backend
                .set_style_property(id, "opacity", &format!("{:.4}", ps.opacity));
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
        let eff = Effect::new(move || {
            let t = sig.get();
            if !tree.has_node(id) {
                return;
            }
            let css = format!(
                "translate({:.3}px, {:.3}px) rotate({:.3}deg) scale({:.4}, {:.4})",
                t.translate_x, t.translate_y, t.rotate_deg, t.scale_x, t.scale_y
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
        let eff = Effect::new(move || {
            let val = eval();
            if !tree.has_node(id) {
                return;
            }
            let mut ls = LayoutStyle::default();
            mutate(&mut ls, val);
            apply_layout_diff_to_css(&tree, id, &ls);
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
            if !tree.has_node(id) {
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

fn apply_layout_diff_to_css(tree: &WebDomTree, id: DomNodeId, ls: &LayoutStyle) {
    let mut guard = tree.inner.borrow_mut();
    let b = guard.backend.as_mut();
    if let Dimension::Px(w) = ls.width {
        b.set_style_property(id, "width", &format!("{w:.2}px"));
    }
    if let Dimension::Px(h) = ls.height {
        b.set_style_property(id, "height", &format!("{h:.2}px"));
    }
    for (prop, dim) in [
        ("top", ls.inset.top),
        ("right", ls.inset.right),
        ("bottom", ls.inset.bottom),
        ("left", ls.inset.left),
    ] {
        if let Dimension::Px(v) = dim {
            b.set_style_property(id, prop, &format!("{v:.2}px"));
        }
    }
    if ls.gap != 0.0 {
        b.set_style_property(id, "gap", &format!("{:.2}px", ls.gap));
    }
    if ls.margin != Edges::ZERO {
        let m = ls.margin;
        let css = format!(
            "{:.2}px {:.2}px {:.2}px {:.2}px",
            m.top, m.right, m.bottom, m.left
        );
        b.set_style_property(id, "margin", &css);
    }
    if ls.padding != Edges::ZERO {
        let p = ls.padding;
        let css = format!(
            "{:.2}px {:.2}px {:.2}px {:.2}px",
            p.top, p.right, p.bottom, p.left
        );
        b.set_style_property(id, "padding", &css);
    }
}

fn update_translate_axis(tree: &WebDomTree, id: DomNodeId, axis: usize, val: f32) {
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
    let mut guard = tree.inner.borrow_mut();
    let Some(meta) = guard.nodes.get_mut(&id) else {
        return;
    };
    if let Some(x) = sx {
        meta.paint_scale[0] = x;
    }
    if let Some(y) = sy {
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
