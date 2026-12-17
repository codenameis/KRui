//! Compile-time [`krui_ui_types::ViewTreeBackend`] implementation for [`WebDomTree`].

use crate::backend::DomNodeId;
use crate::static_ir;
use crate::tree::WebDomTree;
use krui_signals::{FastPathTransform, Signal};
use krui_style::{LayoutStyle, PaintStyle, StyledTextSpan};
use krui_ui_types::{
    for_reconcile::AnchorTarget, BackendBranchMountFn, CanvasDraw, ClickBinding, ClickTarget,
    InputTarget, PointerTarget, StaticDocumentDesc, StaticNodeDesc, SvgVectorTemplate,
    ViewTreeBackend, WheelTarget,
};
use std::path::PathBuf;
use std::sync::Arc;

macro_rules! forward_f32_signals {
    ($($method:ident),* $(,)?) => {
        $(
            #[inline]
            fn $method(&mut self, node_id: Self::NodeId, sig: Signal<f32>) {
                WebDomTree::$method(self, node_id, sig);
            }
        )*
    };
}

impl ViewTreeBackend for WebDomTree {
    type NodeId = DomNodeId;

    #[inline]
    fn begin_mount_batch(&mut self) {
        WebDomTree::begin_mount_batch(self);
    }

    #[inline]
    fn end_mount_batch(&mut self) {
        WebDomTree::end_mount_batch(self);
    }

    #[inline]
    fn register_embedded_font(&mut self, key: &str, bytes: Arc<[u8]>) {
        WebDomTree::register_embedded_font(self, key, bytes);
    }

    #[inline]
    fn mount_static_document(
        &mut self,
        parent: Option<Self::NodeId>,
        doc: &StaticDocumentDesc,
        is_top_mount: bool,
    ) -> Vec<Self::NodeId> {
        static_ir::mount_static_document(self, parent, doc, is_top_mount)
    }

    #[inline]
    fn mount_static_nodes(
        &mut self,
        parent: Option<Self::NodeId>,
        nodes: &[StaticNodeDesc],
    ) -> Vec<Self::NodeId> {
        static_ir::mount_static_nodes(self, parent, nodes)
    }

    #[inline]
    fn mount_static_image_bytes(&mut self, node_id: Self::NodeId, bytes: &'static [u8]) {
        static_ir::mount_static_image_bytes(self, node_id, bytes);
    }

    #[inline]
    fn mount_static_svg_compact(&mut self, node_id: Self::NodeId, compact_bytes: &'static [u8]) {
        static_ir::mount_static_svg_compact(self, node_id, compact_bytes);
    }

    #[inline]
    fn mount_static_svg_bytes(&mut self, node_id: Self::NodeId, svg_bytes: &'static [u8]) {
        static_ir::mount_static_svg_bytes(self, node_id, svg_bytes);
    }

    #[inline]
    fn mount_static_svg_asset(
        &mut self,
        node_id: Self::NodeId,
        _load_bytes: impl FnOnce() -> &'static [u8],
        rel_path: &'static str,
    ) {
        WebDomTree::set_node_svg_src(self, node_id, rel_path);
    }

