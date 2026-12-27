//! Viewport zoom/pan state and interactive cursor/hover state separated by update frequency.

use crate::data::{ChartDataset, SeriesData};
use crate::ids::{PaneId, SeriesId};
use crate::scale::Domain;
use crate::style::SeriesSpec;
use krui_ui_types::Size;

/// Interactive hover target summary returned by hit testing.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverHit {
    /// Active pane containing the hovered mark.
    pub pane: PaneId,
    /// Primary matched series ID.
    pub series: SeriesId,
    /// Matched index within the series or category axis.
    pub index: usize,
    /// Nearest X data coordinate.
    pub x_value: f64,
    /// Primary Y data coordinate.
    pub y_value: f64,
    /// Screen-space anchor X of the matched point/bar center.
    pub anchor_px: [f32; 2],
}

/// Distinguishes plot drag-panning from interactive overview minimap window operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportDragKind {
    /// Dragging across a cartesian plot pane to pan horizontally.
    PlotPan,
    /// Sliding the visible viewport box inside the overview minimap.
    MinimapMove,
    /// Resizing the left boundary handle of the minimap selection window.
    MinimapResizeLeft,
    /// Resizing the right boundary handle of the minimap selection window.
    MinimapResizeRight,
}

/// Active horizontal drag state for plot panning or minimap window dragging/resizing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportDragState {
    /// Active drag interaction kind.
    pub kind: ViewportDragKind,
    /// Initial pointer coordinate along the active axis (`px`).
    pub start_px: f32,
    /// Captured X domain at drag initiation.
    pub start_domain: Domain,
    /// Pixel span of the dragged pane's domain axis (`>= 1.0`).
    pub(crate) plot_span: f32,
    /// `true` once pointer exceeded drag dead-zone or clicked outside minimap window.
    pub moved: bool,
}

/// Synchronized horizontal X-axis zoom & pan state shared across all panes in a chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportState {
    /// Visible `[min_x, max_x]` range.
    pub x_domain: Domain,
    /// Complete extent `[full_min_x, full_max_x]` for auto-fit reset and zoom clamping.
    pub full_x_domain: Domain,
    /// `true` once `x_domain` has been seeded from dataset bounds.
    pub initialized: bool,
    /// Latest measured stage size in logical pixels.
    pub canvas_size: Size,
    /// Active drag state for plot panning or minimap interactions.
    pub drag_anchor: Option<ViewportDragState>,
    /// Last pointer click timestamp / counter helper for reset detection.
    pub revision: u64,
}

impl Default for ViewportState {
    fn default() -> Self {
        Self {
            x_domain: Domain::default(),
            full_x_domain: Domain::default(),
            initialized: false,
            canvas_size: Size::new(640.0, 360.0),
            drag_anchor: None,
            revision: 0,
        }
    }
}

