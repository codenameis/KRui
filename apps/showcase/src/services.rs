//! Pure domain service layer (`Send + Sync + 'static`, 0 UI/Signal dependencies)
//! assembled once at application startup in [`ShowcaseServices`].

pub mod catalog_service;
pub mod chart_data_service;
pub mod chart_demo_data;
pub mod chart_demo_styles;
pub mod chart_enums;
pub mod chart_live_and_3d;
pub mod domain_enums;
pub mod domain_rows;
pub mod event_stream;
pub mod nav_action_enums;
pub mod shell_service;

pub use catalog_service::{filter_catalog_rows, InMemoryCatalogService, ShowcaseCatalogService};
pub use chart_data_service::{
    Chart3dModelRequest, InMemoryChartDataService, InitialStockBundle, InitialStyleBundle,
    PivotQuerySummary, ShowcaseChartDataService, StyleModelRequest,
};
pub use chart_enums::{
    Chart3dCameraPreset, Chart3dColormapKind, Chart3dModeKind, ChartMinimapMode, PivotAggKind,
    PivotColPreset, PivotNormKind, PivotRowPreset, PivotViewKind, StockCandleKind, StockMarketConv,
    StockPivotMethod, StyleCurveKind, StyleMarkerMode, StyleThemePreset, StyleTooltipMode,
};
pub use chart_live_and_3d::LiveOhlcSample;
pub use domain_enums::{
    ActiveOverlay, ChartDemoTab, ColorSchemeMode, ComponentCategory, EngineMode3d, ShowcasePage,
    ThemePack, COLOR_PACK_COUNT, CUSTOM_COLOR_PACK_INDEX, DEFAULT_CUSTOM_SEED_HUE_DEG,
    FULL_CIRCLE_HUE_DEG, SEED_HUE_STEP_DEG,
};
pub use domain_rows::{
    build_carousel_slides, build_color_pack_options, build_containment_list_items,
    chart_color_pack_for_state, clamp_color_pack_index, color_pack_slug_for_index,
    wrap_seed_hue_deg, CarouselSlideRow, CatalogRow, ColorPackOption, ContainmentListRow,
};
pub use nav_action_enums::{
    BottomNavDest, DemoActionKind, DensityMode, DrawerSection, FabQuickAction, NavMenuPreset,
    NavTabKind, SeedHuePreset, ShowcaseCardKind, SplitSaveMode,
};
pub use shell_service::{
    ColorPackSyncEvent, InMemoryShellService, ShowcaseConfig, ShowcaseShellService, SnackbarNotice,
};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

/// Root service composition bundle injected by `main.rs` / `krui-showcase-wasm.rs` / tests.
#[derive(Clone)]
pub struct ShowcaseServices {
    pub shell: Arc<dyn ShowcaseShellService>,
    pub catalog: Arc<dyn ShowcaseCatalogService>,
    pub charts: Arc<dyn ShowcaseChartDataService>,
}

impl ShowcaseServices {
    /// Builds default in-memory pure domain showcase services.
    #[must_use]
    pub fn new_in_memory() -> Self {
        Self::with_config(ShowcaseConfig::default())
    }

    /// Builds in-memory domain services configured with `config`.
    #[must_use]
    pub fn with_config(config: ShowcaseConfig) -> Self {
        let activity = Arc::new(AtomicU64::new(0));
        let shell_impl = Arc::new(InMemoryShellService::new_with_activity(
            config,
            Arc::clone(&activity),
        ));
        let shell: Arc<dyn ShowcaseShellService> = shell_impl;
        let catalog: Arc<dyn ShowcaseCatalogService> =
            Arc::new(InMemoryCatalogService::new(shell.clone()));
        let charts: Arc<dyn ShowcaseChartDataService> = Arc::new(
            InMemoryChartDataService::new_with_activity(shell.clone(), activity),
        );
        Self {
            shell,
            catalog,
            charts,
        }
    }

    /// Returns monotonic publish counter across showcase hubs.
    #[must_use]
    pub fn event_epoch(&self) -> u64 {
        self.shell.event_epoch()
    }

    /// Returns `true` when any broadcast stream subscriber still has an unpolled item.
    #[must_use]
    pub fn has_unpolled_streams(&self) -> bool {
        self.shell.has_unpolled_streams() || self.charts.has_unpolled_streams()
    }
}