    #[inline]
    fn mount_if(
        &mut self,
        parent: Option<Self::NodeId>,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId {
        WebDomTree::mount_if(self, parent, branch_fn, branches)
    }

    #[inline]
    fn attach_if_to_anchor(
        &mut self,
        parent: Option<Self::NodeId>,
        anchor: Self::NodeId,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId {
        WebDomTree::attach_if_to_anchor(self, parent, anchor, branch_fn, branches)
    }

    #[inline]
    fn mount_for<T, K>(
        &mut self,
        parent: Option<Self::NodeId>,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        WebDomTree::mount_for(self, parent, list_fn, key_fn, body_fn, empty_fn)
    }

    #[inline]
    fn attach_for_to_anchor<T, K>(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        WebDomTree::attach_for_to_anchor(
            self,
            target.parent,
            target.anchor,
            list_fn,
            key_fn,
            body_fn,
            empty_fn,
        )
    }

    #[inline]
    fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<Self::NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        (key_fn, eq_fn): (
            impl Fn(&T) -> K + 'static,
            impl Fn(&T, &T) -> bool + 'static,
        ),
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + std::hash::Hash + Clone + 'static,
    {
        WebDomTree::mount_for_sliced(self, parent, with_items, key_fn, eq_fn, body_fn, empty_fn)
    }

    #[inline]
    fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        (key_fn, eq_fn): (
            impl Fn(&T) -> K + 'static,
            impl Fn(&T, &T) -> bool + 'static,
        ),
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + std::hash::Hash + Clone + 'static,
    {
        WebDomTree::attach_for_sliced_to_anchor(
            self,
            target.parent,
            target.anchor,
            with_items,
            key_fn,
            eq_fn,
            body_fn,
            empty_fn,
        )
    }

    #[inline]
    fn set_static_text(&mut self, node_id: Self::NodeId, text: &str) {
        WebDomTree::set_static_text(self, node_id, text);
    }

    #[inline]
    fn bind_dynamic_text(&mut self, node_id: Self::NodeId, text_fn: impl Fn() -> String + 'static) {
        WebDomTree::bind_dynamic_text(self, node_id, text_fn);
    }

    #[inline]
    fn set_rich_spans(&mut self, node_id: Self::NodeId, spans: Vec<StyledTextSpan>) {
        WebDomTree::set_rich_spans(self, node_id, spans);
    }

    #[inline]
    fn bind_dynamic_rich_spans(
        &mut self,
        node_id: Self::NodeId,
        spans_fn: impl Fn() -> Vec<StyledTextSpan> + 'static,
    ) {
        WebDomTree::bind_dynamic_rich_spans(self, node_id, spans_fn);
    }

    #[inline]
    fn set_element_classes(&mut self, node_id: Self::NodeId, classes: &[&str]) {
        WebDomTree::set_element_classes(self, node_id, classes);
    }

    #[inline]
    fn bind_dynamic_class(
        &mut self,
        node_id: Self::NodeId,
        class_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_class(self, node_id, class_fn);
    }

    #[inline]
    fn set_node_attr(
        &mut self,
        node_id: Self::NodeId,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        WebDomTree::set_node_attr(self, node_id, name, value);
    }

    #[inline]
    fn bind_dynamic_attr(
        &mut self,
        node_id: Self::NodeId,
        name: impl Into<String>,
        val_fn: impl Fn() -> Option<String> + 'static,
    ) {
        WebDomTree::bind_dynamic_attr(self, node_id, name, val_fn);
    }

    #[inline]
    fn set_inline_style(&mut self, node_id: Self::NodeId, css: &str) {
        WebDomTree::set_inline_style(self, node_id, css);
    }

    #[inline]
    fn bind_dynamic_inline_style(
        &mut self,
        node_id: Self::NodeId,
        style_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_inline_style(self, node_id, style_fn);
    }

    #[inline]
    fn set_placeholder(&mut self, node_id: Self::NodeId, text: &str) {
        WebDomTree::set_placeholder(self, node_id, text);
    }

    #[inline]
    fn bind_dynamic_placeholder(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_placeholder(self, node_id, val_fn);
    }

    #[inline]
    fn set_aria_label(&mut self, node_id: Self::NodeId, label: &str) {
        WebDomTree::set_aria_label(self, node_id, label);
    }

    #[inline]
    fn bind_dynamic_aria_label(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_aria_label(self, node_id, val_fn);
    }

    #[inline]
    fn set_title(&mut self, node_id: Self::NodeId, title: &str) {
        WebDomTree::set_title(self, node_id, title);
    }

    #[inline]
    fn bind_dynamic_title(&mut self, node_id: Self::NodeId, val_fn: impl Fn() -> String + 'static) {
        WebDomTree::bind_dynamic_title(self, node_id, val_fn);
    }

    #[inline]
    fn set_link_href(&mut self, node_id: Self::NodeId, href: impl Into<String>) {
        WebDomTree::set_link_href(self, node_id, href);
    }

    #[inline]
    fn bind_dynamic_link_href(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_link_href(self, node_id, val_fn);
    }

    #[inline]
    fn set_disabled(&mut self, node_id: Self::NodeId, disabled: bool) {
        WebDomTree::set_disabled(self, node_id, disabled);
    }

    #[inline]
    fn bind_disabled(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static) {
        WebDomTree::bind_disabled(self, node_id, pred);
    }

    #[inline]
    fn set_required(&mut self, node_id: Self::NodeId, required: bool) {
        WebDomTree::set_required(self, node_id, required);
    }

    #[inline]
    fn bind_required(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static) {
        WebDomTree::bind_required(self, node_id, pred);
    }

    #[inline]
    fn set_checked(&mut self, node_id: Self::NodeId, checked: bool) {
        WebDomTree::set_checked(self, node_id, checked);
    }

    #[inline]
    fn bind_checked(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static) {
        WebDomTree::bind_checked(self, node_id, pred);
    }

    #[inline]
    fn bind_select_options(
        &mut self,
        node_id: Self::NodeId,
        opts_fn: impl Fn() -> Vec<(String, String, bool)> + 'static,
    ) {
        WebDomTree::bind_select_options(self, node_id, opts_fn);
    }

    #[inline]
    fn set_custom_tag(&mut self, node_id: Self::NodeId, custom_tag: impl Into<String>) {
        WebDomTree::set_custom_tag(self, node_id, custom_tag);
    }

    #[inline]
    fn bind_paint_eval<T: Copy + 'static>(
        &mut self,
        node_id: Self::NodeId,
        eval: impl Fn() -> T + 'static,
        apply: fn(&mut PaintStyle, T),
    ) {
        WebDomTree::bind_paint_eval(self, node_id, eval, apply);
    }

    forward_f32_signals!(
        bind_paint_translate_x,
        bind_paint_translate_y,
        bind_paint_translate_z,
        bind_paint_scale_x,
        bind_paint_scale_y,
        bind_paint_scale_uniform,
        bind_paint_rotate_deg,
        bind_paint_opacity,
        bind_layout_width_px,
        bind_layout_height_px,
        bind_layout_top_px,
        bind_layout_left_px,
        bind_layout_right_px,
        bind_layout_bottom_px,
        bind_layout_margin_px,
        bind_layout_padding_px,
        bind_layout_gap_px,
    );

    #[inline]
    fn bind_paint_fast_transform(&mut self, node_id: Self::NodeId, sig: Signal<FastPathTransform>) {
        WebDomTree::bind_paint_fast_transform(self, node_id, sig);
    }

    #[inline]
    fn bind_layout_eval(
        &mut self,
        node_id: Self::NodeId,
        eval: impl Fn() -> f32 + 'static,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        WebDomTree::bind_layout_eval(self, node_id, eval, mutate);
    }

    #[inline]
    fn set_node_svg_template(&mut self, node_id: Self::NodeId, template: SvgVectorTemplate) {
        WebDomTree::set_node_svg_template(self, node_id, template);
    }

    #[inline]
    fn set_node_svg_src(&mut self, node_id: Self::NodeId, src: &str) {
        WebDomTree::set_node_svg_src(self, node_id, src);
    }

    #[inline]
    fn set_node_svg_src_in_dir(&mut self, node_id: Self::NodeId, base_dir: PathBuf, src: &str) {
        WebDomTree::set_node_svg_src_in_dir(self, node_id, base_dir, src);
    }

    #[inline]
    fn bind_dynamic_svg_src(
        &mut self,
        node_id: Self::NodeId,
        src_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_svg_src(self, node_id, src_fn);
    }

    #[inline]
    fn bind_dynamic_svg_src_in_dir(
        &mut self,
        node_id: Self::NodeId,
        base_dir: PathBuf,
        src_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_svg_src_in_dir(self, node_id, base_dir, src_fn);
    }

    #[inline]
    fn bind_dynamic_image_src(
        &mut self,
        node_id: Self::NodeId,
        src_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_image_src(self, node_id, src_fn);
    }

    #[inline]
    fn bind_dynamic_image_src_in_dir(
        &mut self,
        node_id: Self::NodeId,
        base_dir: PathBuf,
        src_fn: impl Fn() -> String + 'static,
    ) {
        WebDomTree::bind_dynamic_image_src_in_dir(self, node_id, base_dir, src_fn);
    }

    #[inline]
    fn set_canvas_draw(&mut self, node_id: Self::NodeId, draw: impl Into<CanvasDraw>) {
        WebDomTree::set_canvas_draw(self, node_id, draw);
    }

    #[inline]
    fn bind_click(&mut self, node_id: Self::NodeId, binding: impl Into<ClickBinding>) {
        WebDomTree::bind_click(self, node_id, binding);
    }

    #[inline]
    fn set_on_click(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_click(self, node_id, handler);
    }

    #[inline]
    fn set_on_input(&mut self, node_id: Self::NodeId, handler: impl InputTarget) {
        WebDomTree::set_on_input(self, node_id, handler);
    }

    #[inline]
    fn set_on_change(&mut self, node_id: Self::NodeId, handler: impl InputTarget) {
        WebDomTree::set_on_change(self, node_id, handler);
    }

    #[inline]
    fn set_on_keydown(&mut self, node_id: Self::NodeId, handler: impl InputTarget) {
        WebDomTree::set_on_keydown(self, node_id, handler);
    }

    #[inline]
    fn set_on_checked_change(&mut self, node_id: Self::NodeId, handler: impl Fn(bool) + 'static) {
        WebDomTree::set_on_checked_change(self, node_id, handler);
    }

    #[inline]
    fn set_on_focus(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_focus(self, node_id, handler);
    }

    #[inline]
    fn set_on_blur(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_blur(self, node_id, handler);
    }

    #[inline]
    fn set_on_pointer_down(&mut self, node_id: Self::NodeId, handler: impl PointerTarget) {
        WebDomTree::set_on_pointer_down(self, node_id, handler);
    }

    #[inline]
    fn set_on_pointer_up(&mut self, node_id: Self::NodeId, handler: impl PointerTarget) {
        WebDomTree::set_on_pointer_up(self, node_id, handler);
    }

    #[inline]
    fn set_on_pointer_move(&mut self, node_id: Self::NodeId, handler: impl PointerTarget) {
        WebDomTree::set_on_pointer_move(self, node_id, handler);
    }

    #[inline]
    fn set_on_context_menu(&mut self, node_id: Self::NodeId, handler: impl PointerTarget) {
        WebDomTree::set_on_context_menu(self, node_id, handler);
    }

    #[inline]
    fn set_on_wheel(&mut self, node_id: Self::NodeId, handler: impl WheelTarget) {
        WebDomTree::set_on_wheel(self, node_id, handler);
    }

    #[inline]
    fn set_on_swipe(&mut self, node_id: Self::NodeId, handler: impl krui_ui_types::SwipeTarget) {
        WebDomTree::set_on_swipe(self, node_id, handler);
    }

    #[inline]
    fn set_on_pinch(&mut self, node_id: Self::NodeId, handler: impl krui_ui_types::PinchTarget) {
        WebDomTree::set_on_pinch(self, node_id, handler);
    }

    #[inline]
    fn set_on_long_press(
        &mut self,
        node_id: Self::NodeId,
        handler: impl krui_ui_types::LongPressTarget,
    ) {
        WebDomTree::set_on_long_press(self, node_id, handler);
    }

    #[inline]
    fn set_on_scroll(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_scroll(self, node_id, handler);
    }

    #[inline]
    fn set_on_submit(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_submit(self, node_id, handler);
    }

    #[inline]
    fn set_on_reset(&mut self, node_id: Self::NodeId, handler: impl ClickTarget) {
        WebDomTree::set_on_reset(self, node_id, handler);
    }

    #[inline]
    fn set_node_animate_flip(&mut self, node_id: Self::NodeId, enabled: bool) {
        WebDomTree::set_node_animate_flip(self, node_id, enabled);
    }
}
