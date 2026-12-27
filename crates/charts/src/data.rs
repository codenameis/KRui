//! Structure-of-Arrays (SoA) columnar series buffers and revision-tracked dataset storage.

use crate::ids::SeriesId;
use crate::scale::Domain;
use krui_style::Color;

pub(crate) fn is_monotonic_finite(xs: &[f64]) -> bool {
    xs.first().is_none_or(|v| v.is_finite())
        && xs
            .windows(2)
            .all(|w| w[0].is_finite() && w[1].is_finite() && w[0] <= w[1])
}

/// High-density 2-column `(x, y)` buffer backed by contiguous parallel `Vec<f64>` storage.
#[derive(Clone, Debug, PartialEq)]
pub struct XyColumns {
    x: Vec<f64>,
    y: Vec<f64>,
    is_sorted_finite: bool,
    revision: u64,
}

impl Default for XyColumns {
    fn default() -> Self {
        Self {
            x: Vec::new(),
            y: Vec::new(),
            is_sorted_finite: true,
            revision: 0,
        }
    }
}

impl XyColumns {
    /// Creates an `XyColumns` buffer verifying equal length (`min(x.len(), y.len())`).
    pub fn new(mut x: Vec<f64>, mut y: Vec<f64>) -> Self {
        let len = x.len().min(y.len());
        x.truncate(len);
        y.truncate(len);
        let is_sorted_finite = is_monotonic_finite(&x);
        Self {
            x,
            y,
            is_sorted_finite,
            revision: 1,
        }
    }

