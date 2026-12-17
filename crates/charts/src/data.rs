//! Structure-of-Arrays (SoA) columnar series buffers and revision-tracked dataset storage.

use crate::ids::SeriesId;
use crate::scale::Domain;
use krui_style::Color;

/// High-density 2-column `(x, y)` buffer backed by contiguous parallel `Vec<f64>` storage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XyColumns {
    /// Independent X coordinates (typically monotonic ascending timestamps or indices).
    pub x: Vec<f64>,
    /// Dependent Y values (`NaN` represents gaps / warm-up regions).
    pub y: Vec<f64>,
    /// Monotonically incremented revision counter whenever rows mutate.
    pub revision: u64,
}

impl XyColumns {
    /// Creates an `XyColumns` buffer verifying equal length (`min(x.len(), y.len())`).
    pub fn new(mut x: Vec<f64>, mut y: Vec<f64>) -> Self {
        let len = x.len().min(y.len());
        x.truncate(len);
        y.truncate(len);
        Self { x, y, revision: 1 }
    }

    /// Appends a single `(x, y)` sample in-place without cloning existing rows.
    pub fn append(&mut self, x: f64, y: f64) {
        self.x.push(x);
        self.y.push(y);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Trims oldest samples in-place so at most `max_len` latest points remain.
    pub fn retain_latest(&mut self, max_len: usize) {
        let mut trimmed = trim_to_max(&mut self.x, max_len);
        trimmed |= trim_to_max(&mut self.y, max_len);
        if trimmed {
            self.revision = self.revision.wrapping_add(1);
        }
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

/// High-density financial OHLCV buffer stored as contiguous Structure-of-Arrays vectors.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OhlcColumns {
    /// Monotonic ascending timestamp / bar index vector.
    pub time: Vec<f64>,
    /// Bar open price.
    pub open: Vec<f64>,
    /// Bar high price.
    pub high: Vec<f64>,
    /// Bar low price.
    pub low: Vec<f64>,
    /// Bar close price.
    pub close: Vec<f64>,
    /// Traded volume.
    pub volume: Vec<f64>,
    /// Monotonically incremented revision counter whenever bars append or update.
    pub revision: u64,
}

impl OhlcColumns {
    /// Creates a length-consistent `OhlcColumns` buffer.
    pub fn new(
        mut time: Vec<f64>,
        mut open: Vec<f64>,
        mut high: Vec<f64>,
        mut low: Vec<f64>,
        mut close: Vec<f64>,
        mut volume: Vec<f64>,
    ) -> Self {
        let len = [
            time.len(),
            open.len(),
            high.len(),
            low.len(),
            close.len(),
            volume.len(),
        ]
        .into_iter()
        .min()
        .unwrap_or(0);
        time.truncate(len);
        open.truncate(len);
        high.truncate(len);
        low.truncate(len);
        close.truncate(len);
        volume.truncate(len);
        Self {
            time,
            open,
            high,
            low,
            close,
            volume,
            revision: 1,
        }
    }

    /// Appends a new completed or opening OHLCV bar.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public OHLCV bar appender takes standard (time, O, H, L, C, volume) fields"
    )]
    pub fn append(&mut self, time: f64, open: f64, high: f64, low: f64, close: f64, volume: f64) {
        self.time.push(time);
        self.open.push(open);
        self.high.push(high);
        self.low.push(low);
        self.close.push(close);
        self.volume.push(volume);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Trims oldest bars in-place so at most `max_len` latest bars remain.
    pub fn retain_latest(&mut self, max_len: usize) {
        let mut trimmed = trim_to_max(&mut self.time, max_len);
        trimmed |= trim_to_max(&mut self.open, max_len);
        trimmed |= trim_to_max(&mut self.high, max_len);
        trimmed |= trim_to_max(&mut self.low, max_len);
        trimmed |= trim_to_max(&mut self.close, max_len);
        trimmed |= trim_to_max(&mut self.volume, max_len);
        if trimmed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Updates the current open bar's `high`, `low`, `close`, and `volume` on a live market tick.
    pub fn update_last(&mut self, price: f64, delta_volume: f64) {
        let Some(last_c) = self.close.last_mut() else {
            return;
        };
        *last_c = price;
        if let Some(last_h) = self.high.last_mut() {
            *last_h = last_h.max(price);
        }
        if let Some(last_l) = self.low.last_mut() {
            *last_l = last_l.min(price);
        }
        if let Some(last_v) = self.volume.last_mut() {
            *last_v = (*last_v + delta_volume).max(0.0);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Number of stored OHLC bars.
    pub fn len(&self) -> usize {
        [
            self.time.len(),
            self.open.len(),
            self.high.len(),
            self.low.len(),
            self.close.len(),
            self.volume.len(),
        ]
        .into_iter()
        .min()
        .unwrap_or(0)
    }

    /// Returns `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// X-axis `[min_time, max_time]` domain.
    pub fn x_bounds(&self) -> Option<Domain> {
        slice_bounds(&self.time)
    }

    /// Price `[min_low, max_high]` across visible bar indices `range`.
    pub fn price_bounds_in(&self, range: std::ops::Range<usize>) -> Option<(f64, f64)> {
        let lo = slice_bounds_range(&self.low, range.clone())?.0;
        let hi = slice_bounds_range(&self.high, range)?.1;
        Some((lo, hi))
    }

    /// Volume `[0, max_volume]` across visible bar indices `range`.
    pub fn volume_bounds_in(&self, range: std::ops::Range<usize>) -> Option<(f64, f64)> {
        let (_, max_v) = slice_bounds_range(&self.volume, range)?;
        Some((0.0, max_v.max(1.0)))
    }
}

/// Columnar `[upper, lower]` envelope series (e.g., Bollinger Bands or confidence intervals).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BandColumns {
    /// X coordinates.
    pub x: Vec<f64>,
    /// Upper boundary values.
    pub upper: Vec<f64>,
    /// Lower boundary values.
    pub lower: Vec<f64>,
    /// Revision counter.
    pub revision: u64,
}

impl BandColumns {
    /// Creates a length-consistent `BandColumns` buffer.
    pub fn new(mut x: Vec<f64>, mut upper: Vec<f64>, mut lower: Vec<f64>) -> Self {
        let len = x.len().min(upper.len()).min(lower.len());
        x.truncate(len);
        upper.truncate(len);
        lower.truncate(len);
        Self {
            x,
            upper,
            lower,
            revision: 1,
        }
    }

    /// Appends a single `(x, upper, lower)` sample in-place.
    pub fn append(&mut self, x: f64, upper: f64, lower: f64) {
        self.x.push(x);
        self.upper.push(upper);
        self.lower.push(lower);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Trims oldest band samples in-place so at most `max_len` latest points remain.
    pub fn retain_latest(&mut self, max_len: usize) {
        let mut trimmed = trim_to_max(&mut self.x, max_len);
        trimmed |= trim_to_max(&mut self.upper, max_len);
        trimmed |= trim_to_max(&mut self.lower, max_len);
        if trimmed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Number of band points.
    pub fn len(&self) -> usize {
        self.x.len().min(self.upper.len()).min(self.lower.len())
    }

    /// Returns `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// X-axis domain.
    pub fn x_bounds(&self) -> Option<Domain> {
        slice_bounds(&self.x)
    }

    /// Combined `[min_lower, max_upper]` over `range`.
    pub fn y_bounds_in(&self, range: std::ops::Range<usize>) -> Option<(f64, f64)> {
        let lo = slice_bounds_range(&self.lower, range.clone())?.0;
        let hi = slice_bounds_range(&self.upper, range)?.1;
        Some((lo, hi))
    }
}

/// Row-major matrix grid for heatmap series.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeatmapGrid {
    /// Column labels (X axis).
    pub x_labels: Vec<String>,
    /// Row labels (Y axis).
    pub y_labels: Vec<String>,
    /// Row-major cell values (`row * cols + col`).
    pub values: Vec<f64>,
    /// Row count.
    pub rows: usize,
    /// Column count.
    pub cols: usize,
    /// Revision counter.
    pub revision: u64,
}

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

/// Multi-axis polygon data for Radar / Spider charts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadarData {
    /// Shared dimension labels around the perimeter.
    pub axes: Vec<String>,
    /// Numeric values aligned with `axes`.
    pub values: Vec<f64>,
    /// Optional explicit normalization ceiling (defaults to max across visible radar series).
    pub max_value: Option<f64>,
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
            Self::Heatmap(g) => g.values.len(),
            Self::Pie(s) => s.len(),
            Self::Radar(r) => r.values.len(),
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
    /// Contiguous series data slots aligned with `SeriesId(index)`.
    pub series: Vec<SeriesData>,
    /// Global dataset revision incremented on structural edits or live ticks.
    pub revision: u64,
}

impl ChartDataset {
    /// Creates an empty dataset.
    pub fn new() -> Self {
        Self::default()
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

fn slice_bounds(slice: &[f64]) -> Option<Domain> {
    let (lo, hi) = slice_bounds_range(slice, 0..slice.len())?;
    Some(Domain::normalized(lo, hi))
}

fn slice_bounds_range(slice: &[f64], range: std::ops::Range<usize>) -> Option<(f64, f64)> {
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

fn trim_to_max(vec: &mut Vec<f64>, max_len: usize) -> bool {
    if vec.len() > max_len {
        let excess = vec.len() - max_len;
        vec.drain(..excess);
        return true;
    }
    false
}
