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
        slot.last_round_origin = None;
        if let Some(cache) = slot.cache.as_mut() {
            if matches!(cache.clear(), ClearState::AlreadyEmpty) {
                break;
            }
        }
        cur = slot.parent;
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
        slot.last_round_origin = None;
        if !slot.children.is_empty() {
            stack.extend_from_slice(&slot.children);
        }
    }
}

pub(super) fn resolved_padding_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> [f32; 4] {
    let Some(slot) = slots.get(node.into()) else {
        return [0.0; 4];
    };
    let p = slot.final_layout.padding;
    [p.top, p.right, p.bottom, p.left]
}

pub(super) fn resolved_border_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> [f32; 4] {
    let Some(slot) = slots.get(node.into()) else {
        return [0.0; 4];
    };
    let b = slot.final_layout.border;
    [b.top, b.right, b.bottom, b.left]
}

pub(super) fn content_size_in_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    node: NodeId,
) -> (f32, f32) {
    let Some(slot) = slots.get(node.into()) else {
        return (0.0, 0.0);
    };
    let layout = &slot.final_layout;
    (
        layout.scrollable_overflow_rect.right.max(layout.size.width),
        layout
            .scrollable_overflow_rect
            .bottom
            .max(layout.size.height),
    )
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
