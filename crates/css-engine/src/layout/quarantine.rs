//! Offscreen quarantine configuration, text measurement context, cache eviction, and slot geometry helpers.

use crate::layout::host::LayoutNodeSlot;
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

/// Text and media measurement context attached to leaf nodes in [`crate::layout::LayoutEngine`].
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

pub(super) fn mark_dirty_in_slots(
    slots: &mut SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
    has_any_cv_skipped: bool,
) {
    let mut cur = Some(node);
    let mut saw_empty = false;
    while let Some(id) = cur {
        let Some(slot) = slots.get_mut(id.into()) else {
            break;
        };
        if !saw_empty {
            slot.last_round_origin = [f32::NAN, f32::NAN];
            if let Some(cache) = slot.cache.as_mut()
                && matches!(cache.clear(), ClearState::AlreadyEmpty)
                && id != node
            {
                saw_empty = true;
            }
        }
        if slot.flags.is_cv_skipped() {
            slot.flags.set_dirty_while_skipped(true);
            if saw_empty {
                break;
            }
        }
        if saw_empty && !has_any_cv_skipped {
            break;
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
    has_any_cv_skipped: bool,
) {
    if let Some(p_slot) = slots.get_mut(parent.into()) {
        let before = p_slot.children.len();
        p_slot.children.retain(|&c| c != child);
        if p_slot.children.len() != before {
            mark_dirty_in_slots(slots, parent, has_any_cv_skipped);
        }
    }
}

impl crate::layout::LayoutEngine {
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
        let was_skipped = slot.flags.is_cv_skipped();
        let needs_dirty_flag = skipped && slot.cache.as_deref().is_none_or(taffy::Cache::is_empty);
        slot.flags.set_cv_skipped(skipped);
        if needs_dirty_flag {
            slot.flags.set_dirty_while_skipped(true);
        }
        let needs_parent_dirty = !skipped && slot.flags.is_dirty_while_skipped();
        if !skipped {
            slot.flags.set_dirty_while_skipped(false);
        }
        if was_skipped != skipped {
            if skipped {
                self.cv_skipped_count += 1;
            } else {
                self.cv_skipped_count = self.cv_skipped_count.saturating_sub(1);
            }
        }
        if norm == (None, None) {
            self.sparse.intrinsic_skip_sizes.remove(key);
        } else {
            self.sparse.intrinsic_skip_sizes.insert(key, norm);
        }
        if invalidation == QuarantineInvalidation::MarkDirty || needs_parent_dirty {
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

#[cfg(test)]
mod tests {
    use super::QuarantineInvalidation;
    use crate::layout::LayoutEngine;
    use krui_style::LayoutStyle;

    #[test]
    fn preserve_layout_unskip_propagates_dirty_state_to_ancestors() {
        let mut engine = LayoutEngine::new();
        let root = engine.create_node(&LayoutStyle::default());
        let mid = engine.create_node(&LayoutStyle::default());
        let leaf = engine.create_node(&LayoutStyle::default());
        engine.append_child(root, mid);
        engine.append_child(mid, leaf);
        assert!(engine.compute_if_dirty(root, 400.0, 400.0));

        // First empty-mark ancestor caches so the subsequent skipped mutation hits AlreadyEmpty.
        engine.mark_dirty(mid);
        assert!(engine.set_quarantine_skip(
            mid,
            true,
            (Some(100.0), Some(100.0)),
            QuarantineInvalidation::PreserveLayout,
        ));
        engine.mark_dirty(leaf);
        assert!(
            engine
                .slots
                .get(mid.into())
                .is_some_and(|s| s.flags.is_dirty_while_skipped()),
            "mutation inside skipped subtree must record dirty_while_skipped"
        );
        assert!(engine.compute_if_dirty(root, 400.0, 400.0));
        // Un-skipping with PreserveLayout must still propagate dirty state to ancestors.
        assert!(engine.set_quarantine_skip(
            mid,
            false,
            (None, None),
            QuarantineInvalidation::PreserveLayout,
        ));
        assert!(
            engine
                .slots
                .get(mid.into())
                .is_some_and(|s| !s.flags.is_dirty_while_skipped())
        );
        assert!(
            engine
                .slots
                .get(root.into())
                .and_then(|s| s.cache.as_ref())
                .is_some_and(|c| c.is_empty()),
            "un-skipping a dirty skipped node must clear ancestor layout cache"
        );
    }

    #[test]
    fn nested_dirty_leaf_through_empty_mid_reaches_skipped_outer_and_tracks_count() {
        let mut engine = LayoutEngine::new();
        let root = engine.create_node(&LayoutStyle::default());
        let outer = engine.create_node(&LayoutStyle::default());
        let mid = engine.create_node(&LayoutStyle::default());
        let leaf = engine.create_node(&LayoutStyle::default());
        engine.append_child(root, outer);
        engine.append_child(outer, mid);
        engine.append_child(mid, leaf);
        assert!(engine.compute_if_dirty(root, 400.0, 400.0));

        engine.mark_dirty(leaf);
        assert!(engine.set_quarantine_skip(
            outer,
            true,
            (Some(100.0), Some(100.0)),
            QuarantineInvalidation::PreserveLayout,
        ));
        assert_eq!(engine.cv_skipped_count, 1);
        assert!(engine.compute_if_dirty(root, 400.0, 400.0));

        // Reset flag to prove mark_dirty(leaf) walks past AlreadyEmpty `mid` to reach `outer`.
        if let Some(s) = engine.slots.get_mut(outer.into()) {
            s.flags.set_dirty_while_skipped(false);
        }
        engine.mark_dirty(leaf);
        assert!(
            engine
                .slots
                .get(outer.into())
                .is_some_and(|s| s.flags.is_dirty_while_skipped())
        );

        assert!(engine.set_quarantine_skip(
            outer,
            false,
            (None, None),
            QuarantineInvalidation::PreserveLayout,
        ));
        assert_eq!(engine.cv_skipped_count, 0);
        assert!(engine.compute_if_dirty(root, 400.0, 400.0));

        assert!(engine.set_quarantine_skip(
            outer,
            true,
            (Some(100.0), Some(100.0)),
            QuarantineInvalidation::PreserveLayout,
        ));
        assert_eq!(engine.cv_skipped_count, 1);
        engine.remove_subtree(outer);
        assert_eq!(engine.cv_skipped_count, 0);
    }
}
