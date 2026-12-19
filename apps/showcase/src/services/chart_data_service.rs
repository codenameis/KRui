//! Pure chart data service providing 50K OHLCV, Style, BI Pivot `AsyncQuery`, and 3D models.

use super::chart_demo_data::{
    build_stock_model, build_stock_spec_from_series, generate_stock_ohlc, StockPivotWindow,
};
use super::chart_demo_styles::{
    build_bi_pivot_table, build_donut_and_radar_models, build_style_showcase_model,
};
use super::chart_enums::{
    Chart3dColormapKind, Chart3dModeKind, ChartMinimapMode, StockCandleKind, StockMarketConv,
    StockPivotMethod, StyleCurveKind, StyleMarkerMode, StyleThemePreset, StyleTooltipMode,
};
use super::chart_live_and_3d::{build_3d_demo_model, LiveOhlcSample, LiveTickGenerator};
use super::domain_rows::chart_color_pack_for_state;
use super::event_stream::{LatestHub, LatestStream};
use super::shell_service::{ColorPackSyncEvent, ShowcaseShellService};
use krui::charts::{
    CandleKind, Chart3dDataset, Chart3dKind, Chart3dSpec, ChartColorPack, ChartDataset, ChartSpec,
    ChartTheme, ColorMap3d, CurveKind, DataPivotEngine, MarkerVisibility, MarketConvention,
    MarketPivotMethod, OhlcColumns, PivotSpec, PivotTable, SeriesId, ThemePresetKind, TooltipMode,
    VisibilityMode,
};
use krui::ColorScheme;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Summary metrics evaluated asynchronously for BI Pivot `AsyncQuery` telemetry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotQuerySummary {
    pub rows: usize,
    pub cols: usize,
    pub grand_total: f64,
    pub revision: u64,
}

/// Boxed pivot evaluation future type used by `AsyncQuery`.
pub type PivotQueryFuture = Pin<Box<dyn Future<Output = Result<PivotQuerySummary, String>> + Send>>;

/// Bundle returned when mounting the Stock 50K chart tab.
pub struct InitialStockBundle {
    pub spec: ChartSpec,
    pub dataset: ChartDataset,
    pub theme: ChartTheme,
    pub series_ids: [SeriesId; 5],
}

/// Bundle returned when mounting the Style Packs chart tab.
pub struct InitialStyleBundle {
    pub main_spec: ChartSpec,
    pub main_data: ChartDataset,
    pub donut_spec: ChartSpec,
    pub donut_data: ChartDataset,
    pub radar_spec: ChartSpec,
    pub radar_data: ChartDataset,
    pub theme: ChartTheme,
}

/// Style showcase chart model build request.
#[derive(Clone, Copy, Debug)]
pub struct StyleModelRequest {
    pub curve: StyleCurveKind,
    pub marker: StyleMarkerMode,
    pub tooltip: StyleTooltipMode,
    pub minimap: ChartMinimapMode,
    pub baseline: f64,
}

/// 3D showcase chart model build request.
#[derive(Clone, Copy, Debug)]
pub struct Chart3dModelRequest {
    pub kind: Chart3dModeKind,
    pub cmap: Chart3dColormapKind,
    pub wireframe: VisibilityMode,
    pub contours: VisibilityMode,
    pub floor_map: VisibilityMode,
}

/// Pure domain chart data service interface (`Send + Sync + 'static`).
pub trait ShowcaseChartDataService: Send + Sync + 'static {
    fn initial_stock_bundle(
        &self,
        pack: ChartColorPack,
        conv: StockMarketConv,
    ) -> InitialStockBundle;
    fn build_stock_spec(
        &self,
        ids: [SeriesId; 5],
        candle: StockCandleKind,
        pivot: StockPivotMethod,
        minimap: ChartMinimapMode,
        theme: &ChartTheme,
    ) -> ChartSpec;
    fn initial_style_bundle(&self, pack: ChartColorPack, dark_mode: bool) -> InitialStyleBundle;
    fn build_style_model(
        &self,
        req: StyleModelRequest,
        theme: &ChartTheme,
    ) -> (ChartSpec, ChartDataset);
    fn style_preset_theme(&self, preset: StyleThemePreset) -> ChartTheme;
    fn current_color_pack_event(&self) -> ColorPackSyncEvent;
    fn subscribe_color_pack_sync(&self) -> LatestStream<ColorPackSyncEvent>;

    fn pivot_table(&self) -> PivotTable;
    fn evaluate_pivot_async(&self, spec: PivotSpec, revision: u64) -> PivotQueryFuture;

    fn build_3d_model(&self, req: Chart3dModelRequest) -> (Chart3dSpec, Chart3dDataset);

    fn latest_stock_tick(&self) -> Option<LiveOhlcSample>;
    fn push_stock_tick(&self) -> LiveOhlcSample;
    fn subscribe_stock_ticks(&self) -> LatestStream<Option<LiveOhlcSample>>;

    fn record_style_accent_rgb(&self, rgb: [u8; 3]);
    fn last_style_accent_rgb(&self) -> [u8; 3];
    fn active_subscriber_count(&self) -> usize;
    fn has_unpolled_streams(&self) -> bool;
}

