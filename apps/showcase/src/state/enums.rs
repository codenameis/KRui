//! Domain enums replacing raw integer indices and parallel `is_*` boolean flags across showcase views.

/// Helper macro defining a `#[repr(u8)]` template-compatible domain enum with compile-time
/// (`IntoKruiTemplateScalar`) and live-preview (`IntoRegistryValue` / `TryFromRegistryValue`) parity.
macro_rules! define_showcase_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $( $var:ident = $val:expr ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr(u8)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $vis enum $name {
            $( $var = $val ),+
        }

        impl $name {
            /// Returns the canonical Rust variant identifier string for preview registry comparison.
            #[cfg(feature = "preview")]
            #[must_use]
            pub const fn as_variant_name(self) -> &'static str {
                match self {
                    $( Self::$var => stringify!($var) ),+
                }
            }

            /// Parses a case-insensitive variant name into `Self`.
            #[cfg(feature = "preview")]
            #[must_use]
            pub fn from_variant_name(raw: &str) -> Option<Self> {
                let trimmed = raw.trim();
                $(
                    if trimmed.eq_ignore_ascii_case(stringify!($var)) {
                        return Some(Self::$var);
                    }
                )+
                None
            }
        }

        impl krui::IntoKruiTemplateScalar for $name {
            fn into_krui_scalar(&self) -> krui::KruiTemplateScalar {
                krui::KruiTemplateScalar::Int(*self as u8 as i64)
            }
        }

        #[cfg(feature = "preview")]
        impl krui::IntoRegistryValue for $name {
            fn into_registry_value(self) -> krui::Value {
                krui::Value::Str(self.as_variant_name().to_string())
            }
        }

        #[cfg(feature = "preview")]
        impl krui::RegistryFieldExt for $name {
            fn registry_field_get(&self) -> Option<krui::Value> {
                Some(krui::Value::Str(self.as_variant_name().to_string()))
            }
        }

        #[cfg(feature = "preview")]
        impl krui::TryFromRegistryValue for $name {
            fn try_from_registry_value(value: &krui::Value) -> Option<Self> {
                value.as_str().and_then(Self::from_variant_name)
            }
        }
    };
}

/// Helper macro connecting an existing `#[repr(u8)]` enum (with custom slugs) to KRui template expressions.
macro_rules! impl_showcase_enum_parity {
    (
        $name:ident {
            $( $var:ident ),+ $(,)?
        },
        parse_fallback = $fallback:expr
    ) => {
        impl $name {
            /// Returns the exact Rust variant identifier string (matches `TemplateExpr::EnumVariant`).
            #[cfg(feature = "preview")]
            #[must_use]
            pub const fn as_variant_name(self) -> &'static str {
                match self {
                    $( Self::$var => stringify!($var) ),+
                }
            }

            /// Parses either the Rust variant identifier or canonical slug.
            #[cfg(feature = "preview")]
            #[must_use]
            pub fn from_variant_or_slug(raw: &str) -> Option<Self> {
                let trimmed = raw.trim();
                $(
                    if trimmed.eq_ignore_ascii_case(stringify!($var)) {
                        return Some(Self::$var);
                    }
                )+
                ($fallback)(trimmed)
            }
        }

        impl krui::IntoKruiTemplateScalar for $name {
            fn into_krui_scalar(&self) -> krui::KruiTemplateScalar {
                krui::KruiTemplateScalar::Int(*self as u8 as i64)
            }
        }

        #[cfg(feature = "preview")]
        impl krui::IntoRegistryValue for $name {
            fn into_registry_value(self) -> krui::Value {
                krui::Value::Str(self.as_variant_name().to_string())
            }
        }

        #[cfg(feature = "preview")]
        impl krui::RegistryFieldExt for $name {
            fn registry_field_get(&self) -> Option<krui::Value> {
                Some(krui::Value::Str(self.as_variant_name().to_string()))
            }
        }

        #[cfg(feature = "preview")]
        impl krui::TryFromRegistryValue for $name {
            fn try_from_registry_value(value: &krui::Value) -> Option<Self> {
                value.as_str().and_then(Self::from_variant_or_slug)
            }
        }
    };
}

