//! # `krui-charts`
//!
//! Data-oriented high-performance 2D financial/analytical charts and interactive BI pivot engine
//! for KRui (`0` `Rc<RefCell>`, `0` `Arc<Mutex>`, `0` `unsafe`, 3-layer Data / Overlay / Chrome).
//!
//! Built-in 3D chart rendering executes on the CPU software rasterizer (`raster3d`) by default;
//! `CHART_3D_WGSL` and `build_chart3d_gpu_mesh` / `mesh3d` are exported helper APIs for callers
//! integrating a custom `wgpu` pass.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod chart3d_controller;
mod chart3d_interaction;
mod chart3d_model;
mod chart_canvas_widget;
mod color_pack;
mod controller;
mod controller_runtime;
mod data;
mod decimate;
mod hit_test;
mod ids;
mod indicators;
mod market_pivot;
mod mesh3d;
mod mesh3d_geometry;
mod mesh3d_primitives;
mod pane;
mod pivot_controller;
mod pivot_engine;
mod pivot_model;
mod raster3d;
mod raster3d_tri;
mod render_3d;
mod render_3d_chrome;
mod render_3d_pick;
mod render_3d_scene;
mod render_axes;
mod render_bars_candles;
mod render_cartesian;
mod render_heatmap;
mod render_minimap;
mod render_non_cartesian;
mod render_overlay;
mod scale;
mod scratch;
mod shader3d_wgsl;
mod shading3d;
mod style;
mod theme;
mod tooltip;
mod viewport;

pub use chart_canvas_widget::ChartCanvasWidget;
pub use chart3d_controller::Chart3dController;
pub use chart3d_model::{
    Bar3dData, Camera3d, CameraPreset3d, Chart3dDataset, Chart3dKind, Chart3dSpec, ColorMap3d,
    Hit3d, Scatter3dData, Surface3dData,
};
pub use color_pack::ChartColorPack;
pub use controller::ChartController;
pub use data::{
    BandColumns, ChartDataset, HeatmapGrid, OhlcColumns, PieSlice, RadarData, SeriesData, XyColumns,
};
pub use decimate::{decimate_lttb, decimate_ohlc_buckets, visible_index_range};
pub use hit_test::{hit_test_chart, nearest_sorted_index};
pub use ids::{
    AxisId, AxisSide, BarMode, CandleKind, ChartOrientation, CurveKind, LineDash, MarkerFill,
    MarkerShape, MarkerVisibility, MarketConvention, MinimapMode, PaneId, ScaleKind, SeriesId,
    StrokeColor, ThemePresetKind, TooltipMode, TooltipTrigger, VisibilityMode,
};
pub use indicators::{BollingerOutput, MacdOutput, bollinger_bands, ema, macd, rsi, sma};
pub use market_pivot::{
    MarketPivotLevels, MarketPivotMethod, SwingKind, SwingPivot, compute_market_pivots,
    detect_swing_pivots, market_pivots_to_references, normalize_anchor_return,
    swing_pivots_to_events,
};
pub use mesh3d::{
    Chart3dMeshScratch, build_chart3d_gpu_mesh, rebuild_chart3d_data_into,
    rebuild_chart3d_walls_into,
};
pub use pane::{
    ChartPaneSpec, ChartSpec, ComputedChartLayout, PaneRects, YAxisSpec, compute_chart_layout,
};
pub use pivot_controller::PivotChartController;
pub use pivot_engine::{DataPivotEngine, PivotResult};
pub use pivot_model::{
    AggFn, NormalizeMode, PivotCell, PivotChartView, PivotFilter, PivotSpec, PivotTable, SortOrder,
};
pub use scale::{Domain, PixelRange, Scale, format_tick_value, generate_ticks};
pub use scratch::{MergedOhlc, RenderScratch};
pub use shader3d_wgsl::{
    CHART_3D_UNIFORM_BYTES, CHART_3D_VERTEX_STRIDE, CHART_3D_WGSL, Chart3dGpuMesh,
    Chart3dGpuVertex, Chart3dPassKind, Chart3dThemeTone, chart3d_vertices_as_bytes,
    pack_chart3d_uniforms,
};
pub use style::{
    AreaStyle, BandStyle, BarStyle, CandleStyleConfig, EventMarker, HeatmapStyle, LineStyle,
    PieStyle, PointMarker, RadarStyle, ReferenceLine, ReferenceZone, ScatterStyle, SeriesSpec,
    SeriesStyle,
};
pub use theme::{
    AxisTokens, ChartTheme, FinancialTokens, InteractionTokens, SurfaceTokens, color_to_css, rgba,
};
pub use tooltip::{
    LegendItem, TooltipItem, TooltipSnapshot, build_legend_items, build_tooltip_snapshot,
    compute_tooltip_position, format_scalar_compact,
};
pub use viewport::{HoverHit, InteractionState, ViewportState, compute_full_x_domain};
