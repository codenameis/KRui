//! Chart domain enums (`Stock`, `Style`, `BI Pivot`, and `3D Charts`) using `#[derive(KruiValue)]`.

use krui::charts::MinimapMode;
use krui::KruiValue;

/// Candlestick body style on the Stock 50K tab.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StockCandleKind {
    #[default]
    Solid = 0,
    Hollow = 1,
    HeikinAshi = 2,
}

/// Market convention (up/down color semantics) on the Stock 50K tab.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StockMarketConv {
    #[default]
    KrJp = 0,
    UsEu = 1,
}

/// Overlayed financial pivot line method on the Stock 50K tab.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StockPivotMethod {
    Off = 0,
    #[default]
    Classic = 1,
    Fibonacci = 2,
    Camarilla = 3,
    Woodie = 4,
}

/// Overview minimap visibility option on 2D charts.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartMinimapMode {
    Off = 0,
    #[default]
    Auto = 1,
    Always = 2,
}

impl ChartMinimapMode {
    /// Converts into the underlying `krui::charts::MinimapMode` setting.
    #[must_use]
    pub const fn to_chart_minimap(self) -> MinimapMode {
        match self {
            Self::Off => MinimapMode::Hidden,
            Self::Auto => MinimapMode::AutoWhenZoomed,
            Self::Always => MinimapMode::Always,
        }
    }
}

/// Style Studio built-in theme preset options.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleThemePreset {
    #[default]
    Light = 0,
    Dark = 1,
    TradingKr = 2,
    TradingUs = 3,
    MinimalPrint = 4,
    HighContrast = 5,
}

/// Style Studio line interpolation curve kind.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleCurveKind {
    #[default]
    Linear = 0,
    StepAfter = 1,
    MonotoneCubic = 2,
}

/// Style Studio marker visibility mode.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleMarkerMode {
    #[default]
    Auto = 0,
    Always = 1,
    Extrema = 2,
}

/// Style Studio tooltip presentation mode.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleTooltipMode {
    #[default]
    Both = 0,
    Floating = 1,
    Docked = 2,
}

/// BI Pivot row hierarchy preset.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PivotRowPreset {
    #[default]
    RegionQuarter = 0,
    CategoryRegion = 1,
    ChannelCategory = 2,
    Custom = 3,
}

/// BI Pivot column split dimension preset.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PivotColPreset {
    #[default]
    Category = 0,
    Quarter = 1,
    Channel = 2,
    None = 3,
    Custom = 4,
}

/// BI Pivot value aggregation operator.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PivotAggKind {
    #[default]
    Sum = 0,
    Avg = 1,
    Count = 2,
    Min = 3,
    Max = 4,
    Median = 5,
}

/// BI Pivot normalization mode.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PivotNormKind {
    #[default]
    Raw = 0,
    PctRow = 1,
    PctTotal = 2,
}

/// BI Pivot chart visualization kind.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PivotViewKind {
    #[default]
    Grouped = 0,
    Stacked = 1,
    Stacked100 = 2,
    Line = 3,
    Area = 4,
    Heatmap = 5,
    Pie = 6,
}

/// 3D Chart visualization kind.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chart3dModeKind {
    #[default]
    Surface = 0,
    Bars = 1,
    Scatter = 2,
}

/// 3D Chart height/scalar colormap palette.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chart3dColormapKind {
    #[default]
    SciChart = 0,
    Plasma = 1,
    Viridis = 2,
    Ocean = 3,
    Thermal = 4,
}

/// 3D Chart camera snap preset.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chart3dCameraPreset {
    #[default]
    Iso = 0,
    Top = 1,
    Side = 2,
}
