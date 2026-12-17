//! Sparse secondary component tables (`TextEditData`, `ControlData`, `EventListeners`,
//! `ScrollData`, `CanvasData`, `AnchorData`) stored by `NodeId` on `ViewTreeInner` so plain
//! `<div>`/`<span>` elements carry zero unused editing, form, listener, scroll, or canvas bloat.

use crate::scene::{CanvasCommand, CanvasDraw, CanvasRedrawMode};
use crate::view_tree::form_submit::ButtonKind;
use crate::view_tree::grapheme::TextEditSnapshot;
use crate::view_tree::media_nodes::MediaData;
use crate::view_tree::node::{ElementNode, ImeState};
use crate::view_tree::transitions::ActivePaintTransition;
use crate::view_tree::{InputKind, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::{Effect, Scope};
use krui_style::CompiledStyle;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Compact 4-byte boolean flag bitset stored on every [`ElementNode`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeFlags(u32);

impl NodeFlags {
    pub(crate) const ALIVE: u32 = 1 << 0;
    pub(crate) const IS_ANCHOR: u32 = 1 << 1;
    pub(crate) const IS_SECRET: u32 = 1 << 2;
    pub(crate) const IS_DISABLED: u32 = 1 << 3;
    pub(crate) const IS_CHECKED: u32 = 1 << 4;
    pub(crate) const IS_INVALID: u32 = 1 << 5;
    pub(crate) const TEXT_DIRTY: u32 = 1 << 6;
    pub(crate) const HAS_DYNAMIC_TEXT_BINDING: u32 = 1 << 7;
    pub(crate) const IS_SYNTHETIC_TEXT_RUN: u32 = 1 << 8;
    pub(crate) const VISIBILITY_HIDDEN: u32 = 1 << 9;
    pub(crate) const POINTER_EVENTS_NONE: u32 = 1 << 10;
    pub(crate) const IS_PROGRESS: u32 = 1 << 11;
    pub(crate) const HAS_FIXED_OR_TOP_LAYER_DESCENDANT: u32 = 1 << 12;
    pub(crate) const HAS_UNBOUNDED_VISUAL: u32 = 1 << 13;
    pub(crate) const SUBTREE_PAINT_DIRTY: u32 = 1 << 14;
    pub(crate) const COUNTED_NEG_Z: u32 = 1 << 15;
    pub(crate) const COUNTED_DIALOG: u32 = 1 << 16;
    pub(crate) const IS_DIALOG: u32 = 1 << 17;
    pub(crate) const ANIMATE_FLIP: u32 = 1 << 18;
    pub(crate) const STYLE_INITIALIZED: u32 = 1 << 19;
    pub(crate) const IS_QUARANTINED: u32 = 1 << 20;
    pub(crate) const TEXT_CACHE_RECENT: u32 = 1 << 21;

    #[inline]
    pub(crate) const fn contains(self, mask: u32) -> bool {
        (self.0 & mask) != 0
    }

    #[inline]
    pub(crate) fn set(&mut self, mask: u32, enabled: bool) {
        if enabled {
            self.0 |= mask;
        } else {
            self.0 &= !mask;
        }
    }
}

/// Sparse text editing, selection, IME composition, undo/redo, and inner scroll state
/// allocated only for `<input>`, `<textarea>`, and actively selected text nodes.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextEditData {
    pub(crate) placeholder: String,
    pub(crate) committed_value_on_focus: String,
    pub(crate) cursor_char_idx: usize,
    pub(crate) selection_anchor_char_idx: Option<usize>,
    pub(crate) preferred_x: Option<f32>,
    pub(crate) needs_caret_scroll: bool,
    pub(crate) ime_state: ImeState,
    pub(crate) undo_stack: Vec<TextEditSnapshot>,
    pub(crate) redo_stack: Vec<TextEditSnapshot>,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
}

/// Sparse form control metadata (`<select>` options, radio groups, range bounds, validation flags).
#[derive(Clone)]
pub(crate) struct ControlData {
    pub(crate) input_kind: InputKind,
    pub(crate) title: Option<String>,
    pub(crate) label_for: Option<String>,
    pub(crate) control_name: Option<String>,
    pub(crate) range_bounds: (f32, f32, f32),
    pub(crate) is_required: bool,
    pub(crate) button_kind: ButtonKind,
    pub(crate) select_options: Vec<(String, String, bool)>,
    pub(crate) selected_option_idx: Option<usize>,
    pub(crate) initial_text: Option<String>,
    pub(crate) initial_checked: Option<bool>,
    pub(crate) on_checked_change: Option<Rc<dyn Fn(bool)>>,
    pub(crate) on_submit: Option<Rc<dyn Fn()>>,
    pub(crate) on_reset: Option<Rc<dyn Fn()>>,
}

impl Default for ControlData {
    fn default() -> Self {
        Self {
            input_kind: InputKind::Text,
            title: None,
            label_for: None,
            control_name: None,
            range_bounds: (0.0, 100.0, 1.0),
            is_required: false,
            button_kind: ButtonKind::Auto,
            select_options: Vec::new(),
            selected_option_idx: None,
            initial_text: None,
            initial_checked: None,
            on_checked_change: None,
            on_submit: None,
            on_reset: None,
        }
    }
}

/// Sparse DOM event listener table allocated only for nodes with attached callbacks.
#[derive(Clone, Default)]
pub(crate) struct EventListeners {
    pub(crate) on_click: Option<Rc<dyn Fn()>>,
    pub(crate) on_focus: Option<Rc<dyn Fn()>>,
    pub(crate) on_blur: Option<Rc<dyn Fn()>>,
    pub(crate) on_pointer_down: Option<Rc<dyn Fn(crate::view_tree::PointerEvent)>>,
    pub(crate) on_pointer_up: Option<Rc<dyn Fn(crate::view_tree::PointerEvent)>>,
    pub(crate) on_pointer_move: Option<Rc<dyn Fn(crate::view_tree::PointerEvent)>>,
    pub(crate) on_context_menu: Option<Rc<dyn Fn(crate::view_tree::PointerEvent)>>,
    pub(crate) on_wheel: Option<Rc<dyn Fn(crate::view_tree::WheelEvent) -> bool>>,
    pub(crate) on_swipe: Option<Rc<dyn Fn(crate::view_tree::SwipeEvent) -> bool>>,
    pub(crate) on_pinch: Option<Rc<dyn Fn(crate::view_tree::PinchEvent) -> bool>>,
    pub(crate) on_long_press: Option<Rc<dyn Fn(crate::view_tree::LongPressEvent) -> bool>>,
    pub(crate) on_scroll: Option<Rc<dyn Fn()>>,
    pub(crate) on_input: Option<Rc<dyn Fn(String)>>,
    pub(crate) on_change: Option<Rc<dyn Fn(String)>>,
    pub(crate) on_keydown: Option<Rc<dyn Fn(String)>>,
}

impl EventListeners {
    #[inline]
    pub(crate) fn has_interactive_pointer_or_focus(&self) -> bool {
        self.on_click.is_some()
            || self.on_focus.is_some()
            || self.on_blur.is_some()
            || self.on_pointer_down.is_some()
            || self.on_pointer_up.is_some()
            || self.on_pointer_move.is_some()
            || self.on_context_menu.is_some()
            || self.on_wheel.is_some()
            || self.on_swipe.is_some()
            || self.on_pinch.is_some()
            || self.on_long_press.is_some()
    }
}

/// Sparse scroll offsets and cached content overflow bounds for `overflow: scroll` and `<ul>` containers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollData {
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) cached_max_scroll_x: f32,
    pub(crate) cached_max_scroll_y: f32,
}

