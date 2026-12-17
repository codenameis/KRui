//! Core retained node types (`NodeId`, `ElementNode`, `ViewFragment`, `ClickBinding`).

pub(crate) use crate::view_tree::grapheme::{
    byte_to_char_idx, char_to_byte_idx, delete_active_selection_in_node, next_grapheme_char_idx,
    prev_grapheme_char_idx, snap_char_to_grapheme_boundary, sync_node_text_context,
};
use crate::view_tree::sparse_tables::NodeFlags;
use crate::view_tree::ViewTree;
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{CompiledStyle, TextStyle, UserSelect};
use krui_text::ShapedTextLayout;
pub use krui_ui_types::{ClickBinding, ClickTarget, InputTarget};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    static DEFAULT_COMPILED_STYLE: Rc<CompiledStyle> = Rc::new(CompiledStyle::default());
}

#[inline]
pub(crate) fn default_compiled_style() -> Rc<CompiledStyle> {
    DEFAULT_COMPILED_STYLE.with(Rc::clone)
}

pub(crate) fn compute_node_shaped_key(style: &TextStyle, scale_pct: u32, width_key: u32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    style.font_size.to_bits().hash(&mut h);
    style.font_weight.hash(&mut h);
    style.font_family.hash(&mut h);
    style.text_align.hash(&mut h);
    style.direction.hash(&mut h);
    style.text_box_trim.hash(&mut h);
    style.text_box_edge.hash(&mut h);
    style.italic.hash(&mut h);
    style.letter_spacing_px.to_bits().hash(&mut h);
    style.white_space.hash(&mut h);
    style.word_break.hash(&mut h);
    style.overflow_wrap.hash(&mut h);
    style.text_overflow_ellipsis.hash(&mut h);
    style.line_clamp.hash(&mut h);
    match style.line_height {
        krui_style::LineHeight::Normal => 0_u8.hash(&mut h),
        krui_style::LineHeight::Factor(f) => {
            1_u8.hash(&mut h);
            f.to_bits().hash(&mut h);
        }
        krui_style::LineHeight::Px(p) => {
            2_u8.hash(&mut h);
            p.to_bits().hash(&mut h);
        }
        krui_style::LineHeight::FontRelative {
            em_factor,
            px_offset,
        } => {
            3_u8.hash(&mut h);
            em_factor.to_bits().hash(&mut h);
            px_offset.to_bits().hash(&mut h);
        }
    }
    for v in style.variations.as_slice() {
        v.tag.hash(&mut h);
        v.value.to_bits().hash(&mut h);
    }
    scale_pct.hash(&mut h);
    width_key.hash(&mut h);
    h.finish()
}

/// Input Method Editor (IME) composition state attached to an `<input>` or `<textarea>` node.
///
/// When IME composition begins, `ViewTree` pins the node as `ime_target` until composition
/// finishes via `Commit`, `FinishComposing`, or `Disabled`. On blur during active `preedit`,
/// KRui auto-commits `preedit` and records `pending_blur_commit` so a subsequent late platform
/// `Commit` either deduplicates identical text or replaces the auto-inserted range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImeState {
    /// Whether the platform IME session is currently active for this input.
    pub enabled: bool,
    /// In-progress composition string (`Preedit`), owned by the platform IME.
    pub preedit: String,
    /// Optional byte-offset cursor/clause range `(start_byte, end_byte)` within `preedit`.
    pub preedit_cursor: Option<(usize, usize)>,
    /// Tracks `(start_char, end_char, text)` auto-committed on blur for late platform `Commit` deduplication.
    pub(crate) pending_blur_commit: Option<(usize, usize, String)>,
}

/// Generational identifier for a retained node inside `ViewTree`.
///
/// Accessing a `ViewTree` with a stale `NodeId` (whose slot was unmounted or replaced)
/// safely returns `None` or is ignored without panicking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

impl NodeId {
    /// Creates a new `NodeId` from `index` and `generation`.
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }
}

/// OS mouse cursor shape hint based on CSS `cursor` and hovered widget semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HoveredCursorKind {
    #[default]
    Default,
    None,
    Pointer,
    Text,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    NotAllowed,
    Wait,
    Progress,
    ZoomIn,
    ZoomOut,
    Help,
    Copy,
    Alias,
    Cell,
    AllScroll,
}