/// Defines a keyed option item holder for `<for each={opt in ...} key={opt.id}>` option strips.
macro_rules! define_enum_option_row {
    ($row:ident, $enum_ty:ty) => {
        /// Keyed option item rendered inside `<for>` option toolbars.
        #[krui::state_holder]
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $row {
            /// Unique stable key within the list.
            pub id: i32,
            /// Button display text.
            pub label: String,
            /// Typed enum option passed to click handlers and active checks.
            pub value: $enum_ty,
        }

        #[cfg(feature = "preview")]
        impl krui::TryFromRegistryValue for $row {
            fn try_from_registry_value(_value: &krui::Value) -> Option<Self> {
                None
            }
        }
    };
}

define_showcase_enum! {
    /// Mutually exclusive full-viewport showcase scrim overlay.
    pub enum ActiveOverlay {
        None = 0,
        SyncDialog = 1,
        BottomSheet = 2,
        SideSheet = 3,
        SearchOverlay = 4,
        ModalDrawer = 5,
    }
}

impl ActiveOverlay {
    /// Status banner message emitted when `Escape` dismisses the overlay.
    #[must_use]
    pub const fn dismiss_message(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::SyncDialog => Some("Dialog 닫힘"),
            Self::BottomSheet => Some("BottomSheet 닫힘"),
            Self::SideSheet => Some("SideSheet 닫힘"),
            Self::SearchOverlay => Some("검색 오버레이 닫힘"),
            Self::ModalDrawer => Some("모달 서랍 닫힘"),
        }
    }
}

define_showcase_enum! {
    /// Segmented control density options on the `Actions` panel.
    pub enum DensityMode {
        Standard = 0,
        Compact = 1,
        Comfortable = 2,
    }
}

impl DensityMode {
    /// Localized display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Standard => "보통 (Default)",
            Self::Compact => "컴팩트 (-4px)",
            Self::Comfortable => "터치 여유 (+4px)",
        }
    }
}

define_showcase_enum! {
    /// SplitButton menu selection on the `Actions` panel.
    pub enum SplitSaveMode {
        SaveNow = 0,
        Draft = 1,
        ExportVersion = 2,
    }
}

impl SplitSaveMode {
    /// Localized display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SaveNow => "즉시 저장",
            Self::Draft => "임시 보관",
            Self::ExportVersion => "새 버전 내보내기",
        }
    }
}

define_showcase_enum! {
    /// FAB speed-dial action kinds on the `Actions` panel.
    pub enum FabQuickAction {
        NewDoc = 0,
        LoadRoi = 1,
        ExportTokens = 2,
    }
}

impl FabQuickAction {
    /// Localized display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NewDoc => "새 문서 작성",
            Self::LoadRoi => "ROI 이미지 불러오기",
            Self::ExportTokens => "테마 토큰 내보내기",
        }
    }
}

define_showcase_enum! {
    /// Demo action triggers on `Actions`, `Navigation`, and `Selection` panels.
    pub enum DemoActionKind {
        Filled = 0,
        Elevated = 1,
        Tonal = 2,
        Outlined = 3,
        Text = 4,
        FabSm = 5,
        FabMd = 6,
        FabLg = 7,
        FabExt = 8,
    }
}

impl DemoActionKind {
    /// Display name for the activity banner.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Filled => "Filled Button",
            Self::Elevated => "Elevated Button",
            Self::Tonal => "Tonal Button",
            Self::Outlined => "Outlined Button",
            Self::Text => "Text Button",
            Self::FabSm => "Small FAB",
            Self::FabMd => "Medium FAB",
            Self::FabLg => "Large FAB",
            Self::FabExt => "Extended FAB",
        }
    }
}

