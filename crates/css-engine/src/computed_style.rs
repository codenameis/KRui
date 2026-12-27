//! Computed CSS style storage (`ComputedInherited`, `ComputedNodeStyle`) and extraction of
//! `PaintStyle`, `TextStyle`, `InheritedTextProps`, `BoxMeta`, and `LayoutStyle`.

use crate::atoms::AtomId;
use crate::calc_expr::CssDimValue;
use crate::custom_props::CustomPropMap;
use crate::{BoxMeta, PseudoElementKind};
use krui_style::{
    AnimationDirection, AnimationFillMode, Color, ColorScheme, ContainIntrinsicSize,
    ContentVisibility, CursorStyle, Dimension, DisplayMode, Edges, FontFamilyStack,
    InheritedTextProps, InsetEdges, LayoutStyle, LayoutTransitionMask, LineHeight, PaintStyle,
    TextStyle, TransitionCurve, TransitionMask, WhiteSpaceMode,
};
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ContainerMeta {
    pub(crate) inline_size: bool,
    pub(crate) block_size: bool,
    pub(crate) names: Vec<AtomId>,
}

/// CSS inherited properties propagated from parent element to children.
#[derive(Clone, Debug)]
pub(crate) struct ComputedInherited {
    pub(crate) color: Option<Color>,
    pub(crate) text: InheritedTextProps,
    pub(crate) font_size_px: f32,
    pub(crate) visibility_hidden: bool,
    pub(crate) pointer_events_none: bool,
    pub(crate) cursor: CursorStyle,
    pub(crate) color_scheme: Option<ColorScheme>,
    pub(crate) custom_props: Rc<CustomPropMap>,
}

impl PartialEq for ComputedInherited {
    fn eq(&self, other: &Self) -> bool {
        self.color == other.color
            && self.text == other.text
            && self.font_size_px == other.font_size_px
            && self.visibility_hidden == other.visibility_hidden
            && self.pointer_events_none == other.pointer_events_none
            && self.cursor == other.cursor
            && self.color_scheme == other.color_scheme
            && (Rc::ptr_eq(&self.custom_props, &other.custom_props)
                || *self.custom_props == *other.custom_props)
    }
}

impl Default for ComputedInherited {
    fn default() -> Self {
        Self {
            color: None,
            text: InheritedTextProps::EMPTY,
            font_size_px: krui_style::DEFAULT_FONT_SIZE_PX,
            visibility_hidden: false,
            pointer_events_none: false,
            cursor: CursorStyle::Auto,
            color_scheme: None,
            custom_props: Rc::new(CustomPropMap::new()),
        }
    }
}

/// Deferred Taffy `calc()` dimensions alongside non-deferred layout styles.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeferredDims {
    pub(crate) width: CssDimValue,
    pub(crate) height: CssDimValue,
    pub(crate) min_width: CssDimValue,
    pub(crate) min_height: CssDimValue,
    pub(crate) max_width: CssDimValue,
    pub(crate) max_height: CssDimValue,
    pub(crate) flex_basis: CssDimValue,
    pub(crate) inset: [CssDimValue; 4],
    pub(crate) margin: [CssDimValue; 4],
    pub(crate) padding: [CssDimValue; 4],
}

impl Default for DeferredDims {
    fn default() -> Self {
        Self {
            width: CssDimValue::Auto,
            height: CssDimValue::Auto,
            min_width: CssDimValue::Auto,
            min_height: CssDimValue::Auto,
            max_width: CssDimValue::None,
            max_height: CssDimValue::None,
            flex_basis: CssDimValue::Auto,
            inset: [
                CssDimValue::Auto,
                CssDimValue::Auto,
                CssDimValue::Auto,
                CssDimValue::Auto,
            ],
            margin: [
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
            ],
            padding: [
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
                CssDimValue::Px(0.0),
            ],
        }
    }
}

/// Parsed `transition-*` longhand lists combined via modulo cycling after cascade.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TransitionLonghands {
    pub(crate) properties: Option<Vec<(TransitionMask, LayoutTransitionMask)>>,
    pub(crate) durations_ms: Option<Vec<u16>>,
    pub(crate) delays_ms: Option<Vec<i32>>,
    pub(crate) curves: Option<Vec<TransitionCurve>>,
}

impl TransitionLonghands {
    pub(crate) fn is_any_set(&self) -> bool {
        self.properties.is_some()
            || self.durations_ms.is_some()
            || self.delays_ms.is_some()
            || self.curves.is_some()
    }
}

