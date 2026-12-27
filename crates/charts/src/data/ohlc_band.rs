//! Columnar OHLCV candlestick and upper/lower range band data buffers.

use super::{is_monotonic_finite, slice_bounds, slice_bounds_range, trim_to_max};
use crate::scale::Domain;

const HA_CHECKPOINT_STRIDE: usize = 64;

fn compute_ha_pair(o: f64, h: f64, l: f64, c: f64, prev: Option<(f64, f64)>) -> Option<(f64, f64)> {
    if !(o.is_finite() && h.is_finite() && l.is_finite() && c.is_finite()) {
        return prev;
    }
    let ha_close = 0.25 * (o + h + l + c);
    let ha_open = match prev {
        Some((po, pc)) if po.is_finite() && pc.is_finite() => 0.5 * (po + pc),
        _ => 0.5 * (o + c),
    };
    Some((ha_open, ha_close))
}

/// High-density financial OHLCV buffer stored as contiguous Structure-of-Arrays vectors.
#[derive(Clone, Debug, PartialEq)]
pub struct OhlcColumns {
    time: Vec<f64>,
    open: Vec<f64>,
    high: Vec<f64>,
    low: Vec<f64>,
    close: Vec<f64>,
    volume: Vec<f64>,
    ha_checkpoints: Vec<(f64, f64)>,
    ha_prev_to_last: Option<(f64, f64)>,
    ha_last: Option<(f64, f64)>,
    is_sorted_finite: bool,
    revision: u64,
}

