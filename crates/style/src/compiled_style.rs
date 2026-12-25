//! Combined element style bundle (`TextStyle`, `InheritedTextProps`, `CompiledStyle`).

use crate::box_layout::LayoutStyle;
use crate::color::Color;
use crate::font::FontFamilyStack;
use crate::paint_style::PaintStyle;
use crate::typography::{
    FontVariationList, LineHeight, OverflowWrapMode, TextBoxEdge, TextBoxTrim, WhiteSpaceMode,
    WordBreakMode,
};
use crate::{TextAlign, TextAlignOrigin, TextDirection, DEFAULT_FONT_SIZE_PX, DEFAULT_FONT_WEIGHT};

/// Typography and text-shaping properties that affect intrinsic text measurement and Taffy layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Numeric CSS Fonts 4 font weight (`1..=1000`).
    pub font_weight: u16,
    /// CSS `line-height` (`normal`, unitless factor, or computed pixels).
    pub line_height: LineHeight,
    /// Resolved font family stack.
    pub font_family: FontFamilyStack,
    /// Horizontal text alignment.
    pub text_align: TextAlign,
    /// Whether `text-align` was explicitly authored/inherited or left at its default.
    pub text_align_origin: TextAlignOrigin,
    /// Base BiDi paragraph direction.
    pub direction: TextDirection,
    /// CSS Inline Layout 3 `text-box-trim` (not inherited).
    pub text_box_trim: TextBoxTrim,
    /// CSS Inline Layout 3 `text-box-edge` (inherited).
    pub text_box_edge: TextBoxEdge,
    /// CSS Fonts 4 `font-variation-settings` OpenType `fvar` overrides (inherited).
    pub variations: FontVariationList,
    /// Italic/oblique font posture (`font-style: italic | oblique`, inherited).
    pub italic: bool,
    /// Additional inter-character advance in logical pixels (`letter-spacing`, inherited).
    pub letter_spacing_px: f32,
    /// CSS Text 3 `white-space` collapsing and wrapping mode (inherited).
    pub white_space: WhiteSpaceMode,
    /// CSS Text 3 `word-break` mode (inherited).
    pub word_break: WordBreakMode,
    /// CSS Text 3 `overflow-wrap` mode (inherited).
    pub overflow_wrap: OverflowWrapMode,
    /// `true` when `text-overflow: ellipsis` is active on this box (not inherited).
    pub text_overflow_ellipsis: bool,
    /// Maximum visible line count from `line-clamp` / `-webkit-line-clamp` (not inherited).
    pub line_clamp: Option<u16>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE_PX,
            font_weight: DEFAULT_FONT_WEIGHT,
            line_height: LineHeight::DEFAULT,
            font_family: FontFamilyStack::FluentUI,
            text_align: TextAlign::Left,
            text_align_origin: TextAlignOrigin::Default,
            direction: TextDirection::Auto,
            text_box_trim: TextBoxTrim::None,
            text_box_edge: TextBoxEdge::AUTO,
            variations: FontVariationList::EMPTY,
            italic: false,
            letter_spacing_px: 0.0,
            white_space: WhiteSpaceMode::PreWrap,
            word_break: WordBreakMode::Normal,
            overflow_wrap: OverflowWrapMode::Normal,
            text_overflow_ellipsis: false,
            line_clamp: None,
        }
    }
}

/// Optional CSS-inheritable text and foreground color properties propagated from parent to child.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct InheritedTextProps {
    pub color: Option<Color>,
    pub font_size: Option<f32>,
    pub font_weight: Option<u16>,
    pub line_height: Option<LineHeight>,
    pub font_family: Option<FontFamilyStack>,
    pub text_align: Option<TextAlign>,
    pub direction: Option<TextDirection>,
    pub text_box_edge: Option<TextBoxEdge>,
    pub variations: Option<FontVariationList>,
    pub italic: Option<bool>,
    pub letter_spacing_px: Option<f32>,
    pub white_space: Option<WhiteSpaceMode>,
    pub word_break: Option<WordBreakMode>,
    pub overflow_wrap: Option<OverflowWrapMode>,
    pub caret_color: Option<Color>,
    pub caret_uses_current_color: Option<bool>,
    pub selection_background: Option<Color>,
    pub selection_color: Option<Color>,
    pub accent_color: Option<Option<Color>>,
    pub author_accent_color: Option<bool>,
    pub scrollbar_color: Option<Option<(Color, Color)>>,
}

impl InheritedTextProps {
    /// Empty inherited property set (no explicit overrides).
    pub const EMPTY: Self = Self {
        color: None,
        font_size: None,
        font_weight: None,
        line_height: None,
        font_family: None,
        text_align: None,
        direction: None,
        text_box_edge: None,
        variations: None,
        italic: None,
        letter_spacing_px: None,
        white_space: None,
        word_break: None,
        overflow_wrap: None,
        caret_color: None,
        caret_uses_current_color: None,
        selection_background: None,
        selection_color: None,
        accent_color: None,
        author_accent_color: None,
        scrollbar_color: None,
    };

