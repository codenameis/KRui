//! Shell, page, category, theme, color-scheme, overlay, and 3D engine domain enums (`#[derive(KruiValue)]`).

use krui::{ColorSchemePreference, KruiValue};

/// Default custom OKLCH seed hue angle in degrees.
pub const DEFAULT_CUSTOM_SEED_HUE_DEG: i32 = 250;
/// Step size in degrees for custom OKLCH seed hue buttons.
pub const SEED_HUE_STEP_DEG: i32 = 15;
/// Full circle hue wrap modulus in degrees.
pub const FULL_CIRCLE_HUE_DEG: i32 = 360;
/// Total number of built-in CSS color packs (`default` .. `custom`).
pub const COLOR_PACK_COUNT: usize = 9;
/// Index of the custom OKLCH color pack (`8`).
pub const CUSTOM_COLOR_PACK_INDEX: i32 = (COLOR_PACK_COUNT as i32) - 1;

/// Top-level 3 pages of the KRui showcase.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowcasePage {
    #[default]
    Components = 0,
    Viewport3d = 1,
    Charts = 2,
}

impl ShowcasePage {
    /// Parses a slug or display name into [`ShowcasePage`].
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "components" | "component" => Some(Self::Components),
            "3d" | "viewport3d" => Some(Self::Viewport3d),
            "chart" | "charts" => Some(Self::Charts),
            _ => None,
        }
    }

    /// Human-readable page title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Components => "Components (47종 M3 · Tailwind UI Kit)",
            Self::Viewport3d => "3D Viewport (Raw wgpu / Bevy 0.15 ECS)",
            Self::Charts => "Chart Studio (50K Financial · BI Pivot · 3D Charts)",
        }
    }
}

/// Six Material 3 component categories shown on the `Components` page.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComponentCategory {
    #[default]
    Actions = 0,
    Communication = 1,
    Containment = 2,
    Navigation = 3,
    Selection = 4,
    TextInputs = 5,
}

impl ComponentCategory {
    /// Clamps an integer index (`0..=5`) into a [`ComponentCategory`].
    #[must_use]
    pub const fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::Communication,
            2 => Self::Containment,
            3 => Self::Navigation,
            4 => Self::Selection,
            5 => Self::TextInputs,
            _ => Self::Actions,
        }
    }

    /// Canonical slug identifier.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Actions => "actions",
            Self::Communication => "communication",
            Self::Containment => "containment",
            Self::Navigation => "navigation",
            Self::Selection => "selection",
            Self::TextInputs => "text_inputs",
        }
    }

    /// Parses a slug into [`ComponentCategory`].
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "actions" => Some(Self::Actions),
            "communication" => Some(Self::Communication),
            "containment" => Some(Self::Containment),
            "navigation" => Some(Self::Navigation),
            "selection" => Some(Self::Selection),
            "text_inputs" | "textinputs" => Some(Self::TextInputs),
            _ => None,
        }
    }

    /// Localized display title for the category header.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Actions => "Actions",
            Self::Communication => "Communication",
            Self::Containment => "Containment",
            Self::Navigation => "Navigation",
            Self::Selection => "Selection",
            Self::TextInputs => "Text Inputs",
        }
    }

    /// Short description of components in this category.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Actions => {
                "Button · FAB · ExtendedFAB · FabMenu · IconButton · SegmentedButton · SplitButton"
            }
            Self::Communication => "Badge · LinearProgress · CircularProgress · Snackbar · Tooltip",
            Self::Containment => {
                "Card · Carousel · Dialog · Divider · List · BottomSheet · SideSheet · MICL"
            }
            Self::Navigation => {
                "TopAppBar · BottomAppBar · NavigationBar · Rail · Drawer · Tabs · Menu · Toolbar"
            }
            Self::Selection => {
                "Checkbox · Radio · Switch · Slider · Chip · Select · DatePicker · TimePicker"
            }
            Self::TextInputs => {
                "TextField (Filled / Outlined / Password · 한국어 IME) · SearchBar · SearchView"
            }
        }
    }
}

/// Pure-CSS design system pack (`[data-theme]`).
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePack {
    #[default]
    Material = 0,
    Tailwind = 1,
}

impl ThemePack {
    /// CSS `data-theme` attribute slug.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Material => "material",
            Self::Tailwind => "tailwind",
        }
    }

    /// Parses a theme slug.
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "material" => Some(Self::Material),
            "tailwind" => Some(Self::Tailwind),
            _ => None,
        }
    }

    /// Human-readable theme name.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Material => "Material 3",
            Self::Tailwind => "Tailwind v4",
        }
    }

    /// Shape and surface summary string.
    #[must_use]
    pub const fn shape_spec(self) -> &'static str {
        match self {
            Self::Material => "btn 999px (Pill) · card 12px · 포인터 물결 · 순수 CSS",
            Self::Tailwind => "btn 6px (rounded-md) · card 12px · 1px Ring · 순수 CSS",
        }
    }
}

/// Active `prefers-color-scheme` evaluation mode.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSchemeMode {
    #[default]
    System = 0,
    Light = 1,
    Dark = 2,
}

impl ColorSchemeMode {
    /// Button pill label (`Auto` / `Light` / `Dark`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "Auto",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Converts to `krui::ColorSchemePreference`.
    #[must_use]
    pub const fn preference(self) -> ColorSchemePreference {
        match self {
            Self::System => ColorSchemePreference::System,
            Self::Light => ColorSchemePreference::Light,
            Self::Dark => ColorSchemePreference::Dark,
        }
    }

    /// Cycles `System -> Light -> Dark -> System`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

/// Active backend mode for the 3D viewport page.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineMode3d {
    #[default]
    RawWgpu = 0,
    BevyEcs = 1,
}

impl EngineMode3d {
    /// Numeric backend code (`0` = Raw wgpu, `1` = Bevy ECS).
    #[must_use]
    pub const fn as_code(self) -> i32 {
        self as i32
    }
}

/// Active studio tab on the `Chart` page.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartDemoTab {
    #[default]
    Stock50k = 0,
    StylePacks = 1,
    BiPivot = 2,
    Charts3d = 3,
}

impl ChartDemoTab {
    /// Canonical slug string.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Stock50k => "stock-50k",
            Self::StylePacks => "style-packs",
            Self::BiPivot => "bi-pivot",
            Self::Charts3d => "charts-3d",
        }
    }
}

/// Mutually exclusive full-viewport showcase scrim overlay.
#[repr(u8)]
#[derive(KruiValue, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveOverlay {
    #[default]
    None = 0,
    SyncDialog = 1,
    BottomSheet = 2,
    SideSheet = 3,
    SearchOverlay = 4,
    ModalDrawer = 5,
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