struct LazyStockSeed {
    ohlc_50k: OhlcColumns,
    pivot_window: StockPivotWindow,
    live_gen: Mutex<LiveTickGenerator>,
}

/// Thread-safe in-memory chart data service with lazy on-demand 50K OHLCV and BI Pivot seeds.
pub struct InMemoryChartDataService {
    shell: Arc<dyn ShowcaseShellService>,
    stock_seed: OnceLock<LazyStockSeed>,
    tick_hub: LatestHub<Option<LiveOhlcSample>>,
    pivot_table: OnceLock<PivotTable>,
    accent_rgb: Mutex<[u8; 3]>,
}

impl InMemoryChartDataService {
    /// Initializes lightweight stream hubs; 50K OHLCV and BI pivot tables are built lazily on first access.
    #[must_use]
    pub fn new(shell: Arc<dyn ShowcaseShellService>) -> Self {
        Self::new_with_activity(shell, Arc::new(AtomicU64::new(0)))
    }

    /// Initializes lightweight stream hubs sharing an atomic `activity` epoch.
    #[must_use]
    pub fn new_with_activity(
        shell: Arc<dyn ShowcaseShellService>,
        activity: Arc<AtomicU64>,
    ) -> Self {
        let init_pack =
            chart_color_pack_for_state(shell.color_pack_index(), shell.custom_seed_hue());
        let init_accent = init_pack
            .accent_color(shell.color_scheme_mode() == super::domain_enums::ColorSchemeMode::Dark);
        Self {
            shell,
            stock_seed: OnceLock::new(),
            tick_hub: LatestHub::new_with_activity(None, activity),
            pivot_table: OnceLock::new(),
            accent_rgb: Mutex::new([init_accent.r, init_accent.g, init_accent.b]),
        }
    }

    fn stock_seed(&self) -> &LazyStockSeed {
        self.stock_seed.get_or_init(|| {
            let ohlc_50k = generate_stock_ohlc(50_000);
            let stock_theme = ChartTheme::trading_dark_kr();
            let (_, _, pivot_window, last_ema) = build_stock_model(
                ohlc_50k.clone(),
                CandleKind::Solid,
                Some(MarketPivotMethod::Classic),
                &stock_theme,
            );
            let live_gen = Mutex::new(LiveTickGenerator::from_ohlc(&ohlc_50k, last_ema));
            LazyStockSeed {
                ohlc_50k,
                pivot_window,
                live_gen,
            }
        })
    }

    fn ensure_pivot_table(&self) -> &PivotTable {
        self.pivot_table.get_or_init(build_bi_pivot_table)
    }
}

impl ShowcaseChartDataService for InMemoryChartDataService {
    fn initial_stock_bundle(
        &self,
        pack: ChartColorPack,
        conv: StockMarketConv,
    ) -> InitialStockBundle {
        let m_conv = match conv {
            StockMarketConv::KrJp => MarketConvention::KrJp,
            StockMarketConv::UsEu => MarketConvention::UsEu,
        };
        let theme = ChartTheme::trading_dark_kr()
            .with_color_pack(pack)
            .with_market_convention(m_conv);
        let (spec, dataset, _, _) = build_stock_model(
            self.stock_seed().ohlc_50k.clone(),
            CandleKind::Solid,
            Some(MarketPivotMethod::Classic),
            &theme,
        );
        let ids = [
            spec.series[0].id,
            spec.series[1].id,
            spec.series[2].id,
            spec.series[3].id,
            spec.series[4].id,
        ];
        InitialStockBundle {
            spec,
            dataset,
            theme,
            series_ids: ids,
        }
    }

    fn build_stock_spec(
        &self,
        ids: [SeriesId; 5],
        candle: StockCandleKind,
        pivot: StockPivotMethod,
        minimap: ChartMinimapMode,
        theme: &ChartTheme,
    ) -> ChartSpec {
        let kind = match candle {
            StockCandleKind::Solid => CandleKind::Solid,
            StockCandleKind::Hollow => CandleKind::Hollow,
            StockCandleKind::HeikinAshi => CandleKind::HeikinAshi,
        };
        let pm = match pivot {
            StockPivotMethod::Off => None,
            StockPivotMethod::Classic => Some(MarketPivotMethod::Classic),
            StockPivotMethod::Fibonacci => Some(MarketPivotMethod::Fibonacci),
            StockPivotMethod::Camarilla => Some(MarketPivotMethod::Camarilla),
            StockPivotMethod::Woodie => Some(MarketPivotMethod::Woodie),
        };
        build_stock_spec_from_series(
            ids,
            self.stock_seed().pivot_window,
            kind,
            pm,
            minimap.to_chart_minimap(),
            theme,
        )
    }

