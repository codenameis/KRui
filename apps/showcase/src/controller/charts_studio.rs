//! Showcase `Charts & Pivot Studio` controller covering 50k Financial, Style Pack, and BI Pivot demos.

use super::charts_demo_data::build_style_showcase_model;
use super::charts_live_and_3d::{
    append_live_ohlc_and_indicators, build_3d_demo_model, build_init_charts,
};
use krui::charts::*;
use krui::*;

/// Interactive showcase controller powering all 3 high-performance chart & pivot studios.
#[state_holder]
#[derive(Clone)]
pub struct ChartsStudioController {
    /// Active chart studio demo (`0=Stock 50K Multi-Pane`, `1=Style & Commercial`, `2=BI Pivot`).
    pub active_demo: Signal<i32>,
    /// Multi-pane 50k candlestick + Bollinger + Volume + RSI controller.
    pub stock: ChartController,
    /// Active candle mode (`0=Solid`, `1=Hollow`, `2=HeikinAshi`).
    pub stock_candle_idx: Signal<i32>,
    /// Active market convention (`0=KR Red/Blue`, `1=US Green/Red`).
    pub stock_market_idx: Signal<i32>,
    /// Active pivot lines (`0=Off`, `1=Classic`, `2=Fibonacci`, `3=Camarilla`, `4=Woodie`).
    pub stock_pivot_idx: Signal<i32>,
    /// Live real-time tick streaming flag.
    pub stock_live_streaming: Signal<bool>,
    /// Stock minimap visibility option (`0=Off`, `1=Auto`, `2=Always`).
    pub stock_minimap_idx: Signal<i32>,
    /// Commercial Style / Threshold / Marker / Donut / Radar controller.
    pub style_chart: ChartController,
    /// Donut portfolio breakdown companion controller.
    pub donut_chart: ChartController,
    /// Multi-axis radar framework comparison companion controller.
    pub radar_chart: ChartController,
    /// Active Style Studio theme pack (`0..=5`).
    pub style_theme_idx: Signal<i32>,
    /// Curve kind (`0=Linear`, `1=StepAfter`, `2=MonotoneCubic`).
    pub style_curve_idx: Signal<i32>,
    /// Marker density mode (`0=Auto`, `1=Always`, `2=HoverOnly`, `3=Extrema`).
    pub style_marker_idx: Signal<i32>,
    /// Tooltip presentation (`0=Both`, `1=Floating`, `2=Docked`).
    pub style_tooltip_idx: Signal<i32>,
    /// Style chart minimap visibility option (`0=Off`, `1=Auto`, `2=Always`).
    pub style_minimap_idx: Signal<i32>,
    /// Threshold baseline Y value.
    pub threshold_baseline: Signal<f64>,
    /// Interactive BI Pivot Engine controller.
    pub pivot: PivotChartController,
    /// Active BI Row preset (`0..=2`).
    pub pivot_row_idx: Signal<i32>,
    /// Active BI Column preset (`0..=3`).
    pub pivot_col_idx: Signal<i32>,
    /// Active BI AggFn (`0..=5`).
    pub pivot_agg_idx: Signal<i32>,
    /// Active BI Chart View (`0..=6`).
    pub pivot_view_idx: Signal<i32>,
    /// Active BI Normalization (`0..=2`).
    pub pivot_norm_idx: Signal<i32>,
    /// Whether BI Pivot X and Y axes are flipped horizontally.
    pub pivot_axis_flipped: Signal<bool>,
    /// Interactive 3D Surface / Bar / Scatter controller.
    pub chart3d: Chart3dController,
    /// Active 3D chart kind (`0=Surface`, `1=Bar3d`, `2=Scatter3d`).
    pub chart3d_kind_idx: Signal<i32>,
    /// Active 3D colormap (`0=SciChart`, `1=Plasma`, `2=Viridis`, `3=Ocean`, `4=Thermal`).
    pub chart3d_cmap_idx: Signal<i32>,
    /// Wireframe edge overlay flag for 3D Surface/Bar3d.
    pub chart3d_wireframe: Signal<bool>,
    /// Smooth iso-contour overlay flag for 3D Surface.
    pub chart3d_contours: Signal<bool>,
    /// Floor heightmap + contour projection flag.
    pub chart3d_floor_map: Signal<bool>,
    /// Continuous 3D turntable orbit flag.
    pub chart3d_auto_orbit: Signal<bool>,
    /// Real-time 3D wave streaming animation flag.
    pub chart3d_live_wave: Signal<bool>,
    live_seed: Signal<i64>,
    live_accum: Signal<f32>,
}

