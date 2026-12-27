//! Core retained node types (`NodeId`, `ElementNode`, `ViewFragment`, `ClickBinding`).

mod flags;
mod roles_and_cursor;

pub(crate) use self::flags::NodeFlags;
pub(crate) use self::roles_and_cursor::{is_node_text_selectable, resolve_tag_semantic_role};
pub use self::roles_and_cursor::{
    ElementAttrs, ElementRoleFlags, FocusOrigin, HoveredCursorKind, ViewFragment,
};
use krui_a11y::SemanticRole;
use krui_style::{CompiledStyle, LayoutRect, TextStyle};
use krui_text::ShapedTextLayout;
pub use krui_ui_types::{ClickBinding, ClickTarget, InputTarget};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug)]
struct ShapedGlyphSource {
    glyphs: Arc<[krui_text::RasterizedGlyph]>,
}

impl krui_scene::DeferredGlyphSource for ShapedGlyphSource {
    fn resolve_glyph(
        &self,
        glyph_index: usize,
        cache_key: u64,
    ) -> Option<krui_scene::DecodedGlyphBitmap> {
        let g = self
            .glyphs
            .get(glyph_index)
            .filter(|g| g.cache_key == cache_key)
            .or_else(|| self.glyphs.iter().find(|g| g.cache_key == cache_key))?;
        let decoded = krui_text::rasterize_deferred_glyph(g)?;
        Some(krui_scene::DecodedGlyphBitmap {
            alpha_mask: decoded.alpha_mask,
            color_rgba: decoded.color_rgba,
            is_color: decoded.is_color,
        })
    }
}

pub(crate) fn build_scene_glyph_run(
    glyphs: &Arc<[krui_text::RasterizedGlyph]>,
) -> (
    Arc<[krui_scene::PositionedGlyph]>,
    Option<Arc<dyn krui_scene::DeferredGlyphSource>>,
) {
    if glyphs.is_empty() {
        return (Arc::from([]), None);
    }
    let positioned: Arc<[krui_scene::PositionedGlyph]> = glyphs
        .iter()
        .map(|g| krui_scene::PositionedGlyph {
            x: g.x,
            y: g.y,
            width: g.width,
            height: g.height,
            cache_key: g.cache_key,
            is_notdef: g.is_notdef,
            is_color: g.is_color,
            span_index: g.span_index,
            char_start: g.char_start,
            char_end: g.char_end,
            glyph_color: g.glyph_color,
        })
        .collect();
    let source: Arc<dyn krui_scene::DeferredGlyphSource> = Arc::new(ShapedGlyphSource {
        glyphs: Arc::clone(glyphs),
    });
    (positioned, Some(source))
}

/// Cached shaped text paired with its pre-converted scene glyph run and deferred bitmap resolver.
pub(crate) struct CachedNodeTextLayout {
    pub(crate) shaped: Arc<ShapedTextLayout>,
    pub(crate) scene_glyphs: Arc<[krui_scene::PositionedGlyph]>,
    pub(crate) glyph_source: Option<Arc<dyn krui_scene::DeferredGlyphSource>>,
}

impl CachedNodeTextLayout {
    pub(crate) fn from_shaped(shaped: Arc<ShapedTextLayout>) -> Self {
        let (scene_glyphs, glyph_source) = build_scene_glyph_run(&shaped.glyphs);
        Self {
            shaped,
            scene_glyphs,
            glyph_source,
        }
    }
}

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

/// Offset added to `NodeId` indices when generating `accesskit` node IDs (`1` is reserved for root window).
pub const A11Y_ID_OFFSET: u64 = 10;

/// Strongly-typed wrapper around an `accesskit` 64-bit node identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct A11yId(pub u64);

impl From<NodeId> for A11yId {
    fn from(node_id: NodeId) -> Self {
        let high = (node_id.generation as u64) << 32;
        let low = (node_id.index as u64) + A11Y_ID_OFFSET;
        Self(high | low)
    }
}

impl TryFrom<A11yId> for NodeId {
    type Error = ();

    fn try_from(a11y_id: A11yId) -> Result<Self, Self::Error> {
        let generation = (a11y_id.0 >> 32) as u32;
        let low = a11y_id.0 & 0xFFFF_FFFF;
        if low >= A11Y_ID_OFFSET {
            Ok(NodeId {
                index: (low - A11Y_ID_OFFSET) as u32,
                generation,
            })
        } else {
            Err(())
        }
    }
}

impl TryFrom<u64> for NodeId {
    type Error = ();

    fn try_from(raw_ak_id: u64) -> Result<Self, Self::Error> {
        Self::try_from(A11yId(raw_ak_id))
    }
}

pub(crate) fn attr_bool_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| !matches!(raw.trim().to_ascii_lowercase().as_str(), "false" | "0"))
}

/// Parameters for allocating a retained [`ElementNode`] without wide positional argument lists.
pub(crate) struct ElementNodeInit {
    pub(crate) id: NodeId,
    pub(crate) parent: Option<NodeId>,
    pub(crate) tag: &'static str,
    pub(crate) element_id: Option<String>,
    pub(crate) role: SemanticRole,
    pub(crate) is_secret: bool,
    pub(crate) taffy_node: krui_layout::LayoutNodeId,
    pub(crate) style: Rc<CompiledStyle>,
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
    pub(crate) cached_text_layout: Option<Arc<CachedNodeTextLayout>>,
    pub(crate) last_shaped_key: u64,
    pub(crate) stylo_node: Option<krui_css_engine::CssNodeId>,
    pub(crate) text_stylo_node: Option<krui_css_engine::CssNodeId>,
    pub(crate) last_stylo_state: krui_css_engine::DomElementState,
}

impl ElementNode {
    pub(crate) fn new_element(init: ElementNodeInit) -> Self {
        let ElementNodeInit {
            id,
            parent,
            tag,
            element_id,
            role,
            is_secret,
            taffy_node,
            style,
        } = init;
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

/// Inserts, updates, or removes a raw lowercase HTML attribute in `pseudo_pointer` storage.
/// Returns `true` iff the stored attributes changed.
pub(crate) fn upsert_raw_node_attr(
    inner: &mut crate::view_tree::ViewTreeInner,
    node_id: NodeId,
    key: &str,
    value: Option<String>,
) -> bool {
    if inner.node(node_id).is_none() {
        return false;
    }
    if let Some(val) = value {
        let entry = inner.ensure_pseudo_pointer(node_id);
        if let Some(slot) = entry.attrs.iter_mut().find(|(k, _)| k == key) {
            if slot.1 == val {
                false
            } else {
                slot.1 = val;
                true
            }
        } else {
            entry.attrs.push((key.to_string(), val));
            true
        }
    } else if let Some(entry) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&node_id) {
        let before_len = entry.attrs.len();
        entry.attrs.retain(|(k, _)| k != key);
        entry.attrs.len() != before_len
    } else {
        false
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