define_showcase_enum! {
    /// Selected card / list item showcase variant on `Containment`.
    pub enum ShowcaseCardKind {
        Elevated = 0,
        Filled = 1,
        Outlined = 2,
    }
}

define_showcase_enum! {
    /// NavigationBar / NavigationRail destination on `Navigation`.
    pub enum BottomNavDest {
        Primary = 0,
        Alerts = 1,
        Settings = 2,
    }
}

define_showcase_enum! {
    /// Selected inline/modal navigation drawer destination.
    pub enum DrawerSection {
        ProjectRoot = 0,
        ComponentPack = 1,
        ThemeConfig = 2,
    }
}

impl DrawerSection {
    /// Localized display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProjectRoot => "프로젝트 루트",
            Self::ComponentPack => "기본 컴포넌트 팩",
            Self::ThemeConfig => "테마 프리셋 설정",
        }
    }
}

define_showcase_enum! {
    /// Active tab in the Primary Tabs demo on `Navigation`.
    pub enum NavTabKind {
        Overview = 0,
        TokenMap = 1,
        LayoutLog = 2,
    }
}

define_showcase_enum! {
    /// Selected popup menu item on `Navigation`.
    pub enum NavMenuPreset {
        DefaultView = 0,
        ExpandedLayout = 1,
        TokenInspector = 2,
    }
}

impl NavMenuPreset {
    /// Localized display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DefaultView => "기본 보기",
            Self::ExpandedLayout => "확장 레이아웃",
            Self::TokenInspector => "토큰 인스펙터",
        }
    }
}

define_showcase_enum! {
    /// Preset OKLCH seed hues displayed in the custom hue panel.
    pub enum SeedHuePreset {
        Coral = 0,
        Mint = 1,
        Sky = 2,
        Iris = 3,
        Magenta = 4,
        Custom = 5,
    }
}

impl SeedHuePreset {
    /// Preset hue angle in degrees (`0..360`).
    #[must_use]
    pub const fn degrees(self) -> i32 {
        match self {
            Self::Coral => 15,
            Self::Mint => 145,
            Self::Sky => 210,
            Self::Iris => 285,
            Self::Magenta => 335,
            Self::Custom => super::app_state::DEFAULT_CUSTOM_SEED_HUE_DEG,
        }
    }

    /// Maps an angle in degrees to its matching preset or [`Self::Custom`].
    #[must_use]
    pub const fn from_degrees(deg: i32) -> Self {
        match deg {
            15 => Self::Coral,
            145 => Self::Mint,
            210 => Self::Sky,
            285 => Self::Iris,
            335 => Self::Magenta,
            _ => Self::Custom,
        }
    }
}

define_showcase_enum! {
    /// Candlestick body style on the Stock 50K tab.
    pub enum StockCandleKind {
        Solid = 0,
        Hollow = 1,
        HeikinAshi = 2,
    }
}

define_showcase_enum! {
    /// Market convention (up/down color semantics) on the Stock 50K tab.
    pub enum StockMarketConv {
        KrJp = 0,
        UsEu = 1,
    }
}

define_showcase_enum! {
    /// Overlayed financial pivot line method on the Stock 50K tab.
    pub enum StockPivotMethod {
        Off = 0,
        Classic = 1,
        Fibonacci = 2,
        Camarilla = 3,
        Woodie = 4,
    }
}

define_showcase_enum! {
    /// Overview minimap visibility option on 2D charts.
    pub enum ChartMinimapMode {
        Off = 0,
        Auto = 1,
        Always = 2,
    }
}

impl ChartMinimapMode {
    /// Converts into the underlying `krui::charts::MinimapMode` setting.
    #[must_use]
    pub const fn to_chart_minimap(self) -> krui::charts::MinimapMode {
        match self {
            Self::Off => krui::charts::MinimapMode::Hidden,
            Self::Auto => krui::charts::MinimapMode::AutoWhenZoomed,
            Self::Always => krui::charts::MinimapMode::Always,
        }
    }
}

