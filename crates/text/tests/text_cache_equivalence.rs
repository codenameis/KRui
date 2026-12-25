//! Task 3 equivalence, width-independence, and BiDi fallback tests for L1/L2 text caching.

#![forbid(unsafe_code)]

use krui_style::{
    LineHeight, OverflowWrapMode, TextAlign, TextStyle, WhiteSpaceMode, WordBreakMode,
};
use krui_text::{compute_ime_visuals, TextEngine, DEFAULT_TEXT_CACHE_CAPACITY};

fn base_style(align: TextAlign) -> TextStyle {
    TextStyle {
        font_size: 16.0,
        line_height: LineHeight::Factor(1.4),
        text_align: align,
        ..TextStyle::default()
    }
}

#[test]
fn width_resize_sweep_across_600_korean_cjk_latin_paragraphs_has_zero_reshapes() {
    assert_eq!(DEFAULT_TEXT_CACHE_CAPACITY, 4_096);
    let mut engine = TextEngine::with_cache_capacity(DEFAULT_TEXT_CACHE_CAPACITY);
    let texts: Vec<String> = (0..600)
        .map(|i| format!("한국어 레이아웃 테스트 문장 #{i} with English and 中文內容"))
        .collect();
    let style = base_style(TextAlign::Left);

    for t in &texts {
        drop(engine.shape_styled_text(t, &style, Some(400.0), 1.0));
    }
    engine.reset_perf_counters();

    let widths = [
        380.0, 340.0, 290.0, 250.0, 210.0, 180.0, 160.0, 200.0, 240.0, 280.0, 320.0, 360.0,
    ];
    for w in widths {
        for t in &texts {
            let _ = engine.measure_styled_text(t, &style, Some(w));
            drop(engine.shape_styled_text(t, &style, Some(w), 1.0));
        }
    }
    for t in &texts {
        drop(engine.shape_styled_text(t, &style, Some(360.0), 1.0));
    }
    let counters = engine.perf_counters();
    assert_eq!(
        counters.shape_calls, 0,
        "width resize across 600 LTR/Korean/CJK items must produce 0 reshapes, got {:?}",
        counters
    );
    assert!(counters.l1_hits > 0 && counters.l2_hits > 0);
}

fn assert_layout_and_ime_parity(text: &str, style: &TextStyle, max_width: Option<f32>) {
    let mut uncached = TextEngine::new_isolated();
    let expected = uncached.shape_styled_text(text, style, max_width, 1.0);

    let mut cached = TextEngine::new_isolated();
    let _warm = cached.shape_styled_text(text, style, None, 1.0);
    cached.reset_perf_counters();
    let actual = cached.shape_styled_text(text, style, max_width, 1.0);
    assert_eq!(
        cached.perf_counters().shape_calls,
        0,
        "expected L1 hit with arithmetic wrap for `{text}` at {max_width:?}"
    );

    assert!(
        (expected.measured_width - actual.measured_width).abs() <= 0.5,
        "width mismatch for `{text}`: exp={}, act={}",
        expected.measured_width,
        actual.measured_width
    );
    assert!(
        (expected.measured_height - actual.measured_height).abs() <= 0.5,
        "height mismatch for `{text}`: exp={}, act={}",
        expected.measured_height,
        actual.measured_height
    );
    assert_eq!(
        expected.lines.len(),
        actual.lines.len(),
        "line count mismatch for `{text}`"
    );
    assert_eq!(
        expected.char_line_indices.len(),
        actual.char_line_indices.len()
    );
    for i in 0..expected.char_x_offsets.len() {
        assert_eq!(
            expected.char_line_indices[i], actual.char_line_indices[i],
            "char line {i}"
        );
        assert!(
            (expected.char_x_offsets[i] - actual.char_x_offsets[i]).abs() <= 0.5,
            "caret offset {i} mismatch for `{text}`: exp={}, act={}",
            expected.char_x_offsets[i],
            actual.char_x_offsets[i]
        );
    }
    let mid = text.chars().count() / 2;
    let g_exp = compute_ime_visuals(
        &expected,
        mid..mid.saturating_add(1).min(text.chars().count()),
        None,
    );
    let g_act = compute_ime_visuals(
        &actual,
        mid..mid.saturating_add(1).min(text.chars().count()),
        None,
    );
    assert!((g_exp.candidate_cursor_rect.0 - g_act.candidate_cursor_rect.0).abs() <= 0.5);
    assert!((g_exp.candidate_cursor_rect.1 - g_act.candidate_cursor_rect.1).abs() <= 0.5);
}

