//! Bounded, deduplicated, Sans-IO cold-work queue (Invariant I4).
//!
//! Enforces all 6 I4 rules:
//! 1. Content-verified deduplication across queued entries (key + exact payload equality).
//! 2. Priority ordering (`Visible > Offscreen > Prefetch`), promoting priority on duplicate request.
//! 3. Bounded capacity (`DEFAULT_COLD_QUEUE_CAP = 256`), evicting lowest-priority oldest queued entry.
//! 4. Node generation validation on apply (unmounted or superseded targets are discarded cleanly).
//! 5. Idempotent re-requests (evicted visible items re-enter on the next turn).
//! 6. Fonts are never cancelled; media reuses the existing `AtomicBool` cancel flag when present.

use crate::view_tree::dom::dom_store::components::BytesImageCacheKey;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_host_api::{ColdBudget, ColdOutcome};
use krui_text::ColdPermit;
use krui_ui_types::{DecodedImage, ImageSource, decode_svg_data_uri, parse_svg_markup_to_template};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Default maximum queued cold requests before evicting the lowest-priority oldest item.
pub(crate) const DEFAULT_COLD_QUEUE_CAP: usize = 256;

/// Scheduling priority for cold-lane requests (`Visible > Offscreen > Prefetch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColdPriority {
    Prefetch = 0,
    Offscreen = 1,
    Visible = 2,
}

/// Deduplication identity key for cold-lane requests.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ColdKey {
    FontFamily(String),
    ImageBytes(BytesImageCacheKey),
    SvgDataUri(BytesImageCacheKey),
}

/// Distinguishes which per-node sequence counter guards a cold media target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MediaSeqKind {
    ImageLoad,
    SvgLoad,
}

/// Per-target metadata allowing deduplicated cold loads without cross-node cancellation or seq mismatch.
#[derive(Clone, Debug)]
pub(crate) struct ColdMediaTarget {
    pub(crate) node_id: NodeId,
    pub(crate) req_seq: u64,
    pub(crate) seq_kind: MediaSeqKind,
    pub(crate) cancelled: Option<Arc<AtomicBool>>,
}

/// Payload executed or applied outside the hot frame.
pub(crate) enum ColdPayload {
    FontFamily(String),
    SvgDataUri {
        targets: Vec<ColdMediaTarget>,
        uri: String,
        cache_key: Option<String>,
    },
    ImageBytes {
        targets: Vec<ColdMediaTarget>,
        key: BytesImageCacheKey,
        bytes: Vec<u8>,
    },
}

struct ColdEntry {
    key: ColdKey,
    priority: ColdPriority,
    seq: u64,
    payload: ColdPayload,
}

/// Diagnostic counters exposed for unit and integration tests of Invariant I4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColdQueueStats {
    pub queued: usize,
    pub dropped_evictions: u64,
    pub applied: u64,
    pub discarded_stale: u64,
    pub failed_decodes: u64,
}

/// Pure Sans-IO cold queue owned by `ViewTreeInner`.
pub(crate) struct ColdQueue {
    cap: usize,
    next_seq: u64,
    queued: VecDeque<ColdEntry>,
    dropped_evictions: u64,
    applied: u64,
    discarded_stale: u64,
    failed_decodes: u64,
}

impl Default for ColdQueue {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_COLD_QUEUE_CAP)
    }
}

