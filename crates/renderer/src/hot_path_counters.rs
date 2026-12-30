//! Zero-cost-when-disabled hot-path budget counters for `krui-renderer` (`feature = "test-harness"`).

/// Snapshot of renderer-lane GPU/CPU work measured during a test window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererHotPathSnapshot {
    pub pipelines_created_in_frame: u64,
    pub glyph_rasters_in_frame: u64,
    pub gpu_mipmaps_generated: u64,
    pub draw_calls: u64,
    pub render_passes: u64,
    pub state_binds: u64,
    pub state_bind_cache_hits: u64,
}

#[cfg(feature = "test-harness")]
mod imp {
    use super::RendererHotPathSnapshot;
    use std::sync::atomic::{AtomicU64, Ordering};

    static PIPELINES_CREATED: AtomicU64 = AtomicU64::new(0);
    static GLYPH_RASTERS: AtomicU64 = AtomicU64::new(0);
    static GPU_MIPMAPS_GENERATED: AtomicU64 = AtomicU64::new(0);
    static DRAW_CALLS: AtomicU64 = AtomicU64::new(0);
    static RENDER_PASSES: AtomicU64 = AtomicU64::new(0);
    static STATE_BINDS: AtomicU64 = AtomicU64::new(0);
    static STATE_BIND_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

    pub fn reset() {
        PIPELINES_CREATED.store(0, Ordering::Relaxed);
        GLYPH_RASTERS.store(0, Ordering::Relaxed);
        GPU_MIPMAPS_GENERATED.store(0, Ordering::Relaxed);
        DRAW_CALLS.store(0, Ordering::Relaxed);
        RENDER_PASSES.store(0, Ordering::Relaxed);
        STATE_BINDS.store(0, Ordering::Relaxed);
        STATE_BIND_CACHE_HITS.store(0, Ordering::Relaxed);
    }

    pub fn snapshot() -> RendererHotPathSnapshot {
        RendererHotPathSnapshot {
            pipelines_created_in_frame: PIPELINES_CREATED.load(Ordering::Relaxed),
            glyph_rasters_in_frame: GLYPH_RASTERS.load(Ordering::Relaxed),
            gpu_mipmaps_generated: GPU_MIPMAPS_GENERATED.load(Ordering::Relaxed),
            draw_calls: DRAW_CALLS.load(Ordering::Relaxed),
            render_passes: RENDER_PASSES.load(Ordering::Relaxed),
            state_binds: STATE_BINDS.load(Ordering::Relaxed),
            state_bind_cache_hits: STATE_BIND_CACHE_HITS.load(Ordering::Relaxed),
        }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_pipeline_created() {
        PIPELINES_CREATED.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_glyph_raster() {
        GLYPH_RASTERS.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_gpu_mipmap() {
        GPU_MIPMAPS_GENERATED.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_draw_call() {
        DRAW_CALLS.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_render_pass() {
        RENDER_PASSES.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_state_bind() {
        STATE_BINDS.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn record_state_bind_hit() {
        STATE_BIND_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "test-harness"))]
mod imp {
    use super::RendererHotPathSnapshot;

    #[inline(always)]
    pub fn reset() {}

    #[inline(always)]
    pub fn snapshot() -> RendererHotPathSnapshot {
        RendererHotPathSnapshot::default()
    }

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_pipeline_created() {}

    #[inline(always)]
    pub(crate) fn record_glyph_raster() {}

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_gpu_mipmap() {}

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_draw_call() {}

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_render_pass() {}

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_state_bind() {}

    #[cfg(feature = "gpu")]
    #[inline(always)]
    pub(crate) fn record_state_bind_hit() {}
}

pub(crate) use imp::record_glyph_raster;
#[cfg(feature = "gpu")]
pub(crate) use imp::{
    record_draw_call, record_gpu_mipmap, record_pipeline_created, record_render_pass,
    record_state_bind, record_state_bind_hit,
};
pub use imp::{reset as reset_renderer_hot_path_counters, snapshot as renderer_hot_path_counters};
