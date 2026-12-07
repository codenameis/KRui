//! Actions, Navigation, Containment, and OKLCH Seed Hue domain enums (`#[derive(KruiValue)]`).

use super::domain_enums::DEFAULT_CUSTOM_SEED_HUE_DEG;
use krui::KruiValue;

/// Segmented control density options on the `Actions` panel.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DensityMode {
    #[default]
    Standard = 0,
    Compact = 1,
    Comfortable = 2,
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

/// SplitButton menu selection on the `Actions` panel.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitSaveMode {
    #[default]
    SaveNow = 0,
    Draft = 1,
    ExportVersion = 2,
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

/// FAB speed-dial action kinds on the `Actions` panel.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FabQuickAction {
    #[default]
    NewDoc = 0,
    LoadRoi = 1,
    ExportTokens = 2,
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

/// Demo action triggers on `Actions`, `Navigation`, and `Selection` panels.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DemoActionKind {
    #[default]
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

/// Selected card / list item showcase variant on `Containment`.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowcaseCardKind {
    #[default]
    Elevated = 0,
    Filled = 1,
    Outlined = 2,
}

/// NavigationBar / NavigationRail destination on `Navigation`.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomNavDest {
    #[default]
    Primary = 0,
    Alerts = 1,
    Settings = 2,
}

/// Selected inline/modal navigation drawer destination.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerSection {
    #[default]
    ProjectRoot = 0,
    ComponentPack = 1,
    ThemeConfig = 2,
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

/// Active tab in the Primary Tabs demo on `Navigation`.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavTabKind {
    #[default]
    Overview = 0,
    TokenMap = 1,
    LayoutLog = 2,
}

/// Selected popup menu item on `Navigation`.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavMenuPreset {
    #[default]
    DefaultView = 0,
    ExpandedLayout = 1,
    TokenInspector = 2,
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

/// Preset OKLCH seed hues displayed in the custom hue panel.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeedHuePreset {
    Coral = 0,
    Mint = 1,
    Sky = 2,
    Iris = 3,
    Magenta = 4,
    #[default]
    Custom = 5,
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
            Self::Custom => DEFAULT_CUSTOM_SEED_HUE_DEG,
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