/// Sparse `<canvas>` 2D command buffer.
pub(crate) struct CanvasData {
    pub(crate) canvas_callback: Option<CanvasDraw>,
    pub(crate) canvas_mode: CanvasRedrawMode,
    pub(crate) canvas_commands: Arc<[CanvasCommand]>,
    pub(crate) canvas_dirty: bool,
    pub(crate) canvas_watcher: Option<krui_signals::Effect>,
}

impl Default for CanvasData {
    fn default() -> Self {
        Self {
            canvas_callback: None,
            canvas_mode: CanvasRedrawMode::Reactive,
            canvas_commands: Arc::from([]),
            canvas_dirty: false,
            canvas_watcher: None,
        }
    }
}

/// Sparse `<if>` / `<for>` control-flow anchor state tracking spliced child nodes and owned item scopes.
#[derive(Default)]
pub(crate) struct AnchorData {
    pub(crate) mounted_nodes: Vec<NodeId>,
    pub(crate) owned_scopes: Vec<Scope>,
}

/// Secondary component storage indexed by generational [`NodeId`].
pub(crate) type PaintSlotReapplier = Rc<dyn Fn(&mut krui_style::PaintStyle)>;

/// Full originating `.krui` source span stored sparsely under `preview`/`studio-host`.
#[cfg(any(feature = "preview", feature = "studio-host"))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PreviewSourceSpan {
    pub(crate) file: Option<String>,
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) end_line: u32,
    pub(crate) end_column: u32,
}

