//! Unit tests for `krui-text`.

#![forbid(unsafe_code)]

use krui_style::{FontFamilyStack, LineHeight, TextStyle};
use krui_text::{
    MAX_TEXT_CACHE_ENTRIES, ShapedTextLayout, TextEngine, build_hollow_notdef_mask,
    notdef_warning_count, record_notdef_glyph_warning,
};
use std::sync::Arc;

fn simple_style(
    font_size: f32,
    line_height: f32,
    font_weight: u16,
    font_family: FontFamilyStack,
) -> TextStyle {
    TextStyle {
        font_size,
        font_weight,
        line_height: LineHeight::Factor(line_height),
        font_family,
        ..TextStyle::default()
    }
}

fn shape_with_family(
    engine: &mut TextEngine,
    text: &str,
    style: TextStyle,
    max_width: Option<f32>,
) -> ShapedTextLayout {
    engine.shape_styled_text(text, &style, max_width, 1.0)
}

fn shape_default(
    engine: &mut TextEngine,
    text: &str,
    font_size: f32,
    line_height: f32,
    font_weight: u16,
    max_width: Option<f32>,
) -> ShapedTextLayout {
    shape_with_family(
        engine,
        text,
        simple_style(
            font_size,
            line_height,
            font_weight,
            FontFamilyStack::FluentUI,
        ),
        max_width,
    )
}

#[test]
fn shapes_korean_cjk_rtl_and_emoji_graphemes_correctly() {
    let mut engine = TextEngine::new();
    let sample = "안녕하세요 KRui 韓글 مرحبا 👨‍👩‍👧‍👦";
    let custom_stack = FontFamilyStack::intern_custom(&["Pretendard", "Segoe UI", "sans-serif"]);
    for stack in [
        FontFamilyStack::FluentUI,
        FontFamilyStack::MaterialSans,
        FontFamilyStack::LiquidGlassSans,
        FontFamilyStack::Serif,
        FontFamilyStack::CosmicMono,
        custom_stack,
    ] {
        let shaped = shape_with_family(
            &mut engine,
            sample,
            simple_style(18.0, 1.4, 600, stack),
            Some(600.0),
        );
        assert!(shaped.has_cjk_or_hangul && shaped.has_rtl);
        assert!(
            shaped.measured_width > 0.0
                && shaped.measured_height > 0.0
                && !shaped.glyphs.is_empty()
        );
        assert_eq!(shaped.char_x_offsets.len(), sample.chars().count() + 1);
    }
}

#[test]
fn color_change_reuses_shaped_cache_entry_and_alpha_masks() {
    let mut engine = TextEngine::new();
    let white = shape_default(&mut engine, "KRui 캐시", 16.0, 1.3, 500, None);
    let red = shape_default(&mut engine, "KRui 캐시", 16.0, 1.3, 500, None);
    assert_eq!(engine.cached_layout_count(), 1);
    assert!(Arc::ptr_eq(&white.glyphs, &red.glyphs));
    assert!(Arc::ptr_eq(
        &white.glyphs[0].alpha_mask,
        &red.glyphs[0].alpha_mask
    ));
}

#[test]
fn lru_eviction_preserves_frequently_used_entry_across_513_unique_inserts() {
    let mut engine = TextEngine::new();
    let hot = shape_default(&mut engine, "자주쓰는헤더", 16.0, 1.3, 500, None);
    for i in 0..MAX_TEXT_CACHE_ENTRIES {
        drop(shape_default(
            &mut engine,
            &format!("임시항목-{i}"),
            16.0,
            1.3,
            500,
            None,
        ));
        if i == MAX_TEXT_CACHE_ENTRIES / 2 {
            // Touch `"자주쓰는헤더"` so its LRU timestamp is refreshed!
            let touched = shape_default(&mut engine, "자주쓰는헤더", 16.0, 1.3, 500, None);
            assert!(Arc::ptr_eq(&hot.glyphs, &touched.glyphs));
        }
    }
    assert_eq!(engine.cached_layout_count(), MAX_TEXT_CACHE_ENTRIES);
    // Because `"자주쓰는헤더"` was touched mid-way, `"임시항목-0"` was evicted instead of `"자주쓰는헤더"`!
    let after = shape_default(&mut engine, "자주쓰는헤더", 16.0, 1.3, 500, None);
    assert!(
        Arc::ptr_eq(&hot.glyphs, &after.glyphs),
        "True LRU must keep recently touched entry in cache when capacity (512) is exceeded"
    );
}

