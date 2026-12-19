//! Rich-text span descriptors, system face indexing, cosmic alignment, and Hangul/CJK predicates.

use crate::font_presets::generic_fallback_family;
use cosmic_text::fontdb::ID as FontId;
use cosmic_text::{Align, Attrs, AttrsOwned, Family, FontSystem, Style, Weight};
use krui_style::{Color, FontFamilyStack, FontVariationList, TextAlign, TextDirection};
use std::collections::HashMap;
use std::sync::Arc;

/// Sanitized rich-text span ready for `cosmic-text` `AttrsList` paragraph construction.
pub(crate) struct SanitizedRichSpan {
    pub(crate) text: String,
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) color: Option<Color>,
    pub(crate) variations: FontVariationList,
}

#[derive(Clone, Debug)]
pub(super) struct SystemFaceEntry {
    pub(super) face_id: FontId,
    pub(super) family_name: Arc<str>,
    pub(super) db_weight: u16,
    pub(super) db_style: Style,
    pub(super) maybe_variable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MatchedFace {
    pub(super) cosmic_family: Arc<str>,
    pub(super) db_weight: u16,
    pub(super) db_style: Style,
    pub(super) face_id: FontId,
}

fn face_looks_variable(face: &cosmic_text::fontdb::FaceInfo, fam_name: &str) -> bool {
    let fam_low = fam_name.to_ascii_lowercase();
    let ps_low = face.post_script_name.to_ascii_lowercase();
    if fam_low.contains("variable") || ps_low.contains("var") {
        return true;
    }
    matches!(
        &face.source,
        cosmic_text::fontdb::Source::File(path)
            if path.file_stem().and_then(|s| s.to_str()).is_some_and(|stem| {
                let s = stem.to_ascii_lowercase();
                s.contains("var")
                    || s.ends_with("vf")
                    || s.contains('[')
                    || s.contains("bahnschrift")
            })
    )
}

pub(super) fn index_system_families(
    font_system: &FontSystem,
) -> HashMap<String, Vec<SystemFaceEntry>> {
    let mut map: HashMap<String, Vec<SystemFaceEntry>> = HashMap::new();
    for face in font_system.db().faces() {
        for (fam_name, _) in &face.families {
            let bucket = map.entry(fam_name.to_ascii_lowercase()).or_default();
            let shared_name = bucket
                .iter()
                .find(|entry| entry.family_name.as_ref() == fam_name.as_str())
                .map_or_else(
                    || Arc::from(fam_name.as_str()),
                    |entry| Arc::clone(&entry.family_name),
                );
            bucket.push(SystemFaceEntry {
                face_id: face.id,
                family_name: shared_name,
                db_weight: face.weight.0,
                db_style: face.style,
                maybe_variable: face_looks_variable(face, fam_name),
            });
        }
    }
    map
}

/// Returns `true` if `ch` belongs to Korean Hangul Syllables/Jamo or CJK Unified Ideographs.
pub const fn is_cjk_or_hangul(ch: char) -> bool {
    matches!(
        ch,
        '\u{AC00}'..='\u{D7AF}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{3040}'..='\u{30FF}'
    )
}

pub(super) fn resolve_cosmic_align(
    align: TextAlign,
    direction: TextDirection,
    has_max_width: bool,
) -> Option<Align> {
    if !has_max_width {
        return None;
    }
    match align {
        TextAlign::Left => (direction == TextDirection::Rtl).then_some(Align::Right),
        TextAlign::Center => Some(Align::Center),
        TextAlign::Right => Some(Align::Right),
    }
}

pub(super) fn make_span_attrs(
    span_idx: usize,
    span: &SanitizedRichSpan,
    req_w: u16,
    matched: Option<&MatchedFace>,
) -> AttrsOwned {
    let mut attrs = match matched {
        Some(m) => Attrs::new()
            .family(Family::Name(&m.cosmic_family))
            .weight(Weight(m.db_weight))
            .style(m.db_style),
        None => Attrs::new()
            .family(generic_fallback_family(span.font_family))
            .weight(Weight(req_w))
            .style(if span.italic {
                Style::Italic
            } else {
                Style::Normal
            }),
    }
    .metadata(span_idx);
    if let Some(c) = span.color {
        attrs = attrs.color(cosmic_text::Color::rgba(c.r, c.g, c.b, c.a));
    }
    AttrsOwned::new(attrs)
}