/// Sparse structural path key and `.krui` source span kept off `ElementNode` so release node layout stays identical.
#[cfg(any(feature = "preview", feature = "studio-host"))]
#[derive(Clone, Debug, Default)]
pub(crate) struct PreviewNodeMeta {
    pub(crate) path_key: String,
    pub(crate) source_span: Option<Box<PreviewSourceSpan>>,
}

#[derive(Default)]
pub(crate) struct SparseComponents {
    pub(crate) text_edits: HashMap<NodeId, TextEditData>,
    pub(crate) controls: HashMap<NodeId, ControlData>,
    pub(crate) listeners: HashMap<NodeId, EventListeners>,
    pub(crate) scrolls: HashMap<NodeId, ScrollData>,
    pub(crate) canvases: HashMap<NodeId, CanvasData>,
    pub(crate) media: HashMap<NodeId, MediaData>,
    pub(crate) anchors: HashMap<NodeId, AnchorData>,
    pub(crate) effects: HashMap<NodeId, Vec<Effect>>,
    pub(crate) layout_slot_nodes: HashSet<NodeId>,
    pub(crate) paint_slot_reappliers: HashMap<NodeId, Vec<PaintSlotReapplier>>,
    pub(crate) aria_labels: HashMap<NodeId, String>,
    pub(crate) last_target_styles: HashMap<NodeId, Rc<CompiledStyle>>,
    pub(crate) active_transitions: HashMap<NodeId, ActivePaintTransition>,
    pub(crate) active_layout_transitions:
        HashMap<NodeId, crate::view_tree::transitions_layout::ActiveLayoutTransition>,
    pub(crate) last_cascaded_animations: HashMap<NodeId, krui_style::AnimationListRef>,
    pub(crate) rich_spans: HashMap<NodeId, Arc<[krui_style::StyledTextSpan]>>,
    pub(crate) pseudo_pointer:
        HashMap<NodeId, crate::view_tree::pointer_vars::PointerAndPseudoData>,
    pub(crate) directive_scopes: HashMap<NodeId, Vec<Scope>>,
    pub(crate) pending_flip_origins: HashMap<NodeId, (f32, f32)>,
    #[cfg(any(feature = "preview", feature = "studio-host"))]
    pub(crate) preview_meta: HashMap<NodeId, PreviewNodeMeta>,
    pub(crate) on_link_activate: Option<Rc<dyn Fn(String)>>,
    pub(crate) last_activated_link: Option<String>,
}

impl SparseComponents {
    /// Clears cached target styles and running transitions so state snaps immediately.
    pub(crate) fn clear_transitions(&mut self) {
        self.last_target_styles.clear();
        self.active_transitions.clear();
        self.active_layout_transitions.clear();
        self.pending_flip_origins.clear();
    }

    /// Removes every secondary component entry for `id`, returning its owned `Effect`s and `Scope`s.
    pub(crate) fn purge_node(&mut self, id: NodeId) -> (Vec<Effect>, Vec<Scope>) {
        self.text_edits.remove(&id);
        self.controls.remove(&id);
        self.listeners.remove(&id);
        self.scrolls.remove(&id);
        self.canvases.remove(&id);
        let (media_scope, svg_scope) = match self.media.remove(&id) {
            Some(mut m) => (m.load_scope.take(), m.svg_load_scope.take()),
            None => (None, None),
        };
        self.layout_slot_nodes.remove(&id);
        self.paint_slot_reappliers.remove(&id);
        self.aria_labels.remove(&id);
        self.last_target_styles.remove(&id);
        self.active_transitions.remove(&id);
        self.active_layout_transitions.remove(&id);
        self.last_cascaded_animations.remove(&id);
        self.rich_spans.remove(&id);
        self.pseudo_pointer.remove(&id);
        self.pending_flip_origins.remove(&id);
        #[cfg(any(feature = "preview", feature = "studio-host"))]
        self.preview_meta.remove(&id);
        let dir_scopes = self.directive_scopes.remove(&id).unwrap_or_default();
        let effects = self.effects.remove(&id).unwrap_or_default();
        let mut scopes = self
            .anchors
            .remove(&id)
            .map(|a| a.owned_scopes)
            .unwrap_or_default();
        scopes.extend(dir_scopes);
        if let Some(s) = media_scope {
            scopes.push(s);
        }
        if let Some(s) = svg_scope {
            scopes.push(s);
        }
        (effects, scopes)
    }

