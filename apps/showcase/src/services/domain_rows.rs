//! Keyed `<for>` row DTOs (`#[derive(KruiValue)]`) and option list builders.

use super::chart_enums::{
    Chart3dCameraPreset, Chart3dColormapKind, PivotAggKind, PivotColPreset, PivotNormKind,
    PivotRowPreset, PivotViewKind, StockCandleKind, StockMarketConv, StockPivotMethod,
    StyleCurveKind, StyleMarkerMode, StyleThemePreset, StyleTooltipMode,
};
use super::domain_enums::{
    ComponentCategory, COLOR_PACK_COUNT, CUSTOM_COLOR_PACK_INDEX, FULL_CIRCLE_HUE_DEG,
};
use super::nav_action_enums::ShowcaseCardKind;
use krui::charts::ChartColorPack;
use krui::KruiValue;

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

/// Single search result row in the component catalog (`<for key={row.id}>`).
#[derive(KruiValue, Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogRow {
    pub id: i32,
    pub name: String,
    pub category: String,
    pub category_kind: ComponentCategory,
    pub summary: String,
}

/// Color pack chip/swatch view model (`<for key={pack.id}>`).
#[derive(KruiValue, Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorPackOption {
    pub id: i32,
    pub slug: String,
    pub name: String,
}

/// Keyed slide row rendered inside the `Containment` Carousel (`<for key={slide.id}>`).
#[derive(KruiValue, Clone, Debug, Default, PartialEq, Eq)]
pub struct CarouselSlideRow {
    pub id: i32,
    pub title: String,
    pub subtitle: String,
}

/// Keyed list item rendered inside the `Containment` List (`<for key={row.id}>`).
#[derive(KruiValue, Clone, Debug, Default, PartialEq, Eq)]
pub struct ContainmentListRow {
    pub id: i32,
    pub card_kind: ShowcaseCardKind,
    pub headline: String,
    pub supporting: String,
    pub trailing: String,
    pub leading: String,
}

macro_rules! define_option_row_dto {
    ($row:ident, $enum_ty:ty) => {
        /// Keyed option item rendered inside `<for>` option toolbars.
        #[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
        pub struct $row {
            pub id: i32,
            pub label: String,
            pub value: $enum_ty,
        }
    };
}

define_option_row_dto!(CandleOptionRow, StockCandleKind);
define_option_row_dto!(MarketConvOptionRow, StockMarketConv);
define_option_row_dto!(PivotMethodOptionRow, StockPivotMethod);
define_option_row_dto!(StyleThemeOptionRow, StyleThemePreset);
define_option_row_dto!(StyleCurveOptionRow, StyleCurveKind);
define_option_row_dto!(StyleMarkerOptionRow, StyleMarkerMode);
define_option_row_dto!(StyleTooltipOptionRow, StyleTooltipMode);
define_option_row_dto!(PivotRowOptionRow, PivotRowPreset);
define_option_row_dto!(PivotColOptionRow, PivotColPreset);
define_option_row_dto!(PivotAggOptionRow, PivotAggKind);
define_option_row_dto!(PivotNormOptionRow, PivotNormKind);
define_option_row_dto!(PivotViewOptionRow, PivotViewKind);
define_option_row_dto!(Colormap3dOptionRow, Chart3dColormapKind);
define_option_row_dto!(Camera3dOptionRow, Chart3dCameraPreset);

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

/// Maps active color pack index and custom seed hue to `ChartColorPack`.
#[must_use]
pub fn chart_color_pack_for_state(idx: i32, custom_hue: i32) -> ChartColorPack {
    let clamped = clamp_color_pack_index(idx);
    if clamped == CUSTOM_COLOR_PACK_INDEX {
        return ChartColorPack::CustomHue(wrap_seed_hue_deg(custom_hue) as f32);
    }
    ChartColorPack::from_slug(color_pack_slug_for_index(clamped))
}

/// Builds default carousel slides shown in the `Containment` panel.
#[must_use]
pub fn build_carousel_slides() -> Vec<CarouselSlideRow> {
    [
        ("01. Material 3", "구글 M3 토큰·다이나믹 톤·물결"),
        ("02. Tailwind v4", "Zinc & Indigo 유틸리티 토큰"),
        ("03. Unstyled Base", "순수 CSS 캐스케이드 폴백 코어"),
        ("04. 0-Relayout Switch", "Taffy 재배치 0회 런타임 전환"),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (title, subtitle))| CarouselSlideRow {
        id: id as i32,
        title: title.to_string(),
        subtitle: subtitle.to_string(),
    })
    .collect()
}

/// Builds default containment list items shown in the `Containment` panel.
#[must_use]
pub fn build_containment_list_items() -> Vec<ContainmentListRow> {
    [
        (
            0,
            ShowcaseCardKind::Elevated,
            "Material 3 디자인 토큰",
            "999px 알약 버튼·12px 카드·포인터 좌표 물결",
            "M3",
            "M",
        ),
        (
            1,
            ShowcaseCardKind::Filled,
            "Tailwind v4 디자인 토큰",
            "6px rounded-md 버튼·1px Zinc 링·물결 비활성",
            "TW",
            "T",
        ),
        (
            2,
            ShowcaseCardKind::Outlined,
            "Unstyled 코어 베이스",
            "레이아웃 치수 보존·외부 순수 CSS 덮어쓰기",
            "CSS",
            "U",
        ),
    ]
    .into_iter()
    .map(
        |(id, card_kind, headline, supporting, trailing, leading)| ContainmentListRow {
            id,
            card_kind,
            headline: headline.to_string(),
            supporting: supporting.to_string(),
            trailing: trailing.to_string(),
            leading: leading.to_string(),
        },
    )
    .collect()
}
