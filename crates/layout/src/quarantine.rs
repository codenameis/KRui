//! Offscreen quarantine configuration, text measurement context, cache eviction, and slot geometry helpers.

use crate::host::LayoutNodeSlot;
use slotmap::{DefaultKey, SlotMap};
use std::sync::Arc;
use taffy::{ClearState, NodeId};

/// Controls whether toggling offscreen quarantine invalidates cached Taffy layout results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuarantineInvalidation {
    /// Mark the node dirty so Taffy recomputes layout (e.g. `content-visibility: auto`).
    MarkDirty,
    /// Preserve cached Taffy layout results (0 relayouts during viewport scroll quarantine).
    PreserveLayout,
}

/// Text and media measurement context attached to leaf nodes in [`crate::LayoutEngine`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextContext {
    /// Measured plain text string (shared via `Arc<str>` to deduplicate repeated DOM labels).
    pub text: Arc<str>,
    /// Typography configuration used for shaping and wrapping.
    pub text_style: krui_style::TextStyle,
    /// Reserves at least one full line height when `text` is empty.
    pub min_line_height: bool,
    /// Restricts measurement to a single unwrapped line.
    pub single_line: bool,
    /// Optional intrinsic media dimensions (`<img>`, `<svg>`, `ExternalTexture`) for aspect-preserving `Auto` layout.
    pub intrinsic_size: Option<(f32, f32)>,
    /// Optional multi-span rich paragraph runs for unified single-paragraph wrapping and sizing.
    pub rich_spans: Option<Arc<[krui_style::StyledTextSpan]>>,
}

#[inline]
pub(super) fn opt_f32_eq(a: Option<f32>, b: Option<f32>) -> bool {
    const EPS: f32 = 1e-4;
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() <= EPS,
        _ => false,
    }
}

pub(super) fn mark_dirty_in_slots(slots: &mut SlotMap<DefaultKey, LayoutNodeSlot>, node: NodeId) {
    let mut cur = Some(node);
    while let Some(id) = cur {
        let Some(slot) = slots.get_mut(id.into()) else {
            break;
        };
        slot.last_round_origin = [f32::NAN, f32::NAN];
        if let Some(cache) = slot.cache.as_mut() {
            if matches!(cache.clear(), ClearState::AlreadyEmpty) {
                break;
            }
        }
        cur = slot.parent_id();
    }
}

pub(super) fn evict_subtree_caches_in_slots(
    slots: &mut SlotMap<DefaultKey, LayoutNodeSlot>,
    root: NodeId,
) {
    let mut stack = slots
        .get(root.into())
        .map_or_else(Vec::new, |s| s.children.clone());
    while let Some(id) = stack.pop() {
        let Some(slot) = slots.get_mut(id.into()) else {
            continue;
        };
        slot.cache = None;
        slot.last_round_origin = [f32::NAN, f32::NAN];
        if !slot.children.is_empty() {
            stack.extend_from_slice(&slot.children);
        }
    }
}

pub(super) fn resolved_padding_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> [f32; 4] {
    slots
        .get(node.into())
        .map_or([0.0; 4], |s| s.final_layout.padding)
}

pub(super) fn resolved_border_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> [f32; 4] {
    slots
        .get(node.into())
        .map_or([0.0; 4], |s| s.final_layout.border)
}

pub(super) fn content_size_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> (f32, f32) {
    slots.get(node.into()).map_or((0.0, 0.0), |s| {
        (
            s.final_layout.overflow_max[0],
            s.final_layout.overflow_max[1],
        )
    })
}

pub(super) fn detach_child_from_parent_in_slots(
    slots: &mut SlotMap<DefaultKey, LayoutNodeSlot>,
    parent: NodeId,
    child: NodeId,
) {
    if let Some(p_slot) = slots.get_mut(parent.into()) {
        let before = p_slot.children.len();
        p_slot.children.retain(|&c| c != child);
        if p_slot.children.len() != before {
            mark_dirty_in_slots(slots, parent);
        }
    }
}

impl crate::LayoutEngine {
    /// Returns `true` if `node` currently stores an explicit `TextContext`.
    pub fn has_text_context(&self, node: NodeId) -> bool {
        self.slots
            .get(node.into())
            .is_some_and(|s| s.text_context.is_some())
    }

    /// Configures `content-visibility` offscreen child-skipping state and fallback intrinsic size.
    /// Returns `true` when the skip state or intrinsic placeholder size changed.
    pub fn set_content_visibility_skip(
        &mut self,
        node: NodeId,
        skipped: bool,
        intrinsic_size: (Option<f32>, Option<f32>),
    ) -> bool {
        self.set_quarantine_skip(
            node,
            skipped,
            intrinsic_size,
            QuarantineInvalidation::MarkDirty,
        )
    }

    /// Configures offscreen child-skipping with explicit control over whether Taffy caches are dirtied.
    /// Passing [`QuarantineInvalidation::PreserveLayout`] lets already-laid-out subtrees enter/exit quarantine with 0 relayouts.
    pub fn set_quarantine_skip(
        &mut self,
        node: NodeId,
        skipped: bool,
        intrinsic_size: (Option<f32>, Option<f32>),
        invalidation: QuarantineInvalidation,
    ) -> bool {
        let key: DefaultKey = node.into();
        let Some(slot) = self.slots.get_mut(key) else {
            return false;
        };
        let norm = (
            intrinsic_size
                .0
                .filter(|v| v.is_finite())
                .map(|v| v.max(0.0)),
            intrinsic_size
                .1
                .filter(|v| v.is_finite())
                .map(|v| v.max(0.0)),
        );
        let prev = self
            .sparse
            .intrinsic_skip_sizes
            .get(key)
            .copied()
            .unwrap_or((None, None));
        let unchanged = slot.flags.is_cv_skipped() == skipped
            && opt_f32_eq(prev.0, norm.0)
            && opt_f32_eq(prev.1, norm.1);
        if unchanged {
            return false;
        }
        slot.flags.set_cv_skipped(skipped);
        if norm == (None, None) {
            self.sparse.intrinsic_skip_sizes.remove(key);
        } else {
            self.sparse.intrinsic_skip_sizes.insert(key, norm);
        }
        if invalidation == QuarantineInvalidation::MarkDirty {
            self.mark_dirty(node);
        }
        true
    }

    /// Returns `true` when `node`'s child subtree is skipped by `content-visibility`.
    #[inline]
    pub fn is_content_visibility_skipped(&self, node: NodeId) -> bool {
        self.slots
            .get(node.into())
            .is_some_and(|s| s.flags.is_cv_skipped())
    }

    /// Borrows the current [`TextContext`] on `node`, if any.
    pub fn text_context(&self, node: NodeId) -> Option<&TextContext> {
        self.slots
            .get(node.into())
            .and_then(|s| s.text_context.as_deref())
    }
}
