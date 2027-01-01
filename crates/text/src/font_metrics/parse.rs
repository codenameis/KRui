//! OpenType metric/axis parsing and `@font-face` registration into `cosmic_text::fontdb`.

use super::{CachedFaceMeta, FvarAxisInfo, RegisteredFontFace};
use cosmic_text::FontSystem;
use cosmic_text::fontdb::{self, FaceInfo, ID as FontId, Language, Source, Style, Weight};
use cosmic_text::ttf_parser::{Face as TtfFace, Tag as TtfTag};
use krui_style::{FontFaceRule, FontFaceSource, FontStyleSlope};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) fn extract_face_meta_from_bytes(data: &[u8], index: u32) -> CachedFaceMeta {
    let Ok(face) = TtfFace::parse(data, index) else {
        return CachedFaceMeta::default();
    };
    let upem = (face.units_per_em().max(1)) as f32;
    let use_typo = has_os2_use_typo_metrics_bit(&face);
    let os2 = face.tables().os2;
    let hhea = face.tables().hhea;
    let (ascent_em, descent_em, line_gap_em) = if use_typo {
        if let Some(o) = os2 {
            (
                (o.typographic_ascender() as f32 / upem).max(0.0),
                (-(o.typographic_descender() as f32) / upem).max(0.0),
                (o.typographic_line_gap() as f32 / upem).max(0.0),
            )
        } else {
            (
                (hhea.ascender as f32 / upem).max(0.0),
                (-(hhea.descender as f32) / upem).max(0.0),
                (hhea.line_gap as f32 / upem).max(0.0),
            )
        }
    } else {
        extract_legacy_win_or_hhea_metrics(os2, hhea, upem)
    };
    let cap_height_em = os2
        .and_then(|o| o.capital_height())
        .filter(|&c| c > 0)
        .map_or(0.72, |c| c as f32 / upem);
    let x_height_em = os2
        .and_then(|o| o.x_height())
        .filter(|&x| x > 0)
        .map_or(0.50, |x| x as f32 / upem);
    let (ideo_over_em, ideo_under_em) = os2.map_or((0.88, 0.12), |o| {
        (
            (o.typographic_ascender() as f32 / upem).clamp(0.70, 0.95),
            (-(o.typographic_descender() as f32) / upem).clamp(0.05, 0.30),
        )
    });
    let fvar_axes = extract_fvar_axes(&face);
    CachedFaceMeta {
        ascent_em,
        descent_em,
        line_gap_em,
        cap_height_em,
        x_height_em,
        ideo_over_em,
        ideo_under_em,
        fvar_axes,
    }
}

fn has_os2_use_typo_metrics_bit(face: &TtfFace<'_>) -> bool {
    if let Some(raw_os2) = face.raw_face().table(TtfTag::from_bytes(b"OS/2"))
        && raw_os2.len() >= 64
    {
        let fs_selection = u16::from_be_bytes([raw_os2[62], raw_os2[63]]);
        return (fs_selection & 0x0080) != 0;
    }
    face.tables()
        .os2
        .is_some_and(|o| o.use_typographic_metrics())
}

fn extract_legacy_win_or_hhea_metrics(
    os2: Option<cosmic_text::ttf_parser::os2::Table<'_>>,
    hhea: cosmic_text::ttf_parser::hhea::Table,
    upem: f32,
) -> (f32, f32, f32) {
    if let Some(o) = os2 {
        let win_asc = (o.windows_ascender() as i32).abs() as f32;
        let win_desc = (o.windows_descender() as i32).abs() as f32;
        if win_asc > 0.0 || win_desc > 0.0 {
            let gap = if (hhea.ascender as f32 - win_asc).abs() < 2.0 {
                (hhea.line_gap as f32 / upem).max(0.0)
            } else {
                0.0
            };
            return (win_asc / upem, win_desc / upem, gap);
        }
    }
    (
        (hhea.ascender as f32 / upem).max(0.0),
        (-(hhea.descender as f32) / upem).max(0.0),
        (hhea.line_gap as f32 / upem).max(0.0),
    )
}

