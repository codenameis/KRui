//! Scratch buffer pool reused across rendered frames to minimize hot-path heap allocations.

use krui_style::Color;
use krui_ui_types::{BatchMarker, BatchRect, BatchSegment};

/// Pixel-bucket merged OHLCV candle ready for batched rectangle & wick emission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergedOhlc {
    /// Bucket representative X coordinate in logical pixels.
    pub x_px: f32,
    /// Candle body width in logical pixels.
    pub width_px: f32,
    /// Bucket opening price (`open` of first bar).
    pub open: f64,
    /// Bucket highest price (`max(high)`).
    pub high: f64,
    /// Bucket lowest price (`min(low)`).
    pub low: f64,
    /// Bucket closing price (`close` of last bar).
    pub close: f64,
    /// Bucket total volume (`sum(volume)`).
    pub volume: f64,
    /// First raw dataset index represented by this bucket.
    pub first_index: usize,
    /// Last raw dataset index represented by this bucket.
    pub last_index: usize,
}

/// Persistent frame-reusable scratch buffers owned via `Signal<Cell<RenderScratch>>`.
#[derive(Clone, Debug, Default)]
pub struct RenderScratch {
    /// Batched solid rectangles (`bars`, `candles`, `heatmaps`, `badges`).
    pub rects: Vec<BatchRect>,
    /// Batched independent segments (`grid`, `wicks`, `ticks`, `reference lines`).
    pub segments: Vec<BatchSegment>,
    /// Projected polyline points in logical pixel space.
    pub points: Vec<[f32; 2]>,
    /// Curve/envelope scratch points used by `StepAfter`, `MonotoneCubic`, and `Band`.
    pub aux_points: Vec<[f32; 2]>,
    /// Lower envelope points used by area/band polygons.
    pub lower_points: Vec<[f32; 2]>,
    /// Batched marker instances.
    pub markers: Vec<BatchMarker>,
    /// Pixel-bucket merged OHLC bars.
    pub ohlc_buckets: Vec<MergedOhlc>,
    /// Local extrema index candidates for `MarkerVisibility::ExtremaOnly`.
    pub extrema_indices: Vec<usize>,
    /// Contiguous finite `[start, end)` point runs split at `NaN` gaps.
    pub poly_runs: Vec<(usize, usize)>,
}

impl RenderScratch {
    /// Clears slice lengths while preserving all heap capacities for zero-alloc subsequent frames.
    pub fn clear_frame(&mut self) {
        self.rects.clear();
        self.segments.clear();
        self.points.clear();
        self.aux_points.clear();
        self.lower_points.clear();
        self.markers.clear();
        self.ohlc_buckets.clear();
        self.extrema_indices.clear();
        self.poly_runs.clear();
    }

    /// Takes ownership out of an `std::cell::Cell<RenderScratch>`, keeping capacities reusable.
    pub fn clear_points_and_runs(&mut self) {
        self.points.clear();
        self.aux_points.clear();
        self.lower_points.clear();
        self.poly_runs.clear();
    }
}

/// Returns neutral zero-allocation color helper unused fallback checker.
pub const fn transparent_color() -> Color {
    Color::TRANSPARENT
}