#[test]
fn arithmetic_wrap_matches_cosmic_within_half_pixel_and_ime_carets() {
    for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
        let mut s = base_style(align);
        assert_layout_and_ime_parity("Hello world", &s, None);
        assert_layout_and_ime_parity("안녕하세요", &s, Some(300.0));
        s.word_break = WordBreakMode::KeepAll;
        s.overflow_wrap = OverflowWrapMode::BreakWord;
        assert_layout_and_ime_parity(
            "한글 다중 줄 자동 줄바꿈 성능 테스트입니다",
            &s,
            Some(150.0),
        );
        s.word_break = WordBreakMode::Normal;
        assert_layout_and_ime_parity(
            "The quick brown fox jumps over the lazy dog",
            &s,
            Some(140.0),
        );
    }
    let nowrap_ellip = TextStyle {
        white_space: WhiteSpaceMode::NoWrap,
        text_overflow_ellipsis: true,
        ..base_style(TextAlign::Left)
    };
    assert_layout_and_ime_parity("VeryLongSingleLineTruncatedText", &nowrap_ellip, Some(90.0));
}

#[test]
fn wrapped_multiline_bidi_falls_back_to_cosmic_with_bit_identical_layout() {
    let bidi = "Hello שלום world مرحبا Hebrew and Arabic";
    let style = base_style(TextAlign::Left);

    let mut uncached = TextEngine::new_isolated();
    let expected = uncached.shape_styled_text(bidi, &style, Some(80.0), 1.0);
    assert!(expected.has_rtl && expected.lines.len() > 1);

    let mut cached = TextEngine::new_isolated();
    let _warm = cached.shape_styled_text(bidi, &style, None, 1.0);
    cached.reset_perf_counters();
    let actual = cached.shape_styled_text(bidi, &style, Some(80.0), 1.0);

    assert_eq!(
        cached.perf_counters().shape_calls,
        1,
        "wrapped BiDi must delegate to cosmic-text"
    );
    assert!(
        !expected.glyphs.is_empty() && actual.glyphs.len() == expected.glyphs.len(),
        "wrapped BiDi must preserve non-empty glyph count"
    );
    let char_count = bidi.chars().count();
    let mut prev_line = 0_usize;
    let mut prev_x = -1.0_f32;
    for i in 0..char_count {
        let line = actual.char_line_indices[i];
        let x = actual.char_x_offsets[i];
        assert!(line >= prev_line, "char line index regressed at {i}");
        assert!(
            x.is_finite() && x >= -1.0 && x <= actual.measured_width + 4.0,
            "caret offset {x} out of bounds at {i} (w={})",
            actual.measured_width
        );
        if line == prev_line && !actual.has_rtl {
            assert!(x >= prev_x);
        }
        prev_line = line;
        prev_x = x;
    }
    let caret_exp = compute_ime_visuals(&expected, 0..1, None);
    let caret_act = compute_ime_visuals(&actual, 0..1, None);
    assert_eq!(
        caret_exp.candidate_cursor_rect, caret_act.candidate_cursor_rect,
        "wrapped BiDi IME caret rect must match uncached layout"
    );
    assert_eq!(
        expected, actual,
        "wrapped BiDi layout must be bit-identical to uncached cosmic-text"
    );
}