fn extract_fvar_axes(face: &TtfFace<'_>) -> Vec<FvarAxisInfo> {
    let Some(fvar) = face.tables().fvar else {
        return Vec::new();
    };
    fvar.axes
        .into_iter()
        .filter_map(|ax| {
            if !ax.min_value.is_finite() || !ax.max_value.is_finite() || ax.min_value > ax.max_value
            {
                return None;
            }
            let def = if ax.def_value.is_finite() {
                ax.def_value.clamp(ax.min_value, ax.max_value)
            } else {
                ax.min_value
            };
            Some(FvarAxisInfo {
                tag: ax.tag.to_bytes(),
                min: ax.min_value,
                def,
                max: ax.max_value,
            })
        })
        .collect()
}

const MAX_CUSTOM_FONT_FACES: usize = 256;
const MAX_FACE_META_CACHE: usize = 512;

pub(crate) fn is_font_face_rule_registered(
    custom_faces: &[RegisteredFontFace],
    rule: &FontFaceRule,
) -> bool {
    let dedup = hash_font_face_rule(rule);
    custom_faces
        .iter()
        .any(|f| f.dedup_hash == dedup && font_face_rules_eq(&f.dedup_rule, rule))
}

pub(crate) fn register_font_face_rules(
    font_system: &mut FontSystem,
    face_meta_cache: &mut HashMap<FontId, CachedFaceMeta>,
    custom_faces: &mut Vec<RegisteredFontFace>,
    rules: &[FontFaceRule],
) -> bool {
    let mut added_any = false;
    for rule in rules {
        let dedup = hash_font_face_rule(rule);
        if custom_faces
            .iter()
            .any(|f| f.dedup_hash == dedup && font_face_rules_eq(&f.dedup_rule, rule))
        {
            continue;
        }
        if custom_faces.len() >= MAX_CUSTOM_FONT_FACES {
            continue;
        }
        if register_single_rule(font_system, face_meta_cache, custom_faces, rule, dedup) {
            added_any = true;
        }
    }
    added_any
}

