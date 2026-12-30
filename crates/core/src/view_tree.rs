//! Retained `ViewTree` core structure, node lifecycle, and CSS cascade integration.

pub(crate) mod a11y;
mod cold_queue;
pub(crate) mod controls;
pub(crate) mod dom;
mod facade;
pub(crate) mod ime;
pub(crate) mod input;
pub(crate) mod mutations;
pub(crate) mod paint_scene;
pub(crate) mod style_bridge;

pub(crate) use controls::select_popup;
pub(crate) use controls::{focus_transition, form_submit, semantics};
pub(crate) use dom::node;
pub(crate) use ime::{grapheme, ime_actions, text_selection_granularity};
pub(crate) use ime::{ime_host, text_edit};
pub(crate) use input::hit_test_geom;
pub(crate) use input::{
    events, focus_pointer, hit_test, key_routing, pointer_capture, pointer_events, scroll, touch,
};
pub(crate) use mutations::{for_reconcile, media_nodes};
pub(crate) use paint_scene::paint;
pub(crate) use paint_scene::{
    paint_box_layers, paint_canvas, paint_text, paint_text_decorations, stacking, tooltip_paint,
};
pub(crate) use style_bridge::lifecycle::unmount_node_subtree;
pub(crate) use style_bridge::{
    clip_path_resolve, clip_shape, content_box, flip, keyframes_driver, layout_modes, pointer_vars,
    pseudo_sync, sticky_pos, transitions, transitions_layout,
};
pub(crate) use style_bridge::{insets, sync};

pub use cold_queue::{ColdPriority, ColdQueueStats};
pub use for_reconcile::BranchMountFn;
pub(crate) use form_submit::ButtonKind;
pub use grapheme::TextEditSnapshot;
pub use ime_actions::{CARET_RIGHT_MARGIN, caret_rect};
pub(crate) use ime_host::InputKind;
pub(crate) use key_routing::ImeFocusMode;
pub use key_routing::{key_name_for_keydown, route_key, route_key_with_repeat};
pub(crate) use node::{A11yId, ClickBinding, ClickTarget, InputTarget, NodeId};
pub use node::{
    ElementAttrs, ElementRoleFlags, FocusOrigin, HoveredCursorKind, ImeState, ViewFragment,
};
pub(crate) use pointer_events::{PointerEvent, PointerTarget};
pub use touch::TOUCH_SLOP_PX;

use krui_a11y::AccessibilityEngine;
use krui_css_engine::layout::LayoutEngine;
use krui_signals::Scope;
use krui_text::TextEngine;
use node::ElementNode;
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
    pub(crate) cold: cold_queue::ColdQueue,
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
        let budget = krui_scene::MemoryBudgetProfile::Auto.resolve();
        let mut style = style_bridge::style_state::StyleSyncState::new();
        style.set_lowering_cache_limit(budget.max_lowering_cache_entries);
        let mut dirty = paint_scene::dirty_tracker::DirtyTracker::default();
        dirty.set_memory_budget(budget);
        let mut text_engine = TextEngine::with_cache_capacity(budget.text_glyph_cache_capacity);
        text_engine.set_deferred_glyph_bitmaps(true);
        Self {
            inner: Rc::new(RefCell::new(ViewTreeInner {
                dom: dom::dom_store::DomStore::new_with_text_layout_cap(
                    budget.max_cached_text_layouts,
                ),
                layout_engine: LayoutEngine::new(),
                text_engine,
                a11y_engine: AccessibilityEngine::new(),
                interaction: input::interaction_state::InteractionState::default(),
                style,
                dirty,
                cold: cold_queue::ColdQueue::default(),
            })),
        }
    }

    /// Loads encoded SFNT font bytes (`TTF`/`OTF`/`TTC`) into the engine's font database
    /// and clears cached text layouts when at least one new face is added.
    pub fn load_font_bytes(&mut self, bytes: std::sync::Arc<[u8]>) -> usize {
        let mut inner = self.inner.borrow_mut();
        let added = inner.text_engine.load_font_bytes(bytes);
        if added > 0 {
            let roots = inner.dom.roots().to_vec();
            for root in roots {
                inner.dom.clear_subtree_cached_text_layouts(root);
            }
            inner.mark_dirty();
        }
        added
    }

    /// Updates runtime text/style/cache memory bounds from an explicit [`krui_scene::MemoryBudgetProfile`].
    pub fn set_memory_budget_profile(&mut self, profile: krui_scene::MemoryBudgetProfile) {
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
}