#[test]
fn min_content_narrow_max_width_breaks_overlong_korean_and_english_lines() {
    let mut engine = TextEngine::new_isolated();
    let style = base_style(TextAlign::Left);

    let ko = "매우 긴 한국어 설명 문장이 너비가 폭주하지 않고 줄바꿈되어야 합니다";
    let (ko_unwrapped_w, _) = engine.measure_styled_text(ko, &style, None);
    let (ko_min_w, _) = engine.measure_styled_text(ko, &style, Some(1.0));
    assert!(
        ko_min_w < 60.0 && ko_min_w < ko_unwrapped_w * 0.2,
        "Korean min-content width must wrap per syllable under Normal, got {ko_min_w} vs {ko_unwrapped_w}"
    );

    let en = "hello world";
    let (en_unwrapped_w, _) = engine.measure_styled_text(en, &style, None);
    let (en_min_w, _) = engine.measure_styled_text(en, &style, Some(1.0));
    assert!(
        en_min_w < en_unwrapped_w * 0.7,
        "English min-content width must wrap at whitespace, got {en_min_w} vs {en_unwrapped_w}"
    );

    let keep_all = TextStyle {
        word_break: WordBreakMode::KeepAll,
        ..base_style(TextAlign::Left)
    };
    let ko_short = "매우 긴";
    let (ka_unwrapped_w, _) = engine.measure_styled_text(ko_short, &keep_all, None);
    let (ka_min_w, _) = engine.measure_styled_text(ko_short, &keep_all, Some(1.0));
    assert!(
        ka_min_w < ka_unwrapped_w * 0.8,
        "KeepAll min-content width must wrap at whitespace, got {ka_min_w} vs {ka_unwrapped_w}"
    );
}

#[test]
fn leading_and_double_empty_hard_lines_preserve_next_line_first_glyph_when_wrapped() {
    let style = base_style(TextAlign::Left);
    for sample in ["\nHello world", "foo\n\nbar baz"] {
        let mut uncached = TextEngine::new_isolated();
        let expected = uncached.shape_styled_text(sample, &style, Some(72.0), 1.0);
        let mut cached = TextEngine::new_isolated();
        let _warm = cached.shape_styled_text(sample, &style, None, 1.0);
        let actual = cached.shape_styled_text(sample, &style, Some(72.0), 1.0);
        assert_eq!(
            actual.glyphs.len(),
            expected.glyphs.len(),
            "glyph count mismatch for {sample:?}"
        );
        assert_layout_and_ime_parity(sample, &style, Some(72.0));
    }
}

#[test]
fn unbounded_multiline_line_clamp_matches_cosmic_text() {
    let style = TextStyle {
        line_clamp: Some(2),
        ..base_style(TextAlign::Left)
    };
    let text = "Line one\nLine two\nLine three\nLine four";
    let mut uncached = TextEngine::new_isolated();
    let expected = uncached.shape_styled_text(text, &style, None, 1.0);
    assert_eq!(expected.lines.len(), 2);

    let mut cached = TextEngine::new_isolated();
    let _warm = cached.shape_styled_text(
        text,
        &TextStyle {
            line_clamp: None,
            ..style
        },
        None,
        1.0,
    );
    let actual = cached.shape_styled_text(text, &style, None, 1.0);
    assert_eq!(actual.lines.len(), 2);
    assert!((actual.measured_height - expected.measured_height).abs() <= 0.5);
}

