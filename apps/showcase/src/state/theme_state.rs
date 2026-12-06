//! Pure-CSS design theme (`Material 3` / `Tailwind v4`), 9 color packs, OKLCH custom seed hue,
//! color scheme (`System` / `Light` / `Dark`), and global motion-pause state holder.

use super::app_state::{
    ColorSchemeMode, ShowcaseAppState, ThemePack, COLOR_PACK_COUNT, CUSTOM_COLOR_PACK_INDEX,
    FULL_CIRCLE_HUE_DEG, SEED_HUE_STEP_DEG,
};
use super::enums::SeedHuePreset;
use krui::*;

const MAX_COLOR_PACK_INDEX: i32 = CUSTOM_COLOR_PACK_INDEX;

struct ColorPackMeta {
    slug: &'static str,
    name: &'static str,
}

const COLOR_PACK_META: [ColorPackMeta; COLOR_PACK_COUNT] = [
    ColorPackMeta {
        slug: "default",
        name: "Theme Default",
    },
    ColorPackMeta {
        slug: "ocean",
        name: "Ocean Blue",
    },
    ColorPackMeta {
        slug: "emerald",
        name: "Emerald",
    },
    ColorPackMeta {
        slug: "rose",
        name: "Rose",
    },
    ColorPackMeta {
        slug: "amber",
        name: "Amber",
    },
    ColorPackMeta {
        slug: "violet",
        name: "Violet",
    },
    ColorPackMeta {
        slug: "cyan",
        name: "Cyan",
    },
    ColorPackMeta {
        slug: "slate",
        name: "Slate Mono",
    },
    ColorPackMeta {
        slug: "custom",
        name: "Custom (OKLCH)",
    },
];

/// Color pack chip/swatch view model (`<for key={pack.id}>`).
#[state_holder]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorPackOption {
    /// Stable pack index (`0..=8`).
    pub id: i32,
    /// CSS `data-color` attribute slug.
    pub slug: String,
    /// Display name.
    pub name: String,
}

#[cfg(feature = "preview")]
impl krui::TryFromRegistryValue for ColorPackOption {
    fn try_from_registry_value(_value: &krui::Value) -> Option<Self> {
        None
    }
}

/// Builds the 9 built-in CSS color pack options.
#[must_use]
pub fn build_color_pack_options() -> Vec<ColorPackOption> {
    COLOR_PACK_META
        .iter()
        .enumerate()
        .map(|(id, meta)| ColorPackOption {
            id: id as i32,
            slug: meta.slug.to_string(),
            name: meta.name.to_string(),
        })
        .collect()
}

/// Clamps color pack index into `0..=8`.
#[must_use]
pub fn clamp_color_pack_index(idx: i32) -> i32 {
    idx.clamp(0, MAX_COLOR_PACK_INDEX)
}

/// Wraps OKLCH seed hue angle into `0..360`.
#[must_use]
pub const fn wrap_seed_hue_deg(hue: i32) -> i32 {
    hue.rem_euclid(FULL_CIRCLE_HUE_DEG)
}

/// Returns CSS `data-color` slug for `idx`.
#[must_use]
pub fn color_pack_slug_for_index(idx: i32) -> &'static str {
    let clamped = clamp_color_pack_index(idx) as usize;
    COLOR_PACK_META
        .get(clamped)
        .map_or("default", |meta| meta.slug)
}

/// Maps active color pack index and custom seed hue to [`krui_ui::ChartColorPack`].
#[must_use]
pub fn chart_color_pack_for_state(idx: i32, custom_hue: i32) -> krui_ui::ChartColorPack {
    let clamped = clamp_color_pack_index(idx);
    if clamped == CUSTOM_COLOR_PACK_INDEX {
        return krui_ui::ChartColorPack::CustomHue(wrap_seed_hue_deg(custom_hue) as f32);
    }
    krui_ui::ChartColorPack::from_slug(color_pack_slug_for_index(clamped))
}