/// Parsed `animation-*` longhand lists combined via W3C modulo cycling after cascade.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AnimationLonghands {
    pub(crate) names: Option<Vec<String>>,
    pub(crate) durations_ms: Option<Vec<u32>>,
    pub(crate) delays_ms: Option<Vec<i32>>,
    pub(crate) curves: Option<Vec<TransitionCurve>>,
    pub(crate) iterations: Option<Vec<Option<f32>>>,
    pub(crate) directions: Option<Vec<AnimationDirection>>,
    pub(crate) fill_modes: Option<Vec<AnimationFillMode>>,
    pub(crate) play_states: Option<Vec<bool>>,
}

/// Tracks whether `outline-style` has been explicitly set to visible, hidden/none, or left unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum OutlineLineMode {
    #[default]
    Unset,
    None,
    Visible,
}

/// Preserves authored `outline-width` independently from `outline-style` across declaration orders.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct OutlineMeta {
    pub(crate) raw_width: Option<f32>,
    pub(crate) style: OutlineLineMode,
}

impl OutlineMeta {
    pub(crate) fn effective_width(self) -> f32 {
        match self.style {
            OutlineLineMode::None => 0.0,
            OutlineLineMode::Visible => self.raw_width.unwrap_or(3.0),
            OutlineLineMode::Unset => self.raw_width.unwrap_or(0.0),
        }
    }
}

/// Complete computed style for an element or pseudo-element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComputedNodeStyle {
    pub(crate) layout: LayoutStyle,
    pub(crate) paint: PaintStyle,
    pub(crate) text: TextStyle,
    pub(crate) inherited: ComputedInherited,
    pub(crate) container: ContainerMeta,
    pub(crate) content_visibility: ContentVisibility,
    pub(crate) contain_intrinsic_size: ContainIntrinsicSize,
    pub(crate) deferred: Option<Box<DeferredDims>>,
    pub(crate) has_deferred_calc: bool,
    pub(crate) border_color_explicit_mask: u8,
    pub(crate) transition_lh: Option<Box<TransitionLonghands>>,
    pub(crate) animation_lh: Option<Box<AnimationLonghands>>,
    pub(crate) content: Option<String>,
    pub(crate) selection_bg: Option<Color>,
    pub(crate) selection_fg: Option<Color>,
    pub(crate) placeholder_color: Option<Color>,
    pub(crate) placeholder_opacity: f32,
    pub(crate) outline_meta: OutlineMeta,
    #[cfg(feature = "taffy")]
    pub(crate) taffy_cache: crate::taffy_host::style_slot::TaffyStyleSlot,
}

impl Default for ComputedNodeStyle {
    fn default() -> Self {
        let paint = PaintStyle {
            text_color: Color::BLACK,
            ..PaintStyle::default()
        };
        let text = TextStyle {
            font_family: FontFamilyStack::Serif,
            line_height: LineHeight::Normal,
            white_space: WhiteSpaceMode::Normal,
            ..TextStyle::default()
        };
        Self {
            layout: LayoutStyle::default(),
            paint,
            text,
            inherited: ComputedInherited::default(),
            container: ContainerMeta::default(),
            content_visibility: ContentVisibility::Visible,
            contain_intrinsic_size: ContainIntrinsicSize::default(),
            deferred: None,
            has_deferred_calc: false,
            border_color_explicit_mask: 0,
            transition_lh: None,
            animation_lh: None,
            content: None,
            selection_bg: None,
            selection_fg: None,
            placeholder_color: None,
            placeholder_opacity: 1.0,
            outline_meta: OutlineMeta::default(),
            #[cfg(feature = "taffy")]
            taffy_cache: crate::taffy_host::style_slot::TaffyStyleSlot::default(),
        }
    }
}

impl ComputedNodeStyle {
    /// Initializes baseline element style inheriting typography, color, visibility, and custom props.
    pub(crate) fn from_parent_inherited(
        parent: Option<&ComputedInherited>,
        default_display: DisplayMode,
    ) -> Self {
        let inh = parent.cloned().unwrap_or_default();
        let mut style = Self::default();
        style.layout.display = default_display;
        inh.text.apply_to_style(&mut style.text, &mut style.paint);
        style.text.font_size = inh.font_size_px;
        if let Some(c) = inh.color {
            style.paint.text_color = c;
        }
        style.paint.cursor = inh.cursor;
        // Resolve `line-height` unitless/px inheritance safely.
        style.text.line_height = inh.text.line_height.unwrap_or(LineHeight::Normal);
        style.inherited = inh;
        style
    }

