//! CSS Inline Layout 3 (`line-height`, `text-box-trim`, `text-box-edge`, `text-box`) and
//! CSS Fonts 4 (`font-weight: 1..1000`, `font-variation-settings`) `Copy` domain types.

use crate::DEFAULT_LINE_HEIGHT;

/// Maximum number of OpenType variation axes (`fvar`) stored inline in [`FontVariationList`].
pub const MAX_FONT_VARIATIONS: usize = 6;

/// CSS `line-height` value preserving W3C inheritance semantics (`normal`, unitless factor,
/// computed pixel length, or pre-cascade font-relative `em`/`%` expression).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    /// `line-height: normal` — uses the font's typographic `ascent + descent + line_gap` and inherits as `Normal`.
    Normal,
    /// Unitless multiplier (`line-height: 1.5`) — inherits as `Factor(1.5)` and multiplies each descendant's `font-size`.
    Factor(f32),
    /// Computed absolute length in logical pixels (`20px`, `1.25rem`, or resolved `em`/`%`) — inherits as fixed `Px`.
    Px(f32),
    /// Element-relative `em` / `%` (plus optional `px` offset from `calc(1.2em + 4px)`) resolved against
    /// the declaring element's final `font-size` before inheritance.
    FontRelative {
        /// Multiplier of the declaring element's computed `font-size` (`150%` -> `1.5`, `1.2em` -> `1.2`).
        em_factor: f32,
        /// Fixed logical-pixel additive term (`0.0` for plain `em`/`%`).
        px_offset: f32,
    },
}

impl Default for LineHeight {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl LineHeight {
    /// Default KRui line-height (`Factor(1.4)`).
    pub const DEFAULT: Self = Self::Factor(DEFAULT_LINE_HEIGHT);

    /// Resolves [`Self::FontRelative`] into [`Self::Px`] using the declaring element's final `font-size`,
    /// preserving [`Self::Normal`], [`Self::Factor`], and [`Self::Px`] for W3C child inheritance.
    #[inline]
    pub fn resolve_on_element(self, element_font_size: f32) -> Self {
        match self {
            Self::Normal => Self::Normal,
            Self::Factor(f) if f.is_finite() => Self::Factor(f.max(0.0)),
            Self::Px(px) if px.is_finite() => Self::Px(px.max(0.0)),
            Self::FontRelative {
                em_factor,
                px_offset,
            } if element_font_size.is_finite()
                && em_factor.is_finite()
                && px_offset.is_finite() =>
            {
                let px = element_font_size.max(0.0) * em_factor + px_offset;
                if px.is_finite() {
                    Self::Px(px.max(0.0))
                } else {
                    Self::Normal
                }
            }
            _ => Self::Normal,
        }
    }

    /// Evaluates the concrete line-box height in logical pixels for a given `font_size` and font `normal_px`.
    #[inline]
    pub fn resolve_px(self, font_size: f32, normal_px: f32) -> f32 {
        let fallback = if normal_px.is_finite() {
            normal_px.max(0.0)
        } else {
            0.0
        };
        let safe_fs = if font_size.is_finite() {
            font_size.max(0.0)
        } else {
            0.0
        };
        let raw = match self {
            Self::Normal => fallback,
            Self::Factor(f) if f.is_finite() => safe_fs * f.max(0.0),
            Self::Px(px) if px.is_finite() => px,
            Self::FontRelative {
                em_factor,
                px_offset,
            } if em_factor.is_finite() && px_offset.is_finite() => safe_fs * em_factor + px_offset,
            _ => fallback,
        };
        if raw.is_finite() {
            raw.max(0.0)
        } else {
            fallback
        }
    }

