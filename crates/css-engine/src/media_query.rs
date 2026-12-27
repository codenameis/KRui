//! `@media`, `@container`, and `@supports` CSS condition parsers and evaluators.

mod eval;
mod range_syntax;

use crate::atoms::{AtomId, AtomPool};
use crate::css_split::split_top_level_commas;
use crate::{DeviceConfig, PointerKind};
use eval::{
    eval_container_cond, eval_media_query, eval_supports_expr, parse_container_expr,
    parse_single_media_query,
};
use krui_style::ColorScheme;
use range_syntax::strip_outer_parens;

const DEP_VIEWPORT: u8 = 1 << 0;
const DEP_POINTER: u8 = 1 << 1;

/// Tracks which environment inputs a [`MediaQueryList`] observes for O(1) restyle skipping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MediaDeps {
    bits: u8,
}

impl MediaDeps {
    #[inline]
    pub(crate) const fn uses_viewport(self) -> bool {
        (self.bits & DEP_VIEWPORT) != 0
    }

    #[inline]
    pub(crate) const fn uses_pointer(self) -> bool {
        (self.bits & DEP_POINTER) != 0
    }

    #[inline]
    pub(crate) fn mark_viewport(&mut self) {
        self.bits |= DEP_VIEWPORT;
    }

    #[inline]
    pub(crate) fn mark_pointer(&mut self) {
        self.bits |= DEP_POINTER;
    }

    #[inline]
    pub(crate) fn merge(&mut self, other: Self) {
        self.bits |= other.bits;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CmpOp {
    Eq,
    Ge,
    Gt,
    Le,
    Lt,
}

impl CmpOp {
    #[inline]
    fn eval(self, lhs: f32, rhs: f32) -> bool {
        match self {
            Self::Eq => (lhs - rhs).abs() <= 0.01,
            Self::Ge => lhs >= rhs,
            Self::Gt => lhs > rhs,
            Self::Le => lhs <= rhs,
            Self::Lt => lhs < rhs,
        }
    }

    #[inline]
    const fn flip(self) -> Self {
        match self {
            Self::Eq => Self::Eq,
            Self::Ge => Self::Le,
            Self::Gt => Self::Lt,
            Self::Le => Self::Ge,
            Self::Lt => Self::Gt,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaType {
    All,
    Screen,
    Print,
}

#[derive(Clone, Debug, PartialEq)]
enum MediaFeature {
    Width(CmpOp, f32),
    Height(CmpOp, f32),
    AspectRatio(CmpOp, f32),
    ColorScheme(ColorScheme),
    Pointer(PointerKind),
    Hover(bool),
    And(Vec<MediaFeature>),
    Or(Vec<MediaFeature>),
    Not(Box<MediaFeature>),
    Const(bool),
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
struct MediaQuery {
    negated: bool,
    media_type: MediaType,
    feature: Option<MediaFeature>,
}

/// Parsed `@media` query list with aggregated environment dependencies.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MediaQueryList {
    queries: Vec<MediaQuery>,
    pub(crate) deps: MediaDeps,
}

impl MediaQueryList {
    pub(crate) fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::default();
        }
        let mut deps = MediaDeps::default();
        let mut queries = Vec::new();
        for part in split_top_level_commas(trimmed) {
            if let Some(q) = parse_single_media_query(part, &mut deps) {
                queries.push(q);
            }
        }
        Self { queries, deps }
    }

    pub(crate) fn matches(&self, cfg: DeviceConfig) -> bool {
        if self.queries.is_empty() {
            return true;
        }
        self.queries.iter().any(|q| eval_media_query(q, cfg))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizeAxis {
    Width,
    Height,
}

/// Parsed `@container` condition tree evaluated against ancestor container dimensions.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContainerCond {
    SizeCmp {
        axis: SizeAxis,
        op: CmpOp,
        val_px: f32,
    },
    And(Vec<ContainerCond>),
    Or(Vec<ContainerCond>),
    Not(Box<ContainerCond>),
    Unknown,
}

/// Parsed `@container [<name>] <condition>` rule header.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContainerQuery {
    pub(crate) name: Option<AtomId>,
    pub(crate) cond: ContainerCond,
}

impl ContainerQuery {
    pub(crate) fn parse(raw: &str, atoms: &mut AtomPool) -> Result<Self, ()> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(());
        }
        let (name, rest) = if let Some(paren_pos) = trimmed.find('(') {
            let prefix = trimmed[..paren_pos].trim();
            if prefix.is_empty()
                || prefix.eq_ignore_ascii_case("not")
                || prefix.eq_ignore_ascii_case("and")
                || prefix.eq_ignore_ascii_case("or")
            {
                (None, trimmed)
            } else {
                (Some(atoms.intern(prefix)), trimmed[paren_pos..].trim())
            }
        } else {
            (None, trimmed)
        };
        let cond = parse_container_expr(rest);
        Ok(Self { name, cond })
    }

    pub(crate) fn matches(&self, width_px: Option<f32>, height_px: Option<f32>) -> bool {
        eval_container_cond(&self.cond, width_px, height_px)
    }
}

/// Evaluates a `@supports` condition string using a caller-supplied `prop: value` validator.
pub(crate) fn eval_supports_condition(
    raw: &str,
    atoms: &mut AtomPool,
    prop_validator: &mut dyn FnMut(&str, &str, &mut AtomPool) -> bool,
) -> bool {
    let trimmed = strip_outer_parens(raw.trim());
    if trimmed.is_empty() {
        return false;
    }
    eval_supports_expr(trimmed, atoms, prop_validator)
}