impl ColdQueue {
    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            next_seq: 1,
            queued: VecDeque::new(),
            dropped_evictions: 0,
            applied: 0,
            discarded_stale: 0,
            failed_decodes: 0,
        }
    }

    pub(crate) fn stats(&self) -> ColdQueueStats {
        ColdQueueStats {
            queued: self.queued.len(),
            dropped_evictions: self.dropped_evictions,
            applied: self.applied,
            discarded_stale: self.discarded_stale,
            failed_decodes: self.failed_decodes,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queued.is_empty()
    }

    pub(super) fn enqueue(
        &mut self,
        key: ColdKey,
        priority: ColdPriority,
        payload: ColdPayload,
    ) -> Option<ColdPayload> {
        if let Some(existing) = self
            .queued
            .iter_mut()
            .find(|e| e.key == key && payloads_same_content(&e.payload, &payload))
        {
            if priority > existing.priority {
                existing.priority = priority;
            }
            // Merge media fan-out targets so 1 decode serves all waiting nodes sharing a key.
            match (&mut existing.payload, payload) {
                (
                    ColdPayload::SvgDataUri {
                        targets: dst,
                        cache_key: dst_ck,
                        ..
                    },
                    ColdPayload::SvgDataUri {
                        targets: src,
                        cache_key: src_ck,
                        ..
                    },
                ) => {
                    if dst_ck.is_none() && src_ck.is_some() {
                        *dst_ck = src_ck;
                    }
                    merge_media_targets(dst, src);
                }
                (
                    ColdPayload::ImageBytes { targets: dst, .. },
                    ColdPayload::ImageBytes { targets: src, .. },
                ) => {
                    merge_media_targets(dst, src);
                }
                _ => {}
            }
            return None;
        }
        let mut evicted = None;
        if self.queued.len() >= self.cap {
            let incoming_is_font = matches!(payload, ColdPayload::FontFamily(_));
            let incoming_is_remaining = is_remaining_font_key(&key);
            let victim = self
                .queued
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    (incoming_is_font || !matches!(e.payload, ColdPayload::FontFamily(_)))
                        && (incoming_is_remaining || !is_remaining_font_key(&e.key))
                })
                .min_by_key(|(_, e)| (is_remaining_font_key(&e.key), e.priority, e.seq))
                .map(|(i, e)| (i, e.priority, e.seq));
            if let Some((idx, v_prio, _)) = victim {
                if v_prio <= priority || incoming_is_remaining {
                    evicted = self.queued.remove(idx).map(|e| e.payload);
                    self.dropped_evictions = self.dropped_evictions.saturating_add(1);
                } else {
                    self.dropped_evictions = self.dropped_evictions.saturating_add(1);
                    return Some(payload);
                }
            } else {
                self.dropped_evictions = self.dropped_evictions.saturating_add(1);
                return Some(payload);
            }
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.queued.push_back(ColdEntry {
            key,
            priority,
            seq,
            payload,
        });
        evicted
    }

    #[cfg(test)]
    pub(super) fn pop_highest_font_key(&mut self) -> Option<ColdKey> {
        self.pop_highest(true).map(|e| e.key)
    }

    fn pop_highest(&mut self, want_font: bool) -> Option<ColdEntry> {
        let idx = self
            .queued
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e.payload, ColdPayload::FontFamily(_)) == want_font)
            .max_by_key(|(_, e)| {
                (
                    is_remaining_font_key(&e.key),
                    e.priority,
                    std::cmp::Reverse(e.seq),
                )
            })
            .map(|(i, _)| i)?;
        self.queued.remove(idx)
    }
}

#[inline]
fn is_remaining_font_key(key: &ColdKey) -> bool {
    matches!(key, ColdKey::FontFamily(f) if f == "*")
}

impl ViewTreeInner {
    pub(crate) fn enqueue_cold(
        &mut self,
        key: ColdKey,
        priority: ColdPriority,
        payload: ColdPayload,
    ) {
        if let Some(evicted) = self.cold.enqueue(key, priority, payload) {
            clear_evicted_media_src_keys(self, &evicted);
        }
    }
}

fn payloads_same_content(a: &ColdPayload, b: &ColdPayload) -> bool {
    match (a, b) {
        (ColdPayload::FontFamily(_), ColdPayload::FontFamily(_)) => true,
        (ColdPayload::SvgDataUri { uri: u1, .. }, ColdPayload::SvgDataUri { uri: u2, .. }) => {
            u1 == u2
        }
        (
            ColdPayload::ImageBytes {
                key: k1, bytes: b1, ..
            },
            ColdPayload::ImageBytes {
                key: k2, bytes: b2, ..
            },
        ) => k1 == k2 && b1 == b2,
        _ => false,
    }
}

enum ColdApplyResult {
    Applied,
    Stale,
    Failed,
}

impl ViewTree {
    /// Returns diagnostic statistics for the Sans-IO cold queue (Invariant I4).
    #[must_use]
    pub fn cold_queue_stats(&self) -> ColdQueueStats {
        self.inner.borrow().cold.stats()
    }