    #[must_use]
    pub(crate) fn box_meta(&self) -> BoxMeta {
        BoxMeta {
            display: self.layout.display,
            position: self.layout.position,
            overflow_x: self.layout.effective_overflow_x(),
            overflow_y: self.layout.effective_overflow_y(),
            padding: self.layout.padding,
            border: self.paint.effective_border_edges(&self.layout),
            scrollbar_width: self.layout.scrollbar_width,
            z_index: self.layout.has_z_index.then_some(self.layout.z_index),
            visibility_hidden: self.inherited.visibility_hidden,
            pointer_events_none: self.inherited.pointer_events_none,
            object_fit: self.paint.object_fit,
            user_select: self.paint.user_select,
            content_visibility: self.content_visibility,
            contain_intrinsic_size: self.contain_intrinsic_size,
        }
    }

    #[inline]
    pub(crate) fn layout_style(&self) -> LayoutStyle {
        self.layout
    }

    #[inline]
    pub(crate) fn paint_style(&self) -> PaintStyle {
        self.paint
    }

    #[inline]
    pub(crate) fn text_style(&self) -> (TextStyle, InheritedTextProps) {
        (self.text, self.inherited.text)
    }

    #[inline]
    pub(crate) fn deferred_mut(&mut self) -> &mut DeferredDims {
        self.deferred
            .get_or_insert_with(|| Box::new(DeferredDims::default()))
    }

    #[inline]
    pub(crate) fn transition_lh_mut(&mut self) -> &mut TransitionLonghands {
        self.transition_lh
            .get_or_insert_with(|| Box::new(TransitionLonghands::default()))
    }

    #[inline]
    pub(crate) fn animation_lh_mut(&mut self) -> &mut AnimationLonghands {
        self.animation_lh
            .get_or_insert_with(|| Box::new(AnimationLonghands::default()))
    }

    #[must_use]
    pub(crate) fn inherited_width_dim(&self) -> CssDimValue {
        self.deferred.as_deref().map_or_else(
            || CssDimValue::from_krui_dimension(self.layout.width),
            |d| d.width.clone(),
        )
    }

    #[must_use]
    pub(crate) fn inherited_height_dim(&self) -> CssDimValue {
        self.deferred.as_deref().map_or_else(
            || CssDimValue::from_krui_dimension(self.layout.height),
            |d| d.height.clone(),
        )
    }

    #[must_use]
    pub(crate) fn inherited_margin_dims(&self) -> [CssDimValue; 4] {
        self.deferred.as_deref().map_or_else(
            || edges_to_css_dims(self.layout.margin_dims.as_ref(), self.layout.margin),
            |d| d.margin.clone(),
        )
    }

    #[must_use]
    pub(crate) fn inherited_padding_dims(&self) -> [CssDimValue; 4] {
        self.deferred.as_deref().map_or_else(
            || edges_to_css_dims(self.layout.padding_dims.as_ref(), self.layout.padding),
            |d| d.padding.clone(),
        )
    }

    /// Synchronizes scalar `LayoutStyle` dimensions and margin/padding edges from [`DeferredDims`].
    pub(crate) fn sync_layout_dims(&mut self, vw_px: f32) {
        let Some(def) = self.deferred.as_deref() else {
            self.has_deferred_calc = false;
            return;
        };
        self.layout.width = def.width.to_krui_dimension(vw_px);
        self.layout.height = def.height.to_krui_dimension(vw_px);
        self.layout.min_width = def.min_width.to_krui_dimension(vw_px);
        self.layout.min_height = def.min_height.to_krui_dimension(vw_px);
        self.layout.max_width = def.max_width.to_krui_dimension(vw_px);
        self.layout.max_height = def.max_height.to_krui_dimension(vw_px);
        self.layout.flex_basis = def.flex_basis.to_krui_dimension(vw_px);
        self.layout.inset = InsetEdges {
            top: def.inset[0].to_krui_dimension(vw_px),
            right: def.inset[1].to_krui_dimension(vw_px),
            bottom: def.inset[2].to_krui_dimension(vw_px),
            left: def.inset[3].to_krui_dimension(vw_px),
        };
        sync_margin_edges(&mut self.layout, &def.margin);
        sync_padding_edges(&mut self.layout, &def.padding);
        let has_calc = [
            &def.width,
            &def.height,
            &def.min_width,
            &def.min_height,
            &def.max_width,
            &def.max_height,
            &def.flex_basis,
        ]
        .into_iter()
        .chain(def.inset.iter())
        .chain(def.margin.iter())
        .chain(def.padding.iter())
        .any(|d| matches!(d, CssDimValue::Calc(_)));
        self.has_deferred_calc = has_calc;
        if !has_calc {
            self.deferred = None;
        }
    }
}

