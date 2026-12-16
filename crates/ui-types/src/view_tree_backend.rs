//! Zero-cost compile-time backend contract trait ([`ViewTreeBackend`]) enforced across
//! `krui-core::ViewTree` and `krui-web::WebDomTree`.
//!
//! All methods are statically dispatched (`Sized`, zero `dyn` overhead) so any signature drift
//! between native and web-dom backends fails compilation immediately.

use crate::canvas_2d::CanvasDraw;
use crate::events::{ClickBinding, ClickTarget, InputTarget, PointerTarget, WheelTarget};
use crate::media::SvgVectorTemplate;
use crate::static_ir::{StaticDocumentDesc, StaticNodeDesc};
use krui_signals::{FastPathTransform, Signal};
use krui_style::{LayoutStyle, PaintStyle, StyledTextSpan};
use std::hash::Hash;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Branch mounter closure type shared by `<if>` and `<for><empty>` across [`ViewTreeBackend`] impls.
pub type BackendBranchMountFn<B> = Rc<
    dyn Fn(&mut B, Option<<B as ViewTreeBackend>::NodeId>) -> Vec<<B as ViewTreeBackend>::NodeId>,
>;

/// Zero-cost compile-time contract satisfied by every KRui UI tree backend (`ViewTree`, `WebDomTree`).
///
/// Procedural macros (`krui!`, `include_krui!`) target this exact surface; implementing it on both
/// `krui_core::ViewTree` and `krui_web::WebDomTree` guarantees compile-time parity without dynamic
/// dispatch (`dyn`).
pub trait ViewTreeBackend: Sized {
    /// Lightweight generational or numeric node handle managed by this backend.
    type NodeId: Copy + Eq + Hash + 'static;

    /// Begins a mount batch so backends can coalesce layout/style invalidation.
    fn begin_mount_batch(&mut self);

    /// Ends a mount batch started by [`Self::begin_mount_batch`].
    fn end_mount_batch(&mut self);

    /// Registers embedded font bytes under `key` for `@font-face` resolution.
    fn register_embedded_font(&mut self, key: &str, bytes: Arc<[u8]>);

    /// Mounts a top-level compiled [`StaticDocumentDesc`] under `parent`.
    fn mount_static_document(
        &mut self,
        parent: Option<Self::NodeId>,
        doc: &StaticDocumentDesc,
        is_top_mount: bool,
    ) -> Vec<Self::NodeId>;

    /// Mounts a pre-order slice of [`StaticNodeDesc`] nodes under `parent`.
    fn mount_static_nodes(
        &mut self,
        parent: Option<Self::NodeId>,
        nodes: &[StaticNodeDesc],
    ) -> Vec<Self::NodeId>;

