//! Zero-cost-when-disabled hot-path budget counters for `krui-text` (`feature = "test-harness"`).

/// Snapshot of text-lane hot-path violations and glyph work measured during a test window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHotPathSnapshot {
    pub font_loads_in_frame: u64,
    pub shaping_double_rasters: u64,
    pub glyph_rasters_in_frame: u64,
}

#[cfg(feature = "test-harness")]
mod imp {
    use super::TextHotPathSnapshot;
    use std::sync::atomic::{AtomicU64, Ordering};

    static FONT_LOADS: AtomicU64 = AtomicU64::new(0);
    static SHAPING_DOUBLE_RASTERS: AtomicU64 = AtomicU64::new(0);
    static GLYPH_RASTERS: AtomicU64 = AtomicU64::new(0);

    pub fn reset() {
        FONT_LOADS.store(0, Ordering::Relaxed);
        SHAPING_DOUBLE_RASTERS.store(0, Ordering::Relaxed);
        GLYPH_RASTERS.store(0, Ordering::Relaxed);
    }

    pub fn snapshot() -> TextHotPathSnapshot {
        TextHotPathSnapshot {
            font_loads_in_frame: FONT_LOADS.load(Ordering::Relaxed),
            shaping_double_rasters: SHAPING_DOUBLE_RASTERS.load(Ordering::Relaxed),
            glyph_rasters_in_frame: GLYPH_RASTERS.load(Ordering::Relaxed),
        }
    }

    #[cfg(feature = "system-fonts")]
    pub(crate) fn record_font_load() {
        FONT_LOADS.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_shaping_double_raster() {
        SHAPING_DOUBLE_RASTERS.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_glyph_raster() {
        GLYPH_RASTERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "test-harness"))]
mod imp {
    use super::TextHotPathSnapshot;

    #[inline(always)]
    pub fn reset() {}

    #[inline(always)]
    pub fn snapshot() -> TextHotPathSnapshot {
        TextHotPathSnapshot::default()
    }

    #[cfg(feature = "system-fonts")]
    #[inline(always)]
    pub(crate) fn record_font_load() {}

    #[inline(always)]
    pub(crate) fn record_shaping_double_raster() {}

    #[inline(always)]
    pub(crate) fn record_glyph_raster() {}
}

#[cfg(feature = "system-fonts")]
pub(crate) use imp::record_font_load;
pub(crate) use imp::{record_glyph_raster, record_shaping_double_raster};
pub use imp::{reset as reset_text_hot_path_counters, snapshot as text_hot_path_counters};