define_showcase_enum! {
    /// Style Studio built-in theme preset options.
    pub enum StyleThemePreset {
        Light = 0,
        Dark = 1,
        TradingKr = 2,
        TradingUs = 3,
        MinimalPrint = 4,
        HighContrast = 5,
    }
}

define_showcase_enum! {
    /// Style Studio line interpolation curve kind.
    pub enum StyleCurveKind {
        Linear = 0,
        StepAfter = 1,
        MonotoneCubic = 2,
    }
}

define_showcase_enum! {
    /// Style Studio marker visibility mode.
    pub enum StyleMarkerMode {
        Auto = 0,
        Always = 1,
        Extrema = 2,
    }
}

define_showcase_enum! {
    /// Style Studio tooltip presentation mode.
    pub enum StyleTooltipMode {
        Both = 0,
        Floating = 1,
        Docked = 2,
    }
}

define_showcase_enum! {
    /// BI Pivot row hierarchy preset.
    pub enum PivotRowPreset {
        RegionQuarter = 0,
        CategoryRegion = 1,
        ChannelCategory = 2,
        Custom = 3,
    }
}

define_showcase_enum! {
    /// BI Pivot column split dimension preset.
    pub enum PivotColPreset {
        Category = 0,
        Quarter = 1,
        Channel = 2,
        None = 3,
        Custom = 4,
    }
}

define_showcase_enum! {
    /// BI Pivot value aggregation operator.
    pub enum PivotAggKind {
        Sum = 0,
        Avg = 1,
        Count = 2,
        Min = 3,
        Max = 4,
        Median = 5,
    }
}

define_showcase_enum! {
    /// BI Pivot normalization mode.
    pub enum PivotNormKind {
        Raw = 0,
        PctRow = 1,
        PctTotal = 2,
    }
}

define_showcase_enum! {
    /// BI Pivot chart visualization kind.
    pub enum PivotViewKind {
        Grouped = 0,
        Stacked = 1,
        Stacked100 = 2,
        Line = 3,
        Area = 4,
        Heatmap = 5,
        Pie = 6,
    }
}

define_showcase_enum! {
    /// 3D Chart visualization kind.
    pub enum Chart3dModeKind {
        Surface = 0,
        Bars = 1,
        Scatter = 2,
    }
}

define_showcase_enum! {
    /// 3D Chart height/scalar colormap palette.
    pub enum Chart3dColormapKind {
        SciChart = 0,
        Plasma = 1,
        Viridis = 2,
        Ocean = 3,
        Thermal = 4,
    }
}

define_showcase_enum! {
    /// 3D Chart camera snap preset.
    pub enum Chart3dCameraPreset {
        Iso = 0,
        Top = 1,
        Side = 2,
    }
}

define_enum_option_row!(CandleOptionRow, StockCandleKind);
define_enum_option_row!(MarketConvOptionRow, StockMarketConv);
define_enum_option_row!(PivotMethodOptionRow, StockPivotMethod);
define_enum_option_row!(StyleThemeOptionRow, StyleThemePreset);
define_enum_option_row!(StyleCurveOptionRow, StyleCurveKind);
define_enum_option_row!(StyleMarkerOptionRow, StyleMarkerMode);
define_enum_option_row!(StyleTooltipOptionRow, StyleTooltipMode);
define_enum_option_row!(PivotRowOptionRow, PivotRowPreset);
define_enum_option_row!(PivotColOptionRow, PivotColPreset);
define_enum_option_row!(PivotAggOptionRow, PivotAggKind);
define_enum_option_row!(PivotNormOptionRow, PivotNormKind);
define_enum_option_row!(PivotViewOptionRow, PivotViewKind);
define_enum_option_row!(Colormap3dOptionRow, Chart3dColormapKind);
define_enum_option_row!(Camera3dOptionRow, Chart3dCameraPreset);
