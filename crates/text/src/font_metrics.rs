use cosmic_text::fontdb::{Style, ID as FontId};
use krui_style::{
    FontFaceMetricsOverride, FontStyleSlope, LineHeight, TextBoxEdge, TextBoxTrim, TextOverEdge,
    TextUnderEdge, UnicodeRange,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FvarAxisInfo {
    pub(crate) tag: [u8; 4],
    pub(crate) min: f32,
    pub(crate) def: f32,
    pub(crate) max: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedFaceMeta {
    pub(crate) ascent_em: f32,
    pub(crate) descent_em: f32,
    pub(crate) line_gap_em: f32,
    pub(crate) cap_height_em: f32,
    pub(crate) x_height_em: f32,
    pub(crate) ideo_over_em: f32,
    pub(crate) ideo_under_em: f32,
    pub(crate) fvar_axes: Vec<FvarAxisInfo>,
}

impl Default for CachedFaceMeta {
    fn default() -> Self {
        Self {
            ascent_em: 0.88,
            descent_em: 0.20,
            line_gap_em: 0.0,
            cap_height_em: 0.72,
            x_height_em: 0.50,
            ideo_over_em: 0.88,
            ideo_under_em: 0.12,
            fvar_axes: Vec::new(),
        }
    }
}

impl CachedFaceMeta {
    pub(crate) fn with_overrides(&self, ov: FontFaceMetricsOverride) -> Self {
        let mut out = self.clone();
        if let Some(asc) = ov.ascent_pct {
            out.ascent_em = asc.max(0.0);
        }
        if let Some(desc) = ov.descent_pct {
            out.descent_em = desc.max(0.0);
        }
        if let Some(gap) = ov.line_gap_pct {
            out.line_gap_em = gap.max(0.0);
        }
        out
    }

    pub(crate) fn wght_range(&self) -> Option<(f32, f32)> {
        self.fvar_axes
            .iter()
            .find(|a| a.tag == *b"wght")
            .map(|a| (a.min, a.max))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RegisteredFontFace {
    pub(crate) dedup_hash: u64,
    pub(crate) family_lower: String,
    pub(crate) cosmic_family_name: String,
    pub(crate) face_id: FontId,
    pub(crate) db_weight: u16,
    pub(crate) db_style: Style,
    pub(crate) weight_min: u16,
    pub(crate) weight_max: u16,
    pub(crate) slope: FontStyleSlope,
    pub(crate) unicode_ranges: Vec<UnicodeRange>,
}

impl RegisteredFontFace {
    #[inline]
    pub(crate) fn matches_char(&self, ch: char) -> bool {
        let cp = ch as u32;
        self.unicode_ranges.is_empty() || self.unicode_ranges.iter().any(|r| r.contains(cp))
    }

    #[inline]
    pub(crate) fn weight_distance(&self, req_weight: u16) -> u16 {
        if req_weight < self.weight_min {
            self.weight_min - req_weight
        } else {
            req_weight.saturating_sub(self.weight_max)
        }
    }
}

mod parse;
pub(crate) use self::parse::{extract_face_meta_from_bytes, register_font_face_rules};

#[derive(Clone, Copy, Debug)]
pub(crate) struct LineBoxMetrics {
    pub(crate) line_height: f32,
    pub(crate) baseline_offset: f32,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

/// Identifies a line's position within a paragraph for CSS Inline Layout 3 `text-box-trim`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineEdgeRole {
    Single,
    First,
    Middle,
    Last,
}

impl LineEdgeRole {
    pub(crate) const fn for_line(line_idx: usize, total_lines: usize) -> Self {
        let last_idx = total_lines.saturating_sub(1);
        match (line_idx == 0, line_idx >= last_idx) {
            (true, true) => Self::Single,
            (true, false) => Self::First,
            (false, false) => Self::Middle,
            (false, true) => Self::Last,
        }
    }

    pub(crate) const fn is_first(self) -> bool {
        matches!(self, Self::Single | Self::First)
    }

    pub(crate) const fn is_last(self) -> bool {
        matches!(self, Self::Single | Self::Last)
    }
}

pub(crate) fn compute_w3c_line_box(
    meta: &CachedFaceMeta,
    font_size: f32,
    line_height: LineHeight,
    trim: TextBoxTrim,
    edge: TextBoxEdge,
    edge_role: LineEdgeRole,
) -> LineBoxMetrics {
    let ascent = meta.ascent_em * font_size;
    let descent = meta.descent_em * font_size;
    let gap = meta.line_gap_em * font_size;
    let normal_px = ascent + descent + gap;
    let raw_lh = line_height.resolve_px(font_size, normal_px);
    let half_leading = (raw_lh - (ascent + descent)) * 0.5;
    let mut over = half_leading + ascent;
    let mut under = descent + half_leading;

    if edge_role.is_first() && matches!(trim, TextBoxTrim::TrimStart | TextBoxTrim::TrimBoth) {
        over = match edge.over {
            TextOverEdge::Auto | TextOverEdge::Text => ascent,
            TextOverEdge::Cap => meta.cap_height_em * font_size,
            TextOverEdge::Ex => meta.x_height_em * font_size,
            TextOverEdge::Ideographic | TextOverEdge::IdeographicInk => {
                meta.ideo_over_em * font_size
            }
        };
    }
    if edge_role.is_last() && matches!(trim, TextBoxTrim::TrimEnd | TextBoxTrim::TrimBoth) {
        under = match edge.under {
            TextUnderEdge::Auto | TextUnderEdge::Text => descent,
            TextUnderEdge::Alphabetic => 0.0,
            TextUnderEdge::Ideographic | TextUnderEdge::IdeographicInk => {
                meta.ideo_under_em * font_size
            }
        };
    }
    LineBoxMetrics {
        line_height: (over + under).max(0.0),
        baseline_offset: over,
        ascent,
        descent,
    }
}