#[state_holder]
impl ChartsStudioController {
    /// Switches showcase studio demo tab (`0=Stock 50K`, `1=Style`, `2=BI Pivot`, `3=3D Charts`).
    pub fn set_active_demo(&self, idx: i32) {
        self.active_demo.set(idx.clamp(0, 3));
        self.stock.clear_hover();
        self.style_chart.clear_hover();
        self.donut_chart.clear_hover();
        self.radar_chart.clear_hover();
        self.pivot.chart.clear_hover();
        self.chart3d.clear_hover();
    }

    /// Switches Stock candle body rendering (`0=Solid`, `1=Hollow`, `2=HeikinAshi`).
    pub fn set_stock_candle_kind(&self, idx: i32) {
        let clamped = idx.clamp(0, 2);
        self.stock_candle_idx.set(clamped);
        let kind = match clamped {
            1 => CandleKind::Hollow,
            2 => CandleKind::HeikinAshi,
            _ => CandleKind::Solid,
        };
        self.stock.spec.update(|sp| {
            for s in &mut sp.series {
                if let SeriesStyle::Candle(ref mut c) = s.style {
                    c.kind = kind;
                }
            }
        });
    }

    /// Switches Stock KR/JP (Red Up / Blue Down) vs US/EU (Green Up / Red Down) theme.
    pub fn set_stock_market_conv(&self, idx: i32) {
        let clamped = idx.clamp(0, 1);
        self.stock_market_idx.set(clamped);
        let conv = if clamped == 0 {
            MarketConvention::KrJp
        } else {
            MarketConvention::UsEu
        };
        let next = self
            .stock
            .theme
            .get_untracked()
            .with_market_convention(conv);
        self.stock.apply_chart_theme(next);
        self.rebuild_stock_pivots();
    }

    /// Switches overlayed financial market pivots (`0=Off`, `1=Classic`, `2=Fibonacci`, `3=Camarilla`, `4=Woodie`).
    pub fn set_stock_pivot_method(&self, idx: i32) {
        self.stock_pivot_idx.set(idx.clamp(0, 4));
        self.rebuild_stock_pivots();
    }

    /// Toggles continuous live tick streaming on the 50k Stock chart.
    pub fn toggle_live_stream(&self) {
        self.stock_live_streaming.update(|v| *v = !*v);
    }

    /// Appends one live OHLCV bar + synchronized indicators to demonstrate real-time growth.
    pub fn step_live_tick(&self) {
        let mut seed = self.live_seed.get_untracked().cast_unsigned();
        self.stock.update_dataset(|ds| {
            append_live_ohlc_and_indicators(ds, &mut seed);
        });
        self.live_seed.set(seed.cast_signed());
    }

    /// Resets Stock viewport back to the full 50,000-bar span.
    pub fn reset_stock_zoom(&self) {
        self.stock.reset_zoom();
    }

    /// Toggles Stock series visibility by legend ID.
    pub fn toggle_stock_series(&self, id: u32) {
        self.stock.toggle_series(id);
    }

    /// Switches Stock overview minimap visibility (`0=Off`, `1=Auto`, `2=Always`).
    pub fn set_stock_minimap_mode(&self, idx: i32) {
        let clamped = idx.clamp(0, 2);
        self.stock_minimap_idx.set(clamped);
        self.stock.set_minimap_mode(MinimapMode::from_code(clamped));
    }

    /// Switches Style Studio theme preset across all 6 built-in themes (`0..=5`).
    pub fn set_style_theme(&self, idx: i32) {
        let clamped = idx.clamp(0, 5);
        self.style_theme_idx.set(clamped);
        let preset = match clamped {
            1 => ThemePresetKind::Dark,
            2 => ThemePresetKind::TradingDarkKr,
            3 => ThemePresetKind::TradingDarkUs,
            4 => ThemePresetKind::MinimalPrint,
            5 => ThemePresetKind::HighContrast,
            _ => ThemePresetKind::Light,
        };
        let theme = ChartTheme::from_preset(preset);
        self.donut_chart.apply_chart_theme(theme);
        self.radar_chart.apply_chart_theme(theme);
        self.style_chart.apply_chart_theme(theme);
        self.rebuild_style_model();
    }

    /// Switches Style Studio line interpolation curve (`0=Linear`, `1=StepAfter`, `2=MonotoneCubic`).
    pub fn set_style_curve(&self, idx: i32) {
        self.style_curve_idx.set(idx.clamp(0, 2));
        self.rebuild_style_model();
    }