impl ViewportState {
    /// Updates full dataset bounds and initializes visible range if uninitialized.
    pub fn sync_full_domain(&mut self, full: Domain) {
        let old_full = self.full_x_domain;
        self.full_x_domain = full;
        if !self.initialized {
            self.x_domain = full;
            self.initialized = true;
            self.revision = self.revision.wrapping_add(1);
            return;
        }
        // If viewport was pinned to the right edge (auto-follow live stream), keep right edge aligned.
        let at_right = (self.x_domain.max() - old_full.max()).abs() <= old_full.span() * 0.015;
        if at_right && full.max() > old_full.max() {
            let span = self.x_domain.span().min(full.span());
            self.x_domain = Domain::normalized(full.max() - span, full.max());
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Zooms X range anchored cleanly under normalized horizontal fraction `anchor_frac in 0..=1`.
    pub fn zoom_at_anchor(&mut self, anchor_frac: f32, zoom_factor: f64) {
        if !self.initialized
            || !anchor_frac.is_finite()
            || !zoom_factor.is_finite()
            || zoom_factor <= 0.0
        {
            return;
        }
        let frac = (anchor_frac as f64).clamp(0.0, 1.0);
        let full_span = self.full_x_domain.span();
        let min_span = (full_span * 0.002).max(1e-6);
        let cur_span = self.x_domain.span();
        let new_span = (cur_span * zoom_factor).clamp(min_span, full_span);
        let anchor_x = self.x_domain.min() + cur_span * frac;
        let mut lo = anchor_x - new_span * frac;
        let mut hi = lo + new_span;
        if lo < self.full_x_domain.min() {
            lo = self.full_x_domain.min();
            hi = (lo + new_span).min(self.full_x_domain.max());
        }
        if hi > self.full_x_domain.max() {
            hi = self.full_x_domain.max();
            lo = (hi - new_span).max(self.full_x_domain.min());
        }
        self.x_domain = Domain::normalized(lo, hi);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Returns `true` when the visible X range is zoomed noticeably inside `full_x_domain`.
    pub fn is_zoomed(&self) -> bool {
        self.initialized
            && self.full_x_domain.span() > 1e-9
            && self.x_domain.span() < self.full_x_domain.span() * 0.995
    }

    /// Pans visible X domain horizontally by `delta_data`, clamped cleanly inside `full_x_domain`.
    pub fn pan_by_data(&mut self, delta_data: f64) {
        if !self.initialized || !delta_data.is_finite() {
            return;
        }
        let full_lo = self.full_x_domain.min();
        let full_hi = self.full_x_domain.max();
        let span = self.x_domain.span().min(self.full_x_domain.span());
        let max_lo = (full_hi - span).max(full_lo);
        let lo = (self.x_domain.min() + delta_data).clamp(full_lo, max_lo);
        self.x_domain = Domain::normalized(lo, (lo + span).min(full_hi));
        self.revision = self.revision.wrapping_add(1);
    }

    /// Pans visible X domain horizontally by `frac_of_visible` (`+` right, `-` left).
    pub fn pan_by_fraction(&mut self, frac_of_visible: f64) {
        if !frac_of_visible.is_finite() {
            return;
        }
        self.pan_by_data(self.x_domain.span() * frac_of_visible);
    }

    /// Sets explicit `[lo, hi]` window edges clamped within `full_x_domain` and `min_span`.
    pub fn set_window_edges(&mut self, lo_in: f64, hi_in: f64) {
        if !self.initialized || !lo_in.is_finite() || !hi_in.is_finite() {
            return;
        }
        let full_lo = self.full_x_domain.min();
        let full_hi = self.full_x_domain.max();
        let full_span = self.full_x_domain.span();
        let min_span = (full_span * 0.002).max(1e-6).min(full_span);
        let mut lo = lo_in.clamp(full_lo, (full_hi - min_span).max(full_lo));
        let mut hi = hi_in.clamp((lo + min_span).min(full_hi), full_hi);
        if hi - lo < min_span {
            lo = (hi - min_span).max(full_lo);
            hi = (lo + min_span).min(full_hi);
        }
        self.x_domain = Domain::normalized(lo, hi);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Pans visible domain horizontally starting from a recorded drag anchor.
    pub fn pan_from_anchor(&mut self, cur_x_px: f32, plot_w: f32) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        if !cur_x_px.is_finite() || !plot_w.is_finite() || plot_w <= 1.0 {
            return;
        }
        let dx_data =
            ((anchor.start_px - cur_x_px) as f64 / plot_w as f64) * anchor.start_domain.span();
        let span = anchor.start_domain.span();
        let max_lo = (self.full_x_domain.max() - span).max(self.full_x_domain.min());
        let lo = (anchor.start_domain.min() + dx_data).clamp(self.full_x_domain.min(), max_lo);
        self.x_domain = Domain::normalized(lo, (lo + span).min(self.full_x_domain.max()));
        self.revision = self.revision.wrapping_add(1);
    }

    /// Applies an active overview minimap drag (`Move` or `ResizeLeft`/`ResizeRight`).
    pub fn apply_minimap_drag(&mut self, cur_px: f32, bar_x: f32, bar_w: f32) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        if !cur_px.is_finite()
            || !bar_x.is_finite()
            || !bar_w.is_finite()
            || bar_w <= 1.0
            || !self.initialized
        {
            return;
        }
        let full_span = self.full_x_domain.span();
        let cursor_frac = ((cur_px - bar_x) / bar_w).clamp(0.0, 1.0) as f64;
        let cursor_data = self.full_x_domain.min() + cursor_frac * full_span;
        match anchor.kind {
            ViewportDragKind::PlotPan => {}
            ViewportDragKind::MinimapMove => {
                let d_data = ((cur_px - anchor.start_px) as f64 / bar_w as f64) * full_span;
                let span = anchor.start_domain.span();
                let max_lo = (self.full_x_domain.max() - span).max(self.full_x_domain.min());
                let lo =
                    (anchor.start_domain.min() + d_data).clamp(self.full_x_domain.min(), max_lo);
                self.x_domain = Domain::normalized(lo, (lo + span).min(self.full_x_domain.max()));
                self.revision = self.revision.wrapping_add(1);
            }
            ViewportDragKind::MinimapResizeLeft => {
                self.set_window_edges(cursor_data, anchor.start_domain.max());
            }
            ViewportDragKind::MinimapResizeRight => {
                self.set_window_edges(anchor.start_domain.min(), cursor_data);
            }
        }
    }

    /// Resets visible domain to show the entire dataset extent.
    pub fn auto_fit(&mut self) {
        self.x_domain = self.full_x_domain;
        self.drag_anchor = None;
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Fast-changing pointer hover state decoupled from immutable data buffers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InteractionState {
    /// Latest cursor coordinate relative to canvas top-left (`None` outside or idle).
    pub cursor_px: Option<[f32; 2]>,
    /// Active hover result matching crosshair / nearest point.
    pub active_hit: Option<HoverHit>,
}

/// Computes the combined X domain `[min_x, max_x]` over all visible cartesian series.
pub fn compute_full_x_domain(
    series: &[SeriesSpec],
    dataset: &ChartDataset,
    x_categories: &[String],
) -> Domain {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut has_heatmap = false;
    for spec in series {
        if !spec.visibility.is_visible() {
            continue;
        }
        match dataset.get(spec.id) {
            Some(SeriesData::Xy(col)) => {
                if let Some(d) = col.x_bounds() {
                    lo = lo.min(d.min());
                    hi = hi.max(d.max());
                }
            }
            Some(SeriesData::Ohlc(ohlc)) => {
                if let Some(d) = ohlc.x_bounds() {
                    lo = lo.min(d.min());
                    hi = hi.max(d.max());
                }
            }
            Some(SeriesData::Band(band)) => {
                if let Some(d) = band.x_bounds() {
                    lo = lo.min(d.min());
                    hi = hi.max(d.max());
                }
            }
            Some(SeriesData::Heatmap(g)) => {
                has_heatmap = true;
                lo = lo.min(-0.5);
                hi = hi.max((g.cols().max(1) as f64) - 0.5);
            }
            Some(SeriesData::Pie(_)) | Some(SeriesData::Radar(_)) | None => {}
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        if !x_categories.is_empty() {
            return Domain::normalized(-0.5, (x_categories.len() as f64) - 0.5);
        }
        return Domain::normalized(0.0, 10.0);
    }
    if !x_categories.is_empty() && !has_heatmap {
        Domain::normalized(lo - 0.5, hi + 0.5)
    } else {
        Domain::normalized(lo, hi)
    }
}
