//! Sparse secondary component tables (`TextEditData`, `ControlData`, `EventListeners`,
//! `ScrollData`, `CanvasData`, `AnchorData`) stored by `NodeId` on `ViewTreeInner` so plain
//! `<div>`/`<span>` elements carry zero unused editing, form, listener, scroll, or canvas bloat.

mod view_api;

pub(crate) use view_api::{
    attach_compiled_node_to_parent, init_sparse_for_compiled_node, CompiledNodeSparseInit,
    NodeEditBorrow,
};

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
use std::collections::{HashMap, HashSet, VecDeque};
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
    pub(crate) undo_stack: VecDeque<TextEditSnapshot>,
    pub(crate) redo_stack: VecDeque<TextEditSnapshot>,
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
    pub(crate) stop_click_propagation: bool,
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
pub(crate) type LayoutSlotReapplier = Rc<dyn Fn(&mut krui_style::LayoutStyle)>;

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
    pub(crate) layout_slot_reappliers: HashMap<NodeId, Vec<LayoutSlotReapplier>>,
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
        self.layout_slot_reappliers.remove(&id);
        self.paint_slot_reappliers.remove(&id);
        self.aria_labels.remove(&id);
        self.last_target_styles.remove(&id);
        self.active_transitions.remove(&id);
        self.active_layout_transitions.remove(&id);
        self.last_cascaded_animations.remove(&id);
        self.rich_spans.remove(&id);
        self.pseudo_pointer.remove(&id);
        self.pending_flip_origins.remove(&id);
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
        self.layout_slot_reappliers.clear();
        self.paint_slot_reappliers.clear();
        self.aria_labels.clear();
        self.rich_spans.clear();
        self.pseudo_pointer.clear();
        self.clear_transitions();
        self.last_cascaded_animations.clear();
        self.last_activated_link = None;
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
        shrink_map(&mut self.layout_slot_reappliers);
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
        self.behavior_entry_count()
            + self.effects.len()
            + self.layout_slot_nodes.len()
            + self.layout_slot_reappliers.len()
            + self.paint_slot_reappliers.len()
            + self.aria_labels.len()
            + self.last_target_styles.len()
            + self.active_transitions.len()
            + self.active_layout_transitions.len()
            + self.last_cascaded_animations.len()
            + self.rich_spans.len()
            + self.pseudo_pointer.len()
            + self.directive_scopes.len()
            + self.pending_flip_origins.len()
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