    fn initial_style_bundle(&self, pack: ChartColorPack, dark_mode: bool) -> InitialStyleBundle {
        let scheme = if dark_mode {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let theme = ChartTheme::from_color_pack(pack, scheme);
        let accent = theme.palette[0];
        self.record_style_accent_rgb([accent.r, accent.g, accent.b]);
        let (main_spec, main_data) = build_style_showcase_model(
            CurveKind::Linear,
            MarkerVisibility::Auto { min_gap_px: 20.0 },
            TooltipMode::Both,
            0.0,
            &theme,
        );
        let ((donut_spec, donut_data), (radar_spec, radar_data)) = build_donut_and_radar_models();
        InitialStyleBundle {
            main_spec,
            main_data,
            donut_spec,
            donut_data,
            radar_spec,
            radar_data,
            theme,
        }
    }

    fn build_style_model(
        &self,
        req: StyleModelRequest,
        theme: &ChartTheme,
    ) -> (ChartSpec, ChartDataset) {
        let ck = match req.curve {
            StyleCurveKind::Linear => CurveKind::Linear,
            StyleCurveKind::StepAfter => CurveKind::StepAfter,
            StyleCurveKind::MonotoneCubic => CurveKind::MonotoneCubic,
        };
        let mv = match req.marker {
            StyleMarkerMode::Always => MarkerVisibility::Always,
            StyleMarkerMode::Extrema => MarkerVisibility::ExtremaOnly,
            StyleMarkerMode::Auto => MarkerVisibility::Auto { min_gap_px: 20.0 },
        };
        let tt = match req.tooltip {
            StyleTooltipMode::Floating => TooltipMode::Floating,
            StyleTooltipMode::Docked => TooltipMode::Docked,
            StyleTooltipMode::Both => TooltipMode::Both,
        };
        let (mut sp, ds) = build_style_showcase_model(ck, mv, tt, req.baseline, theme);
        sp.minimap = req.minimap.to_chart_minimap();
        (sp, ds)
    }

    fn style_preset_theme(&self, preset: StyleThemePreset) -> ChartTheme {
        let kind = match preset {
            StyleThemePreset::Light => ThemePresetKind::Light,
            StyleThemePreset::Dark => ThemePresetKind::Dark,
            StyleThemePreset::TradingKr => ThemePresetKind::TradingDarkKr,
            StyleThemePreset::TradingUs => ThemePresetKind::TradingDarkUs,
            StyleThemePreset::MinimalPrint => ThemePresetKind::MinimalPrint,
            StyleThemePreset::HighContrast => ThemePresetKind::HighContrast,
        };
        ChartTheme::from_preset(kind)
    }

    fn current_color_pack_event(&self) -> ColorPackSyncEvent {
        ColorPackSyncEvent {
            pack_index: self.shell.color_pack_index(),
            custom_hue: self.shell.custom_seed_hue(),
            dark_mode: self.shell.color_scheme_mode() == super::domain_enums::ColorSchemeMode::Dark,
        }
    }

    fn subscribe_color_pack_sync(&self) -> LatestStream<ColorPackSyncEvent> {
        self.shell.subscribe_color_pack_sync()
    }

    fn pivot_table(&self) -> PivotTable {
        self.ensure_pivot_table().clone()
    }

    fn evaluate_pivot_async(&self, spec: PivotSpec, revision: u64) -> PivotQueryFuture {
        let res = DataPivotEngine::evaluate(self.ensure_pivot_table(), &spec);
        let summary = PivotQuerySummary {
            rows: res.row_labels.len(),
            cols: res.col_labels.len(),
            grand_total: res.grand_total,
            revision,
        };
        Box::pin(std::future::ready(Ok(summary)))
    }

    fn build_3d_model(&self, req: Chart3dModelRequest) -> (Chart3dSpec, Chart3dDataset) {
        let k = match req.kind {
            Chart3dModeKind::Surface => Chart3dKind::Surface,
            Chart3dModeKind::Bars => Chart3dKind::Bar3d,
            Chart3dModeKind::Scatter => Chart3dKind::Scatter3d,
        };
        let cm = ColorMap3d::from_code(req.cmap as u8 as i32);
        build_3d_demo_model(k, cm, req.wireframe, req.contours, req.floor_map)
    }

    fn latest_stock_tick(&self) -> Option<LiveOhlcSample> {
        self.tick_hub.current()
    }

    fn push_stock_tick(&self) -> LiveOhlcSample {
        let sample = self
            .stock_seed()
            .live_gen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next_sample();
        self.tick_hub.publish(Some(sample));
        sample
    }

    fn subscribe_stock_ticks(&self) -> LatestStream<Option<LiveOhlcSample>> {
        self.tick_hub.subscribe()
    }

    fn record_style_accent_rgb(&self, rgb: [u8; 3]) {
        *self
            .accent_rgb
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = rgb;
    }

    fn last_style_accent_rgb(&self) -> [u8; 3] {
        *self
            .accent_rgb
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn active_subscriber_count(&self) -> usize {
        self.tick_hub.subscriber_count()
    }

    fn has_unpolled_streams(&self) -> bool {
        self.tick_hub.has_unpolled_items()
    }
}