    /// Parses non-`calc()` CSS `line-height` tokens (`normal`, `<number>`, `px`, `rem`, `pt`, `em`, `%`).
    pub fn parse_css_simple(raw: &str, rem_px: f32) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        if lower == "normal" {
            return Some(Self::Normal);
        }
        if let Some(v) = lower.strip_suffix("rem") {
            if !rem_px.is_finite() {
                return None;
            }
            let n = v
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
            let px = n * rem_px;
            if !px.is_finite() {
                return None;
            }
            return Some(Self::Px(px));
        }
        if let Some(v) = lower.strip_suffix("px") {
            let n = v
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
            return Some(Self::Px(n));
        }
        if let Some(v) = lower.strip_suffix("pt") {
            let n = v
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
            let px = n * (96.0 / 72.0);
            if !px.is_finite() {
                return None;
            }
            return Some(Self::Px(px));
        }
        if let Some(v) = lower.strip_suffix("em") {
            let n = v
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
            return Some(Self::FontRelative {
                em_factor: n,
                px_offset: 0.0,
            });
        }
        if let Some(v) = lower.strip_suffix('%') {
            let n = v
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
            return Some(Self::FontRelative {
                em_factor: n * 0.01,
                px_offset: 0.0,
            });
        }
        let n = lower
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)?;
        Some(Self::Factor(n))
    }
}

/// CSS Inline Layout 3 `text-box-trim` property (`none | trim-start | trim-end | trim-both`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextBoxTrim {
    /// Keep standard half-leading above the first line and below the last line.
    #[default]
    None,
    /// Trim leading above the first formatted line to [`TextBoxEdge::over`].
    TrimStart,
    /// Trim leading below the last formatted line to [`TextBoxEdge::under`].
    TrimEnd,
    /// Trim both over-edge of the first line and under-edge of the last line.
    TrimBoth,
}

impl TextBoxTrim {
    /// Parses a CSS `text-box-trim` keyword.
    pub fn parse_css(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "trim-start" => Some(Self::TrimStart),
            "trim-end" => Some(Self::TrimEnd),
            "trim-both" => Some(Self::TrimBoth),
            _ => None,
        }
    }
}

/// Over-edge reference metric for CSS `text-box-edge`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextOverEdge {
    /// `auto` (behaves as `text` ascent bound).
    #[default]
    Auto,
    /// Font ascent bound (`text`).
    Text,
    /// Capital-letter top bound (`cap`, OpenType `OS/2.sCapHeight`).
    Cap,
    /// Lowercase x-height top bound (`ex`, OpenType `OS/2.sxHeight`).
    Ex,
    /// CJK ideographic em-box top bound (`ideographic`).
    Ideographic,
    /// CJK ideographic ink top bound (`ideographic-ink`).
    IdeographicInk,
}

/// Under-edge reference metric for CSS `text-box-edge`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextUnderEdge {
    /// `auto` (behaves as `text` descent bound).
    #[default]
    Auto,
    /// Font descent bound (`text`).
    Text,
    /// Alphabetic baseline (`alphabetic`, zero distance below baseline).
    Alphabetic,
    /// CJK ideographic em-box bottom bound (`ideographic`).
    Ideographic,
    /// CJK ideographic ink bottom bound (`ideographic-ink`).
    IdeographicInk,
}

/// CSS Inline Layout 3 `text-box-edge` pair (`<over-edge> <under-edge>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct TextBoxEdge {
    /// Over-edge metric applied when trimming block-start.
    pub over: TextOverEdge,
    /// Under-edge metric applied when trimming block-end.
    pub under: TextUnderEdge,
}

impl TextBoxEdge {
    /// Initial CSS value (`auto`).
    pub const AUTO: Self = Self {
        over: TextOverEdge::Auto,
        under: TextUnderEdge::Auto,
    };

    /// Parses a CSS `text-box-edge` value (`auto`, single keyword, or `<over> <under>` pair).
    pub fn parse_css(raw: &str) -> Option<Self> {
        let toks: Vec<String> = raw
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        match toks.as_slice() {
            [single] => match single.as_str() {
                "auto" | "leading" => Some(Self::AUTO),
                "text" => Some(Self {
                    over: TextOverEdge::Text,
                    under: TextUnderEdge::Text,
                }),
                "cap" => Some(Self {
                    over: TextOverEdge::Cap,
                    under: TextUnderEdge::Text,
                }),
                "ex" => Some(Self {
                    over: TextOverEdge::Ex,
                    under: TextUnderEdge::Text,
                }),
                "ideographic" => Some(Self {
                    over: TextOverEdge::Ideographic,
                    under: TextUnderEdge::Ideographic,
                }),
                "ideographic-ink" => Some(Self {
                    over: TextOverEdge::IdeographicInk,
                    under: TextUnderEdge::IdeographicInk,
                }),
                _ => None,
            },
            [over_raw, under_raw] => {
                let over = match over_raw.as_str() {
                    "text" => TextOverEdge::Text,
                    "cap" => TextOverEdge::Cap,
                    "ex" => TextOverEdge::Ex,
                    "ideographic" => TextOverEdge::Ideographic,
                    "ideographic-ink" => TextOverEdge::IdeographicInk,
                    _ => return None,
                };
                let under = match under_raw.as_str() {
                    "text" => TextUnderEdge::Text,
                    "alphabetic" => TextUnderEdge::Alphabetic,
                    "ideographic" => TextUnderEdge::Ideographic,
                    "ideographic-ink" => TextUnderEdge::IdeographicInk,
                    _ => return None,
                };
                Some(Self { over, under })
            }
            _ => None,
        }
    }
}