impl HoveredCursorKind {
    /// Maps an explicit CSS `CursorStyle` (`!= Auto`) to [`HoveredCursorKind`].
    #[must_use]
    pub const fn from_css_cursor(cursor: krui_style::CursorStyle) -> Option<Self> {
        use krui_style::CursorStyle as C;
        Some(match cursor {
            C::Auto => return None,
            C::Default => Self::Default,
            C::None => Self::None,
            C::Pointer => Self::Pointer,
            C::Text => Self::Text,
            C::Crosshair => Self::Crosshair,
            C::Move => Self::Move,
            C::Grab => Self::Grab,
            C::Grabbing => Self::Grabbing,
            C::EwResize => Self::EwResize,
            C::NsResize => Self::NsResize,
            C::NeswResize => Self::NeswResize,
            C::NwseResize => Self::NwseResize,
            C::ColResize => Self::ColResize,
            C::RowResize => Self::RowResize,
            C::NotAllowed => Self::NotAllowed,
            C::Wait => Self::Wait,
            C::Progress => Self::Progress,
            C::ZoomIn => Self::ZoomIn,
            C::ZoomOut => Self::ZoomOut,
            C::Help => Self::Help,
            C::Copy => Self::Copy,
            C::Alias => Self::Alias,
            C::Cell => Self::Cell,
            C::AllScroll => Self::AllScroll,
        })
    }
}