    /// Appends a single `(x, y)` sample in-place without cloning existing rows.
    pub fn append(&mut self, x: f64, y: f64) {
        self.is_sorted_finite =
            self.is_sorted_finite && x.is_finite() && self.x.last().is_none_or(|&prev| prev <= x);
        self.x.push(x);
        self.y.push(y);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Trims oldest samples in-place so at most `max_len` latest points remain.
    pub fn retain_latest(&mut self, max_len: usize) {
        let mut trimmed = trim_to_max(&mut self.x, max_len);
        trimmed |= trim_to_max(&mut self.y, max_len);
        if trimmed {
            if !self.is_sorted_finite {
                self.is_sorted_finite = is_monotonic_finite(&self.x);
            }
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Returns `true` when every stored X value is finite and sorted non-decreasing.
    #[inline]
    pub fn is_x_sorted_finite(&self) -> bool {
        self.is_sorted_finite
    }

    /// Updates the final point in-place (ideal for live tick streaming on the latest bar).
    pub fn update_last(&mut self, y: f64) {
        if let Some(last) = self.y.last_mut() {
            *last = y;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Number of stored points.
    pub fn len(&self) -> usize {
        self.x.len().min(self.y.len())
    }

    /// Equal-length slice of X coordinates.
    pub fn x(&self) -> &[f64] {
        &self.x[..self.len()]
    }

    /// Equal-length slice of Y values.
    pub fn y(&self) -> &[f64] {
        &self.y[..self.len()]
    }

    /// Monotonically incremented revision counter.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Overall `[min_x, max_x]` domain across finite X coordinates.
    pub fn x_bounds(&self) -> Option<Domain> {
        slice_bounds(&self.x)
    }

    /// Finite `[min_y, max_y]` domain restricted to index range `start..end`.
    pub fn y_bounds_in(&self, range: std::ops::Range<usize>) -> Option<(f64, f64)> {
        slice_bounds_range(&self.y, range)
    }
}

mod heatmap_radar;
mod ohlc_band;
pub use self::heatmap_radar::{HeatmapGrid, RadarData};
pub use self::ohlc_band::{BandColumns, OhlcColumns};

/// Single category slice for Pie / Donut charts.
#[derive(Clone, Debug, PartialEq)]
pub struct PieSlice {
    /// Slice display name.
    pub label: String,
    /// Positive numeric value.
    pub value: f64,
    /// Optional explicit fill color (falls back to theme palette when `None`).
    pub color: Option<Color>,
}

impl PieSlice {
    /// Returns `value` when finite and positive, otherwise `0.0`.
    #[inline]
    pub(crate) fn finite_positive_value(&self) -> f64 {
        if self.value.is_finite() && self.value > 0.0 {
            self.value
        } else {
            0.0
        }
    }
}

/// Closed heterogeneous series storage enum (zero heap boxing / trait objects).
#[derive(Clone, Debug, PartialEq)]
pub enum SeriesData {
    /// Two-column `(x, y)` series (line, area, bar, scatter, volume bars).
    Xy(XyColumns),
    /// Financial OHLCV candlestick/bar series.
    Ohlc(OhlcColumns),
    /// Upper/lower shaded range band.
    Band(BandColumns),
    /// Categorical 2D heatmap matrix.
    Heatmap(HeatmapGrid),
    /// Pie / Donut slice collection.
    Pie(Vec<PieSlice>),
    /// Radar / Spider polygon coordinates.
    Radar(RadarData),
}

impl SeriesData {
    /// Number of primary elements/rows in the series.
    pub fn len(&self) -> usize {
        match self {
            Self::Xy(c) => c.len(),
            Self::Ohlc(c) => c.len(),
            Self::Band(c) => c.len(),
            Self::Heatmap(g) => g.values().len(),
            Self::Pie(s) => s.len(),
            Self::Radar(r) => r.values().len(),
        }
    }

    /// Returns `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Flat SoA dataset store indexed directly by [`SeriesId`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartDataset {
    series: Vec<SeriesData>,
    revision: u64,
}

impl ChartDataset {
    /// Creates an empty dataset.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read-only slice of all stored series aligned with `SeriesId(index)`.
    pub fn series(&self) -> &[SeriesData] {
        &self.series
    }

    /// Number of stored series.
    pub fn len(&self) -> usize {
        self.series.len()
    }

    /// Returns `true` when no series have been pushed.
    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    /// Monotonically incremented global revision counter.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Inserts `data` and returns its [`SeriesId`].
    pub fn push_series(&mut self, data: SeriesData) -> SeriesId {
        let id = SeriesId::new(self.series.len() as u32);
        self.series.push(data);
        self.revision = self.revision.wrapping_add(1);
        id
    }

    /// Returns an immutable reference to series `id`.
    pub fn get(&self, id: SeriesId) -> Option<&SeriesData> {
        self.series.get(id.index())
    }

    /// Returns a mutable reference to series `id` and bumps dataset revision.
    pub fn get_mut(&mut self, id: SeriesId) -> Option<&mut SeriesData> {
        self.revision = self.revision.wrapping_add(1);
        self.series.get_mut(id.index())
    }

    /// Appends an `(x, y)` point onto an `Xy` series cleanly.
    pub fn append_xy(&mut self, id: SeriesId, x: f64, y: f64) {
        if let Some(SeriesData::Xy(col)) = self.series.get_mut(id.index()) {
            col.append(x, y);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Updates the final OHLC bar of an `Ohlc` series on a live market tick.
    pub fn update_last_ohlc(&mut self, id: SeriesId, price: f64, delta_volume: f64) {
        if let Some(SeriesData::Ohlc(ohlc)) = self.series.get_mut(id.index()) {
            ohlc.update_last(price, delta_volume);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Bumps global revision explicitly.
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

pub(super) fn slice_bounds(slice: &[f64]) -> Option<Domain> {
    let (lo, hi) = slice_bounds_range(slice, 0..slice.len())?;
    Some(Domain::normalized(lo, hi))
}

pub(super) fn slice_bounds_range(
    slice: &[f64],
    range: std::ops::Range<usize>,
) -> Option<(f64, f64)> {
    let end = range.end.min(slice.len());
    let start = range.start.min(end);
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &v in &slice[start..end] {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

pub(super) fn trim_to_max(vec: &mut Vec<f64>, max_len: usize) -> bool {
    if vec.len() > max_len {
        let excess = vec.len() - max_len;
        vec.drain(..excess);
        return true;
    }
    false
}