    /// Clears all sparse component tables during full-tree replacement, returning leftover `Effect`s and `Scope`s.
    pub(crate) fn clear_all_for_reset(&mut self) -> (Vec<Effect>, Vec<Scope>) {
        self.text_edits.clear();
        self.controls.clear();
        self.listeners.clear();
        self.scrolls.clear();
        self.canvases.clear();
        let mut media_scopes = Vec::new();
        for (_, mut m) in self.media.drain() {
            if let Some(s) = m.load_scope.take() {
                media_scopes.push(s);
            }
            if let Some(s) = m.svg_load_scope.take() {
                media_scopes.push(s);
            }
        }
        self.layout_slot_nodes.clear();
        self.paint_slot_reappliers.clear();
        self.aria_labels.clear();
        self.rich_spans.clear();
        self.pseudo_pointer.clear();
        self.clear_transitions();
        self.last_cascaded_animations.clear();
        self.last_activated_link = None;
        #[cfg(any(feature = "preview", feature = "studio-host"))]
        self.preview_meta.clear();
        let effects = self
            .effects
            .drain()
            .flat_map(|(_, effs)| effs.into_iter())
            .collect();
        let mut scopes: Vec<Scope> = self
            .anchors
            .drain()
            .flat_map(|(_, a)| a.owned_scopes.into_iter())
            .collect();
        let dir_scopes: Vec<Scope> = self
            .directive_scopes
            .drain()
            .flat_map(|(_, sc)| sc.into_iter())
            .collect();
        scopes.extend(dir_scopes);
        scopes.extend(media_scopes);
        (effects, scopes)
    }

    /// Shrinks over-provisioned sparse component hash tables after mass unmounts or resets.
    pub(crate) fn shrink_after_unmount(&mut self) {
        shrink_map(&mut self.text_edits);
        shrink_map(&mut self.controls);
        shrink_map(&mut self.listeners);
        shrink_map(&mut self.scrolls);
        shrink_map(&mut self.canvases);
        shrink_map(&mut self.media);
        shrink_map(&mut self.anchors);
        shrink_map(&mut self.effects);
        shrink_set(&mut self.layout_slot_nodes);
        shrink_map(&mut self.paint_slot_reappliers);
        shrink_map(&mut self.aria_labels);
        shrink_map(&mut self.last_target_styles);
        shrink_map(&mut self.active_transitions);
        shrink_map(&mut self.active_layout_transitions);
        shrink_map(&mut self.last_cascaded_animations);
        shrink_map(&mut self.rich_spans);
        shrink_map(&mut self.pseudo_pointer);
        shrink_map(&mut self.directive_scopes);
        shrink_map(&mut self.pending_flip_origins);
        #[cfg(any(feature = "preview", feature = "studio-host"))]
        shrink_map(&mut self.preview_meta);
    }

    /// Returns the number of live entries across secondary component tables.
    pub(crate) fn behavior_entry_count(&self) -> usize {
        self.text_edits.len()
            + self.controls.len()
            + self.listeners.len()
            + self.scrolls.len()
            + self.canvases.len()
            + self.media.len()
            + self.anchors.len()
    }

    /// Returns the total number of live entries across all sparse secondary component tables.
    pub(crate) fn total_entry_count(&self) -> usize {
        #[cfg(any(feature = "preview", feature = "studio-host"))]
        let preview_entries = self.preview_meta.len();
        #[cfg(not(any(feature = "preview", feature = "studio-host")))]
        let preview_entries = 0_usize;
        self.behavior_entry_count()
            + self.effects.len()
            + self.layout_slot_nodes.len()
            + self.paint_slot_reappliers.len()
            + self.aria_labels.len()
            + self.rich_spans.len()
            + self.pseudo_pointer.len()
            + self.directive_scopes.len()
            + self.pending_flip_origins.len()
            + preview_entries
    }
}

/// Split mutable borrow bundle combining an [`ElementNode`] with its [`TextEditData`] and input listener.
pub(crate) struct NodeEditBorrow<'a> {
    pub(crate) node: &'a mut ElementNode,
    pub(crate) edit: &'a mut TextEditData,
    pub(crate) on_input: Option<Rc<dyn Fn(String)>>,
}