#[test]
fn notdef_hollow_box_has_transparent_interior_and_visible_border_and_deduplicates_warning() {
    let mask = build_hollow_notdef_mask(8, 10);
    assert_eq!(mask.len(), 80);
    // Top-left border pixel is non-zero
    assert!(mask[0] > 0);
    // Interior pixel `(4, 5)` is 0 (hollow rectangle, not a solid gray block)
    assert_eq!(mask[5 * 8 + 4], 0);

    let before = notdef_warning_count();
    assert!(record_notdef_glyph_warning(
        FontFamilyStack::CosmicMono,
        '\u{F8FF}'
    ));
    assert!(!record_notdef_glyph_warning(
        FontFamilyStack::CosmicMono,
        '\u{F8FF}'
    ));
    assert_eq!(notdef_warning_count(), before + 1);
}

#[test]
fn strips_malicious_bidi_override_before_shaping() {
    let mut engine = TextEngine::new();
    let shaped = shape_default(&mut engine, "safe\u{202E}txt.exe", 16.0, 1.2, 400, None);
    assert_eq!(shaped.sanitized_text, "safetxt.exe");
}

#[test]
fn weight_500_mixed_korean_and_latin_never_falls_back_to_symbol_font() {
    let mut engine = TextEngine::new();
    let labels = [
        "[F2] 02 Material 스토어",
        "[F3] 03 LiquidGlass 데스크",
        "[F4] 04 Cosmic HUD",
        "[F6/2] Material 3",
    ];
    let custom_stack = FontFamilyStack::intern_custom(&["Pretendard", "Segoe UI", "sans-serif"]);
    for stack in [
        FontFamilyStack::FluentUI,
        FontFamilyStack::MaterialSans,
        FontFamilyStack::LiquidGlassSans,
        FontFamilyStack::Serif,
        FontFamilyStack::CosmicMono,
        custom_stack,
    ] {
        for label in labels {
            let w400 = shape_with_family(
                &mut engine,
                label,
                simple_style(12.0, 1.3, 400, stack),
                None,
            );
            let w500 = shape_with_family(
                &mut engine,
                label,
                simple_style(12.0, 1.3, 500, stack),
                None,
            );
            assert!(
                !w500.glyphs.is_empty(),
                "Expected non-empty glyphs for {label}"
            );
            assert!(
                w500.glyphs.iter().all(|g| !g.is_notdef),
                "Expected zero .notdef glyphs for {label} across {stack:?}"
            );
            // Symbol/dingbat faces (Marlett, Wingdings) are purged from FontSystem so weight 500
            // resolves to real text fonts with sensible positive width alongside weight 400.
            assert!(
                w400.measured_width > 10.0 && w500.measured_width > 10.0,
                "Expected valid positive width for {label} ({stack:?})"
            );
        }
    }
}

#[test]
fn non_finite_max_width_does_not_poison_unwrapped_cache() {
    let text = "Hello world from KRui text cache";
    let default_style = TextStyle::default();
    let ellipsis_style = TextStyle {
        text_overflow_ellipsis: true,
        ..TextStyle::default()
    };

    let mut fresh = TextEngine::new();
    let expected_dims = fresh.measure_styled_text(text, &default_style, None);
    let expected_shape = fresh.shape_styled_text_shared(text, &ellipsis_style, None, 1.0);

    let mut eng = TextEngine::new();
    let _ = eng.measure_styled_text(text, &default_style, Some(f32::NEG_INFINITY));
    let got_dims = eng.measure_styled_text(text, &default_style, None);
    assert_eq!(got_dims, expected_dims);

    drop(eng.shape_styled_text_shared(text, &ellipsis_style, Some(f32::NAN), 1.0));
    let got_shape = eng.shape_styled_text_shared(text, &ellipsis_style, None, 1.0);
    assert_eq!(got_shape.lines.len(), 1);
    assert_eq!(got_shape.measured_width, expected_shape.measured_width);
    assert_eq!(got_shape.measured_height, expected_shape.measured_height);
}

#[test]
fn low_dpi_preserves_subpixel_x_bins_and_matches_deferred_placement() {
    let text = "iiiiiiiiiillllllllll Hello KRui!";
    let style = simple_style(14.0, 1.3, 400, FontFamilyStack::FluentUI);
    for scale in [1.0_f32, 1.25_f32] {
        let mut eager_eng = TextEngine::new();
        eager_eng.set_deferred_glyph_bitmaps(false);
        let eager = eager_eng.shape_styled_text(text, &style, None, scale);
        let mut deferred_eng = TextEngine::new();
        deferred_eng.set_deferred_glyph_bitmaps(true);
        let deferred = deferred_eng.shape_styled_text(text, &style, None, scale);

        assert_eq!(eager.glyphs.len(), deferred.glyphs.len());
        assert!(
            deferred.glyphs.iter().any(|g| g.raster_desc.is_some()),
            "scale {scale}: expected shared deferred engine to emit deferred raster descriptors"
        );
        let unique_keys: std::collections::HashSet<u64> = eager
            .glyphs
            .iter()
            .filter(|g| !g.is_notdef)
            .map(|g| g.cache_key)
            .collect();
        // Repeated identical glyphs (`i`, `l`) at fractional horizontal advances must produce
        // more than one distinct subpixel-bin cache key at < 2.0x scale.
        assert!(
            unique_keys.len() > text.chars().collect::<std::collections::HashSet<_>>().len(),
            "scale {scale}: expected multiple subpixel x_bin keys for repeated glyphs, got {}",
            unique_keys.len()
        );
        for (eg, dg) in eager.glyphs.iter().zip(deferred.glyphs.iter()) {
            assert_eq!(eg.cache_key, dg.cache_key);
            assert!((eg.x - dg.x).abs() < 1e-4);
            assert!((eg.y - dg.y).abs() < 1e-4);
        }
    }
}