    /// Switches Style Studio point marker visibility (`0=Auto`, `1=Always`, `2=HoverOnly`, `3=Extrema`).
    pub fn set_style_marker_vis(&self, idx: i32) {
        self.style_marker_idx.set(idx.clamp(0, 3));
        self.rebuild_style_model();
    }

    /// Switches Style Studio tooltip mode (`0=Both`, `1=Floating`, `2=Docked`).
    pub fn set_style_tooltip_mode(&self, idx: i32) {
        self.style_tooltip_idx.set(idx.clamp(0, 2));
        self.rebuild_style_model();
    }

    /// Switches Style chart overview minimap visibility (`0=Off`, `1=Auto`, `2=Always`).
    pub fn set_style_minimap_mode(&self, idx: i32) {
        let clamped = idx.clamp(0, 2);
        self.style_minimap_idx.set(clamped);
        self.style_chart
            .set_minimap_mode(MinimapMode::from_code(clamped));
    }

    /// Shifts Style Studio threshold baseline down by 5 units.
    pub fn threshold_down(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v - 5.0).clamp(-30.0, 30.0));
        self.rebuild_style_model();
    }

    /// Shifts Style Studio threshold baseline up by 5 units.
    pub fn threshold_up(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v + 5.0).clamp(-30.0, 30.0));
        self.rebuild_style_model();
    }

    /// Toggles visibility of a BI Pivot chart series by legend ID.
    pub fn toggle_pivot_series(&self, id: u32) {
        self.pivot.chart.toggle_series(id);
    }

    /// Switches BI Pivot row hierarchy preset (`0..=2`).
    pub fn set_pivot_row_preset(&self, idx: i32) {
        let c = idx.clamp(0, 2);
        self.pivot_row_idx.set(c);
        let dims = match c {
            1 => vec!["Category".to_string(), "Region".to_string()],
            2 => vec!["Channel".to_string(), "Category".to_string()],
            _ => vec!["Region".to_string(), "Quarter".to_string()],
        };
        self.pivot.set_row_dims(dims);
    }

    /// Switches BI Pivot column split dimension (`0=Category`, `1=Quarter`, `2=Channel`, `3=None`).
    pub fn set_pivot_col_preset(&self, idx: i32) {
        let c = idx.clamp(0, 3);
        self.pivot_col_idx.set(c);
        let col = match c {
            1 => Some("Quarter".to_string()),
            2 => Some("Channel".to_string()),
            3 => None,
            _ => Some("Category".to_string()),
        };
        self.pivot.set_col_dim(col);
    }

    /// Switches BI Pivot aggregation operator (`0..=5`).
    pub fn set_pivot_agg(&self, idx: i32) {
        let c = idx.clamp(0, 5);
        self.pivot_agg_idx.set(c);
        self.pivot.set_agg(AggFn::from_code(c));
    }

    /// Switches BI Pivot chart visualization (`0..=6`).
    pub fn set_pivot_view(&self, idx: i32) {
        let c = idx.clamp(0, 6);
        self.pivot_view_idx.set(c);
        self.pivot.set_view(PivotChartView::from_code(c));
    }

    /// Switches BI Pivot normalization (`0=Raw`, `1=% Row`, `2=% Total`).
    pub fn set_pivot_normalize(&self, idx: i32) {
        let c = idx.clamp(0, 2);
        self.pivot_norm_idx.set(c);
        self.pivot.set_normalize(NormalizeMode::from_code(c));
    }

    /// 1-click BI Pivot Transpose (Row <-> Col swap) synced to preset highlight pills.
    pub fn pivot_transpose(&self) {
        self.pivot.transpose();
        let sp = self.pivot.spec.get_untracked();
        let row_idx = match sp.row_dims.first().map(String::as_str) {
            Some("Region") => 0,
            Some("Category") => 1,
            Some("Channel") => 2,
            _ => -1,
        };
        let col_idx = match sp.col_dim.as_deref() {
            Some("Category") => 0,
            Some("Quarter") => 1,
            Some("Channel") => 2,
            None => 3,
            _ => -1,
        };
        self.pivot_row_idx.set(row_idx);
        self.pivot_col_idx.set(col_idx);
    }

    /// Flips BI Pivot chart X and Y axes (`Vertical` <-> `Horizontal`).
    pub fn toggle_pivot_axis_flip(&self) {
        self.pivot.toggle_axis_flip();
        self.pivot_axis_flipped
            .set(self.pivot.axis_flipped.get_untracked());
    }

    /// Expands BI Pivot row grouping one hierarchy level deeper.
    pub fn pivot_drill_down(&self) {
        self.pivot.drill_down();
    }

    /// Collapses BI Pivot row grouping one level higher.
    pub fn pivot_roll_up(&self) {
        self.pivot.roll_up();
    }

    /// Switches 3D chart kind (`0=Surface`, `1=Bar3d`, `2=Scatter3d`).
    pub fn set_chart3d_kind(&self, idx: i32) {
        self.chart3d_kind_idx.set(idx.clamp(0, 2));
        self.rebuild_chart3d_model();
    }

    /// Switches 3D scalar colormap (`0=SciChart`, `1=Plasma`, `2=Viridis`, `3=Ocean`, `4=Thermal`).
    pub fn set_chart3d_colormap(&self, idx: i32) {
        let clamped = idx.clamp(0, 4);
        self.chart3d_cmap_idx.set(clamped);
        self.chart3d.set_color_map(ColorMap3d::from_code(clamped));
    }

    /// Snaps 3D camera to preset (`0=Iso`, `1=TopDown`, `2=FrontSide`).
    pub fn set_chart3d_camera(&self, idx: i32) {
        let preset = match idx {
            1 => CameraPreset3d::TopDown,
            2 => CameraPreset3d::FrontSide,
            _ => CameraPreset3d::Isometric,
        };
        self.chart3d.set_camera_preset(preset);
    }

    /// Toggles 3D wireframe mesh/edge overlay.
    pub fn toggle_chart3d_wireframe(&self) {
        self.chart3d_wireframe.update(|v| *v = !*v);
        self.chart3d.toggle_wireframe();
    }

    /// Toggles anti-aliased iso-contour lines on 3D surfaces.
    pub fn toggle_chart3d_contours(&self) {
        self.chart3d_contours.update(|v| *v = !*v);
        self.chart3d.toggle_contours();
    }

    /// Toggles floor heightmap and contour projection.
    pub fn toggle_chart3d_floor_map(&self) {
        self.chart3d_floor_map.update(|v| *v = !*v);
        self.chart3d.toggle_floor_projection();
    }

    /// Toggles continuous 3D turntable auto-orbit.
    pub fn toggle_chart3d_orbit(&self) {
        self.chart3d.toggle_auto_orbit();
        self.chart3d_auto_orbit
            .set(self.chart3d.auto_orbit.get_untracked());
    }

    /// Toggles real-time 3D wave streaming animation.
    pub fn toggle_chart3d_live_wave(&self) {
        self.chart3d.toggle_live_wave();
        self.chart3d_live_wave
            .set(self.chart3d.live_wave.get_untracked());
    }
}

