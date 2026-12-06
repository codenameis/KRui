//! Typed domain enums and immutable root application configuration (`ShowcaseAppState`).

use krui::*;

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

/// Top-level 3 pages of the redesigned KRui showcase.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowcasePage {
    Components = 0,
    Viewport3d = 1,
    Charts = 2,
}

impl ShowcasePage {
    /// Parses a slug or display name into `ShowcasePage`.
    #[cfg(any(feature = "desktop", feature = "preview"))]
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

impl_showcase_enum_parity!(
    ShowcasePage {
        Components,
        Viewport3d,
        Charts,
    },
    parse_fallback = ShowcasePage::from_slug
);

/// Six Material 3 component categories shown on the Components page.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentCategory {
    Actions = 0,
    Communication = 1,
    Containment = 2,
    Navigation = 3,
    Selection = 4,
    TextInputs = 5,
}

impl ComponentCategory {
    /// Clamps an integer index (`0..=5`) into a `ComponentCategory`.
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

    /// Parses a slug into `ComponentCategory`.
    #[cfg(any(feature = "desktop", feature = "preview"))]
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

impl_showcase_enum_parity!(
    ComponentCategory {
        Actions,
        Communication,
        Containment,
        Navigation,
        Selection,
        TextInputs,
    },
    parse_fallback = ComponentCategory::from_slug
);

/// Pure-CSS design system pack (`[data-theme]`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePack {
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
    #[cfg(any(feature = "desktop", feature = "preview"))]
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

impl_showcase_enum_parity!(
    ThemePack { Material, Tailwind },
    parse_fallback = ThemePack::from_slug
);

/// Active prefers-color-scheme evaluation mode.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSchemeMode {
    System = 0,
    Light = 1,
    Dark = 2,
}

impl ColorSchemeMode {
    /// Parses a color scheme slug.
    #[cfg(feature = "preview")]
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "system" | "auto" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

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

impl_showcase_enum_parity!(
    ColorSchemeMode {
        System,
        Light,
        Dark,
    },
    parse_fallback = ColorSchemeMode::from_slug
);

/// Active backend mode for the 3D viewport page.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineMode3d {
    RawWgpu = 0,
    BevyEcs = 1,
}

impl EngineMode3d {
    /// Numeric backend code (`0` = Raw wgpu, `1` = Bevy ECS).
    #[must_use]
    pub const fn as_code(self) -> i32 {
        self as i32
    }

    /// Parses a slug string.
    #[cfg(feature = "preview")]
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "raw-wgpu" | "wgpu" => Some(Self::RawWgpu),
            "bevy-ecs" | "bevy" => Some(Self::BevyEcs),
            _ => None,
        }
    }
}

impl_showcase_enum_parity!(
    EngineMode3d { RawWgpu, BevyEcs },
    parse_fallback = EngineMode3d::from_slug
);

/// Active studio tab on the Chart page.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartDemoTab {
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

    /// Parses a slug string.
    #[cfg(feature = "preview")]
    #[must_use]
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stock-50k" | "stock" => Some(Self::Stock50k),
            "style-packs" | "style" => Some(Self::StylePacks),
            "bi-pivot" | "pivot" => Some(Self::BiPivot),
            "charts-3d" | "3d" => Some(Self::Charts3d),
            _ => None,
        }
    }
}

impl_showcase_enum_parity!(
    ChartDemoTab {
        Stock50k,
        StylePacks,
        BiPivot,
        Charts3d,
    },
    parse_fallback = ChartDemoTab::from_slug
);

/// Immutable root application settings injected into Track 1 `#[state_holder]` models via `FromAppState`.
#[state_holder(readonly)]
#[derive(Clone)]
pub struct ShowcaseAppState {
    /// Initial active showcase page (`Components`, `Viewport3d`, or `Charts`).
    pub initial_page: ShowcasePage,
    /// Initial component category shown on the `Components` page.
    pub initial_category: ComponentCategory,
    /// Initial pure-CSS design system (`Material` or `Tailwind`).
    pub initial_theme: ThemePack,
    /// Initial color scheme preference (`System`, `Light`, or `Dark`).
    pub initial_color_scheme: ColorSchemeMode,
    /// Default OKLCH custom seed hue angle in degrees.
    pub initial_seed_hue_deg: i32,
}

impl Default for ShowcaseAppState {
    fn default() -> Self {
        Self {
            initial_page: ShowcasePage::Components,
            initial_category: ComponentCategory::Actions,
            initial_theme: ThemePack::Material,
            initial_color_scheme: ColorSchemeMode::System,
            initial_seed_hue_deg: DEFAULT_CUSTOM_SEED_HUE_DEG,
        }
    }
}