/// Parses CSS Inline Layout 3 `text-box` shorthand (`normal | <text-box-trim> || <text-box-edge>`).
pub fn parse_text_box_shorthand(raw: &str) -> Option<(TextBoxTrim, TextBoxEdge)> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("normal") {
        return Some((TextBoxTrim::None, TextBoxEdge::AUTO));
    }
    let toks: Vec<&str> = trimmed.split_whitespace().collect();
    if toks.is_empty() || toks.len() > 3 {
        return None;
    }
    if let Some(t) = TextBoxTrim::parse_css(toks[0]) {
        if toks.len() == 1 {
            return Some((t, TextBoxEdge::AUTO));
        }
        let edge = TextBoxEdge::parse_css(&toks[1..].join(" "))?;
        return Some((t, edge));
    }
    if let Some(&last) = toks.last() {
        if let Some(t) = TextBoxTrim::parse_css(last) {
            let edge = TextBoxEdge::parse_css(&toks[..toks.len() - 1].join(" "))?;
            return Some((t, edge));
        }
    }
    let edge = TextBoxEdge::parse_css(trimmed)?;
    Some((TextBoxTrim::TrimBoth, edge))
}

mod variations;
pub use self::variations::{
    parse_css_font_weight, FontVariation, FontVariationList, OverflowWrapMode, WhiteSpaceMode,
    WordBreakMode,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_height_resolution_guards_non_finite_and_overflow() {
        let normal_px = 19.2;
        assert_eq!(
            LineHeight::Factor(f32::NAN).resolve_on_element(16.0),
            LineHeight::Normal
        );
        assert_eq!(
            LineHeight::Px(f32::INFINITY).resolve_on_element(16.0),
            LineHeight::Normal
        );
        assert_eq!(
            LineHeight::FontRelative {
                em_factor: f32::MAX,
                px_offset: 0.0,
            }
            .resolve_on_element(16.0),
            LineHeight::Normal
        );
        assert_eq!(
            LineHeight::FontRelative {
                em_factor: f32::NAN,
                px_offset: f32::INFINITY,
            }
            .resolve_on_element(16.0),
            LineHeight::Normal
        );
        assert_eq!(
            LineHeight::Factor(f32::INFINITY).resolve_px(16.0, normal_px),
            normal_px
        );
        assert_eq!(
            LineHeight::Factor(f32::MAX).resolve_px(16.0, normal_px),
            normal_px
        );
        assert_eq!(
            LineHeight::Px(f32::NAN).resolve_px(16.0, normal_px),
            normal_px
        );
        assert_eq!(
            LineHeight::FontRelative {
                em_factor: f32::NAN,
                px_offset: f32::INFINITY,
            }
            .resolve_px(16.0, normal_px),
            normal_px
        );
        assert_eq!(
            LineHeight::FontRelative {
                em_factor: f32::MAX,
                px_offset: 0.0,
            }
            .resolve_px(16.0, normal_px),
            normal_px
        );
        assert_eq!(LineHeight::Normal.resolve_px(16.0, f32::NAN), 0.0);
        assert!(LineHeight::parse_css_simple("1e38rem", 16.0).is_none());
        assert!(LineHeight::parse_css_simple("1rem", f32::INFINITY).is_none());
        assert!(LineHeight::parse_css_simple("3e38pt", 16.0).is_none());
    }
}