    /// Mounts compiled-in static image bytes onto `node_id`.
    fn mount_static_image_bytes(&mut self, node_id: Self::NodeId, bytes: &'static [u8]);

    /// Mounts a compiled-in compact `KSVG` vector icon blob onto `node_id`.
    fn mount_static_svg_compact(&mut self, node_id: Self::NodeId, compact_bytes: &'static [u8]);

    /// Mounts raw static `.svg` XML bytes onto `node_id`.
    fn mount_static_svg_bytes(&mut self, node_id: Self::NodeId, svg_bytes: &'static [u8]);

    /// Mounts a local `<svg src="..."/>` asset (embedding bytes on native, fetching `rel_path` on web).
    fn mount_static_svg_asset(
        &mut self,
        node_id: Self::NodeId,
        load_bytes: impl FnOnce() -> &'static [u8],
        rel_path: &'static str,
    );

    /// Mounts a standalone `<if>` control-flow anchor under `parent`.
    fn mount_if(
        &mut self,
        parent: Option<Self::NodeId>,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId;

    /// Attaches `<if>` conditional branches to an existing control-flow `anchor`.
    fn attach_if_to_anchor(
        &mut self,
        parent: Option<Self::NodeId>,
        anchor: Self::NodeId,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId;

    /// Mounts a standalone keyed `<for>` control-flow anchor under `parent`.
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
        K: Eq + Clone + 'static;

    /// Attaches keyed `<for>` reconciliation to an existing control-flow `anchor`.
    fn attach_for_to_anchor<T, K>(
        &mut self,
        parent: Option<Self::NodeId>,
        anchor: Self::NodeId,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static;

    /// Mounts keyed `<for>` reconciliation borrowing item slices without cloning unchanged rows.
    fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<Self::NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + std::hash::Hash + Clone + 'static;

    /// Attaches sliced keyed `<for>` reconciliation to an existing control-flow `anchor`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Backend trait passes explicit closures without intermediate allocation"
    )]
    fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        parent: Option<Self::NodeId>,
        anchor: Self::NodeId,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<Self::NodeId>, Signal<T>) -> Vec<Self::NodeId> + 'static,
        empty_fn: Option<BackendBranchMountFn<Self>>,
    ) -> Self::NodeId
    where
        T: Clone + 'static,
        K: Eq + std::hash::Hash + Clone + 'static;

    /// Sets static text or form control value on `node_id`.
    fn set_static_text(&mut self, node_id: Self::NodeId, text: &str);

    /// Reactively binds text or form control value on `node_id`.
    fn bind_dynamic_text(&mut self, node_id: Self::NodeId, text_fn: impl Fn() -> String + 'static);

    /// Replaces inline styled rich-text runs on `node_id`.
    fn set_rich_spans(&mut self, node_id: Self::NodeId, spans: Vec<StyledTextSpan>);

    /// Reactively binds inline styled rich-text runs on `node_id`.
    fn bind_dynamic_rich_spans(
        &mut self,
        node_id: Self::NodeId,
        spans_fn: impl Fn() -> Vec<StyledTextSpan> + 'static,
    );

    /// Sets static CSS classes on `node_id`.
    fn set_element_classes(&mut self, node_id: Self::NodeId, classes: &[&str]);

    /// Reactively updates CSS classes on `node_id`.
    fn bind_dynamic_class(
        &mut self,
        node_id: Self::NodeId,
        class_fn: impl Fn() -> String + 'static,
    );

    /// Sets an HTML attribute on `node_id`.
    fn set_node_attr(
        &mut self,
        node_id: Self::NodeId,
        name: impl Into<String>,
        value: impl Into<String>,
    );

    /// Reactively binds an optional HTML attribute on `node_id`.
    fn bind_dynamic_attr(
        &mut self,
        node_id: Self::NodeId,
        name: impl Into<String>,
        val_fn: impl Fn() -> Option<String> + 'static,
    );

    /// Sets static inline `style="..."` CSS declarations on `node_id`.
    fn set_inline_style(&mut self, node_id: Self::NodeId, css: &str);

    /// Reactively updates inline `style="..."` CSS declarations on `node_id`.
    fn bind_dynamic_inline_style(
        &mut self,
        node_id: Self::NodeId,
        style_fn: impl Fn() -> String + 'static,
    );

    /// Sets static placeholder text on `node_id`.
    fn set_placeholder(&mut self, node_id: Self::NodeId, text: &str);

    /// Reactively binds placeholder text on `node_id`.
    fn bind_dynamic_placeholder(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    );

    /// Sets static `aria-label` text on `node_id`.
    fn set_aria_label(&mut self, node_id: Self::NodeId, label: &str);

    /// Reactively binds `aria-label` text on `node_id`.
    fn bind_dynamic_aria_label(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    );

    /// Sets static `title` tooltip text on `node_id`.
    fn set_title(&mut self, node_id: Self::NodeId, title: &str);

    /// Reactively binds `title` tooltip text on `node_id`.
    fn bind_dynamic_title(&mut self, node_id: Self::NodeId, val_fn: impl Fn() -> String + 'static);

    /// Sets static `<a href="...">` destination on `node_id`.
    fn set_link_href(&mut self, node_id: Self::NodeId, href: impl Into<String>);

    /// Reactively binds `<a href="...">` destination on `node_id`.
    fn bind_dynamic_link_href(
        &mut self,
        node_id: Self::NodeId,
        val_fn: impl Fn() -> String + 'static,
    );

    /// Sets static `disabled` state on `node_id`.
    fn set_disabled(&mut self, node_id: Self::NodeId, disabled: bool);

    /// Reactively binds `disabled` state on `node_id`.
    fn bind_disabled(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static);

    /// Sets static `required` state on `node_id`.
    fn set_required(&mut self, node_id: Self::NodeId, required: bool);

    /// Reactively binds `required` state on `node_id`.
    fn bind_required(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static);

    /// Sets static `checked` state on `node_id`.
    fn set_checked(&mut self, node_id: Self::NodeId, checked: bool);

    /// Reactively binds `checked` state on `node_id`.
    fn bind_checked(&mut self, node_id: Self::NodeId, pred: impl Fn() -> bool + 'static);

    /// Reactively binds `<option>` entries inside `<select>` `node_id`.
    fn bind_select_options(
        &mut self,
        node_id: Self::NodeId,
        opts_fn: impl Fn() -> Vec<(String, String, bool)> + 'static,
    );

    /// Records a custom non-standard HTML tag name on `node_id`.
    fn set_custom_tag(&mut self, node_id: Self::NodeId, custom_tag: impl Into<String>);

    /// Reactively evaluates a Tier-1 paint slot update on `node_id`.
    fn bind_paint_eval<T: Copy + 'static>(
        &mut self,
        node_id: Self::NodeId,
        eval: impl Fn() -> T + 'static,
        apply: fn(&mut PaintStyle, T),
    );

    /// Reactively binds `transform: translateX(...)` on `node_id`.
    fn bind_paint_translate_x(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `transform: translateY(...)` on `node_id`.
    fn bind_paint_translate_y(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `transform: translate3d(..., z)` depth axis on `node_id`.
    fn bind_paint_translate_z(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `transform: scaleX(...)` on `node_id`.
    fn bind_paint_scale_x(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `transform: scaleY(...)` on `node_id`.
    fn bind_paint_scale_y(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds uniform `transform: scale(...)` on `node_id`.
    fn bind_paint_scale_uniform(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `transform: rotate(...)` on `node_id`.
    fn bind_paint_rotate_deg(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `opacity` on `node_id`.
    fn bind_paint_opacity(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds a composite [`FastPathTransform`] on `node_id`.
    fn bind_paint_fast_transform(&mut self, node_id: Self::NodeId, sig: Signal<FastPathTransform>);

    /// Reactively evaluates a Tier-2 layout slot update on `node_id`.
    fn bind_layout_eval(
        &mut self,
        node_id: Self::NodeId,
        eval: impl Fn() -> f32 + 'static,
        mutate: fn(&mut LayoutStyle, f32),
    );

    /// Reactively binds `width` in logical px on `node_id`.
    fn bind_layout_width_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `height` in logical px on `node_id`.
    fn bind_layout_height_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `top` in logical px on `node_id`.
    fn bind_layout_top_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `left` in logical px on `node_id`.
    fn bind_layout_left_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `right` in logical px on `node_id`.
    fn bind_layout_right_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `bottom` in logical px on `node_id`.
    fn bind_layout_bottom_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `margin` in logical px on `node_id`.
    fn bind_layout_margin_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `padding` in logical px on `node_id`.
    fn bind_layout_padding_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Reactively binds `gap` in logical px on `node_id`.
    fn bind_layout_gap_px(&mut self, node_id: Self::NodeId, sig: Signal<f32>);

    /// Attaches a compiled [`SvgVectorTemplate`] to `node_id`.
    fn set_node_svg_template(&mut self, node_id: Self::NodeId, template: SvgVectorTemplate);

    /// Sets a static `<svg src="...">` path or URI on `node_id`.
    fn set_node_svg_src(&mut self, node_id: Self::NodeId, src: &str);

    /// Sets a static `<svg src="...">` path resolved relative to `base_dir` on `node_id`.
    fn set_node_svg_src_in_dir(&mut self, node_id: Self::NodeId, base_dir: PathBuf, src: &str);

    /// Reactively binds `<svg src={expr}>` on `node_id`.
    fn bind_dynamic_svg_src(
        &mut self,
        node_id: Self::NodeId,
        src_fn: impl Fn() -> String + 'static,
    );

    /// Reactively binds `<svg src={expr}>` resolved relative to `base_dir` on `node_id`.
    fn bind_dynamic_svg_src_in_dir(
        &mut self,
        node_id: Self::NodeId,
        base_dir: PathBuf,
        src_fn: impl Fn() -> String + 'static,
    );

    /// Reactively binds `<img src={expr}>` on `node_id`.
    fn bind_dynamic_image_src(
        &mut self,
        node_id: Self::NodeId,
        src_fn: impl Fn() -> String + 'static,
    );

    /// Reactively binds `<img src={expr}>` resolved relative to `base_dir` on `node_id`.
    fn bind_dynamic_image_src_in_dir(
        &mut self,
        node_id: Self::NodeId,
        base_dir: PathBuf,
        src_fn: impl Fn() -> String + 'static,
    );

    /// Binds a 2D [`CanvasDraw`] closure to `<canvas>` `node_id`.
    fn set_canvas_draw(&mut self, node_id: Self::NodeId, draw: impl Into<CanvasDraw>);

    /// Binds a [`ClickBinding`] (callback + optional `can_execute` guard) on `node_id`.
    fn bind_click(&mut self, node_id: Self::NodeId, binding: impl Into<ClickBinding>);

    /// Sets a `click` event handler on `node_id`.
    fn set_on_click(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Sets an `input` event handler on `node_id`.
    fn set_on_input(&mut self, node_id: Self::NodeId, handler: impl InputTarget);

    /// Sets a `change` event handler on `node_id`.
    fn set_on_change(&mut self, node_id: Self::NodeId, handler: impl InputTarget);

    /// Sets a `keydown` event handler on `node_id`.
    fn set_on_keydown(&mut self, node_id: Self::NodeId, handler: impl InputTarget);

    /// Sets a checkbox/radio `checked` change callback on `node_id`.
    fn set_on_checked_change(&mut self, node_id: Self::NodeId, handler: impl Fn(bool) + 'static);

    /// Sets a `focus` event handler on `node_id`.
    fn set_on_focus(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Sets a `blur` event handler on `node_id`.
    fn set_on_blur(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Sets a `pointerdown` event handler on `node_id`.
    fn set_on_pointer_down(&mut self, node_id: Self::NodeId, handler: impl PointerTarget);

    /// Sets a `pointerup` event handler on `node_id`.
    fn set_on_pointer_up(&mut self, node_id: Self::NodeId, handler: impl PointerTarget);

    /// Sets a `pointermove` event handler on `node_id`.
    fn set_on_pointer_move(&mut self, node_id: Self::NodeId, handler: impl PointerTarget);

    /// Sets a `contextmenu` event handler on `node_id`.
    fn set_on_context_menu(&mut self, node_id: Self::NodeId, handler: impl PointerTarget);

    /// Sets a `wheel` event handler on `node_id`.
    fn set_on_wheel(&mut self, node_id: Self::NodeId, handler: impl WheelTarget);

    /// Sets a `swipe` gesture handler (`onswipe`) on `node_id`.
    fn set_on_swipe(&mut self, node_id: Self::NodeId, handler: impl crate::events::SwipeTarget);

    /// Sets a `pinch` gesture handler (`onpinch`) on `node_id`.
    fn set_on_pinch(&mut self, node_id: Self::NodeId, handler: impl crate::events::PinchTarget);

    /// Sets a `longpress` gesture handler (`onlongpress`) on `node_id`.
    fn set_on_long_press(
        &mut self,
        node_id: Self::NodeId,
        handler: impl crate::events::LongPressTarget,
    );

    /// Sets a `scroll` event handler on `node_id`.
    fn set_on_scroll(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Sets a `<form>` `submit` event handler on `node_id`.
    fn set_on_submit(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Sets a `<form>` `reset` event handler on `node_id`.
    fn set_on_reset(&mut self, node_id: Self::NodeId, handler: impl ClickTarget);

    /// Marks whether `node_id` participates in keyed `<for>` FLIP reorder transitions.
    fn set_node_animate_flip(&mut self, node_id: Self::NodeId, enabled: bool);

    /// Records a stable structural preview path key for state-preserving hot reload.
    #[cfg(feature = "preview")]
    fn set_node_preview_path_key(&mut self, _node_id: Self::NodeId, _path_key: impl Into<String>) {}

    /// Registers the root reactive scope registry for live preview hot reload.
    #[cfg(feature = "preview")]
    fn set_preview_registry(&mut self, _registry: crate::registry::RegistryRef) {}
}

/// Zero-cost compile-time assertion helper verifying that `B` implements [`ViewTreeBackend`].
#[inline(always)]
pub const fn assert_view_tree_backend<B: ViewTreeBackend>() {}
