use super::*;

impl ColdQueue {
    pub(in crate::view_tree) fn pop_highest_font_key(&mut self) -> Option<ColdKey> {
        self.pop_highest(ColdPopFilter::Font {
            allow_wildcard: true,
        })
        .map(|e| e.key)
    }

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
    let pop_all_fonts = ColdPopFilter::Font {
        allow_wildcard: true,
    };
    assert_eq!(q.pop_highest(pop_all_fonts).expect("first").key, k1);
    assert_eq!(q.pop_highest(pop_all_fonts).expect("second").key, k3);
    assert!(q.pop_highest(pop_all_fonts).is_none());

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

#[test]
fn post_present_small_skips_wildcard_system_font_scan_until_idle() {
    let mut tree = ViewTree::new();
    tree.request_cold_font("*", ColdPriority::Visible);
    assert_eq!(tree.cold_queue_stats().queued, 1);
    let small = tree.run_cold(ColdBudget::post_present_small());
    assert_eq!(small.fonts_loaded, 0);
    assert!(small.has_pending);
    assert_eq!(tree.cold_queue_stats().queued, 1);
    let idle = tree.run_cold(ColdBudget::idle());
    assert!(!idle.has_pending);
    assert_eq!(tree.cold_queue_stats().queued, 0);
}
