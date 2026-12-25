//! OpenType font-variation settings, CSS Text 3 wrapping modes, and font-weight parsing.

use super::MAX_FONT_VARIATIONS;

/// Single OpenType `fvar` variation axis setting (`tag` + numeric coordinate).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FontVariation {
    /// Four-byte ASCII OpenType axis tag (e.g. `*b"wght"`, `*b"FILL"`, `*b"GRAD"`, `*b"opsz"`).
    pub tag: [u8; 4],
    /// User-space variation coordinate value.
    pub value: f32,
}

/// Fixed-capacity `Copy` list of CSS `font-variation-settings` axis overrides.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FontVariationList {
    /// Inline storage of axis settings (`0..len` active).
    pub items: [FontVariation; MAX_FONT_VARIATIONS],
    /// Number of active entries in `items`.
    pub len: u8,
}

impl FontVariationList {
    /// Empty `font-variation-settings: normal` list.
    pub const EMPTY: Self = Self {
        items: [FontVariation {
            tag: [b' '; 4],
            value: 0.0,
        }; MAX_FONT_VARIATIONS],
        len: 0,
    };

    /// Active slice of OpenType variation settings.
    #[inline]
    pub fn as_slice(&self) -> &[FontVariation] {
        &self.items[..(self.len as usize).min(MAX_FONT_VARIATIONS)]
    }

    /// Returns `true` when no explicit `font-variation-settings` are active.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Parses CSS `font-variation-settings` (`normal` or comma-separated `"TAG" <number>` pairs).
    pub fn parse_css(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        if s.eq_ignore_ascii_case("normal") {
            return Some(Self::EMPTY);
        }
        let mut out = Self::EMPTY;
        for entry in s.split(',') {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let (tag, rest) = parse_quoted_axis_tag(entry)?;
            let val = rest.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
            out.upsert(tag, val);
        }
        Some(out)
    }

    /// Inserts or replaces an axis tag setting in declaration order.
    pub fn upsert(&mut self, tag: [u8; 4], value: f32) {
        let n = (self.len as usize).min(MAX_FONT_VARIATIONS);
        for item in &mut self.items[..n] {
            if item.tag == tag {
                item.value = value;
                return;
            }
        }
        if n < MAX_FONT_VARIATIONS {
            self.items[n] = FontVariation { tag, value };
            self.len = (n + 1) as u8;
        }
    }
}

fn parse_quoted_axis_tag(entry: &str) -> Option<([u8; 4], &str)> {
    let quote = entry.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let after_open = entry.strip_prefix(quote)?;
    let (tag_str, rest) = after_open.split_once(quote)?;
    let bytes = tag_str.as_bytes();
    if bytes.len() != 4 || !bytes.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return None;
    }
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(([bytes[0], bytes[1], bytes[2], bytes[3]], rest))
}

/// CSS Text 3 `white-space` collapsing and wrapping mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WhiteSpaceMode {
    /// Collapses ASCII whitespace runs and wraps lines (`white-space: normal`).
    Normal,
    /// Collapses ASCII whitespace runs and suppresses soft line wrapping (`white-space: nowrap`).
    NoWrap,
    /// Preserves spaces and newlines and suppresses soft line wrapping (`white-space: pre`).
    Pre,
    /// Preserves spaces and newlines and wraps lines (`white-space: pre-wrap`, raw Rust default).
    #[default]
    PreWrap,
    /// Collapses spaces/tabs, preserves newlines, and wraps lines (`white-space: pre-line`).
    PreLine,
    /// Preserves spaces/newlines and wraps at spaces (`white-space: break-spaces`).
    BreakSpaces,
}

impl WhiteSpaceMode {
    /// Returns `true` when soft line wrapping is permitted at container `max-width`.
    #[inline]
    pub const fn allows_wrap(self) -> bool {
        !matches!(self, Self::NoWrap | Self::Pre)
    }

    /// Returns `true` when runs of collapsible spaces/tabs should be collapsed.
    #[inline]
    pub const fn collapses_spaces(self) -> bool {
        matches!(self, Self::Normal | Self::NoWrap | Self::PreLine)
    }

    /// Returns `true` when explicit `\n` line breaks are preserved.
    #[inline]
    pub const fn preserves_newlines(self) -> bool {
        !matches!(self, Self::Normal | Self::NoWrap)
    }
}

/// CSS Text 3 `word-break` mode (`normal | break-all | keep-all`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WordBreakMode {
    /// Standard UAX #14 word breaking (`word-break: normal`).
    #[default]
    Normal,
    /// Allows soft breaks between any two characters (`word-break: break-all`).
    BreakAll,
    /// Suppresses implicit mid-word CJK/Hangul breaks (`word-break: keep-all`).
    KeepAll,
}

/// CSS Text 3 `overflow-wrap` / `word-wrap` mode (`normal | break-word | anywhere`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum OverflowWrapMode {
    /// Only break at allowed word break points (`overflow-wrap: normal`).
    #[default]
    Normal,
    /// Break otherwise-unbreakable words if a line has no other break points (`break-word`).
    BreakWord,
    /// Break otherwise-unbreakable words anywhere if needed (`anywhere`).
    Anywhere,
}

/// Parses CSS Fonts 4 `font-weight` (`normal`, `medium`, `semibold`, `bold`, or numeric `1..=1000`).
pub fn parse_css_font_weight(raw: &str) -> Option<u16> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "normal" => Some(400),
        "medium" => Some(500),
        "semibold" => Some(600),
        "bold" => Some(700),
        other => {
            let v = other.parse::<f32>().ok().filter(|n| n.is_finite())?;
            if !(1.0..=1000.0).contains(&v) {
                return None;
            }
            Some(v.round().clamp(1.0, 1000.0) as u16)
        }
    }
}