fn edges_to_css_dims(dims: Option<&InsetEdges>, edges: Edges) -> [CssDimValue; 4] {
    match dims {
        Some(ie) => [
            CssDimValue::from_krui_dimension(ie.top),
            CssDimValue::from_krui_dimension(ie.right),
            CssDimValue::from_krui_dimension(ie.bottom),
            CssDimValue::from_krui_dimension(ie.left),
        ],
        None => [
            CssDimValue::Px(edges.top),
            CssDimValue::Px(edges.right),
            CssDimValue::Px(edges.bottom),
            CssDimValue::Px(edges.left),
        ],
    }
}

fn sync_margin_edges(layout: &mut LayoutStyle, m: &[CssDimValue; 4]) {
    let all_px = m.iter().all(|v| matches!(v, CssDimValue::Px(_)));
    layout.margin = Edges {
        top: m[0].resolve_px_or(0.0, 0.0),
        right: m[1].resolve_px_or(0.0, 0.0),
        bottom: m[2].resolve_px_or(0.0, 0.0),
        left: m[3].resolve_px_or(0.0, 0.0),
    };
    layout.margin_dims = if all_px {
        None
    } else {
        Some(InsetEdges {
            top: m[0].to_krui_dimension(0.0),
            right: m[1].to_krui_dimension(0.0),
            bottom: m[2].to_krui_dimension(0.0),
            left: m[3].to_krui_dimension(0.0),
        })
    };
}

fn sync_padding_edges(layout: &mut LayoutStyle, p: &[CssDimValue; 4]) {
    let all_px = p.iter().all(|v| matches!(v, CssDimValue::Px(_)));
    layout.padding = Edges {
        top: p[0].resolve_px_or(0.0, 0.0).max(0.0),
        right: p[1].resolve_px_or(0.0, 0.0).max(0.0),
        bottom: p[2].resolve_px_or(0.0, 0.0).max(0.0),
        left: p[3].resolve_px_or(0.0, 0.0).max(0.0),
    };
    layout.padding_dims = if all_px {
        None
    } else {
        Some(InsetEdges {
            top: clamp_nonneg_dim(p[0].to_krui_dimension(0.0)),
            right: clamp_nonneg_dim(p[1].to_krui_dimension(0.0)),
            bottom: clamp_nonneg_dim(p[2].to_krui_dimension(0.0)),
            left: clamp_nonneg_dim(p[3].to_krui_dimension(0.0)),
        })
    };
}

#[inline]
const fn clamp_nonneg_dim(d: Dimension) -> Dimension {
    match d {
        Dimension::Px(v) if v < 0.0 => Dimension::Px(0.0),
        Dimension::Percent(v) if v < 0.0 => Dimension::Percent(0.0),
        other => other,
    }
}

/// Maps `PseudoElementKind` to dense array index `0..5`.
#[inline]
pub(crate) const fn pseudo_idx(kind: PseudoElementKind) -> usize {
    match kind {
        PseudoElementKind::Before => 0,
        PseudoElementKind::After => 1,
        PseudoElementKind::Selection => 2,
        PseudoElementKind::Placeholder => 3,
        PseudoElementKind::Backdrop => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calc_expr::DeferredCalc;

    #[test]
    fn non_calc_styles_release_cold_boxes_and_preserve_inherit_dims() {
        let mut parent = ComputedNodeStyle::default();
        parent.deferred_mut().width = CssDimValue::Percent(50.0);
        parent.deferred_mut().margin = [
            CssDimValue::Px(4.0),
            CssDimValue::Auto,
            CssDimValue::Px(8.0),
            CssDimValue::Percent(10.0),
        ];
        parent.sync_layout_dims(1280.0);
        assert!(parent.deferred.is_none());
        assert!(!parent.has_deferred_calc);
        assert_eq!(parent.inherited_width_dim(), CssDimValue::Percent(50.0));
        assert_eq!(
            parent.inherited_margin_dims(),
            [
                CssDimValue::Px(4.0),
                CssDimValue::Auto,
                CssDimValue::Px(8.0),
                CssDimValue::Percent(10.0),
            ]
        );

        let mut with_calc = ComputedNodeStyle::default();
        with_calc.deferred_mut().width = CssDimValue::Calc(DeferredCalc::Add(
            Box::new(DeferredCalc::PctFraction(0.5)),
            Box::new(DeferredCalc::Px(-8.0)),
        ));
        with_calc.sync_layout_dims(1280.0);
        assert!(with_calc.has_deferred_calc);
        assert!(with_calc.deferred.is_some());
    }
}