/// Reactive theme, color pack, OKLCH hue, color-scheme, and motion-pause state holder.
#[state_holder]
#[derive(Clone)]
pub struct ThemeState {
    /// Active CSS design system (`Material` | `Tailwind`).
    pub theme: Signal<ThemePack>,
    /// Active CSS `data-theme` slug.
    pub theme_slug: Computed<String>,
    /// Display name of active theme.
    pub theme_name: Computed<String>,
    /// Shape and FX summary string.
    pub theme_shape_spec: Computed<String>,
    /// Active CSS color pack index (`0..=8`).
    pub color_pack_index: Signal<i32>,
    /// Active CSS `data-color` slug.
    pub color_pack_slug: Computed<String>,
    /// Derived flag: `true` when `Custom (OKLCH)` pack is active.
    pub is_custom_color: Computed<bool>,
    /// Custom OKLCH seed hue angle (`0..=359` deg).
    pub custom_seed_hue: Signal<i32>,
    /// Active OKLCH preset matching `custom_seed_hue` (or `SeedHuePreset::Custom`).
    pub active_hue_preset: Computed<SeedHuePreset>,
    /// CSS variable `--krui-seed-hue` string binding.
    pub custom_seed_hue_css: Computed<String>,
    /// All 9 color pack options for `<for>`.
    pub color_packs: Signal<Vec<ColorPackOption>>,
    /// Range slider input callback for live OKLCH hue scrubbing.
    pub on_seed_hue_input: Callback<String>,
    /// Active color scheme evaluation mode.
    pub color_scheme_mode: Signal<ColorSchemeMode>,
    /// Dark mode boolean flag synced with `color_scheme_mode`.
    pub dark_mode: Signal<bool>,
    /// Button label (`Auto` | `Light` | `Dark`).
    pub color_scheme_label: Computed<String>,
    /// Global reduced-motion / animation pause toggle.
    pub animations_paused: Signal<bool>,
}

impl FromAppState<ShowcaseAppState> for ThemeState {
    fn from_app_state(app: &ShowcaseAppState) -> Self {
        let theme = Signal::new(app.initial_theme);
        let color_pack_index = Signal::new(0);
        let custom_seed_hue = Signal::new(wrap_seed_hue_deg(app.initial_seed_hue_deg));
        let color_scheme_mode = Signal::new(app.initial_color_scheme);
        let dark_mode = Signal::new(app.initial_color_scheme == ColorSchemeMode::Dark);
        let animations_paused = Signal::new(false);

        let theme_slug = Computed::new(move || theme.get().slug().to_string());
        let theme_name = Computed::new(move || theme.get().display_name().to_string());
        let theme_shape_spec = Computed::new(move || theme.get().shape_spec().to_string());

        let color_pack_slug =
            Computed::new(move || color_pack_slug_for_index(color_pack_index.get()).to_string());
        let is_custom_color =
            Computed::new(move || color_pack_index.get() == CUSTOM_COLOR_PACK_INDEX);
        let active_hue_preset =
            Computed::new(move || SeedHuePreset::from_degrees(custom_seed_hue.get()));
        let custom_seed_hue_css = Computed::new(move || custom_seed_hue.get().to_string());
        let color_scheme_label = Computed::new(move || color_scheme_mode.get().label().to_string());

        let mut state = Self {
            theme,
            theme_slug,
            theme_name,
            theme_shape_spec,
            color_pack_index,
            color_pack_slug,
            is_custom_color,
            custom_seed_hue,
            active_hue_preset,
            custom_seed_hue_css,
            color_packs: Signal::new(build_color_pack_options()),
            on_seed_hue_input: Callback::noop(),
            color_scheme_mode,
            dark_mode,
            color_scheme_label,
            animations_paused,
        };
        let this = state.clone();
        state.on_seed_hue_input = Callback::new(move |raw: String| {
            if let Ok(parsed) = raw.trim().parse::<f32>() {
                if parsed.is_finite() {
                    this.set_custom_seed_hue(parsed.round() as i32);
                }
            }
        });
        state
    }
}

#[state_holder]
impl ThemeState {
    /// Selects a [`ThemePack`] (`Material` | `Tailwind`).
    pub fn select_theme(&self, pack: ThemePack) {
        self.theme.set(pack);
    }

    /// Switches pure-CSS theme pack to `Material 3`.
    pub fn select_material(&self) {
        self.select_theme(ThemePack::Material);
    }

    /// Switches pure-CSS theme pack to `Tailwind v4`.
    pub fn select_tailwind(&self) {
        self.select_theme(ThemePack::Tailwind);
    }

    /// Toggles Light / Dark mode explicitly.
    pub fn toggle_dark_mode(&self) {
        let next_dark = !self.dark_mode.get_untracked();
        let next_mode = if next_dark {
            ColorSchemeMode::Dark
        } else {
            ColorSchemeMode::Light
        };
        self.set_color_scheme_mode(next_mode);
    }