    /// Enqueues a deferred font family request into the cold queue (Invariant I4).
    pub fn request_cold_font(&mut self, family: &str, priority: ColdPriority) {
        let norm = family.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return;
        }
        self.inner.borrow_mut().enqueue_cold(
            ColdKey::FontFamily(norm),
            priority,
            ColdPayload::FontFamily(family.trim().to_owned()),
        );
    }

    /// Executes bounded cold-lane work (fonts + queued SVG/image decodes) outside the hot frame.
    pub fn run_cold(&mut self, budget: ColdBudget) -> ColdOutcome {
        let mut inner = self.inner.borrow_mut();
        apply_cold_budget(&mut inner, budget)
    }
}

fn drain_text_engine_cold_fonts(inner: &mut ViewTreeInner) {
    let pending_fonts = inner.text_engine.drain_pending_font_loads();
    for fam in pending_fonts {
        let norm = fam.trim().to_ascii_lowercase();
        if !norm.is_empty() {
            inner.enqueue_cold(
                ColdKey::FontFamily(norm),
                ColdPriority::Visible,
                ColdPayload::FontFamily(fam),
            );
        }
    }
}

pub(crate) fn apply_cold_budget(inner: &mut ViewTreeInner, budget: ColdBudget) -> ColdOutcome {
    drain_text_engine_cold_fonts(inner);

    let mut outcome = ColdOutcome::default();
    let permit = ColdPermit::issue_for_cold_lane();

    for _ in 0..budget.font_loads {
        let Some(entry) = inner.cold.pop_highest(true) else {
            break;
        };
        let ColdPayload::FontFamily(family) = entry.payload else {
            continue;
        };
        if inner.text_engine.load_deferred_family(&permit, &family) {
            outcome.fonts_loaded = outcome.fonts_loaded.saturating_add(1);
            outcome.needs_frame = true;
            inner.cold.applied = inner.cold.applied.saturating_add(1);
        }
    }
    if outcome.fonts_loaded > 0 {
        mark_all_text_nodes_dirty(inner);
    }
    // Re-drain after font loads so any fallback sentinel queued by a failed or partial load
    // enters `inner.cold` before reporting `outcome.has_pending`.
    drain_text_engine_cold_fonts(inner);

    for _ in 0..budget.decode_applies {
        let Some(entry) = inner.cold.pop_highest(false) else {
            break;
        };
        let result = match entry.payload {
            ColdPayload::FontFamily(_) => ColdApplyResult::Stale,
            ColdPayload::SvgDataUri {
                targets,
                uri,
                cache_key,
            } => apply_cold_svg_data_uri(inner, &targets, &uri, cache_key),
            ColdPayload::ImageBytes {
                targets,
                key,
                bytes,
            } => apply_cold_image_bytes(inner, &targets, key, &bytes),
        };
        match result {
            ColdApplyResult::Applied => {
                outcome.decodes_applied = outcome.decodes_applied.saturating_add(1);
                outcome.needs_frame = true;
                inner.cold.applied = inner.cold.applied.saturating_add(1);
            }
            ColdApplyResult::Stale => {
                inner.cold.discarded_stale = inner.cold.discarded_stale.saturating_add(1);
            }
            ColdApplyResult::Failed => {
                outcome.needs_frame = true;
                inner.cold.failed_decodes = inner.cold.failed_decodes.saturating_add(1);
            }
        }
    }

    outcome.has_pending = !inner.cold.is_empty();
    outcome
}

fn mark_all_text_nodes_dirty(inner: &mut ViewTreeInner) {
    let ids = inner.dom.live_node_ids();
    for id in ids {
        if let Some(n) = inner.node_mut(id) {
            n.set_text_dirty(true);
        }
        sync_node_text_context(inner, id);
    }
    inner.mark_dirty();
}

fn merge_media_targets(dst: &mut Vec<ColdMediaTarget>, src: Vec<ColdMediaTarget>) {
    for target in src {
        if !dst.iter().any(|existing| {
            existing.node_id == target.node_id
                && existing.req_seq == target.req_seq
                && existing.seq_kind == target.seq_kind
        }) {
            dst.push(target);
        }
    }
}