#[test]
fn measure_styled_text_matches_shape_styled_text_without_rasterization_and_handles_width_jitter() {
    let cases: [(&str, TextStyle, Option<f32>); 7] = [
        ("Card #0042", base_style(TextAlign::Left), Some(180.0)),
        (
            "The quick brown fox jumps over the lazy dog",
            base_style(TextAlign::Left),
            Some(140.0),
        ),
        (
            "한글 다중 줄 자동 줄바꿈 성능 테스트입니다",
            base_style(TextAlign::Left),
            Some(150.0),
        ),
        (
            "한글 단어 단위 줄바꿈 테스트",
            TextStyle {
                word_break: WordBreakMode::KeepAll,
                overflow_wrap: OverflowWrapMode::BreakWord,
                ..base_style(TextAlign::Left)
            },
            Some(110.0),
        ),
        (
            "First\nSecond\nThird\nFourth",
            TextStyle {
                line_clamp: Some(2),
                ..base_style(TextAlign::Left)
            },
            None,
        ),
        (
            "VeryLongSingleLineTruncatedText",
            TextStyle {
                white_space: WhiteSpaceMode::NoWrap,
                text_overflow_ellipsis: true,
                ..base_style(TextAlign::Left)
            },
            Some(90.0),
        ),
        (
            "Hello שלום world مرحبا Hebrew and Arabic",
            base_style(TextAlign::Left),
            Some(80.0),
        ),
    ];
    for (sample, style, mw) in cases {
        let mut meas_engine = TextEngine::new_isolated();
        let (actual_w, actual_h) = meas_engine.measure_styled_text(sample, &style, mw);
        let mut shape_engine = TextEngine::new_isolated();
        let shaped = shape_engine.shape_styled_text(sample, &style, mw, 1.0);
        assert!(
            (actual_w - shaped.measured_width.ceil()).abs() <= 1.0,
            "width mismatch for {sample:?}: got {actual_w}, exp {}",
            shaped.measured_width.ceil()
        );
        assert!(
            (actual_h - shaped.measured_height.ceil()).abs() <= 1.0,
            "height mismatch for {sample:?}: got {actual_h}, exp {}",
            shaped.measured_height.ceil()
        );
    }

    let mut engine = TextEngine::new_isolated();
    let style = base_style(TextAlign::Left);
    let labels: Vec<String> = (0..3_000).map(|i| format!("Card #{i:04}")).collect();
    for t in &labels {
        let _ = engine.measure_styled_text(t, &style, Some(220.0));
    }
    engine.reset_perf_counters();
    for step in 0..20 {
        let w = 190.0 + (step as f32) * 0.9;
        for t in &labels {
            let _ = engine.measure_styled_text(t, &style, Some(w));
        }
    }
    let counters = engine.perf_counters();
    assert_eq!(
        counters.shape_calls, 0,
        "width jitter across 3000 labels must incur 0 reshapes, got {:?}",
        counters
    );
    assert!(counters.l1_hits >= 3_000 * 20);
}

#[test]
fn wrapped_narrow_measure_does_not_poison_unwrapped_cache_on_widen() {
    let hero_style = TextStyle {
        font_size: 88.0,
        font_weight: 500,
        line_height: LineHeight::Px(96.0),
        overflow_wrap: OverflowWrapMode::BreakWord,
        ..base_style(TextAlign::Left)
    };
    let mut reference = TextEngine::new_isolated();
    let (unwrapped_w, unwrapped_h) =
        reference.measure_styled_text("Containment", &hero_style, None);
    assert!((unwrapped_h - 96.0).abs() <= 1.0);

    let mut hero_engine = TextEngine::new_isolated();
    let narrow = (unwrapped_w * 0.7).floor().max(40.0);
    let (_, narrow_h) = hero_engine.measure_styled_text("Containment", &hero_style, Some(narrow));
    assert!(
        narrow_h >= 190.0,
        "expected wrapped hero height >= 190px at width {narrow}, got {narrow_h}"
    );
    let (wide_w, wide_h) =
        hero_engine.measure_styled_text("Containment", &hero_style, Some(unwrapped_w + 200.0));
    assert!(
        (wide_h - 96.0).abs() <= 1.0,
        "widened hero height stayed poisoned: {wide_h} vs expected 96.0"
    );
    assert!(
        (wide_w - unwrapped_w).abs() <= 1.0,
        "widened hero width mismatch: {wide_w} vs {unwrapped_w}"
    );

    let phrase = "The quick brown fox jumps over the lazy dog";
    let phrase_style = base_style(TextAlign::Left);
    let mut phrase_ref = TextEngine::new_isolated();
    let (exp_w, exp_h) = phrase_ref.measure_styled_text(phrase, &phrase_style, None);

    let mut phrase_engine = TextEngine::new_isolated();
    let (_, wrapped_h) = phrase_engine.measure_styled_text(phrase, &phrase_style, Some(140.0));
    assert!(wrapped_h > exp_h);
    let (widened_w, widened_h) =
        phrase_engine.measure_styled_text(phrase, &phrase_style, Some(1200.0));
    assert!((widened_w - exp_w).abs() <= 1.0);
    assert!((widened_h - exp_h).abs() <= 1.0);
}
