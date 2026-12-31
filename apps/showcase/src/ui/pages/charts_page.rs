//! Page 5: Unified 2D Financial/Analytical Charts, Interactive BI Pivot, and 3D Charts
//! synchronized with the active main showcase theme and floating hover tooltips.

use super::chart_datasets::{
    FloatingTooltipState, LegendChips, MotionToggles, OverlayToggles, build_bar3d_model,
    build_default_pivot_spec, build_grouped_bar_model, build_heatmap_model, build_line_area_model,
    build_ohlc_model, build_pie_model, build_radar_model, build_sample_pivot_table,
    build_scatter3d_model, build_surface_model, color_map_index,
};
use crate::chart_bridge::{self, CHART3D_TEX_ID};
use crate::{ActiveShowcaseTheme, ShowcaseRuntimeFlags, showcase_theme_to_index};
use krui::charts::{
    AggFn, CameraPreset3d, Chart3dController, ChartCanvasWidget, ChartController, ColorMap3d,
    MinimapMode, NormalizeMode, PivotChartController, PivotChartView,
};
use krui::controls::themes::{BuiltInTheme, SLOT_COMMON_THEME};
use krui::{
    CanvasDraw, CanvasRedrawMode, ColorScheme, ExternalTextureId, PointerEvent, Scope, WheelEvent,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use ui::{StylesheetSlot, Use, View};

const DEFAULT_VP3D_SIZE: (u32, u32) = (640, 440);

struct ScopedChartsState {
    scope: Option<Scope>,
    reg_id_2d: u64,
    reg_id_3d: u64,
    chart: ChartController,
    pivot: PivotChartController,
    chart3d: Chart3dController,
    is_dark_3d: Rc<Cell<bool>>,
    chart_data_draw: CanvasDraw,
    chart_overlay_draw: CanvasDraw,
    pivot_data_draw: CanvasDraw,
    pivot_overlay_draw: CanvasDraw,
    chart3d_data_draw: CanvasDraw,
    chart3d_overlay_draw: CanvasDraw,
    redraw_mode: CanvasRedrawMode,
    chart_summary: String,
    chart_zoom: String,
    pivot_summary: String,
    chart3d_summary: String,
    chart3d_cam_status: String,
    legends: LegendChips,
    chart_tt: FloatingTooltipState,
    pivot_tt: FloatingTooltipState,
    chart3d_tt: FloatingTooltipState,
    use_gpu_3d: bool,
    gpu_tex_id: ExternalTextureId,
    gpu_vp_size: (u32, u32),
}

impl Default for ScopedChartsState {
    fn default() -> Self {
        let (theme, default_cmap, eff_scheme) = chart_bridge::current_chart_theme();
        let scope = Scope::new();
        let (chart, pivot, chart3d) = scope.run(|| {
            let (spec, ds) = build_ohlc_model(&theme);
            let chart = ChartController::new(spec, ds, theme);
            let pivot = PivotChartController::new(
                build_sample_pivot_table(),
                build_default_pivot_spec(),
                theme,
            );
            let (spec3d, ds3d) = build_surface_model(default_cmap, OverlayToggles::default(), true);
            let chart3d = Chart3dController::new(spec3d, ds3d, theme);
            (chart, pivot, chart3d)
        });
        let is_dark_3d = Rc::new(Cell::new(eff_scheme == ColorScheme::Dark));
        let use_gpu_3d = chart_bridge::gpu_3d_enabled();
        let reg_id_2d = chart_bridge::next_registration_id();
        let reg_id_3d = chart_bridge::next_registration_id();
        chart_bridge::register_charts(reg_id_2d, chart.clone(), pivot.clone());
        chart_bridge::register_viewer3d(
            reg_id_3d,
            chart3d.clone(),
            Rc::clone(&is_dark_3d),
            CHART3D_TEX_ID,
            Arc::new(ShowcaseRuntimeFlags::new(use_gpu_3d)),
        );
        let chart_data_draw = chart.data_draw.clone();
        let chart_overlay_draw = chart.overlay_draw.clone();
        let pivot_data_draw = pivot.chart.data_draw.clone();
        let pivot_overlay_draw = pivot.chart.overlay_draw.clone();
        let chart3d_data_draw = chart3d.data_draw.clone();
        let chart3d_overlay_draw = chart3d.overlay_draw.clone();
        let chart_summary = chart.docked_summary.get_untracked();
        let chart_zoom = chart.viewport_status.get_untracked();
        let pivot_summary = pivot.summary_label.get_untracked();
        let chart3d_summary = chart3d.docked_summary.get_untracked();
        let chart3d_cam_status = chart3d.camera_status.get_untracked();
        let legends = LegendChips::from_chart(&chart);
        Self {
            scope: Some(scope),
            reg_id_2d,
            reg_id_3d,
            chart,
            pivot,
            chart3d,
            is_dark_3d,
            chart_data_draw,
            chart_overlay_draw,
            pivot_data_draw,
            pivot_overlay_draw,
            chart3d_data_draw,
            chart3d_overlay_draw,
            redraw_mode: CanvasRedrawMode::Reactive,
            chart_summary,
            chart_zoom,
            pivot_summary,
            chart3d_summary,
            chart3d_cam_status,
            legends,
            chart_tt: FloatingTooltipState::default(),
            pivot_tt: FloatingTooltipState::default(),
            chart3d_tt: FloatingTooltipState::default(),
            use_gpu_3d,
            gpu_tex_id: CHART3D_TEX_ID,
            gpu_vp_size: DEFAULT_VP3D_SIZE,
        }
    }
}

impl Drop for ScopedChartsState {
    fn drop(&mut self) {
        chart_bridge::unregister_viewer3d(self.reg_id_3d);
        chart_bridge::unregister_charts(self.reg_id_2d);
        if let Some(scope) = self.scope.take() {
            scope.dispose();
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Chart3dControls {
    model_kind: u8,
    color_map_idx: u8,
    overlays: OverlayToggles,
    motion: MotionToggles,
    floor_on: bool,
    cmap_custom: bool,
}

impl Default for Chart3dControls {
    fn default() -> Self {
        let (_, default_cmap, _) = chart_bridge::current_chart_theme();
        Self {
            model_kind: 0,
            color_map_idx: color_map_index(default_cmap),
            overlays: OverlayToggles::default(),
            motion: MotionToggles::default(),
            floor_on: true,
            cmap_custom: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ThemeSelection {
    idx: u8,
}

impl Default for ThemeSelection {
    fn default() -> Self {
        Self {
            idx: showcase_theme_to_index(chart_bridge::current_theme()),
        }
    }
}

#[derive(View)]
pub struct ChartsPage {
    runtime: Use<ShowcaseRuntimeFlags>,
    theme_sheet: StylesheetSlot<ActiveShowcaseTheme>,
    state: ScopedChartsState,
    theme_sel: ThemeSelection,
    chart_preset: u8,
    minimap_on: bool,
    pivot_agg: u8,
    pivot_view: u8,
    pivot_norm: u8,
    pivot_flipped: bool,
    c3d: Chart3dControls,
}

impl ChartsPage {
    fn apply_theme(&mut self, theme: BuiltInTheme) {
        self.runtime.set_active_theme(theme);
        self.theme_sel.idx = showcase_theme_to_index(theme);
        self.theme_sheet.set(SLOT_COMMON_THEME, theme.css());
        let scheme = if self.runtime.is_dark_mode() {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        chart_bridge::sync_showcase_theme(theme, scheme);
        let (_, theme_cmap, _) = chart_bridge::chart_theme_for(theme, scheme);
        if !self.c3d.cmap_custom {
            self.c3d.color_map_idx = color_map_index(theme_cmap);
            self.state.chart3d.set_color_map(theme_cmap);
        }
        self.sync_all_chrome();
    }

    fn select_m3(&mut self) {
        self.apply_theme(BuiltInTheme::Material3Expressive);
    }

    fn select_tailwind(&mut self) {
        self.apply_theme(BuiltInTheme::TailwindCss);
    }

    fn select_glass(&mut self) {
        self.apply_theme(BuiltInTheme::LiquidGlass);
    }

    fn sync_all_chrome(&mut self) {
        self.theme_sel.idx = self.runtime.active_theme_index();
        self.sync_chart_chrome();
        self.sync_pivot_chrome();
        self.sync_3d_chrome();
    }

    fn sync_chart_chrome(&mut self) {
        self.state.chart_summary = self.state.chart.docked_summary.get_untracked();
        self.state.chart_zoom = self.state.chart.viewport_status.get_untracked();
        self.state.legends = LegendChips::from_chart(&self.state.chart);
        self.state.chart_tt = FloatingTooltipState::from_chart(&self.state.chart);
    }

    fn sync_pivot_chrome(&mut self) {
        self.state.pivot_summary = self.state.pivot.summary_label.get_untracked();
        self.state.pivot_tt = FloatingTooltipState::from_chart(&self.state.pivot.chart);
    }

    fn sync_3d_chrome(&mut self) {
        self.state.chart3d_summary = self.state.chart3d.docked_summary.get_untracked();
        self.state.chart3d_cam_status = self.state.chart3d.camera_status.get_untracked();
        self.state.chart3d_tt = FloatingTooltipState::from_chart3d(&self.state.chart3d);
        self.state.use_gpu_3d =
            self.runtime.is_gpu_3d_available() && chart_bridge::gpu_3d_enabled();
        let measured = self.state.chart3d.measured_size();
        if measured.width >= 1.0 && measured.height >= 1.0 {
            self.state.gpu_vp_size = (
                measured.width.round().max(1.0) as u32,
                measured.height.round().max(1.0) as u32,
            );
        }
        let (_, _, eff_scheme) = chart_bridge::chart_theme_for(
            self.runtime.active_theme(),
            if self.runtime.is_dark_mode() {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            },
        );
        self.state.is_dark_3d.set(eff_scheme == ColorScheme::Dark);
    }

    fn apply_preset(&mut self, preset: u8) {
        self.chart_preset = preset;
        let theme = self.state.chart.theme.get_untracked();
        let (mut spec, ds) = match preset {
            1 => build_line_area_model(),
            2 => build_grouped_bar_model(),
            3 => build_heatmap_model(&theme),
            4 => build_radar_model(),
            5 => build_pie_model(),
            _ => build_ohlc_model(&theme),
        };
        if self.minimap_on && matches!(preset, 0..=2) {
            spec.minimap = MinimapMode::Always;
        }
        self.state.chart.set_model(spec, ds, true);
        self.sync_chart_chrome();
    }

    fn preset_ohlc(&mut self) {
        self.apply_preset(0);
    }
    fn preset_line_area(&mut self) {
        self.apply_preset(1);
    }
    fn preset_bar(&mut self) {
        self.apply_preset(2);
    }
    fn preset_heatmap(&mut self) {
        self.apply_preset(3);
    }
    fn preset_radar(&mut self) {
        self.apply_preset(4);
    }
    fn preset_pie(&mut self) {
        self.apply_preset(5);
    }

    fn zoom_in(&mut self) {
        self.state.chart.zoom_center(0.75);
        self.sync_chart_chrome();
    }
    fn zoom_out(&mut self) {
        self.state.chart.zoom_center(1.35);
        self.sync_chart_chrome();
    }
    fn reset_zoom(&mut self) {
        self.state.chart.reset_zoom();
        self.sync_chart_chrome();
    }

    fn toggle_minimap(&mut self) {
        self.minimap_on = !self.minimap_on;
        let mode = if self.minimap_on {
            MinimapMode::Always
        } else {
            MinimapMode::Hidden
        };
        self.state.chart.set_minimap_mode(mode);
        self.sync_chart_chrome();
    }

    fn toggle_legend_slot(&mut self, slot: usize) {
        let items = self.state.chart.legend_items.get_untracked();
        if let Some(item) = items.get(slot) {
            self.state.chart.toggle_series(item.id);
            self.sync_chart_chrome();
        }
    }
    fn toggle_legend_0(&mut self) {
        self.toggle_legend_slot(0);
    }
    fn toggle_legend_1(&mut self) {
        self.toggle_legend_slot(1);
    }
    fn toggle_legend_2(&mut self) {
        self.toggle_legend_slot(2);
    }
    fn toggle_legend_3(&mut self) {
        self.toggle_legend_slot(3);
    }

    fn on_chart_down(&mut self, ev: PointerEvent) {
        self.state.chart.on_pointer_down.call(ev);
        self.sync_chart_chrome();
    }
    fn on_chart_move(&mut self, ev: PointerEvent) {
        self.state.chart.on_pointer_move.call(ev);
        self.sync_chart_chrome();
    }
    fn on_chart_up(&mut self, ev: PointerEvent) {
        self.state.chart.on_pointer_up.call(ev);
        self.sync_chart_chrome();
    }
    fn on_chart_wheel(&mut self, ev: WheelEvent) {
        let _ = self.state.chart.on_wheel.call(ev);
        self.sync_chart_chrome();
    }

    fn pivot_agg_sum(&mut self) {
        self.pivot_agg = 0;
        self.state.pivot.set_agg(AggFn::Sum);
        self.sync_pivot_chrome();
    }
    fn pivot_agg_avg(&mut self) {
        self.pivot_agg = 1;
        self.state.pivot.set_agg(AggFn::Avg);
        self.sync_pivot_chrome();
    }
    fn pivot_agg_max(&mut self) {
        self.pivot_agg = 2;
        self.state.pivot.set_agg(AggFn::Max);
        self.sync_pivot_chrome();
    }
    fn pivot_view_grouped(&mut self) {
        self.pivot_view = 0;
        self.state.pivot.set_view(PivotChartView::GroupedBar);
        self.sync_pivot_chrome();
    }
    fn pivot_view_stacked(&mut self) {
        self.pivot_view = 1;
        self.state.pivot.set_view(PivotChartView::StackedBar);
        self.sync_pivot_chrome();
    }
    fn pivot_view_heatmap(&mut self) {
        self.pivot_view = 2;
        self.state.pivot.set_view(PivotChartView::Heatmap);
        self.sync_pivot_chrome();
    }
    fn pivot_norm_raw(&mut self) {
        self.pivot_norm = 0;
        self.state.pivot.set_normalize(NormalizeMode::None);
        self.sync_pivot_chrome();
    }
    fn pivot_norm_pct(&mut self) {
        self.pivot_norm = 1;
        self.state.pivot.set_normalize(NormalizeMode::PercentOfRow);
        self.sync_pivot_chrome();
    }
    fn pivot_toggle_flip(&mut self) {
        self.pivot_flipped = !self.pivot_flipped;
        self.state.pivot.toggle_axis_flip();
        self.sync_pivot_chrome();
    }

    fn on_pivot_down(&mut self, ev: PointerEvent) {
        self.state.pivot.chart.on_pointer_down.call(ev);
        self.sync_pivot_chrome();
    }
    fn on_pivot_move(&mut self, ev: PointerEvent) {
        self.state.pivot.chart.on_pointer_move.call(ev);
        self.sync_pivot_chrome();
    }
    fn on_pivot_up(&mut self, ev: PointerEvent) {
        self.state.pivot.chart.on_pointer_up.call(ev);
        self.sync_pivot_chrome();
    }
    fn on_pivot_wheel(&mut self, ev: WheelEvent) {
        let _ = self.state.pivot.chart.on_wheel.call(ev);
        self.sync_pivot_chrome();
    }

    fn switch_3d_model(&mut self, kind: u8) {
        self.c3d.model_kind = kind;
        let cmap = ColorMap3d::from_code(i32::from(self.c3d.color_map_idx));
        let (spec, ds) = match kind {
            1 => build_bar3d_model(cmap, self.c3d.overlays, self.c3d.floor_on),
            2 => build_scatter3d_model(cmap, self.c3d.overlays, self.c3d.floor_on),
            _ => build_surface_model(cmap, self.c3d.overlays, self.c3d.floor_on),
        };
        self.state.chart3d.set_model(spec, ds);
        self.sync_3d_chrome();
    }

    fn mode_surface(&mut self) {
        self.switch_3d_model(0);
    }
    fn mode_bars(&mut self) {
        self.switch_3d_model(1);
    }
    fn mode_scatter(&mut self) {
        self.switch_3d_model(2);
    }
    fn cam_iso(&mut self) {
        self.state
            .chart3d
            .set_camera_preset(CameraPreset3d::Isometric);
        self.sync_3d_chrome();
    }
    fn cam_top(&mut self) {
        self.state
            .chart3d
            .set_camera_preset(CameraPreset3d::TopDown);
        self.sync_3d_chrome();
    }
    fn cam_front(&mut self) {
        self.state
            .chart3d
            .set_camera_preset(CameraPreset3d::FrontSide);
        self.sync_3d_chrome();
    }

    fn select_cmap(&mut self, idx: u8) {
        self.c3d.cmap_custom = true;
        self.c3d.color_map_idx = idx;
        self.state
            .chart3d
            .set_color_map(ColorMap3d::from_code(i32::from(idx)));
        self.sync_3d_chrome();
    }
    fn cmap_scichart(&mut self) {
        self.select_cmap(0);
    }
    fn cmap_plasma(&mut self) {
        self.select_cmap(1);
    }
    fn cmap_viridis(&mut self) {
        self.select_cmap(2);
    }
    fn cmap_ocean(&mut self) {
        self.select_cmap(3);
    }
    fn cmap_thermal(&mut self) {
        self.select_cmap(4);
    }

    fn toggle_wireframe(&mut self) {
        self.c3d.overlays.wireframe = !self.c3d.overlays.wireframe;
        self.state.chart3d.toggle_wireframe();
        self.sync_3d_chrome();
    }
    fn toggle_contours(&mut self) {
        self.c3d.overlays.contours = !self.c3d.overlays.contours;
        self.state.chart3d.toggle_contours();
        self.sync_3d_chrome();
    }
    fn toggle_floor(&mut self) {
        self.c3d.floor_on = !self.c3d.floor_on;
        self.state.chart3d.toggle_floor_projection();
        self.sync_3d_chrome();
    }
    fn toggle_auto_orbit(&mut self) {
        self.c3d.motion.auto_orbit = !self.c3d.motion.auto_orbit;
        self.state.chart3d.toggle_auto_orbit();
        self.sync_3d_chrome();
    }
    fn toggle_live_wave(&mut self) {
        self.c3d.motion.live_wave = !self.c3d.motion.live_wave;
        self.state.chart3d.toggle_live_wave();
        self.sync_3d_chrome();
    }

    fn on_3d_down(&mut self, ev: PointerEvent) {
        self.state.chart3d.on_pointer_down.call(ev);
        self.sync_3d_chrome();
    }
    fn on_3d_move(&mut self, ev: PointerEvent) {
        self.state.chart3d.on_pointer_move.call(ev);
        self.sync_3d_chrome();
    }
    fn on_3d_up(&mut self, ev: PointerEvent) {
        self.state.chart3d.on_pointer_up.call(ev);
        self.sync_3d_chrome();
    }
    fn on_3d_wheel(&mut self, ev: WheelEvent) {
        let _ = self.state.chart3d.on_wheel.call(ev);
        self.sync_3d_chrome();
    }
}