impl Default for OhlcColumns {
    fn default() -> Self {
        Self {
            time: Vec::new(),
            open: Vec::new(),
            high: Vec::new(),
            low: Vec::new(),
            close: Vec::new(),
            volume: Vec::new(),
            ha_checkpoints: Vec::new(),
            ha_prev_to_last: None,
            ha_last: None,
            is_sorted_finite: true,
            revision: 0,
        }
    }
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
        let is_sorted_finite = is_monotonic_finite(&time);
        let mut out = Self {
            time,
            open,
            high,
            low,
            close,
            volume,
            ha_checkpoints: Vec::new(),
            ha_prev_to_last: None,
            ha_last: None,
            is_sorted_finite,
            revision: 1,
        };
        out.rebuild_ha_checkpoints();
        out
    }

    fn rebuild_ha_checkpoints(&mut self) {
        let len = self.len();
        self.ha_checkpoints.clear();
        self.ha_prev_to_last = None;
        self.ha_last = None;
        let mut prev: Option<(f64, f64)> = None;
        for i in 0..len {
            let next =
                compute_ha_pair(self.open[i], self.high[i], self.low[i], self.close[i], prev);
            if i + 1 == len {
                self.ha_prev_to_last = prev;
                self.ha_last = next;
            }
            if i.is_multiple_of(HA_CHECKPOINT_STRIDE) {
                self.ha_checkpoints
                    .push(next.unwrap_or((f64::NAN, f64::NAN)));
            }
            prev = next;
        }
    }

    pub(crate) fn heikin_ashi_seed_before(&self, idx: usize) -> (usize, Option<(f64, f64)>) {
        if idx == 0 {
            return (0, None);
        }
        let cp_idx = (idx - 1) / HA_CHECKPOINT_STRIDE;
        let Some(&(po, pc)) = self.ha_checkpoints.get(cp_idx) else {
            return (0, None);
        };
        let seed = (po.is_finite() && pc.is_finite()).then_some((po, pc));
        (cp_idx * HA_CHECKPOINT_STRIDE + 1, seed)
    }

    /// Appends a new completed or opening OHLCV bar (`ohlc = [open, high, low, close]`).
    pub fn append(&mut self, time: f64, [open, high, low, close]: [f64; 4], volume: f64) {
        self.is_sorted_finite = self.is_sorted_finite
            && time.is_finite()
            && self.time.last().is_none_or(|&prev| prev <= time);
        let idx = self.time.len();
        self.time.push(time);
        self.open.push(open);
        self.high.push(high);
        self.low.push(low);
        self.close.push(close);
        self.volume.push(volume);
        let next = compute_ha_pair(open, high, low, close, self.ha_last);
        self.ha_prev_to_last = self.ha_last;
        self.ha_last = next;
        if idx.is_multiple_of(HA_CHECKPOINT_STRIDE) {
            self.ha_checkpoints
                .push(next.unwrap_or((f64::NAN, f64::NAN)));
        }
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
            if !self.is_sorted_finite {
                self.is_sorted_finite = is_monotonic_finite(&self.time);
            }
            self.rebuild_ha_checkpoints();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Returns `true` when every stored timestamp is finite and sorted non-decreasing.
    #[inline]
    pub fn is_time_sorted_finite(&self) -> bool {
        self.is_sorted_finite
    }

    /// Updates the current open bar's `high`, `low`, `close`, and `volume` on a live market tick.
    pub fn update_last(&mut self, price: f64, delta_volume: f64) {
        if !price.is_finite() {
            return;
        }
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
        if delta_volume.is_finite() {
            if let Some(last_v) = self.volume.last_mut() {
                *last_v = (*last_v + delta_volume).max(0.0);
            }
        }
        let len = self.len();
        if len > 0 {
            let last_i = len - 1;
            let next = compute_ha_pair(
                self.open[last_i],
                self.high[last_i],
                self.low[last_i],
                self.close[last_i],
                self.ha_prev_to_last,
            );
            self.ha_last = next;
            if last_i.is_multiple_of(HA_CHECKPOINT_STRIDE) {
                if let Some(slot) = self.ha_checkpoints.get_mut(last_i / HA_CHECKPOINT_STRIDE) {
                    *slot = next.unwrap_or((f64::NAN, f64::NAN));
                }
            }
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

    /// Equal-length slice of timestamps / bar indices.
    pub fn time(&self) -> &[f64] {
        &self.time[..self.len()]
    }

    /// Equal-length slice of open prices.
    pub fn open(&self) -> &[f64] {
        &self.open[..self.len()]
    }

    /// Equal-length slice of high prices.
    pub fn high(&self) -> &[f64] {
        &self.high[..self.len()]
    }

    /// Equal-length slice of low prices.
    pub fn low(&self) -> &[f64] {
        &self.low[..self.len()]
    }

    /// Equal-length slice of close prices.
    pub fn close(&self) -> &[f64] {
        &self.close[..self.len()]
    }

    /// Equal-length slice of volumes.
    pub fn volume(&self) -> &[f64] {
        &self.volume[..self.len()]
    }

    /// Monotonically incremented revision counter.
    pub fn revision(&self) -> u64 {
        self.revision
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
#[derive(Clone, Debug, PartialEq)]
pub struct BandColumns {
    x: Vec<f64>,
    upper: Vec<f64>,
    lower: Vec<f64>,
    is_sorted_finite: bool,
    revision: u64,
}

impl Default for BandColumns {
    fn default() -> Self {
        Self {
            x: Vec::new(),
            upper: Vec::new(),
            lower: Vec::new(),
            is_sorted_finite: true,
            revision: 0,
        }
    }
}

impl BandColumns {
    /// Creates a length-consistent `BandColumns` buffer.
    pub fn new(mut x: Vec<f64>, mut upper: Vec<f64>, mut lower: Vec<f64>) -> Self {
        let len = x.len().min(upper.len()).min(lower.len());
        x.truncate(len);
        upper.truncate(len);
        lower.truncate(len);
        let is_sorted_finite = is_monotonic_finite(&x);
        Self {
            x,
            upper,
            lower,
            is_sorted_finite,
            revision: 1,
        }
    }

    /// Appends a single `(x, upper, lower)` sample in-place.
    pub fn append(&mut self, x: f64, upper: f64, lower: f64) {
        self.is_sorted_finite =
            self.is_sorted_finite && x.is_finite() && self.x.last().is_none_or(|&prev| prev <= x);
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

    /// Number of band points.
    pub fn len(&self) -> usize {
        self.x.len().min(self.upper.len()).min(self.lower.len())
    }

    /// Equal-length slice of X coordinates.
    pub fn x(&self) -> &[f64] {
        &self.x[..self.len()]
    }

    /// Equal-length slice of upper envelope values.
    pub fn upper(&self) -> &[f64] {
        &self.upper[..self.len()]
    }

    /// Equal-length slice of lower envelope values.
    pub fn lower(&self) -> &[f64] {
        &self.lower[..self.len()]
    }

    /// Monotonically incremented revision counter.
    pub fn revision(&self) -> u64 {
        self.revision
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