impl ViewTreeInner {
    #[inline]
    pub(crate) fn text_edit(&self, id: NodeId) -> Option<&TextEditData> {
        self.dom.sparse().text_edits.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_text_edit(&mut self, id: NodeId) -> &mut TextEditData {
        self.dom.sparse_mut().text_edits.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn control(&self, id: NodeId) -> Option<&ControlData> {
        self.dom.sparse().controls.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_control(&mut self, id: NodeId) -> &mut ControlData {
        self.dom.sparse_mut().controls.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn ensure_pseudo_pointer(
        &mut self,
        id: NodeId,
    ) -> &mut crate::view_tree::pointer_vars::PointerAndPseudoData {
        self.dom.sparse_mut().pseudo_pointer.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn listeners(&self, id: NodeId) -> Option<&EventListeners> {
        self.dom.sparse().listeners.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_listeners(&mut self, id: NodeId) -> &mut EventListeners {
        self.dom.sparse_mut().listeners.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn scroll(&self, id: NodeId) -> Option<&ScrollData> {
        self.dom.sparse().scrolls.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_scroll(&mut self, id: NodeId) -> &mut ScrollData {
        self.dom.sparse_mut().scrolls.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn ensure_canvas(&mut self, id: NodeId) -> &mut CanvasData {
        self.dom.sparse_mut().canvases.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn anchor(&self, id: NodeId) -> Option<&AnchorData> {
        self.dom.sparse().anchors.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_anchor(&mut self, id: NodeId) -> &mut AnchorData {
        self.dom.sparse_mut().anchors.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn push_effect(&mut self, id: NodeId, effect: Effect) {
        if self.node(id).is_some() {
            self.dom
                .sparse_mut()
                .effects
                .entry(id)
                .or_default()
                .push(effect);
        } else {
            effect.dispose();
        }
    }

    #[inline]
    pub(crate) fn node_edit_mut(&mut self, id: NodeId) -> Option<NodeEditBorrow<'_>> {
        let (node_opt, sparse) = self.dom.node_and_sparse_mut(id);
        let node = node_opt?;
        let edit = sparse.text_edits.entry(id).or_default();
        let on_input = sparse.listeners.get(&id).and_then(|l| l.on_input.clone());
        Some(NodeEditBorrow {
            node,
            edit,
            on_input,
        })
    }
}

impl ViewTree {
    /// Returns the number of live entries across the 6 secondary behavior tables
    /// (`TextEditData`, `ControlData`, `EventListeners`, `ScrollData`, `CanvasData`, `AnchorData`).
    pub fn sparse_behavior_entry_count(&self) -> usize {
        self.inner.borrow().dom.sparse().behavior_entry_count()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CompiledNodeSparseInit {
    pub(crate) role: SemanticRole,
    pub(crate) input_kind: Option<InputKind>,
    pub(crate) is_canvas: bool,
    pub(crate) is_scroll: bool,
}

pub(crate) fn init_sparse_for_compiled_node(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    init: CompiledNodeSparseInit,
) {
    if init.role.is_text_editable() {
        let _ = inner.ensure_text_edit(node_id);
    }
    if let Some(kind) = init.input_kind {
        inner.ensure_control(node_id).input_kind = kind;
    }
    if init.is_canvas {
        inner.ensure_canvas(node_id).canvas_dirty = true;
    }
    if init.is_scroll {
        let _ = inner.ensure_scroll(node_id);
    }
}

pub(crate) fn attach_compiled_node_to_parent(
    inner: &mut ViewTreeInner,
    parent: Option<NodeId>,
    node_id: NodeId,
    taffy_node: krui_layout::LayoutNodeId,
) {
    if let Some(pid) = parent {
        if inner.node(pid).and_then(|p| p.taffy_node).is_some() {
            if let Some(pnode) = inner.node_mut(pid) {
                pnode.children.push(node_id);
            }
            crate::view_tree::layout_modes::sync_after_dom_attach(
                inner,
                Some(pid),
                node_id,
                taffy_node,
            );
            inner.style.auto_quarantine_mut().mark_needs_rescan();
        } else {
            inner
                .a11y_engine
                .unregister_focusable(crate::view_tree::A11yId::from(node_id).0);
            let idx = node_id.index as usize;
            crate::view_tree::paint_scene::retained_cache::dec_stacking_counters_before_unmount(
                inner, idx,
            );
            let (orphan_sn, orphan_ts) = inner.dom.release_orphan_slot(node_id);
            inner.style.dispose_stylo_subtrees(orphan_sn, orphan_ts);
            inner.layout_engine.remove_node(taffy_node);
        }
    } else {
        inner.dom.push_root(node_id);
        crate::view_tree::layout_modes::sync_after_dom_attach(inner, None, node_id, taffy_node);
        inner.style.auto_quarantine_mut().mark_needs_rescan();
    }
}

fn shrink_map<K: Eq + std::hash::Hash, V>(m: &mut HashMap<K, V>) {
    if m.capacity() > 256 && m.len() * 4 < m.capacity() {
        m.shrink_to((m.len() * 2).max(64));
    }
}

fn shrink_set<K: Eq + std::hash::Hash>(s: &mut HashSet<K>) {
    if s.capacity() > 256 && s.len() * 4 < s.capacity() {
        s.shrink_to((s.len() * 2).max(64));
    }
}