    /// Merges `self` over `parent`, preserving child overrides while filling unset fields from `parent`.
    pub const fn inherit_from(&self, parent: &Self) -> Self {
        let own_caret = self.caret_uses_current_color.is_some() || self.caret_color.is_some();
        Self {
            color: pick_opt(&self.color, &parent.color),
            font_size: pick_opt(&self.font_size, &parent.font_size),
            font_weight: pick_opt(&self.font_weight, &parent.font_weight),
            line_height: pick_opt(&self.line_height, &parent.line_height),
            font_family: pick_opt(&self.font_family, &parent.font_family),
            text_align: pick_opt(&self.text_align, &parent.text_align),
            direction: pick_opt(&self.direction, &parent.direction),
            text_box_edge: pick_opt(&self.text_box_edge, &parent.text_box_edge),
            variations: pick_opt(&self.variations, &parent.variations),
            italic: pick_opt(&self.italic, &parent.italic),
            letter_spacing_px: pick_opt(&self.letter_spacing_px, &parent.letter_spacing_px),
            white_space: pick_opt(&self.white_space, &parent.white_space),
            word_break: pick_opt(&self.word_break, &parent.word_break),
            overflow_wrap: pick_opt(&self.overflow_wrap, &parent.overflow_wrap),
            caret_color: if own_caret {
                self.caret_color
            } else {
                parent.caret_color
            },
            caret_uses_current_color: if own_caret {
                self.caret_uses_current_color
            } else {
                parent.caret_uses_current_color
            },
            selection_background: pick_opt(
                &self.selection_background,
                &parent.selection_background,
            ),
            selection_color: pick_opt(&self.selection_color, &parent.selection_color),
            accent_color: pick_opt(&self.accent_color, &parent.accent_color),
            author_accent_color: pick_opt(&self.author_accent_color, &parent.author_accent_color),
            scrollbar_color: pick_opt(&self.scrollbar_color, &parent.scrollbar_color),
        }
    }

    /// Applies resolved inherited properties onto `text` and `paint`.
    pub fn apply_to_style(&self, text: &mut TextStyle, paint: &mut PaintStyle) {
        self.apply_text_props(text);
        self.apply_paint_props(paint);
    }

    fn apply_text_props(&self, text: &mut TextStyle) {
        if let Some(sz) = self.font_size {
            text.font_size = sz;
        }
        if let Some(wt) = self.font_weight {
            text.font_weight = wt;
        }
        if let Some(lh) = self.line_height {
            text.line_height = lh;
        }
        if let Some(ff) = self.font_family {
            text.font_family = ff;
        }
        if let Some(ta) = self.text_align {
            text.text_align = ta;
            text.text_align_origin = TextAlignOrigin::Explicit;
        }
        if let Some(dir) = self.direction {
            text.direction = dir;
        }
        if let Some(edge) = self.text_box_edge {
            text.text_box_edge = edge;
        }
        if let Some(vars) = self.variations {
            text.variations = vars;
        }
        if let Some(it) = self.italic {
            text.italic = it;
        }
        if let Some(ls) = self.letter_spacing_px {
            text.letter_spacing_px = ls;
        }
        if let Some(ws) = self.white_space {
            text.white_space = ws;
        }
        if let Some(wb) = self.word_break {
            text.word_break = wb;
        }
        if let Some(ow) = self.overflow_wrap {
            text.overflow_wrap = ow;
        }
    }

    fn apply_paint_props(&self, paint: &mut PaintStyle) {
        if let Some(c) = self.color {
            paint.text_color = c;
        }
        if let Some(cur) = self.caret_uses_current_color {
            paint.flags.set_caret_uses_current_color(cur);
            paint.caret_color = self.caret_color;
        } else if let Some(cc) = self.caret_color {
            paint.caret_color = Some(cc);
            paint.flags.set_caret_uses_current_color(false);
        }
        if let Some(sbg) = self.selection_background {
            paint.selection_background = Some(sbg);
        }
        if let Some(sfg) = self.selection_color {
            paint.selection_color = Some(sfg);
        }
        if let Some(ac) = self.accent_color {
            paint.accent_color = ac;
        }
        if let Some(auth) = self.author_accent_color {
            paint.flags.set_author_accent_color(auth);
        }
        if let Some(sc) = self.scrollbar_color {
            paint.scrollbar_color = sc;
        }
    }
}

const fn pick_opt<T: Copy>(child: &Option<T>, parent: &Option<T>) -> Option<T> {
    if child.is_some() {
        *child
    } else {
        *parent
    }
}

/// Combined element style bundle (`LayoutStyle`, `TextStyle`, `PaintStyle`) with interactive
/// states computed directly by `krui-stylo-bridge`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct CompiledStyle {
    /// Box layout properties.
    pub layout: LayoutStyle,
    /// Typography and shaping properties.
    pub text: TextStyle,
    /// Resolved paint and compositing properties.
    pub paint: PaintStyle,
}
