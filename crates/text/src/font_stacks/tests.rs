use super::*;
use crate::TextEngine;

#[test]
fn selective_font_db_shapes_core_scripts_without_full_scan_and_supports_lazy_fallback() {
    let mut ctx = FontContext::new();
    for ch in ['A', '한', '🎨'] {
        let candidates = crate::font_presets::expand_stack_candidates(FontFamilyStack::FluentUI);
        drop(ctx.resolve_char_face(&candidates, ch, 400, false, crate::FontLoadPolicy::NoLoad));
    }
    #[cfg(target_os = "windows")]
    if !matches!(
        crate::shared_font_policy(),
        crate::SystemFontPolicy::FullSystem
    ) {
        assert!(
            !ctx.remaining_system_fonts_loaded,
            "core Latin/Korean/Emoji scripts must not trigger full system font loading"
        );
        let material_roboto =
            FontFamilyStack::intern_custom(&["Roboto", "Segoe UI", "Malgun Gothic", "sans-serif"]);
        drop(ctx.resolve_strut(material_roboto, 400, false, crate::FontLoadPolicy::NoLoad));
        assert!(
            !ctx.remaining_system_fonts_loaded,
            "missing optional theme font Roboto must fall through without loading all system fonts"
        );
    }
    let mut engine = TextEngine::new_isolated();
    let permit = crate::ColdPermit::new_internal();
    let _ = engine.prewarm_locale_fonts(&permit, "ar");
    let comic = FontFamilyStack::intern_custom(&["Comic Sans MS", "sans-serif"]);
    let shaped = engine.shape_styled_text(
        "Fallback test مرحبا",
        &krui_style::TextStyle {
            font_family: comic,
            ..krui_style::TextStyle::default()
        },
        None,
        1.0,
    );
    let queued = engine.drain_pending_font_loads();
    for fam in queued {
        let _ = engine.load_deferred_family(&permit, &fam);
    }
    let shaped = if shaped.glyphs.is_empty() {
        engine.shape_styled_text(
            "Fallback test مرحبا",
            &krui_style::TextStyle {
                font_family: comic,
                ..krui_style::TextStyle::default()
            },
            None,
            1.0,
        )
    } else {
        shaped
    };
    assert!(shaped.measured_width > 0.0 && !shaped.glyphs.is_empty());
}

#[test]
fn unlisted_non_ascii_script_queues_and_loads_remaining_system_fonts_cold() {
    let mut sys = FontContext::new();
    let probe_chars = ['Ω', 'Д', 'é', 'α', '—'];
    let candidates: Vec<(FontId, PathBuf)> = sys
        .font_system
        .db()
        .faces()
        .filter_map(|f| {
            let cosmic_text::fontdb::Source::File(p) = &f.source else {
                return None;
            };
            Some((f.id, p.clone()))
        })
        .collect();
    let picked = candidates
        .into_iter()
        .find_map(|(fid, p)| {
            let path_slice = std::slice::from_ref(&p);
            let ch = probe_chars.iter().copied().find(|&c| {
                sys.face_covers_char(fid, c)
                    && !loader::script_fallback_families_for_char(c)
                        .iter()
                        .any(|fam| {
                            crate::font_presets::has_matching_deferred_family_file(path_slice, fam)
                        })
            })?;
            if crate::font_presets::has_matching_deferred_family_file(path_slice, "UnrelatedStack")
            {
                return None;
            }
            Some((p, ch))
        })
        .expect("expected a file-backed font covering a non-ASCII char outside script list");
    let (path, ch) = picked;
    let mut ctx = FontContext::from_font_system_with_flag(
        FontSystem::new_with_locale_and_db(
            "en-US".to_owned(),
            cosmic_text::fontdb::Database::new(),
        ),
        false,
        vec![path],
    );
    assert!(
        ctx.resolve_char_face(
            &["UnrelatedStack"],
            ch,
            400,
            false,
            crate::FontLoadPolicy::NoLoad
        )
        .is_none()
    );
    assert!(!ctx.remaining_system_fonts_loaded);
    let queued = ctx.drain_pending_cold_families();
    assert!(
        queued
            .iter()
            .any(|f| f == loader::REMAINING_SYSTEM_FONTS_TOKEN),
        "expected cold remaining-fonts sentinel in {queued:?}"
    );

    let permit = crate::ColdPermit::new_internal();
    assert!(ctx.try_load_deferred_family(loader::REMAINING_SYSTEM_FONTS_TOKEN, &permit));
    assert!(ctx.remaining_system_fonts_loaded);
    assert!(ctx.missing_chars.is_empty());
    assert!(
        ctx.resolve_char_face(
            &["UnrelatedStack"],
            ch,
            400,
            false,
            crate::FontLoadPolicy::NoLoad
        )
        .is_some(),
        "cold remaining-system scan must resolve {ch:?} on next NoLoad pass"
    );
}