fn clear_media_loaded_key(inner: &mut ViewTreeInner, node_id: NodeId, seq_kind: MediaSeqKind) {
    if let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) {
        match seq_kind {
            MediaSeqKind::SvgLoad => media.loaded_svg_src_key = None,
            MediaSeqKind::ImageLoad => media.loaded_src_key = None,
        }
    }
}

fn clear_evicted_media_src_keys(inner: &mut ViewTreeInner, payload: &ColdPayload) {
    let targets = match payload {
        ColdPayload::FontFamily(_) => return,
        ColdPayload::SvgDataUri { targets, .. } | ColdPayload::ImageBytes { targets, .. } => {
            targets
        }
    };
    for (node_id, seq_kind) in filter_live_media_targets(inner, targets) {
        clear_media_loaded_key(inner, node_id, seq_kind);
    }
}

fn filter_live_media_targets(
    inner: &ViewTreeInner,
    targets: &[ColdMediaTarget],
) -> Vec<(NodeId, MediaSeqKind)> {
    targets
        .iter()
        .filter(|t| {
            !t.cancelled
                .as_ref()
                .is_some_and(|f| f.load(Ordering::Acquire))
                && inner.node(t.node_id).is_some()
                && inner.media(t.node_id).is_some_and(|m| match t.seq_kind {
                    MediaSeqKind::SvgLoad => m.svg_load_request_seq == t.req_seq,
                    MediaSeqKind::ImageLoad => m.load_request_seq == t.req_seq,
                })
        })
        .map(|t| (t.node_id, t.seq_kind))
        .collect()
}

fn apply_cold_svg_data_uri(
    inner: &mut ViewTreeInner,
    targets: &[ColdMediaTarget],
    uri: &str,
    cache_key: Option<String>,
) -> ColdApplyResult {
    let live_targets = filter_live_media_targets(inner, targets);
    if live_targets.is_empty() {
        return ColdApplyResult::Stale;
    }
    match decode_svg_data_uri(uri).map(|xml| parse_svg_markup_to_template(&xml)) {
        Some(Ok(tpl)) => {
            if let Some(ck) = cache_key {
                inner.style.cache_svg(ck, tpl.clone());
            }
            for (node_id, _) in live_targets {
                let media = inner.ensure_media(node_id);
                media.image_source = None;
                media.svg_template = Some(tpl.clone());
                media.svg_cached = None;
                media.host_mounted_image = false;
                media.last_media_error = None;
                if let Some(n) = inner.node_mut(node_id) {
                    n.set_text_dirty(true);
                }
                sync_node_text_context(inner, node_id);
                inner.mark_node_structure_dirty(node_id);
            }
            ColdApplyResult::Applied
        }
        Some(Err(err)) => {
            for (node_id, seq_kind) in live_targets {
                clear_media_loaded_key(inner, node_id, seq_kind);
                crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                crate::view_tree::media_nodes::record_media_err(inner, node_id, err.clone());
                inner.mark_node_structure_dirty(node_id);
            }
            ColdApplyResult::Failed
        }
        None => {
            for (node_id, seq_kind) in live_targets {
                clear_media_loaded_key(inner, node_id, seq_kind);
                crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                crate::view_tree::media_nodes::record_media_err(
                    inner,
                    node_id,
                    "Unsupported data: URI for <img>/<svg> source".to_string(),
                );
                inner.mark_node_structure_dirty(node_id);
            }
            ColdApplyResult::Failed
        }
    }
}