impl ChartsStudioController {
    /// Builds all 4 showcase chart demos with default initial state.
    pub fn new() -> Self {
        let (stock, style_chart, donut_chart, radar_chart, pivot, chart3d) = build_init_charts();
        Self {
            active_demo: Signal::new(0),
            stock,
            stock_candle_idx: Signal::new(0),
            stock_market_idx: Signal::new(0),
            stock_pivot_idx: Signal::new(1),
            stock_live_streaming: Signal::new(false),
            stock_minimap_idx: Signal::new(1),
            style_chart,
            donut_chart,
            radar_chart,
            style_theme_idx: Signal::new(0),
            style_curve_idx: Signal::new(0),
            style_marker_idx: Signal::new(0),
            style_tooltip_idx: Signal::new(0),
            style_minimap_idx: Signal::new(1),
            threshold_baseline: Signal::new(0.0),
            pivot,
            pivot_row_idx: Signal::new(0),
            pivot_col_idx: Signal::new(0),
            pivot_agg_idx: Signal::new(0),
            pivot_view_idx: Signal::new(0),
            pivot_norm_idx: Signal::new(0),
            pivot_axis_flipped: Signal::new(false),
            chart3d,
            chart3d_kind_idx: Signal::new(0),
            chart3d_cmap_idx: Signal::new(0),
            chart3d_wireframe: Signal::new(false),
            chart3d_contours: Signal::new(true),
            chart3d_floor_map: Signal::new(true),
            chart3d_auto_orbit: Signal::new(false),
            chart3d_live_wave: Signal::new(false),
            live_seed: Signal::new(0x1337_BEEF_9876_5432_u64.cast_signed()),
            live_accum: Signal::new(0.0),
        }
    }