fn register_single_rule(
    font_system: &mut FontSystem,
    face_meta_cache: &mut HashMap<FontId, CachedFaceMeta>,
    custom_faces: &mut Vec<RegisteredFontFace>,
    rule: &FontFaceRule,
    dedup_hash: u64,
) -> bool {
    let slot_idx = custom_faces.len();
    for src in &rule.sources {
        match src {
            FontFaceSource::Local(local_name) => {
                if let Some((local_src, local_idx, stretch, mono)) =
                    find_local_face_source(font_system, local_name, rule)
                    && let Some(reg) = push_aliased_face(
                        font_system,
                        face_meta_cache,
                        slot_idx,
                        rule,
                        (local_src, local_idx, stretch, mono),
                        dedup_hash,
                    )
                {
                    custom_faces.push(reg);
                    return true;
                }
            }
            FontFaceSource::Embedded(bytes) => {
                if TtfFace::parse(bytes, 0).is_ok() {
                    let bin = Source::Binary(Arc::new(bytes.to_vec()));
                    if let Some(reg) = push_aliased_face(
                        font_system,
                        face_meta_cache,
                        slot_idx,
                        rule,
                        (bin, 0, fontdb::Stretch::Normal, false),
                        dedup_hash,
                    ) {
                        custom_faces.push(reg);
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn find_local_face_source(
    font_system: &FontSystem,
    local_name: &str,
    rule: &FontFaceRule,
) -> Option<(Source, u32, fontdb::Stretch, bool)> {
    let target_style = match rule.style {
        FontStyleSlope::Normal => Style::Normal,
        FontStyleSlope::Italic => Style::Italic,
        FontStyleSlope::Oblique => Style::Oblique,
    };
    let mid_w = rule.weight_min.midpoint(rule.weight_max);
    font_system
        .db()
        .faces()
        .filter(|f| {
            f.post_script_name.eq_ignore_ascii_case(local_name)
                || f.families
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(local_name))
        })
        .min_by_key(|f| {
            let style_pen = u16::from(f.style != target_style) * 1000;
            style_pen + f.weight.0.abs_diff(mid_w)
        })
        .map(|f| (f.source.clone(), f.index, f.stretch, f.monospaced))
}

fn push_aliased_face(
    font_system: &mut FontSystem,
    face_meta_cache: &mut HashMap<FontId, CachedFaceMeta>,
    slot_idx: usize,
    rule: &FontFaceRule,
    (source, index, stretch, monospaced): (Source, u32, fontdb::Stretch, bool),
    dedup_hash: u64,
) -> Option<RegisteredFontFace> {
    let alias = format!("__krui_ff_{slot_idx}");
    let db_style = match rule.style {
        FontStyleSlope::Normal => Style::Normal,
        FontStyleSlope::Italic => Style::Italic,
        FontStyleSlope::Oblique => Style::Oblique,
    };
    let db_weight = rule.weight_min.midpoint(rule.weight_max);
    font_system.db_mut().push_face_info(FaceInfo {
        id: fontdb::ID::dummy(),
        source,
        index,
        families: vec![
            (alias.clone(), Language::English_UnitedStates),
            (rule.family.clone(), Language::English_UnitedStates),
        ],
        post_script_name: alias.clone(),
        style: db_style,
        weight: Weight(db_weight),
        stretch,
        monospaced,
    });
    let real_id = font_system
        .db()
        .faces()
        .find(|f| f.post_script_name == alias)?
        .id;
    let base_meta = font_system
        .get_font(real_id)
        .map_or_else(CachedFaceMeta::default, |f| {
            extract_face_meta_from_bytes(f.data(), index)
        });
    if face_meta_cache.len() >= MAX_FACE_META_CACHE {
        face_meta_cache.clear();
    }
    face_meta_cache.insert(real_id, base_meta.with_overrides(rule.metrics_override));
    Some(RegisteredFontFace {
        dedup_hash,
        dedup_rule: rule.clone(),
        family_lower: rule.family.to_ascii_lowercase(),
        cosmic_family_name: alias,
        face_id: real_id,
        db_weight,
        db_style,
        weight_min: rule.weight_min,
        weight_max: rule.weight_max,
        slope: rule.style,
        unicode_ranges: rule.unicode_ranges.clone(),
    })
}

fn canonical_f32_bits(v: f32) -> u32 {
    if v.is_nan() {
        0x7fc0_0000
    } else if v == 0.0 {
        0
    } else {
        v.to_bits()
    }
}

pub(crate) fn font_face_rules_eq(a: &FontFaceRule, b: &FontFaceRule) -> bool {
    let opt_bits = |v: Option<f32>| v.map(canonical_f32_bits);
    a.family == b.family
        && a.container_format == b.container_format
        && a.weight_min == b.weight_min
        && a.weight_max == b.weight_max
        && a.style == b.style
        && a.unicode_ranges == b.unicode_ranges
        && a.sources == b.sources
        && opt_bits(a.metrics_override.ascent_pct) == opt_bits(b.metrics_override.ascent_pct)
        && opt_bits(a.metrics_override.descent_pct) == opt_bits(b.metrics_override.descent_pct)
        && opt_bits(a.metrics_override.line_gap_pct) == opt_bits(b.metrics_override.line_gap_pct)
}

fn fnv_mix(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

fn fnv_mix_bytes(h: &mut u64, bytes: &[u8]) {
    fnv_mix(h, &(bytes.len() as u64).to_le_bytes());
    fnv_mix(h, bytes);
}

fn hash_font_face_rule(r: &FontFaceRule) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv_mix_bytes(&mut h, r.family.as_bytes());
    fnv_mix(&mut h, &[r.container_format as u8, r.style as u8]);
    fnv_mix(&mut h, &r.weight_min.to_le_bytes());
    fnv_mix(&mut h, &r.weight_max.to_le_bytes());
    fnv_mix(&mut h, &(r.unicode_ranges.len() as u64).to_le_bytes());
    for ur in &r.unicode_ranges {
        fnv_mix(&mut h, &ur.start.to_le_bytes());
        fnv_mix(&mut h, &ur.end.to_le_bytes());
    }
    for opt in [
        r.metrics_override.ascent_pct,
        r.metrics_override.descent_pct,
        r.metrics_override.line_gap_pct,
    ] {
        fnv_mix(
            &mut h,
            &opt.map_or(u32::MAX, canonical_f32_bits).to_le_bytes(),
        );
    }
    fnv_mix(&mut h, &(r.sources.len() as u64).to_le_bytes());
    for s in &r.sources {
        match s {
            FontFaceSource::Local(n) => {
                fnv_mix(&mut h, &[0]);
                fnv_mix_bytes(&mut h, n.as_bytes());
            }
            FontFaceSource::Embedded(b) => {
                fnv_mix(&mut h, &[1]);
                fnv_mix_bytes(&mut h, b);
            }
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::FontFaceMetricsOverride;

    #[test]
    fn font_face_dedup_checks_structure_and_hash_separates_boundaries() {
        let base = FontFaceRule {
            family: "ab".to_owned(),
            sources: vec![FontFaceSource::Local("c".to_owned())],
            container_format: krui_style::FontContainerFormat::Sfnt,
            weight_min: 400,
            weight_max: 400,
            style: FontStyleSlope::Normal,
            unicode_ranges: Vec::new(),
            metrics_override: FontFaceMetricsOverride::default(),
        };
        let shifted = FontFaceRule {
            family: "a".to_owned(),
            sources: vec![FontFaceSource::Local("bc".to_owned())],
            ..base.clone()
        };
        assert_ne!(hash_font_face_rule(&base), hash_font_face_rule(&shifted));
        assert!(!font_face_rules_eq(&base, &shifted));
        assert!(font_face_rules_eq(&base, &base));

        let mut nan_rule = base.clone();
        nan_rule.metrics_override.ascent_pct = Some(f32::from_bits(0x7fc0_0001));
        let mut nan_rule_2 = base.clone();
        nan_rule_2.metrics_override.ascent_pct = Some(f32::from_bits(0x7fc0_1234));
        assert!(font_face_rules_eq(&nan_rule, &nan_rule_2));
        assert_eq!(
            hash_font_face_rule(&nan_rule),
            hash_font_face_rule(&nan_rule_2)
        );
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn font_face_registry_enforces_max_custom_faces_cap() {
        let mut fs = FontSystem::new();
        let sample_family = fs
            .db()
            .faces()
            .find_map(|f| f.families.first().map(|(n, _)| n.clone()))
            .expect("expected at least one installed font face");
        let mut meta = HashMap::new();
        let mut custom = Vec::new();
        let rules: Vec<FontFaceRule> = (0..(MAX_CUSTOM_FONT_FACES + 8))
            .map(|i| FontFaceRule {
                family: format!("CapFont{i}"),
                sources: vec![FontFaceSource::Local(sample_family.clone())],
                container_format: krui_style::FontContainerFormat::Sfnt,
                weight_min: 400,
                weight_max: 400,
                style: FontStyleSlope::Normal,
                unicode_ranges: Vec::new(),
                metrics_override: FontFaceMetricsOverride::default(),
            })
            .collect();
        assert!(register_font_face_rules(
            &mut fs,
            &mut meta,
            &mut custom,
            &rules
        ));
        assert_eq!(custom.len(), MAX_CUSTOM_FONT_FACES);
        assert!(meta.len() <= MAX_FACE_META_CACHE);
    }
}
