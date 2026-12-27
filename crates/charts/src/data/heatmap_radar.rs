//! Validated row-major heatmap grid and multi-axis radar dataset containers.

fn sanitize_grid(
    mut rows: usize,
    mut cols: usize,
    mut values: Vec<f64>,
) -> (usize, usize, Vec<f64>) {
    match rows.checked_mul(cols) {
        Some(expected) if values.len() >= expected => {
            values.truncate(expected);
        }
        _ if cols == 0 => {
            rows = 0;
            cols = 0;
            values.clear();
        }
        _ => {
            rows = values.len() / cols;
            values.truncate(rows.saturating_mul(cols));
        }
    }
    (rows, cols, values)
}

/// Row-major matrix grid for heatmap series (`rows * cols == values.len()`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeatmapGrid {
    x_labels: Vec<String>,
    y_labels: Vec<String>,
    values: Vec<f64>,
    rows: usize,
    cols: usize,
    revision: u64,
}

impl HeatmapGrid {
    /// Creates a validated `HeatmapGrid`, returning `Err` if `rows * cols != values.len()`.
    pub fn try_new(
        rows: usize,
        cols: usize,
        x_labels: Vec<String>,
        y_labels: Vec<String>,
        values: Vec<f64>,
    ) -> Result<Self, &'static str> {
        let Some(expected) = rows.checked_mul(cols) else {
            return Err("HeatmapGrid dimensions overflow usize");
        };
        if values.len() != expected {
            return Err("HeatmapGrid values length must equal rows * cols");
        }
        Ok(Self {
            x_labels,
            y_labels,
            values,
            rows,
            cols,
            revision: 1,
        })
    }

    /// Creates a `HeatmapGrid`, trimming rows/values to satisfy `rows * cols == values.len()`.
    pub fn new(
        rows: usize,
        cols: usize,
        x_labels: Vec<String>,
        y_labels: Vec<String>,
        values: Vec<f64>,
    ) -> Self {
        let (rows, cols, values) = sanitize_grid(rows, cols, values);
        Self {
            x_labels,
            y_labels,
            values,
            rows,
            cols,
            revision: 1,
        }
    }

    /// Assigns an explicit revision counter.
    #[must_use]
    pub const fn with_revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }

    /// Row count.
    #[inline]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Column count.
    #[inline]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Column labels (X axis).
    #[inline]
    pub fn x_labels(&self) -> &[String] {
        &self.x_labels
    }

    /// Row labels (Y axis).
    #[inline]
    pub fn y_labels(&self) -> &[String] {
        &self.y_labels
    }

    /// Row-major cell values (`row * cols + col`).
    #[inline]
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// Revision counter.
    #[inline]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns cell `(row, col)` if in bounds.
    #[inline]
    pub fn get(&self, row: usize, col: usize) -> Option<f64> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.values.get(row * self.cols + col).copied()
    }
}

/// Multi-axis polygon data for Radar / Spider charts (`axes.len() == values.len()`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadarData {
    axes: Vec<String>,
    values: Vec<f64>,
    max_value: Option<f64>,
}

impl RadarData {
    /// Creates a validated `RadarData`, checking matching lengths and positive finite `max_value`.
    pub fn try_new(
        axes: Vec<String>,
        values: Vec<f64>,
        max_value: Option<f64>,
    ) -> Result<Self, &'static str> {
        if axes.len() != values.len() {
            return Err("RadarData axes and values must have equal length");
        }
        if max_value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            return Err("RadarData max_value must be finite and positive");
        }
        Ok(Self {
            axes,
            values,
            max_value,
        })
    }

    /// Creates a `RadarData`, truncating to `min(axes.len(), values.len())` and sanitizing `max_value`.
    pub fn new(mut axes: Vec<String>, mut values: Vec<f64>, max_value: Option<f64>) -> Self {
        let len = axes.len().min(values.len());
        axes.truncate(len);
        values.truncate(len);
        Self {
            axes,
            values,
            max_value: max_value.filter(|v| v.is_finite() && *v > 0.0),
        }
    }

    /// Shared dimension labels around the perimeter.
    #[inline]
    pub fn axes(&self) -> &[String] {
        &self.axes
    }

    /// Numeric values aligned with `axes`.
    #[inline]
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// Optional explicit positive finite normalization ceiling.
    #[inline]
    pub const fn max_value(&self) -> Option<f64> {
        self.max_value
    }

    /// Number of aligned radar axes.
    #[inline]
    pub fn len(&self) -> usize {
        self.axes.len().min(self.values.len())
    }

    /// Returns `true` when empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