#[test]
fn failed_deferred_family_load_and_full_queue_still_trigger_remaining_scan() {
    let mut sys = FontContext::new();
    let probe_chars = ['Ω', 'Д', 'é', 'α', '—'];
    let candidates: Vec<(FontId, PathBuf)> = sys
        .font_system
        .db()
        .faces()
        .filter_map(|f| match &f.source {
            cosmic_text::fontdb::Source::File(p) => Some((f.id, p.clone())),
            _ => None,
        })
        .collect();
    let (path, ch) = candidates
        .into_iter()
        .find_map(|(fid, p)| {
            let path_slice = std::slice::from_ref(&p);
            let ch = probe_chars.iter().copied().find(|&c| {
                sys.face_covers_char(fid, c)
                    && !loader::script_fallback_families_for_char(c)
                        .iter()
                        .any(|fam| {
                            crate::font_presets::has_matching_deferred_family_file(path_slice, fam)
                        })
            })?;
            Some((p, ch))
        })
        .expect("file-backed non-ASCII font");
    let bad_stem = PathBuf::from("SegoeUISymbol.ttf");
    let mut ctx = FontContext::from_font_system_with_flag(
        FontSystem::new_with_locale_and_db(
            "en-US".to_owned(),
            cosmic_text::fontdb::Database::new(),
        ),
        false,
        vec![bad_stem, path],
    );
    assert!(ctx.has_matching_deferred_family("Segoe UI Symbol"));
    assert!(
        ctx.resolve_char_face(
            &["UnrelatedStack"],
            ch,
            400,
            false,
            crate::FontLoadPolicy::NoLoad
        )
        .is_none()
    );
    assert!(ctx.missing_chars.contains(&ch));
    let permit = crate::ColdPermit::new_internal();
    assert!(!ctx.try_load_deferred_family("Segoe UI Symbol", &permit));
    let queued = ctx.drain_pending_cold_families();
    assert!(
        queued
            .iter()
            .any(|f| f == loader::REMAINING_SYSTEM_FONTS_TOKEN)
    );
    for i in 0..MAX_PENDING_COLD_FAMILIES {
        assert!(ctx.queue_cold_family(&format!("FillerFamily{i}")));
    }
    assert!(ctx.queue_cold_family(loader::REMAINING_SYSTEM_FONTS_TOKEN));
    assert!(ctx.try_load_deferred_family(loader::REMAINING_SYSTEM_FONTS_TOKEN, &permit));
    assert!(ctx.missing_chars.is_empty());
    assert!(
        ctx.resolve_char_face(
            &["UnrelatedStack"],
            ch,
            400,
            false,
            crate::FontLoadPolicy::NoLoad
        )
        .is_some()
    );
}

#[test]
fn remaining_system_fonts_loads_in_bounded_four_file_slices() {
    let paths: Vec<PathBuf> = (0..12)
        .map(|i| PathBuf::from(format!("missing_deferred_slice_{i}.ttf")))
        .collect();
    let mut ctx = FontContext::from_font_system_with_flag(
        FontSystem::new_with_locale_and_db(
            "en-US".to_owned(),
            cosmic_text::fontdb::Database::new(),
        ),
        false,
        paths,
    );
    ctx.missing_chars.insert('Ω');
    let permit = crate::ColdPermit::new_internal();
    let _ = ctx.try_load_deferred_family(loader::REMAINING_SYSTEM_FONTS_TOKEN, &permit);
    assert!(!ctx.remaining_system_fonts_loaded);
    assert_eq!(
        ctx.deferred_font_paths.len(),
        12 - loader::MAX_DEFERRED_FONT_FILES_PER_STEP
    );
    let queued = ctx.drain_pending_cold_families();
    assert!(
        queued
            .iter()
            .any(|f| f == loader::REMAINING_SYSTEM_FONTS_TOKEN)
    );
}
