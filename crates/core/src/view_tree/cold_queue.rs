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
#[cfg(feature = "image-decode")]
use krui_ui_types::DecodedImage;
use krui_ui_types::{ImageSource, decode_svg_data_uri, parse_svg_markup_to_template};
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

#[derive(Clone, Copy)]
enum ColdPopFilter {
    Font { allow_wildcard: bool },
    Media,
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

    fn pop_highest(&mut self, filter: ColdPopFilter) -> Option<ColdEntry> {
        let idx = self
            .queued
            .iter()
            .enumerate()
            .filter(|(_, e)| match filter {
                ColdPopFilter::Font { allow_wildcard } => {
                    matches!(e.payload, ColdPayload::FontFamily(_))
                        && (allow_wildcard || !is_remaining_font_key(&e.key))
                }
                ColdPopFilter::Media => !matches!(e.payload, ColdPayload::FontFamily(_)),
            })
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

    /// Drains pending cold-lane work (SVG/image decodes and deferred fonts) using bounded idle passes.
    pub fn drain_cold_idle(&mut self) -> bool {
        let mut any_frame = false;
        for _ in 0..16 {
            let outcome = self.run_cold(ColdBudget::idle());
            any_frame |= outcome.needs_frame;
            if !outcome.has_pending {
                break;
            }
        }
        any_frame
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

    let allow_wildcard = budget.font_loads > 1;
    for _ in 0..budget.font_loads {
        let Some(entry) = inner
            .cold
            .pop_highest(ColdPopFilter::Font { allow_wildcard })
        else {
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
        let Some(entry) = inner.cold.pop_highest(ColdPopFilter::Media) else {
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
    #[cfg(feature = "image-decode")]
    let decoded_res = DecodedImage::from_encoded_bytes(bytes);
    #[cfg(not(feature = "image-decode"))]
    let decoded_res: Result<krui_ui_types::DecodedImage, String> = {
        let _ = bytes;
        Err("Image decoding requires the `image-decode` feature".to_string())
    };
    match decoded_res {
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
mod tests;