type OnceFragmentFn = Box<dyn FnOnce(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;
type RepeatableFragmentFn = std::rc::Rc<dyn Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;

enum FragmentMountInner {
    Once(OnceFragmentFn),
    Repeatable(RepeatableFragmentFn),
}

/// Composable view fragment returned by `krui! { ... }` and widget builders.
pub struct ViewFragment {
    mount_fn: FragmentMountInner,
}

impl ViewFragment {
    /// Creates a one-shot `ViewFragment` from an `FnOnce` mount closure.
    pub fn new(
        mount_fn: impl FnOnce(&mut ViewTree, Option<NodeId>) -> Vec<NodeId> + 'static,
    ) -> Self {
        Self {
            mount_fn: FragmentMountInner::Once(Box::new(mount_fn)),
        }
    }

    /// Creates a reusable Keep-Alive `ViewFragment` from an `Fn` mount closure (`RouterOutlet` remounts).
    pub fn repeatable(
        mount_fn: impl Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId> + 'static,
    ) -> Self {
        Self {
            mount_fn: FragmentMountInner::Repeatable(std::rc::Rc::new(mount_fn)),
        }
    }

    /// Returns `true` when this fragment can be remounted across Keep-Alive navigation without
    /// re-running setup code.
    #[must_use]
    pub fn is_repeatable(&self) -> bool {
        matches!(self.mount_fn, FragmentMountInner::Repeatable(_))
    }

    /// Mounts this fragment into `tree` under `parent`.
    pub fn mount(self, tree: &mut ViewTree, parent: Option<NodeId>) -> Vec<NodeId> {
        match self.mount_fn {
            FragmentMountInner::Once(f) => f(tree, parent),
            FragmentMountInner::Repeatable(f) => f(tree, parent),
        }
    }

    /// Remounts a `Repeatable` fragment without consuming `self`; returns `None` for one-shot fragments.
    pub fn mount_retained(
        &self,
        tree: &mut ViewTree,
        parent: Option<NodeId>,
    ) -> Option<Vec<NodeId>> {
        match &self.mount_fn {
            FragmentMountInner::Once(_) => None,
            FragmentMountInner::Repeatable(f) => Some(f(tree, parent)),
        }
    }
}

/// Lean retained DOM element slot. Editing, form control, listener, scroll, canvas, and
/// `<if>`/`<for>` anchor state live in sparse secondary tables (`SparseComponents`) on `ViewTreeInner`.
pub(crate) struct ElementNode {
    pub(crate) id: NodeId,
    pub(crate) flags: NodeFlags,
    pub(crate) role: SemanticRole,
    pub(crate) parent: Option<NodeId>,
    pub(crate) children: Vec<NodeId>,
    pub(crate) taffy_node: Option<krui_layout::LayoutNodeId>,
    pub(crate) _tag: &'static str,
    pub(crate) element_id: Option<Box<str>>,
    pub(crate) style: Rc<CompiledStyle>,
    pub(crate) world_rect: LayoutRect,
    pub(crate) text: String,
    pub(crate) cached_text_layout: Option<Arc<ShapedTextLayout>>,
    pub(crate) last_shaped_key: u64,
    pub(crate) stylo_node: Option<krui_css_engine::CssNodeId>,
    pub(crate) text_stylo_node: Option<krui_css_engine::CssNodeId>,
    pub(crate) last_stylo_state: krui_css_engine::DomElementState,
}

impl ElementNode {
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub(crate) fn new_element(
        id: NodeId,
        parent: Option<NodeId>,
        tag: &'static str,
        element_id: Option<String>,
        role: SemanticRole,
        is_secret: bool,
        taffy_node: krui_layout::LayoutNodeId,
        style: Rc<CompiledStyle>,
    ) -> Self {
        let mut flags = NodeFlags::default();
        flags.set(NodeFlags::ALIVE, true);
        flags.set(NodeFlags::IS_SECRET, is_secret);
        flags.set(
            NodeFlags::IS_PROGRESS,
            tag == krui_style::HtmlTag::Progress.as_str(),
        );
        flags.set(
            NodeFlags::IS_DIALOG,
            tag == krui_style::HtmlTag::Dialog.as_str(),
        );
        flags.set(NodeFlags::SUBTREE_PAINT_DIRTY, true);
        Self {
            id,
            flags,
            role,
            parent,
            children: Vec::new(),
            taffy_node: Some(taffy_node),
            _tag: tag,
            element_id: element_id.map(String::into_boxed_str),
            style,
            world_rect: LayoutRect::default(),
            text: String::new(),
            cached_text_layout: None,
            last_shaped_key: 0,
            stylo_node: None,
            text_stylo_node: None,
            last_stylo_state: krui_css_engine::DomElementState::EMPTY,
        }
    }

    pub(crate) fn new_anchor(id: NodeId, parent: Option<NodeId>) -> Self {
        let mut flags = NodeFlags::default();
        flags.set(NodeFlags::ALIVE, true);
        flags.set(NodeFlags::IS_ANCHOR, true);
        flags.set(NodeFlags::SUBTREE_PAINT_DIRTY, true);
        Self {
            id,
            flags,
            role: SemanticRole::GenericContainer,
            parent,
            children: Vec::new(),
            taffy_node: None,
            _tag: "#anchor",
            element_id: None,
            style: default_compiled_style(),
            world_rect: LayoutRect::default(),
            text: String::new(),
            cached_text_layout: None,
            last_shaped_key: 0,
            stylo_node: None,
            text_stylo_node: None,
            last_stylo_state: krui_css_engine::DomElementState::EMPTY,
        }
    }

    #[inline]
    pub(crate) const fn alive(&self) -> bool {
        self.flags.contains(NodeFlags::ALIVE)
    }

    #[inline]
    pub(crate) const fn is_anchor(&self) -> bool {
        self.flags.contains(NodeFlags::IS_ANCHOR)
    }

    #[inline]
    pub(crate) const fn is_dialog(&self) -> bool {
        self.flags.contains(NodeFlags::IS_DIALOG)
    }

    #[inline]
    pub(crate) const fn is_secret(&self) -> bool {
        self.flags.contains(NodeFlags::IS_SECRET)
    }

    #[inline]
    pub(crate) fn set_secret(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_SECRET, v);
    }

    #[inline]
    pub(crate) const fn is_disabled(&self) -> bool {
        self.flags.contains(NodeFlags::IS_DISABLED)
    }

    #[inline]
    pub(crate) fn set_disabled(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_DISABLED, v);
    }

    #[inline]
    pub(crate) const fn is_checked(&self) -> bool {
        self.flags.contains(NodeFlags::IS_CHECKED)
    }

    #[inline]
    pub(crate) fn set_checked(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_CHECKED, v);
    }

    #[inline]
    pub(crate) const fn is_invalid(&self) -> bool {
        self.flags.contains(NodeFlags::IS_INVALID)
    }

    #[inline]
    pub(crate) fn set_invalid(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_INVALID, v);
    }

    #[inline]
    pub(crate) const fn is_visibility_hidden(&self) -> bool {
        self.flags.contains(NodeFlags::VISIBILITY_HIDDEN)
    }

    #[inline]
    pub(crate) fn set_visibility_hidden(&mut self, v: bool) {
        self.flags.set(NodeFlags::VISIBILITY_HIDDEN, v);
    }

    #[inline]
    pub(crate) const fn is_pointer_events_none(&self) -> bool {
        self.flags.contains(NodeFlags::POINTER_EVENTS_NONE)
    }

    #[inline]
    pub(crate) fn set_pointer_events_none(&mut self, v: bool) {
        self.flags.set(NodeFlags::POINTER_EVENTS_NONE, v);
    }

    #[inline]
    pub(crate) const fn is_synthetic_text_run(&self) -> bool {
        self.flags.contains(NodeFlags::IS_SYNTHETIC_TEXT_RUN)
    }

    #[inline]
    pub(crate) fn set_synthetic_text_run(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_SYNTHETIC_TEXT_RUN, v);
    }

    #[inline]
    pub(crate) const fn text_dirty(&self) -> bool {
        self.flags.contains(NodeFlags::TEXT_DIRTY)
    }

    #[inline]
    pub(crate) fn set_text_dirty(&mut self, v: bool) {
        self.flags.set(NodeFlags::TEXT_DIRTY, v);
    }

    #[inline]
    pub(crate) const fn has_dynamic_text_binding(&self) -> bool {
        self.flags.contains(NodeFlags::HAS_DYNAMIC_TEXT_BINDING)
    }

    #[inline]
    pub(crate) fn set_has_dynamic_text_binding(&mut self, v: bool) {
        self.flags.set(NodeFlags::HAS_DYNAMIC_TEXT_BINDING, v);
    }

    #[inline]
    pub(crate) const fn is_subtree_paint_dirty(&self) -> bool {
        self.flags.contains(NodeFlags::SUBTREE_PAINT_DIRTY)
    }

    #[inline]
    pub(crate) fn set_subtree_paint_dirty(&mut self, v: bool) {
        self.flags.set(NodeFlags::SUBTREE_PAINT_DIRTY, v);
    }

    #[inline]
    pub(crate) const fn has_fixed_or_top_layer_descendant(&self) -> bool {
        self.flags
            .contains(NodeFlags::HAS_FIXED_OR_TOP_LAYER_DESCENDANT)
    }

    #[inline]
    pub(crate) const fn has_unbounded_visual(&self) -> bool {
        self.flags.contains(NodeFlags::HAS_UNBOUNDED_VISUAL)
    }

    #[inline]
    pub(crate) const fn animate_flip(&self) -> bool {
        self.flags.contains(NodeFlags::ANIMATE_FLIP)
    }

    #[inline]
    pub(crate) fn set_animate_flip(&mut self, v: bool) {
        self.flags.set(NodeFlags::ANIMATE_FLIP, v);
    }

    #[inline]
    pub(crate) const fn is_style_initialized(&self) -> bool {
        self.flags.contains(NodeFlags::STYLE_INITIALIZED)
    }

    #[inline]
    pub(crate) fn set_style_initialized(&mut self, v: bool) {
        self.flags.set(NodeFlags::STYLE_INITIALIZED, v);
    }

    #[inline]
    pub(crate) const fn is_quarantined(&self) -> bool {
        self.flags.contains(NodeFlags::IS_QUARANTINED)
    }

    #[inline]
    pub(crate) fn set_quarantined(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_QUARANTINED, v);
    }

    #[inline]
    pub(crate) const fn text_cache_recent(&self) -> bool {
        self.flags.contains(NodeFlags::TEXT_CACHE_RECENT)
    }

    #[inline]
    pub(crate) fn set_text_cache_recent(&mut self, v: bool) {
        self.flags.set(NodeFlags::TEXT_CACHE_RECENT, v);
    }

    pub(crate) fn clear_for_unmount(&mut self) -> Option<krui_layout::LayoutNodeId> {
        self.flags.set(NodeFlags::ALIVE, false);
        self.flags.set(NodeFlags::ANIMATE_FLIP, false);
        self.flags.set(NodeFlags::STYLE_INITIALIZED, false);
        self.flags.set(NodeFlags::IS_QUARANTINED, false);
        self.flags.set(NodeFlags::TEXT_CACHE_RECENT, false);
        self.flags.set(NodeFlags::SUBTREE_PAINT_DIRTY, true);
        self.element_id = None;
        self.style = default_compiled_style();
        self.text.clear();
        self.cached_text_layout = None;
        self.children.clear();
        self.stylo_node = None;
        self.text_stylo_node = None;
        self.last_stylo_state = krui_css_engine::DomElementState::EMPTY;
        self.taffy_node.take()
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Tag semantic role classifier maps independent HTML tag boolean flags from static IR"
)]
pub(crate) fn resolve_tag_semantic_role(
    tag: &'static str,
    is_button: bool,
    is_input: bool,
    is_canvas: bool,
    is_secret: bool,
) -> SemanticRole {
    if is_secret {
        SemanticRole::PasswordInput
    } else if is_input {
        SemanticRole::TextInput
    } else if is_button {
        SemanticRole::Button
    } else if is_canvas {
        SemanticRole::Canvas
    } else {
        match tag {
            "textarea" => SemanticRole::MultilineTextInput,
            "form" => SemanticRole::Form,
            "select" => SemanticRole::ComboBox,
            "a" => SemanticRole::Link,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => SemanticRole::Heading,
            "span" | "p" | "label" | "b" | "strong" | "em" | "code" => SemanticRole::Label,
            "ul" => SemanticRole::List,
            "li" => SemanticRole::ListItem,
            _ => SemanticRole::GenericContainer,
        }
    }
}

/// Origin of the current focus assignment (`Keyboard` triggers `:focus-visible`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusOrigin {
    #[default]
    Programmatic,
    Pointer,
    Keyboard,
}

pub(crate) fn is_node_text_selectable(node: &ElementNode) -> bool {
    match node.style.paint.user_select {
        UserSelect::None => false,
        UserSelect::Text | UserSelect::All => true,
        UserSelect::Auto => node.role.is_text_editable(),
    }
}

#[cfg(test)]
mod tests {
    use super::ElementNode;

    #[test]
    fn element_node_size_is_independent_of_preview_features() {
        let size = std::mem::size_of::<ElementNode>();
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            size, 192,
            "ElementNode size must stay identical across release/preview/studio-host"
        );
        assert!(size > 0);
    }
}
