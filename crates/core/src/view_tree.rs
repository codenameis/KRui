//! Retained `ViewTree` core structure, node lifecycle, Stylo cascade, and dev-preview helpers.

mod backend_impl;
pub(crate) mod controls;
pub(crate) mod dom;
pub(crate) mod ime;
pub(crate) mod input;
pub(crate) mod paint_scene;
pub mod static_ir;
pub(crate) mod style_bridge;

pub(crate) use controls::{a11y, select_popup};
pub(crate) use controls::{form_submit, semantics};
pub(crate) use dom::{control_flow, directives, media_nodes, node, router_outlet};
pub(crate) use dom::{lifecycle::unmount_node_subtree, sparse_tables};
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub(crate) use dom::{preview_inspect, preview_remount};
pub(crate) use ime::{grapheme, ime_actions, text_selection_granularity};
pub(crate) use ime::{hangul_automaton, ime_host, text_edit};
pub(crate) use input::{
    events, focus_pointer, hit_test, key_routing, pointer_capture, pointer_events, pointer_types,
    scroll, spatial_focus, touch, touch_calib,
};
pub(crate) use input::{focus_transition, hit_test_geom};
pub(crate) use paint_scene::paint;
pub(crate) use paint_scene::{
    paint_box_layers, paint_canvas, paint_text, paint_text_decorations, stacking, sticky_pos,
    tooltip_paint,
};
pub(crate) use style_bridge::{
    clip_path_resolve, clip_shape, content_box, flip, keyframes_driver, layout_modes, pointer_vars,
    pseudo_sync, transitions, transitions_layout,
};
pub(crate) use style_bridge::{insets, sync};

pub use a11y::{A11yId, A11Y_ID_OFFSET};
pub use control_flow::BranchMountFn;
pub use directives::{DirectiveArgProbe, DirectiveContext, ElementHandle, FallbackDirectiveArg};
pub use form_submit::ButtonKind;
pub use grapheme::TextEditSnapshot;
pub use hangul_automaton::{Hangul2BulsikAutomaton, HangulStep};
pub use ime_host::{
    utf16_to_utf8_offset, utf16_to_utf8_range, utf8_to_utf16_offset, utf8_to_utf16_range,
    EditingState, EditorActionKind, ImeEvent, InputKind, TextInputHost,
};
pub use insets::ViewportInsets;
pub use key_routing::{
    caret_rect, key_name_for_keydown, prevent_default_key, route_key, route_key_with_repeat,
    FocusState, KeyAction, KeyInfo, KeydownOutcome, Mods, CARET_RIGHT_MARGIN,
};
pub use node::{
    ClickBinding, ClickTarget, FocusOrigin, HoveredCursorKind, ImeState, InputTarget, NodeId,
    ViewFragment,
};
pub use pointer_events::{
    prevent_default_wheel, GestureConfig, GesturePhase, LongPressEvent, LongPressHandler,
    LongPressTarget, PinchEvent, PinchHandler, PinchTarget, PointerButton, PointerEvent,
    PointerHandler, PointerTarget, SwipeDirection, SwipeEvent, SwipeHandler, SwipeTarget,
    WheelEvent, WheelHandler, WheelTarget,
};
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub use preview_inspect::InspectedNodeInfo;
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub use preview_remount::{normalize_preview_path_key, PreviewSavedNodes, SavedPreviewNode};
pub use router_outlet::{create_router, Router, RouterOutlet};
pub use spatial_focus::{next_spatial_focus, FocusableCandidate, SpatialNavDirection};
pub use touch::{TouchPhaseKind, TOUCH_SLOP_PX};
pub use touch_calib::{CalibrationPair, TouchCalibrationMatrix};

