//! Zero-cost-when-disabled hot-path budget counters for `krui-core` (`feature = "test-harness"`).

/// Snapshot of core-lane hot-path activity measured during a test window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreHotPathSnapshot {
    pub layout_visits: u64,
    pub ui_turns: u64,
    pub scroll_shift_fast_hits: u64,
}

#[cfg(feature = "test-harness")]
mod imp {
    use super::CoreHotPathSnapshot;
    use std::sync::atomic::{AtomicU64, Ordering};

    static LAYOUT_VISITS: AtomicU64 = AtomicU64::new(0);
    static UI_TURNS: AtomicU64 = AtomicU64::new(0);
    static SCROLL_SHIFT_FAST_HITS: AtomicU64 = AtomicU64::new(0);

    pub fn reset() {
        LAYOUT_VISITS.store(0, Ordering::Relaxed);
        UI_TURNS.store(0, Ordering::Relaxed);
        SCROLL_SHIFT_FAST_HITS.store(0, Ordering::Relaxed);
    }

    pub fn snapshot() -> CoreHotPathSnapshot {
        CoreHotPathSnapshot {
            layout_visits: LAYOUT_VISITS.load(Ordering::Relaxed),
            ui_turns: UI_TURNS.load(Ordering::Relaxed),
            scroll_shift_fast_hits: SCROLL_SHIFT_FAST_HITS.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn record_layout_visit() {
        LAYOUT_VISITS.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_ui_turn() {
        UI_TURNS.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_scroll_shift_fast_hit() {
        SCROLL_SHIFT_FAST_HITS.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "test-harness"))]
mod imp {
    use super::CoreHotPathSnapshot;

    #[inline(always)]
    pub fn reset() {}

    #[inline(always)]
    pub fn snapshot() -> CoreHotPathSnapshot {
        CoreHotPathSnapshot::default()
    }

    #[inline(always)]
    pub(crate) fn record_layout_visit() {}

    #[inline(always)]
    pub(crate) fn record_ui_turn() {}

    #[inline(always)]
    pub(crate) fn record_scroll_shift_fast_hit() {}
}

pub(crate) use imp::{record_layout_visit, record_scroll_shift_fast_hit, record_ui_turn};
pub use imp::{reset as reset_core_hot_path_counters, snapshot as core_hot_path_counters};
