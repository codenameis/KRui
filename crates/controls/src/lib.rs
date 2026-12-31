//! Reusable Sans-IO `.htmlx` standard controls and 3 normalized pure-CSS built-in themes.
//!
//! All widgets ship zero sibling `.css` files and emit semantic classes (`.ui-*`, `.m3e-*`,
//! `.tw-*`, `.lg-*`) styled exclusively by the active managed stylesheet slot from [`themes`].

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

pub mod icons;
#[cfg(feature = "theme-liquid-glass")]
pub mod liquid_glass;
#[cfg(feature = "theme-material3")]
pub mod material3;
pub mod standard;
#[cfg(feature = "theme-tailwind")]
pub mod tailwind;
pub mod themes;

pub use icons::{
    CustomSvgIconPack, DirectoryIconPack, IconPack, MaterialSymbolsPack, StrokeIconPack,
    active_icon_pack, reset_active_icon_pack, resolve_icon_src, set_active_icon_pack,
    svg_markup_to_data_uri,
};
pub use themes::{
    BuiltInTheme, SLOT_COMMON_THEME, SLOT_LIQUID_GLASS_DEDICATED, SLOT_M3_DEDICATED,
    SLOT_TAILWIND_DEDICATED,
};