use krui_a11y::AccessibilityEngine;
use krui_layout::LayoutEngine;
use krui_signals::{FrameClock, Scope, Signal};
use krui_style::{
    ColorDepthBits, CompiledStyle, DisplayShape, ReducedMotionPreference, RootProfileAttrs,
    TierProfile,
};
use krui_text::TextEngine;
use node::{resolve_tag_semantic_role, sync_node_text_context, ElementNode};
use sparse_tables::{
    attach_compiled_node_to_parent, init_sparse_for_compiled_node, CompiledNodeSparseInit,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Shared interior state of a `ViewTree` so fine-grained signal `Effect`s can mutate
/// specific node paint/layout slots in constant time without tree diffing.
pub(crate) struct ViewTreeInner {
    pub(crate) dom: dom::dom_store::DomStore,
    pub(crate) layout_engine: LayoutEngine,
    pub(crate) text_engine: TextEngine,
    pub(crate) a11y_engine: AccessibilityEngine,
    pub(crate) interaction: input::interaction_state::InteractionState,
    pub(crate) style: style_bridge::style_state::StyleSyncState,
    pub(crate) dirty: paint_scene::dirty_tracker::DirtyTracker,
    #[cfg(any(feature = "preview", feature = "studio-host"))]
    pub(crate) preview_registry: Option<crate::registry::RegistryRef>,
}

impl ViewTreeInner {
    #[inline]
    pub(crate) fn node(&self, id: NodeId) -> Option<&ElementNode> {
        self.dom.node(id)
    }

    #[inline]
    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut ElementNode> {
        self.dom.node_mut(id)
    }
}

impl Drop for ViewTreeInner {
    fn drop(&mut self) {
        self.dom.drop_cleanup();
    }
}

/// Retained view tree constructed once at mount time and updated directly by fine-grained signals.
#[derive(Clone)]
pub struct ViewTree {
    pub(crate) inner: Rc<RefCell<ViewTreeInner>>,
}

impl Default for ViewTree {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewTree {
    /// Creates an empty `ViewTree`.
    pub fn new() -> Self {
        let budget = crate::scene::MemoryBudgetProfile::Auto.resolve();
        let mut style = style_bridge::style_state::StyleSyncState::new();
        style.set_lowering_cache_limit(budget.max_lowering_cache_entries);
        let mut dirty = paint_scene::dirty_tracker::DirtyTracker::default();
        dirty.set_memory_budget(budget);
        Self {
            inner: Rc::new(RefCell::new(ViewTreeInner {
                dom: dom::dom_store::DomStore::new_with_text_layout_cap(
                    budget.max_cached_text_layouts,
                ),
                layout_engine: LayoutEngine::new(),
                text_engine: TextEngine::with_cache_capacity(budget.text_glyph_cache_capacity),
                a11y_engine: AccessibilityEngine::new(),
                interaction: input::interaction_state::InteractionState::default(),
                style,
                dirty,
                #[cfg(any(feature = "preview", feature = "studio-host"))]
                preview_registry: None,
            })),
        }
    }

    /// Updates runtime text/style/cache memory bounds from an explicit [`crate::scene::MemoryBudgetProfile`].
    pub fn set_memory_budget_profile(&mut self, profile: crate::scene::MemoryBudgetProfile) {
        let budget = profile.resolve();
        let mut inner = self.inner.borrow_mut();
        inner
            .dom
            .set_max_cached_text_layouts(budget.max_cached_text_layouts);
        inner
            .text_engine
            .set_cache_capacity(budget.text_glyph_cache_capacity);
        inner
            .style
            .set_lowering_cache_limit(budget.max_lowering_cache_entries);
        inner.dirty.set_memory_budget(budget);
    }

    /// Returns the in-memory byte size of a single core `ElementNode` slot.
    pub const fn element_node_byte_size() -> usize {
        std::mem::size_of::<ElementNode>()
    }

    /// Returns the total number of live entries across all sparse secondary component tables.
    pub fn sparse_component_entry_count(&self) -> usize {
        self.inner.borrow().dom.sparse().total_entry_count()
    }

    /// Returns the first root `NodeId` of the tree, if any.
    pub fn first_root(&self) -> Option<NodeId> {
        self.inner.borrow().dom.roots().first().copied()
    }

    /// Mounts a compiled `ViewFragment` (such as the output of `krui!(...)`) into the tree.
    pub fn mount(&mut self, fragment: ViewFragment) -> Vec<NodeId> {
        let scope = self.inner.borrow().dom.root_scope();
        scope.run(|| fragment.mount(self, None))
    }

    /// Evaluates `build` and mounts the resulting `ViewFragment` inside the page's `root_scope`.
    pub fn mount_with(&mut self, build: impl FnOnce() -> ViewFragment) -> Vec<NodeId> {
        let scope = self.inner.borrow().dom.root_scope();
        let fragment = scope.run(build);
        scope.run(|| fragment.mount(self, None))
    }

    /// Safely clears all existing nodes, disposes the previous root `Scope`, and mounts `fragment`.
    pub fn replace_root(&mut self, fragment: ViewFragment) -> Vec<NodeId> {
        self.replace_root_with(|| fragment)
    }

    /// Safely clears all existing nodes, disposes the previous root `Scope`, and runs `build`.
    pub fn replace_root_with(&mut self, build: impl FnOnce() -> ViewFragment) -> Vec<NodeId> {
        let next_scope = Scope::new();
        let (old_scope, leftover_effects, leftover_scopes) =
            self.inner.borrow_mut().reset_for_replace_root(next_scope);
        old_scope.dispose();
        for eff in leftover_effects {
            eff.dispose();
        }
        for scope in leftover_scopes {
            scope.dispose();
        }
        let fragment = next_scope.run(build);
        next_scope.run(|| fragment.mount(self, None))
    }

    /// Replaces the current root view with `fragment` and triggers a page transition.
    pub fn transition_to(&mut self, clock: &mut FrameClock, fragment: ViewFragment) -> Vec<NodeId> {
        self.transition_to_with(clock, |_| fragment)
    }

    /// Replaces the current root view by running `build` inside a fresh page `root_scope`.
    pub fn transition_to_with(
        &mut self,
        clock: &mut FrameClock,
        build: impl FnOnce(&mut FrameClock) -> ViewFragment,
    ) -> Vec<NodeId> {
        let next_scope = Scope::new();
        let (old_scope, leftover_effects, leftover_scopes) =
            self.inner.borrow_mut().reset_for_replace_root(next_scope);
        old_scope.dispose();
        for eff in leftover_effects {
            eff.dispose();
        }
        for scope in leftover_scopes {
            scope.dispose();
        }
        let fragment = next_scope.run(|| build(clock));
        let roots = next_scope.run(|| fragment.mount(self, None));
        next_scope.run(|| {
            let slide_target = Signal::new(0.0_f32);
            let fade_target = Signal::new(1.0_f32);
            let slide_x = clock.spring_to(32.0_f32, slide_target, 260.0, 26.0);
            let fade_alpha = clock.spring_to(0.12_f32, fade_target, 220.0, 24.0);
            for &root_id in &roots {
                self.bind_paint_translate_x(root_id, slide_x);
                self.bind_paint_opacity(root_id, fade_alpha);
            }
        });
        roots
    }

    /// Returns the number of alive element nodes in the view tree (excluding `<if>`/`<for>` anchors).
    pub fn node_count(&self) -> usize {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .filter(|n| n.alive() && !n.is_anchor())
            .count()
    }

    /// Returns the total number of alive retained node slots (including `<if>`/`<for>` anchors).
    pub fn retained_node_count(&self) -> usize {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .filter(|n| n.alive())
            .count()
    }

    /// Returns the allocated slot capacity of the internal retained DOM arena.
    pub fn retained_node_arena_capacity(&self) -> usize {
        self.inner.borrow().dom.node_arena_capacity()
    }

    /// Returns the total number of live Taffy layout nodes in the internal `LayoutEngine`.
    pub fn taffy_node_count(&self) -> usize {
        self.inner.borrow().layout_engine.total_node_count()
    }

    /// Returns the total number of Taffy layout passes performed on this tree.
    pub fn relayout_passes(&self) -> u64 {
        self.inner.borrow().layout_engine.relayout_passes()
    }

    /// Returns the number of shaped text layouts currently cached in the `TextEngine`.
    pub fn cached_text_layout_count(&self) -> usize {
        self.inner.borrow().text_engine.cached_layout_count()
    }

    /// Returns the number of retained nodes currently holding a cached [`ShapedTextLayout`].
    pub fn node_cached_text_layout_count(&self) -> usize {
        self.inner.borrow().dom.node_cached_text_layout_count()
    }

    /// Called by compiled `krui!` code to allocate a node with pre-resolved `CompiledStyle`.
    #[expect(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "Codegen entry point unpacks static compiled node role flags without extra struct allocation"
    )]
    pub fn create_compiled_node(
        &mut self,
        parent: Option<NodeId>,
        tag: &'static str,
        element_id: Option<String>,
        aria_label: Option<String>,
        style: CompiledStyle,
        is_button: bool,
        is_input: bool,
        is_canvas: bool,
        is_secret: bool,
    ) -> NodeId {
        let role = resolve_tag_semantic_role(tag, is_button, is_input, is_canvas, is_secret);
        let is_scroll = style.layout.is_scroll_container();
        let mut inner = self.inner.borrow_mut();
        let taffy_node = inner.layout_engine.create_node(&style.layout);
        let style_rc = Rc::new(style);
        let node_id = inner.dom.alloc_node(|node_id| {
            ElementNode::new_element(
                node_id, parent, tag, element_id, role, is_secret, taffy_node, style_rc,
            )
        });
        if let Some(label) = aria_label {
            inner.dom.set_aria_label(node_id, label);
        }
        if role.is_focusable() {
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        init_sparse_for_compiled_node(
            &mut inner,
            node_id,
            CompiledNodeSparseInit {
                role,
                input_kind: is_secret.then_some(InputKind::Password),
                is_canvas,
                is_scroll,
            },
        );
        attach_compiled_node_to_parent(&mut inner, parent, node_id, taffy_node);
        semantics::sync_semantic_visibility(&mut inner, node_id);
        sync_node_text_context(&mut inner, node_id);
        inner.sync_node_stacking_counters(node_id);
        inner.dirty.push_unseeded_transition_node(node_id);
        inner.mark_node_structure_dirty(node_id);
        node_id
    }

    /// Returns `true` if any visual state changed since the last `build_paint_scene`.
    pub fn is_paint_dirty(&self) -> bool {
        self.inner.borrow().is_paint_dirty()
    }

    /// Requests a single host redraw after `delay` (used by deferred GPU viewport resize convergence).
    pub fn schedule_deferred_redraw(&mut self, delay: std::time::Duration) {
        self.inner
            .borrow_mut()
            .dirty
            .schedule_deferred_redraw(delay);
    }

    /// Takes and clears any pending deferred redraw delay scheduled during the last frame.
    pub fn take_deferred_redraw_delay(&mut self) -> Option<std::time::Duration> {
        self.inner.borrow_mut().dirty.take_deferred_redraw_delay()
    }

    /// Sets whether the focused `<input>` caret is currently in the visible phase of its blink cycle.
    pub fn set_caret_visible(&mut self, visible: bool) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.interaction.set_caret_visible(visible) {
            if let Some(fid) = inner
                .a11y_engine
                .focused_id()
                .and_then(|aid| NodeId::try_from(aid).ok())
            {
                inner.mark_node_paint_only_dirty(fid);
                return true;
            } else if inner.a11y_engine.focused_id().is_some() {
                inner.mark_dirty();
                return true;
            }
        }
        false
    }

    /// Updates the display HiDPI scale factor (`1.0..=4.0`), marking text layouts dirty when changed.
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_scale_factor(scale_factor) {
            inner.dom.mark_all_alive_text_dirty();
            inner.mark_dirty();
        }
    }

    /// Looks up an alive node by its HTML `id="..."` attribute.
    pub fn find_by_id(&self, element_id: &str) -> Option<NodeId> {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .find(|n| n.alive() && !n.is_anchor() && n.element_id.as_deref() == Some(element_id))
            .map(|n| n.id)
    }

    /// Returns the text content of `node_id`, or `None` if `node_id` is stale.
    pub fn node_text(&self, node_id: NodeId) -> Option<String> {
        self.inner.borrow().node(node_id).map(|n| n.text.clone())
    }

    /// Returns the caret character index of `node_id`, or `None` if `node_id` is stale.
    pub fn node_cursor_char_idx(&self, node_id: NodeId) -> Option<usize> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        Some(
            inner
                .text_edit(node_id)
                .map(|e| e.cursor_char_idx)
                .unwrap_or(0),
        )
    }

    /// Updates CSS viewport dimensions, DPR, and media-query state on the Stylo engine.
    pub fn set_root_attribute(&mut self, name: &str, value: Option<&str>) {
        let mut inner = self.inner.borrow_mut();
        inner.style.set_root_attribute(name, value);
        inner.mark_dirty();
    }

    /// Synchronizes host tier, display silhouette, color depth, and reduced-motion attributes onto `:root`.
    pub fn apply_root_profile_attrs(&mut self, attrs: RootProfileAttrs) {
        let tier_val = match attrs.tier {
            TierProfile::FullGpu => "gpu",
            TierProfile::CpuKiosk => "cpu",
        };
        let shape_val = match attrs.shape {
            DisplayShape::Rectangular => "rect",
            DisplayShape::Round => "round",
        };
        let depth_val = match attrs.color_depth {
            ColorDepthBits::Bpp24OrMore => "24",
            ColorDepthBits::Bpp16Rgb565 => "16",
        };
        self.set_root_attribute("data-krui-tier", Some(tier_val));
        self.set_root_attribute("data-krui-shape", Some(shape_val));
        self.set_root_attribute("data-krui-color-depth", Some(depth_val));
        self.set_reduced_motion_preference(if attrs.reduced_motion {
            ReducedMotionPreference::Reduce
        } else {
            ReducedMotionPreference::NoPreference
        });
    }

    /// Programmatically sets accessibility/keyboard focus to `node_id` if it is alive, focusable, and enabled.
    pub fn set_focus_to_node(&mut self, node_id: NodeId) -> bool {
        let Some(focus_cbs) =
            focus_pointer::set_focus_to_node_inner(&mut self.inner.borrow_mut(), node_id)
        else {
            return false;
        };
        focus_cbs.invoke();
        true
    }
}