#[test]
fn font_face_epoch_increments_on_custom_font_load() {
    let mut engine = TextEngine::new_isolated();
    let before = engine.font_face_epoch();
    assert_eq!(engine.load_font_bytes(Arc::from(&[][..])), 0);
    assert_eq!(engine.font_face_epoch(), before);

    let mut candidates = Vec::new();
    if let Ok(win_dir) = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")) {
        candidates.push(
            std::path::PathBuf::from(win_dir)
                .join("Fonts")
                .join("segoeui.ttf"),
        );
    }
    candidates.extend([
        std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        std::path::PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        std::path::PathBuf::from("/System/Library/Fonts/Helvetica.ttc"),
    ]);
    let font_path = candidates
        .into_iter()
        .find(|p| p.is_file())
        .expect("readable system font required for epoch increment test");
    let bytes = std::fs::read(&font_path).expect("readable font bytes");
    let loaded = engine.load_font_bytes(Arc::from(bytes));
    assert!(loaded > 0, "expected valid font load to add >= 1 face");
    assert!(
        engine.font_face_epoch() > before,
        "expected font_face_epoch to increment after loading valid font bytes"
    );
}

#[test]
fn shared_shaping_with_epoch_reports_authoritative_font_epoch() {
    let mut candidates = Vec::new();
    if let Ok(win_dir) = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")) {
        candidates.push(
            std::path::PathBuf::from(win_dir)
                .join("Fonts")
                .join("segoeui.ttf"),
        );
    }
    candidates.extend([
        std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        std::path::PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        std::path::PathBuf::from("/System/Library/Fonts/Helvetica.ttc"),
    ]);
    let font_path = candidates
        .into_iter()
        .find(|p| p.is_file())
        .expect("readable system font required for shared epoch shaping test");
    let bytes = std::fs::read(&font_path).expect("readable font bytes");

    let mut engine = TextEngine::new_isolated();
    let style = simple_style(14.0, 1.3, 400, FontFamilyStack::FluentUI);
    let spans = [krui_style::StyledTextSpan {
        text: "KRui Rich Epoch".to_owned(),
        font_weight: 400,
        italic: false,
        font_family: FontFamilyStack::FluentUI,
        color: None,
        variations: style.variations,
    }];

    let before = engine.font_face_epoch();
    let (plain_miss, plain_ep1) =
        engine.shape_styled_text_shared_with_epoch("KRui Epoch", &style, None, 1.0);
    let (plain_hit, plain_ep2) =
        engine.shape_styled_text_shared_with_epoch("KRui Epoch", &style, None, 1.0);
    assert_eq!(plain_ep1, before);
    assert_eq!(plain_ep2, before);
    assert!(Arc::ptr_eq(&plain_miss, &plain_hit));

    let (rich_miss, rich_ep1) =
        engine.shape_styled_rich_text_shared_with_epoch(&spans, &style, None, 1.0);
    let (rich_hit, rich_ep2) =
        engine.shape_styled_rich_text_shared_with_epoch(&spans, &style, None, 1.0);
    assert_eq!(rich_ep1, before);
    assert_eq!(rich_ep2, before);
    assert!(Arc::ptr_eq(&rich_miss, &rich_hit));

    let loaded = engine.load_font_bytes(Arc::from(bytes));
    let after = engine.font_face_epoch();
    assert!(loaded > 0 && after > before);

    let (plain_after, plain_ep3) =
        engine.shape_styled_text_shared_with_epoch("KRui Epoch", &style, None, 1.0);
    let (rich_after, rich_ep3) =
        engine.shape_styled_rich_text_shared_with_epoch(&spans, &style, None, 1.0);
    assert_eq!(plain_ep3, after);
    assert_eq!(rich_ep3, after);
    assert!(!Arc::ptr_eq(&plain_miss, &plain_after));
    assert!(!Arc::ptr_eq(&rich_miss, &rich_after));
}
