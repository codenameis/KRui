//! Stylesheet registry, cascade `@layer` order, `@property` registry, rightmost selector
//! bucketing, and aggregated `SelectorDeps` for O(1) restyle skipping.

use crate::media_query::{ContainerQuery, MediaDeps, MediaQueryList};
use crate::selector_match::ScopeFrame;
use crate::selector_parse::ComplexSelector;
mod buckets;

pub(crate) use self::buckets::RuleIndex;

use crate::{CssDiagnostic, StyleSheetHandle, StyleSheetOrigin};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

/// Unparsed CSS declaration preserved until cascade & `var()` substitution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawDeclaration {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) important: bool,
}

/// Shared metadata across selectors in one rule block.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RuleBlock {
    pub(crate) origin: StyleSheetOrigin,
    pub(crate) layer_name: Option<String>,
    pub(crate) layer_order: Option<u16>,
    pub(crate) source_order: u32,
    pub(crate) media: Vec<MediaQueryList>,
    pub(crate) containers: Vec<ContainerQuery>,
    pub(crate) scopes: Vec<ScopeFrame>,
    pub(crate) decls: Vec<RawDeclaration>,
}

/// Single flattened complex selector paired with its rule declarations and conditions.
#[derive(Clone, Debug)]
pub(crate) struct IndexedRule {
    pub(crate) rule_id: u32,
    pub(crate) selector: ComplexSelector,
    pub(crate) block: Arc<RuleBlock>,
}

/// Registered `@property` typed custom property descriptor.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PropertyDef {
    pub(crate) name: String,
    pub(crate) syntax: String,
    pub(crate) inherits: bool,
    pub(crate) initial_value: Option<String>,
    pub(crate) media: Vec<MediaQueryList>,
}

/// Raw parsed keyframe stop prior to converting paint/layout patch operations.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawKeyframeStop {
    pub(crate) offset: f32,
    pub(crate) easing_raw: Option<String>,
    pub(crate) decls: Vec<RawDeclaration>,
}

/// Raw `@keyframes <name>` rule retained per stylesheet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawKeyframesRule {
    pub(crate) name: String,
    pub(crate) stops: Vec<RawKeyframeStop>,
    pub(crate) media: Vec<MediaQueryList>,
}

/// Raw `@font-face` descriptor bundle retained per stylesheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RawFontFaceRule {
    pub(crate) family: String,
    pub(crate) src: String,
    pub(crate) weight: String,
    pub(crate) style: String,
    pub(crate) unicode_range: String,
    pub(crate) ascent_override: String,
    pub(crate) descent_override: String,
    pub(crate) line_gap_override: String,
    pub(crate) media: Vec<MediaQueryList>,
}

const SF_CONTAINER_QUERIES: u8 = 1 << 0;
const SF_SIZE_CONTAINERS: u8 = 1 << 1;
const SF_VIEWPORT_UNITS: u8 = 1 << 2;
const SF_CONTAINER_UNITS: u8 = 1 << 3;
const SF_VIEWPORT_W: u8 = 1 << 4;
const SF_VIEWPORT_H: u8 = 1 << 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SheetFlags(pub(crate) u8);

impl SheetFlags {
    #[inline]
    pub(crate) const fn has_container_queries(self) -> bool {
        (self.0 & SF_CONTAINER_QUERIES) != 0
    }

    #[inline]
    pub(crate) const fn has_size_containers(self) -> bool {
        (self.0 & SF_SIZE_CONTAINERS) != 0
    }

    #[inline]
    pub(crate) const fn uses_viewport_units(self) -> bool {
        (self.0 & (SF_VIEWPORT_UNITS | SF_VIEWPORT_W | SF_VIEWPORT_H)) != 0
    }

    #[inline]
    pub(crate) const fn uses_container_units(self) -> bool {
        (self.0 & SF_CONTAINER_UNITS) != 0
    }

    #[inline]
    pub(crate) fn set_container_queries(&mut self) {
        self.0 |= SF_CONTAINER_QUERIES;
    }

    #[inline]
    pub(crate) fn set_size_containers(&mut self) {
        self.0 |= SF_SIZE_CONTAINERS;
    }

    #[inline]
    pub(crate) fn set_viewport_w(&mut self) {
        self.0 |= SF_VIEWPORT_W | SF_VIEWPORT_UNITS;
    }

    #[inline]
    pub(crate) fn set_viewport_h(&mut self) {
        self.0 |= SF_VIEWPORT_H | SF_VIEWPORT_UNITS;
    }

    #[inline]
    pub(crate) fn set_container_units(&mut self) {
        self.0 |= SF_CONTAINER_UNITS;
    }

    #[inline]
    pub(crate) fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Intermediate result of parsing a single stylesheet string.
#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedStylesheet {
    /// `@layer name;` and `@layer block` declarations in statement encounter order.
    pub(crate) layer_decls: Vec<String>,
    pub(crate) rules: Vec<(Vec<ComplexSelector>, Arc<RuleBlock>)>,
    pub(crate) properties: Vec<PropertyDef>,
    pub(crate) keyframes: Vec<RawKeyframesRule>,
    pub(crate) font_faces: Vec<RawFontFaceRule>,
    pub(crate) media_deps: MediaDeps,
    pub(crate) flags: SheetFlags,
    pub(crate) diagnostics: Vec<CssDiagnostic>,
}

/// Registered stylesheet entry paired with its cached parse output.
#[derive(Clone)]
pub(crate) struct SheetEntry {
    pub(crate) handle: StyleSheetHandle,
    pub(crate) origin: StyleSheetOrigin,
    pub(crate) is_unstyled_ua: bool,
    pub(crate) parsed: ParsedStylesheet,
}

#[derive(Clone, Debug, Default)]
struct LayerNode {
    children: Vec<(String, LayerNode)>,
}

impl LayerNode {
    fn insert_path(&mut self, segments: &[&str]) {
        let Some((&first, rest)) = segments.split_first() else {
            return;
        };
        if let Some((_, child)) = self.children.iter_mut().find(|(k, _)| k == first) {
            child.insert_path(rest);
        } else {
            let mut child = Self::default();
            child.insert_path(rest);
            self.children.push((first.to_owned(), child));
        }
    }

    fn collect_post_order(&self, prefix: &str, out: &mut Vec<String>) {
        for (seg, child) in &self.children {
            let full = if prefix.is_empty() {
                seg.clone()
            } else {
                format!("{prefix}.{seg}")
            };
            child.collect_post_order(&full, out);
            out.push(full);
        }
    }
}

/// Ordered CSS Cascade Layer registry assigning dense post-order ranks (sub-layers precede parent).
#[derive(Clone, Debug, Default)]
pub(crate) struct LayerTable {
    root: LayerNode,
    index: HashMap<String, u16>,
}

impl LayerTable {
    pub(crate) fn declare(&mut self, name: &str) {
        let segs: SmallVec<[&str; 4]> = name
            .split('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !segs.is_empty() {
            self.root.insert_path(&segs);
        }
    }

    pub(crate) fn finalize(&mut self) {
        self.index.clear();
        let mut ordered = Vec::new();
        self.root.collect_post_order("", &mut ordered);
        for (pos, full) in ordered.into_iter().enumerate() {
            let id = u16::try_from(pos).unwrap_or(u16::MAX);
            self.index.insert(full, id);
        }
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<u16> {
        self.index.get(name).copied()
    }
}
