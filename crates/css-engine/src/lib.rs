//! # `krui-css-engine`
//!
//! Pure-Rust CSS engine built on `cssparser` (`0.38`) and `krui-style` with optional
//! Taffy `0.15` layout integration. Single owner of CSS parsing, selector matching,
//! `@media`/`@container`/`@layer`/`@scope`/`@property` cascade, CSS variable inheritance,
//! and incremental damage classification.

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

mod atoms;
mod calc_expr;
mod cascade;
mod color_parse;
mod computed_style;
pub mod css_scope;
mod css_split;
mod custom_props;
mod dom;
mod engine;
mod layer_prelude;
#[cfg(feature = "taffy")]
pub mod layout;
#[cfg(feature = "taffy")]
mod layout_to_taffy;
mod logical_props;
mod media_query;
mod prop_layout;
mod prop_paint;
mod prop_text;
mod restyle;
mod rule_index;
mod selector_match;
mod selector_parse;
mod sheet_parse;
#[cfg(feature = "taffy")]
mod taffy_adapter;
#[cfg(feature = "taffy")]
mod taffy_host;

pub use engine::CssEngine;
pub use layer_prelude::build_effective_layer_prelude;
#[cfg(feature = "taffy")]
pub use taffy_adapter::run_taffy_layout;
#[cfg(feature = "taffy")]
pub use taffy_host::{run_taffy_layout_standalone, TaffyLayoutHost};

use krui_style::{
    ColorScheme, ContainIntrinsicSize, ContentVisibility, DisplayMode, Edges, ObjectFit,
    OverflowMode, PositionMode, ScrollbarWidth, UserSelect,
};
use std::collections::HashMap;

/// Box layout/interaction metadata extracted alongside paint and text styles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxMeta {
    pub display: DisplayMode,
    pub position: PositionMode,
    pub overflow_x: OverflowMode,
    pub overflow_y: OverflowMode,
    pub padding: Edges,
    pub border: Edges,
    pub scrollbar_width: ScrollbarWidth,
    pub z_index: Option<i32>,
    pub visibility_hidden: bool,
    pub pointer_events_none: bool,
    pub object_fit: ObjectFit,
    pub user_select: UserSelect,
    pub content_visibility: ContentVisibility,
    pub contain_intrinsic_size: ContainIntrinsicSize,
}

/// Generational node handle inside [`CssEngine`]'s mirrored DOM arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CssNodeId {
    index: u32,
    generation: u32,
}

impl CssNodeId {
    #[must_use]
    pub(crate) const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }

    /// Arena slot index of this node.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Allocation generation preventing stale-handle use after disposal.
    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

/// Opaque handle referencing a registered User-Agent or Author stylesheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StyleSheetHandle(pub u64);

/// Cascade origin of a registered stylesheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleSheetOrigin {
    /// Built-in UA defaults (`ua_shared.css`, `unstyled.css`).
    UserAgent,
    /// Application or component-scoped author CSS.
    Author,
}

/// Element XML/HTML namespace classification tracked on DOM nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ElementNamespace {
    /// Standard HTML document namespace (`http://www.w3.org/1999/xhtml`).
    #[default]
    Html,
    /// Inline SVG vector namespace (`http://www.w3.org/2000/svg`).
    Svg,
}

/// Supported CSS pseudo-elements queryable on styled DOM elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PseudoElementKind {
    Before,
    After,
    Selection,
    Placeholder,
    Backdrop,
}

/// Pointer input fidelity reported to CSS `@media (pointer)` and `@media (hover)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PointerKind {
    /// Mouse/trackpad pointer with fine targeting and hover support.
    #[default]
    FineHover,
    /// Touch-first pointer without convenient hover.
    CoarseTouch,
}

/// Media environment configuration applied to [`CssEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceConfig {
    /// Logical viewport width in CSS pixels.
    pub viewport_width: f32,
    /// Logical viewport height in CSS pixels.
    pub viewport_height: f32,
    /// Device pixel ratio (`device_px / css_px`).
    pub dpr: f32,
    /// Active light/dark preference for `@media (prefers-color-scheme)` and `light-dark()`.
    pub color_scheme: ColorScheme,
    /// Primary pointing device fidelity.
    pub pointer: PointerKind,
    /// Whether built-in minimal unstyled UA stylesheet (`krui://preset/unstyled`) is active.
    pub unstyled: bool,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            viewport_width: 1280.0,
            viewport_height: 720.0,
            dpr: 1.0,
            color_scheme: ColorScheme::Light,
            pointer: PointerKind::FineHover,
            unstyled: false,
        }
    }
}