fn apply_cold_image_bytes(
    inner: &mut ViewTreeInner,
    targets: &[ColdMediaTarget],
    key: BytesImageCacheKey,
    bytes: &[u8],
) -> ColdApplyResult {
    let live_targets = filter_live_media_targets(inner, targets);
    if live_targets.is_empty() {
        return ColdApplyResult::Stale;
    }
    match DecodedImage::from_encoded_bytes(bytes) {
        Ok(decoded) => {
            inner.style.image_dedup_mut().insert_bytes(key, &decoded);
            for (node_id, _) in live_targets {
                let media = inner.ensure_media(node_id);
                media.image_source = Some(ImageSource::Decoded(decoded.clone()));
                media.svg_template = None;
                media.svg_cached = None;
                media.host_mounted_image = true;
                media.last_media_error = None;
                if let Some(n) = inner.node_mut(node_id) {
                    n.set_text_dirty(true);
                }
                sync_node_text_context(inner, node_id);
            }
            inner.mark_dirty();
            ColdApplyResult::Applied
        }
        Err(err) => {
            for (node_id, seq_kind) in live_targets {
                clear_media_loaded_key(inner, node_id, seq_kind);
                crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                crate::view_tree::media_nodes::record_media_err(inner, node_id, err.clone());
                inner.mark_node_structure_dirty(node_id);
            }
            ColdApplyResult::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ColdQueue {
        fn cancel_media_key(&mut self, key: &ColdKey) {
            if matches!(key, ColdKey::FontFamily(_)) {
                return; // Fonts are globally reusable and never cancelled (I4 rule 6).
            }
            self.queued.retain(|e| {
                if &e.key == key {
                    if let ColdPayload::SvgDataUri { targets, .. }
                    | ColdPayload::ImageBytes { targets, .. } = &e.payload
                    {
                        for t in targets {
                            if let Some(flag) = &t.cancelled {
                                flag.store(true, Ordering::Release);
                            }
                        }
                    }
                    false
                } else {
                    true
                }
            });
        }
    }

    #[test]
    fn cold_queue_deduplicates_promotes_priority_and_evicts_lowest_oldest() {
        let mut q = ColdQueue::with_capacity(2);
        let k1 = ColdKey::FontFamily("a".into());
        let k2 = ColdKey::FontFamily("b".into());
        let k3 = ColdKey::FontFamily("c".into());

        drop(q.enqueue(
            k1.clone(),
            ColdPriority::Prefetch,
            ColdPayload::FontFamily("A".into()),
        ));
        drop(q.enqueue(
            k1.clone(),
            ColdPriority::Visible,
            ColdPayload::FontFamily("A".into()),
        ));
        assert_eq!(q.stats().queued, 1);

        drop(q.enqueue(
            k2.clone(),
            ColdPriority::Offscreen,
            ColdPayload::FontFamily("B".into()),
        ));
        assert_eq!(q.stats().queued, 2);

        drop(q.enqueue(
            k3.clone(),
            ColdPriority::Visible,
            ColdPayload::FontFamily("C".into()),
        ));
        assert_eq!(q.stats().queued, 2);
        assert_eq!(q.stats().dropped_evictions, 1);

        // Highest priority kept: k1 (Visible) and k3 (Visible); k2 (Offscreen) evicted.
        assert_eq!(q.pop_highest(true).expect("first").key, k1);
        assert_eq!(q.pop_highest(true).expect("second").key, k3);
        assert!(q.pop_highest(true).is_none());

        // Different payloads sharing a synthetic key must never merge targets.
        let shared_key = ColdKey::SvgDataUri(BytesImageCacheKey::from_bytes(b"same-key"));
        drop(q.enqueue(
            shared_key.clone(),
            ColdPriority::Visible,
            ColdPayload::SvgDataUri {
                targets: Vec::new(),
                uri: "data:image/svg+xml,<svg id='a'></svg>".into(),
                cache_key: None,
            },
        ));
        drop(q.enqueue(
            shared_key,
            ColdPriority::Visible,
            ColdPayload::SvgDataUri {
                targets: Vec::new(),
                uri: "data:image/svg+xml,<svg id='b'></svg>".into(),
                cache_key: None,
            },
        ));
        assert_eq!(q.stats().queued, 2);
    }

    #[test]
    fn cold_queue_never_cancels_fonts() {
        let mut q = ColdQueue::with_capacity(4);
        let fk = ColdKey::FontFamily("malgun gothic".into());
        drop(q.enqueue(
            fk.clone(),
            ColdPriority::Visible,
            ColdPayload::FontFamily("Malgun Gothic".into()),
        ));
        q.cancel_media_key(&fk);
        assert_eq!(q.stats().queued, 1);
    }

    #[test]
    fn cold_queue_merges_mixed_media_seq_kinds_and_keeps_per_target_cancel() {
        let mut tree = ViewTree::new();
        let n_img = tree.create_element_node(
            None,
            "img",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let n_svg = tree.create_element_node(
            None,
            "svg",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let img_seq = tree.inner.borrow_mut().ensure_media(n_img).load_request_seq;
        let svg_seq = tree
            .inner
            .borrow_mut()
            .ensure_media(n_svg)
            .svg_load_request_seq;
        let cancel_a = Arc::new(AtomicBool::new(false));
        let uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'></svg>".to_string();
        let key = ColdKey::SvgDataUri(BytesImageCacheKey::from_bytes(uri.as_bytes()));

        tree.inner.borrow_mut().enqueue_cold(
            key.clone(),
            ColdPriority::Visible,
            ColdPayload::SvgDataUri {
                targets: vec![ColdMediaTarget {
                    node_id: n_img,
                    req_seq: img_seq,
                    seq_kind: MediaSeqKind::ImageLoad,
                    cancelled: Some(Arc::clone(&cancel_a)),
                }],
                uri: uri.clone(),
                cache_key: None,
            },
        );
        tree.inner.borrow_mut().enqueue_cold(
            key,
            ColdPriority::Visible,
            ColdPayload::SvgDataUri {
                targets: vec![ColdMediaTarget {
                    node_id: n_svg,
                    req_seq: svg_seq,
                    seq_kind: MediaSeqKind::SvgLoad,
                    cancelled: None,
                }],
                uri,
                cache_key: Some("svg-cache-hit".to_string()),
            },
        );
        cancel_a.store(true, Ordering::Release);
        let outcome = tree.run_cold(ColdBudget {
            decode_applies: 1,
            ..ColdBudget::default()
        });
        assert_eq!(outcome.decodes_applied, 1);
        let inner = tree.inner.borrow();
        assert!(
            inner
                .media(n_img)
                .and_then(|m| m.svg_template.as_ref())
                .is_none()
        );
        assert!(
            inner
                .media(n_svg)
                .and_then(|m| m.svg_template.as_ref())
                .is_some()
        );
        assert!(inner.style.cached_svg("svg-cache-hit").is_some());
    }

    #[test]
    fn cold_queue_distinguishes_stale_from_failed_decode() {
        let mut tree = ViewTree::new();
        let bad_node = tree.create_element_node(
            None,
            "img",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let stale_node = tree.create_element_node(
            None,
            "img",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let bad_seq = tree
            .inner
            .borrow_mut()
            .ensure_media(bad_node)
            .load_request_seq;
        let stale_seq = tree
            .inner
            .borrow_mut()
            .ensure_media(stale_node)
            .load_request_seq;
        let bad_bytes = b"not-a-valid-png".to_vec();
        let bad_key = BytesImageCacheKey::from_bytes(&bad_bytes);
        let cancel_flag = Arc::new(AtomicBool::new(true));
        let stale_bytes = b"cancelled-bytes".to_vec();
        let stale_key = BytesImageCacheKey::from_bytes(&stale_bytes);
        tree.inner.borrow_mut().enqueue_cold(
            ColdKey::ImageBytes(bad_key),
            ColdPriority::Visible,
            ColdPayload::ImageBytes {
                targets: vec![ColdMediaTarget {
                    node_id: bad_node,
                    req_seq: bad_seq,
                    seq_kind: MediaSeqKind::ImageLoad,
                    cancelled: None,
                }],
                key: bad_key,
                bytes: bad_bytes,
            },
        );
        tree.inner.borrow_mut().enqueue_cold(
            ColdKey::ImageBytes(stale_key),
            ColdPriority::Visible,
            ColdPayload::ImageBytes {
                targets: vec![ColdMediaTarget {
                    node_id: stale_node,
                    req_seq: stale_seq,
                    seq_kind: MediaSeqKind::ImageLoad,
                    cancelled: Some(cancel_flag),
                }],
                key: stale_key,
                bytes: stale_bytes,
            },
        );
        let outcome = tree.run_cold(ColdBudget {
            decode_applies: 2,
            ..ColdBudget::default()
        });
        assert!(outcome.needs_frame);
        assert_eq!(outcome.decodes_applied, 0);
        assert_eq!(tree.cold_queue_stats().failed_decodes, 1);
        assert_eq!(tree.cold_queue_stats().discarded_stale, 1);
    }
}