    /// Cycles color scheme preference (`Auto -> Light -> Dark -> Auto`).
    pub fn cycle_color_scheme_mode(&self) {
        let next = self.color_scheme_mode.get_untracked().next();
        self.set_color_scheme_mode(next);
    }

    /// Toggles global reduced-motion / animation pause.
    pub fn toggle_animations_paused(&self) {
        self.animations_paused.update(|v| *v = !*v);
    }

    /// Selects one of the 9 built-in CSS color packs (`0..=8`).
    pub fn select_color_pack(&self, idx: i32) {
        self.color_pack_index.set(clamp_color_pack_index(idx));
    }

    /// Activates the `custom` color pack from a preset hue enum.
    pub fn apply_hue_preset(&self, preset: SeedHuePreset) {
        self.set_custom_seed_hue(preset.degrees());
    }

    /// Steps custom OKLCH seed hue backward by `SEED_HUE_STEP_DEG`.
    pub fn prev_custom_seed_hue(&self) {
        self.step_custom_seed_hue(-SEED_HUE_STEP_DEG);
    }

    /// Steps custom OKLCH seed hue forward by `SEED_HUE_STEP_DEG`.
    pub fn next_custom_seed_hue(&self) {
        self.step_custom_seed_hue(SEED_HUE_STEP_DEG);
    }
}

impl ThemeState {
    /// Activates the `custom` color pack with OKLCH hue `hue` (`0..=359` deg).
    pub fn set_custom_seed_hue(&self, hue: i32) {
        let wrapped = wrap_seed_hue_deg(hue);
        let this = self.clone();
        batch(move || {
            this.color_pack_index.set(CUSTOM_COLOR_PACK_INDEX);
            this.custom_seed_hue.set(wrapped);
        });
    }

    /// Rotates custom OKLCH seed hue by `delta` degrees.
    pub fn step_custom_seed_hue(&self, delta: i32) {
        let next = self.custom_seed_hue.get_untracked() + delta;
        self.set_custom_seed_hue(next);
    }

    /// Sets [`ColorSchemeMode`] and keeps `dark_mode` synchronized.
    pub fn set_color_scheme_mode(&self, mode: ColorSchemeMode) {
        let dark = mode == ColorSchemeMode::Dark;
        let this = self.clone();
        batch(move || {
            this.color_scheme_mode.set(mode);
            this.dark_mode.set(dark);
        });
    }

    /// Returns active [`krui::ColorSchemePreference`].
    #[must_use]
    pub fn current_color_scheme_pref(&self) -> ColorSchemePreference {
        self.color_scheme_mode.get_untracked().preference()
    }

    /// Serializes current theme token metadata to JSON.
    #[must_use]
    pub fn theme_tokens_json(&self) -> String {
        let name = self.theme_name.get_untracked().replace('"', "\\\"");
        let slug = self.theme_slug.get_untracked().replace('"', "\\\"");
        let color_slug = self.color_pack_slug.get_untracked().replace('"', "\\\"");
        let seed_hue = self.custom_seed_hue.get_untracked();
        let scheme = self.color_scheme_label.get_untracked().replace('"', "\\\"");
        let motion = self.animations_paused.get_untracked();
        let spec = self.theme_shape_spec.get_untracked().replace('"', "\\\"");
        format!(
            r#"{{"theme":"{name}","data_theme":"{slug}","data_color":"{color_slug}","seed_hue":{seed_hue},"color_scheme":"{scheme}","reduced_motion":{motion},"shape_spec":"{spec}"}}"#
        )
    }

    /// Copies serialized theme token JSON to the OS clipboard on desktop builds.
    pub fn copy_theme_tokens_to_clipboard(&self) -> String {
        let json = self.theme_tokens_json();
        copy_theme_json_desktop(&json);
        let name = self.theme_name.get_untracked();
        let color_slug = self.color_pack_slug.get_untracked();
        format!("{name} ({color_slug}) 테마 토큰 JSON을 클립보드에 복사했습니다.")
    }
}

fn copy_theme_json_desktop(json: &str) {
    #[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
    set_clipboard_text(json);
    #[cfg(not(all(feature = "desktop", not(target_arch = "wasm32"))))]
    let _ = json;
}