/// Platform-neutral element interaction and control state flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct DomElementState(u32);

impl DomElementState {
    pub const EMPTY: Self = Self(0);
    pub const HOVER: Self = Self(1 << 0);
    pub const FOCUS: Self = Self(1 << 1);
    pub const FOCUS_VISIBLE: Self = Self(1 << 2);
    pub const FOCUS_WITHIN: Self = Self(1 << 3);
    pub const ACTIVE: Self = Self(1 << 4);
    pub const DISABLED: Self = Self(1 << 5);
    pub const ENABLED: Self = Self(1 << 6);
    pub const CHECKED: Self = Self(1 << 7);
    pub const INDETERMINATE: Self = Self(1 << 8);
    pub const PLACEHOLDER_SHOWN: Self = Self(1 << 9);
    pub const READ_ONLY: Self = Self(1 << 10);
    pub const READ_WRITE: Self = Self(1 << 11);
    pub const REQUIRED: Self = Self(1 << 12);
    pub const VALID: Self = Self(1 << 13);
    pub const INVALID: Self = Self(1 << 14);
    pub const OPEN: Self = Self(1 << 15);
    pub const MODAL: Self = Self(1 << 16);

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

/// Non-fatal CSS parse diagnostic collected during stylesheet parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssDiagnostic {
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Classification of incremental style changes produced by [`CssEngine::restyle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleDamage {
    /// Computed style remained identical.
    None,
    /// Only paint-layer properties changed (colors, opacity, border color, shadow, transform).
    Repaint,
    /// Layout-affecting properties or display visibility changed; node must be marked dirty.
    Relayout,
}

/// Per-node damage report returned after an incremental restyle pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestyleReport {
    /// Map of nodes that incurred non-empty damage during the last restyle traversal.
    pub nodes: HashMap<CssNodeId, StyleDamage>,
}

/// Key/value HTML attribute pair synchronized into [`CssEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementAttr {
    pub name: String,
    pub value: String,
}

/// Incremental DOM or interaction mutation streamed from `ViewTree` into [`CssEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CssDomMutation {
    /// Appends `child` as the last child of `parent`.
    AppendChild { parent: CssNodeId, child: CssNodeId },
    /// Inserts `child` inside `parent` before `before` (or appends when `None`).
    InsertBefore {
        parent: CssNodeId,
        child: CssNodeId,
        before: Option<CssNodeId>,
    },
    /// Replaces all children of `parent` with `children` in a single `O(K)` structural batch.
    ReplaceChildren {
        parent: CssNodeId,
        children: Vec<CssNodeId>,
    },
    /// Temporarily detaches `node` from its parent without disposing slots.
    DetachNode(CssNodeId),
    /// Recursively detaches `node` and recycles its entire subtree into the slot free list.
    DisposeSubtree(CssNodeId),
    /// Updates an element's tag name and namespace (`Html` vs `Svg`).
    SetTag {
        node: CssNodeId,
        tag_name: String,
        namespace: ElementNamespace,
    },
    /// Replaces an element's normalized CSS class token list.
    SetClasses {
        node: CssNodeId,
        classes: Vec<String>,
    },
    /// Sets or clears an element's HTML `id` attribute.
    SetId { node: CssNodeId, id: Option<String> },
    /// Replaces an element's generic HTML attributes (syncing `"id"`/`"class"` if included).
    SetAttributes {
        node: CssNodeId,
        attrs: Vec<ElementAttr>,
    },
    /// Sets or removes a single HTML attribute while preserving all other attributes on `node`.
    SetSingleAttribute {
        node: CssNodeId,
        name: String,
        value: Option<String>,
    },
    /// Parses and sets an inline `style="..."` declaration block on `node`.
    SetInlineStyle { node: CssNodeId, css: String },
    /// Updates platform-neutral interaction/control state flags on `node`.
    SetState {
        node: CssNodeId,
        state: DomElementState,
    },
    /// Updates whether a text node contains non-whitespace characters (for `:empty`).
    SetTextNonEmpty { node: CssNodeId, non_empty: bool },
}

/// Diagnostic counters tracking pre-filter skips, restyle passes, and lowering cache reuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CssPerfCounters {
    /// Number of DOM mutations bypassed by selector dependency filtering without restyling.
    pub restyle_skipped_by_filter: u64,
    /// Number of style queries satisfied from the epoch-scoped lowering cache.
    pub lowering_cache_hits: u64,
    /// Number of queries that missed the lowering cache and ran full extraction.
    pub lowering_cache_misses: u64,
    /// Number of full or incremental CSS restyle passes executed inside `restyle()`.
    pub restyle_passes: u64,
}