    /// Advances live market streaming (`~0.26s` bar append, demo 0) and 3D animation (demo 3).
    pub fn tick_live_stream(&self, dt_secs: f32) -> bool {
        let demo = self.active_demo.get_untracked();
        let anim_3d = if demo == 3 {
            self.chart3d.tick_animation(dt_secs)
        } else {
            false
        };
        if demo != 0 || !self.stock_live_streaming.get_untracked() {
            return anim_3d;
        }
        let next = self.live_accum.get_untracked() + dt_secs;
        if next < 0.26 {
            self.live_accum.set(next);
            return true;
        }
        self.live_accum.set(0.0);
        self.step_live_tick();
        true
    }

    /// Returns `true` when the active chart demo needs continuous 120Hz frame ticks.
    pub fn has_active_stream_or_3d(&self) -> bool {
        match self.active_demo.get_untracked() {
            0 => self.stock_live_streaming.get_untracked(),
            3 => self.chart3d.auto_orbit.get_untracked() || self.chart3d.live_wave.get_untracked(),
            _ => false,
        }
    }

    fn rebuild_chart3d_model(&self) {
        let kind = Chart3dKind::from_code(self.chart3d_kind_idx.get_untracked());
        let cmap = ColorMap3d::from_code(self.chart3d_cmap_idx.get_untracked());
        let vis = |b: bool| {
            if b {
                VisibilityMode::Visible
            } else {
                VisibilityMode::Hidden
            }
        };
        let (sp, ds) = build_3d_demo_model(
            kind,
            cmap,
            vis(self.chart3d_wireframe.get_untracked()),
            vis(self.chart3d_contours.get_untracked()),
            vis(self.chart3d_floor_map.get_untracked()),
        );
        self.chart3d.set_model(sp, ds);
    }

    fn rebuild_stock_pivots(&self) {
        let method = match self.stock_pivot_idx.get_untracked() {
            1 => Some(MarketPivotMethod::Classic),
            2 => Some(MarketPivotMethod::Fibonacci),
            3 => Some(MarketPivotMethod::Camarilla),
            4 => Some(MarketPivotMethod::Woodie),
            _ => None,
        };
        let theme = self.stock.theme.get_untracked();
        let lines = self.stock.dataset.with_untracked(|ds| {
            let Some(SeriesData::Ohlc(ohlc)) = ds.series.first() else {
                return Vec::new();
            };
            let last = ohlc.len().saturating_sub(1);
            let win_hi = ohlc.high[last.saturating_sub(240)..=last]
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let win_lo = ohlc.low[last.saturating_sub(240)..=last]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let mut out = match method {
                Some(m) => market_pivots_to_references(
                    compute_market_pivots(win_hi, win_lo, ohlc.close[last], ohlc.open[last], m),
                    PaneId::new(0),
                    AxisId::new(0),
                    &theme,
                ),
                None => Vec::new(),
            };
            out.push(ReferenceLine {
                pane: PaneId::new(1),
                y_axis: AxisId::new(0),
                value: 70.0,
                label: "OB 70".to_string(),
                color: rgba(0xfb, 0x71, 0x85, 0xf2),
                width: 1.0,
                dash: LineDash::Dashed,
            });
            out.push(ReferenceLine {
                pane: PaneId::new(1),
                y_axis: AxisId::new(0),
                value: 30.0,
                label: "OS 30".to_string(),
                color: rgba(0x60, 0xa5, 0xfa, 0xf2),
                width: 1.0,
                dash: LineDash::Dashed,
            });
            out
        });
        self.stock.spec.update(|sp| sp.reference_lines = lines);
    }

    fn rebuild_style_model(&self) {
        let curve = match self.style_curve_idx.get_untracked() {
            1 => CurveKind::StepAfter,
            2 => CurveKind::MonotoneCubic,
            _ => CurveKind::Linear,
        };
        let marker_vis = match self.style_marker_idx.get_untracked() {
            1 => MarkerVisibility::Always,
            2 => MarkerVisibility::HoverOnly,
            3 => MarkerVisibility::ExtremaOnly,
            _ => MarkerVisibility::Auto { min_gap_px: 20.0 },
        };
        let tt_mode = match self.style_tooltip_idx.get_untracked() {
            1 => TooltipMode::Floating,
            2 => TooltipMode::Docked,
            _ => TooltipMode::Both,
        };
        let baseline = self.threshold_baseline.get_untracked();
        let theme = self.style_chart.theme.get_untracked();
        let (mut sp, ds) = build_style_showcase_model(curve, marker_vis, tt_mode, baseline, &theme);
        sp.minimap = MinimapMode::from_code(self.style_minimap_idx.get_untracked());
        self.style_chart.set_model(sp, ds, true);
    }
}
