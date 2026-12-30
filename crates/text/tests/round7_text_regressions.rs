//! Round 7 regression tests for `krui-text`.

#![forbid(unsafe_code)]

use krui_style::{
    FontContainerFormat, FontFaceMetricsOverride, FontFaceRule, FontFaceSource, FontFamilyStack,
    FontStyleSlope, LineHeight, TextDirection, TextStyle, WordBreakMode,
};
use krui_text::TextEngine;

fn base_style(font_size: f32) -> TextStyle {
    TextStyle {
        font_size,
        line_height: LineHeight::Normal,
        font_family: FontFamilyStack::FluentUI,
        ..TextStyle::default()
    }
}

#[test]
fn rtl_text_respects_max_width_and_line_clamp_in_direct_bidi_path() {
    let mut engine = TextEngine::new_isolated();
    let mut style = base_style(16.0);
    style.direction = TextDirection::Rtl;
    let sample = "مرحبا بالعالم هذا نص طويل لاختبار الاتجاه من اليمين إلى اليسار";

    let unwrapped = engine.shape_styled_text(sample, &style, None, 1.0);
    let wrapped = engine.shape_styled_text(sample, &style, Some(120.0), 1.0);
    assert!(!wrapped.glyphs.is_empty());
    assert!(
        wrapped.lines.len() >= 2,
        "expected wrapped RTL lines, got {}",
        wrapped.lines.len()
    );
    assert!(wrapped.measured_width < unwrapped.measured_width);

    style.line_clamp = Some(1);
    let clamped = engine.shape_styled_text(sample, &style, Some(120.0), 1.0);
    assert_eq!(clamped.lines.len(), 1);
    assert!(clamped.measured_width <= wrapped.measured_width + 1.0);
}

#[test]
fn non_finite_font_face_metrics_overrides_are_ignored_safely() {
    let mut engine = TextEngine::new_isolated();
    let rule = FontFaceRule {
        family: "Round7CustomFallback".to_owned(),
        sources: vec![FontFaceSource::Local("Segoe UI".to_owned())],
        container_format: FontContainerFormat::Sfnt,
        weight_min: 400,
        weight_max: 400,
        style: FontStyleSlope::Normal,
        unicode_ranges: Vec::new(),
        metrics_override: FontFaceMetricsOverride {
            ascent_pct: Some(f32::NAN),
            descent_pct: Some(f32::INFINITY),
            line_gap_pct: Some(f32::NEG_INFINITY),
        },
    };
    let registered = engine.register_font_faces(&[rule]);
    assert!(
        registered,
        "expected Round7CustomFallback registration to succeed"
    );
    let mut style = base_style(16.0);
    style.font_family = FontFamilyStack::intern_custom(&["Round7CustomFallback", "sans-serif"]);
    let shaped = engine.shape_styled_text("Hello Round7", &style, None, 1.0);
    assert!(shaped.measured_width.is_finite() && shaped.measured_width > 0.0);
    assert!(shaped.measured_height.is_finite() && shaped.measured_height > 0.0);
    assert!(
        shaped
            .lines
            .iter()
            .all(|l| l.baseline_y.is_finite() && l.line_height.is_finite())
    );
}

#[test]
fn keep_all_and_monospace_preserve_leading_whitespace_indent() {
    let mut engine = TextEngine::new_isolated();
    let mut keep_style = base_style(16.0);
    keep_style.word_break = WordBreakMode::KeepAll;
    let tight = engine.shape_styled_text("가나다 라마바", &keep_style, Some(160.0), 1.0);
    let indented = engine.shape_styled_text("    가나다 라마바", &keep_style, Some(160.0), 1.0);
    assert!(!tight.glyphs.is_empty() && !indented.glyphs.is_empty());
    let first_tight_x = tight
        .glyphs
        .iter()
        .map(|g| g.x)
        .fold(f32::INFINITY, f32::min);
    let first_indented_x = indented
        .glyphs
        .iter()
        .map(|g| g.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        first_indented_x > first_tight_x,
        "keep-all dropped leading indent: tight={first_tight_x}, indented={first_indented_x}"
    );

    let mut mono = base_style(14.0);
    mono.font_family = FontFamilyStack::CosmicMono;
    let m_tight = engine.shape_styled_text("fn main()", &mono, None, 1.0);
    let m_indented = engine.shape_styled_text("    fn main()", &mono, None, 1.0);
    assert!(m_indented.measured_width > m_tight.measured_width);
}

#[test]
fn multiline_newline_caret_maps_to_end_of_line0_and_start_of_line1() {
    let mut engine = TextEngine::new_isolated();
    let style = base_style(16.0);
    let text = "ab\ncd";
    let shaped = engine.shape_styled_text(text, &style, None, 1.0);
    assert!(shaped.lines.len() >= 2);
    assert!(shaped.char_x_offsets.len() > text.chars().count());
    assert!(shaped.char_line_indices.len() > text.chars().count());
    let nl_idx = 2;
    assert_eq!(shaped.char_line_indices[nl_idx], 0);
    assert!(shaped.char_x_offsets[nl_idx] > 0.0);
    assert_eq!(shaped.char_line_indices[nl_idx + 1], 1);
    assert_eq!(shaped.char_x_offsets[nl_idx + 1], 0.0);
}

#[test]
fn font_relative_line_height_cache_keys_distinguish_sizes_and_reject_non_finite() {
    let mut engine = TextEngine::new_isolated();
    let mut s16 = base_style(16.0);
    s16.line_height = LineHeight::FontRelative {
        em_factor: 1.5,
        px_offset: 4.0,
    };
    let mut s32 = base_style(32.0);
    s32.line_height = s16.line_height;
    let l16 = engine.shape_styled_text("Line", &s16, None, 1.0);
    let l32 = engine.shape_styled_text("Line", &s32, None, 1.0);
    assert!(l32.measured_height > l16.measured_height + 10.0);

    let normal = base_style(16.0);
    let l_normal = engine.shape_styled_text("Line", &normal, None, 1.0);

    let mut bad = base_style(16.0);
    bad.line_height = LineHeight::FontRelative {
        em_factor: f32::NAN,
        px_offset: f32::INFINITY,
    };
    let l_bad = engine.shape_styled_text("Line", &bad, None, 1.0);
    assert!(l_bad.measured_height.is_finite() && l_bad.measured_height > 0.0);
    assert!(
        (l_bad.measured_height - l_normal.measured_height).abs() < 1e-3,
        "non-finite line-height mismatch: bad={} normal={}",
        l_bad.measured_height,
        l_normal.measured_height
    );

    let mut overflow = base_style(16.0);
    overflow.line_height = LineHeight::FontRelative {
        em_factor: f32::MAX,
        px_offset: 0.0,
    };
    let l_overflow = engine.shape_styled_text("Line", &overflow, None, 1.0);
    assert!(l_overflow.measured_height.is_finite() && l_overflow.measured_height > 0.0);
    assert!(
        (l_overflow.measured_height - l_normal.measured_height).abs() < 1e-3,
        "overflow line-height mismatch: overflow={} normal={}",
        l_overflow.measured_height,
        l_normal.measured_height
    );

    let mut cold_huge = TextEngine::new_isolated();
    let mut s_huge = base_style(16.0);
    s_huge.line_height = LineHeight::Factor(1e36);
    let l_huge = cold_huge.shape_styled_text("Line", &s_huge, None, 1.0);
    assert!(l_huge.measured_height.is_finite() && l_huge.measured_height > 0.0);
    assert!(
        (l_huge.measured_height - l_normal.measured_height).abs() < 1e-3,
        "huge factor line-height mismatch on cold engine: huge={} normal={}",
        l_huge.measured_height,
        l_normal.measured_height
    );

    let mut s_huge_ov = base_style(16.0);
    let ov_rule = FontFaceRule {
        family: "Round8HugeOverride".to_owned(),
        sources: vec![FontFaceSource::Local("Segoe UI".to_owned())],
        container_format: FontContainerFormat::Sfnt,
        weight_min: 400,
        weight_max: 400,
        style: FontStyleSlope::Normal,
        unicode_ranges: Vec::new(),
        metrics_override: FontFaceMetricsOverride {
            ascent_pct: Some(1e36),
            descent_pct: Some(1e36),
            line_gap_pct: Some(1e36),
        },
    };
    assert!(
        engine.register_font_faces(&[ov_rule]),
        "expected Round8HugeOverride registration to succeed"
    );
    s_huge_ov.font_family = FontFamilyStack::intern_custom(&["Round8HugeOverride", "sans-serif"]);
    let l_huge_ov = engine.shape_styled_text("Line", &s_huge_ov, None, 1.0);
    assert!(l_huge_ov.measured_height.is_finite() && l_huge_ov.measured_height > 0.0);
    assert!(
        l_huge_ov
            .lines
            .iter()
            .all(|l| l.baseline_y.is_finite() && l.line_height.is_finite())
    );
}

#[test]
fn round10_negative_letter_spacing_parity_and_auto_rtl_ellipsis_single_shape() {
    let mut engine = TextEngine::new_isolated();
    let mut tight = base_style(16.0);
    tight.letter_spacing_px = -10.0;
    let measured = engine.measure_styled_text("MWi", &tight, None);
    let shaped = engine.shape_styled_text("MWi", &tight, None, 1.0);
    assert!(
        (measured.0 - shaped.measured_width.ceil()).abs() < 1e-3,
        "measure={} vs shape.ceil()={} (raw={})",
        measured.0,
        shaped.measured_width.ceil(),
        shaped.measured_width
    );

    let mut auto_rtl = base_style(16.0);
    auto_rtl.direction = TextDirection::Auto;
    auto_rtl.text_overflow_ellipsis = true;
    auto_rtl.white_space = krui_style::WhiteSpaceMode::NoWrap;
    let rtl_sample = "مرحبا بالعالم هذا نص طويل جدا";
    let before = engine.perf_counters().shape_calls;
    let ell = engine.shape_styled_text(rtl_sample, &auto_rtl, Some(80.0), 1.0);
    let delta_shapes = engine.perf_counters().shape_calls - before;
    assert_eq!(delta_shapes, 1, "cold RTL miss must shape only once");
    assert!(ell.has_rtl);
    assert!(
        ell.lines[0].line_width <= 85.0,
        "expected truncated line_width <= 85.0, got {}",
        ell.lines[0].line_width
    );
    let first_g = ell.glyphs.first().expect("RTL ellipsis glyph");
    let last_g = ell.glyphs.last().expect("kept RTL glyph");
    assert_eq!(first_g.char_start, ell.lines[0].end_char as u32);
    assert!(
        first_g.x < last_g.x,
        "expected RTL ellipsis at visual left: first={} last={}",
        first_g.x,
        last_g.x
    );
    let ell_measured = engine.measure_styled_text(rtl_sample, &auto_rtl, Some(80.0));
    assert!(
        (ell_measured.0 - ell.measured_width.ceil()).abs() <= 1.0,
        "measure={} vs shape.measured_width.ceil()={} (line_width={})",
        ell_measured.0,
        ell.measured_width.ceil(),
        ell.lines[0].line_width
    );

    let mut cold_rtl = TextEngine::new_isolated();
    let m_before = cold_rtl.perf_counters().shape_calls;
    let m_dims = cold_rtl.measure_styled_text(rtl_sample, &auto_rtl, Some(80.0));
    assert_eq!(
        cold_rtl.perf_counters().shape_calls - m_before,
        1,
        "cold RTL measure_styled_text must shape only once"
    );
    assert!(m_dims.0 > 0.0 && m_dims.1 > 0.0);
}

#[test]
fn round13_text_wave_b_regressions() {
    let mut engine = TextEngine::new_isolated();

    let mut preline = base_style(16.0);
    preline.white_space = krui_style::WhiteSpaceMode::PreLine;
    preline.line_clamp = Some(1);
    let nl_clamped = engine.shape_styled_text("\nHello", &preline, Some(200.0), 1.0);
    assert_eq!(nl_clamped.lines.len(), 1);
    assert!(nl_clamped.glyphs.iter().all(|g| !g.is_notdef));

    let zwsp = engine.shape_styled_text("\u{200B}", &base_style(16.0), None, 1.0);
    assert!(zwsp.glyphs.iter().all(|g| !g.is_notdef));

    let mut ltr_mix = base_style(16.0);
    ltr_mix.direction = TextDirection::Ltr;
    ltr_mix.text_align = krui_style::TextAlign::Left;
    ltr_mix.white_space = krui_style::WhiteSpaceMode::NoWrap;
    ltr_mix.text_overflow_ellipsis = true;
    let mixed =
        engine.shape_styled_text("Hello مرحبا بالعالم هذا نص طويل", &ltr_mix, Some(80.0), 1.0);
    let first = mixed.glyphs.first().expect("first kept LTR glyph");
    let last = mixed.glyphs.last().expect("trailing ellipsis glyph");
    assert_eq!(first.char_start, 0, "LTR mix must keep leading Hello");
    assert!(
        last.x > first.x,
        "LTR mix must place ellipsis on visual right"
    );

    let mut pre_ell = base_style(16.0);
    pre_ell.white_space = krui_style::WhiteSpaceMode::Pre;
    pre_ell.text_overflow_ellipsis = true;
    let indented = engine.shape_styled_text("    Hello World", &pre_ell, Some(90.0), 1.0);
    let ind_first = indented.glyphs.first().expect("indented H glyph");
    assert!(
        ind_first.x > 4.0,
        "expected preserved leading indent, got x={}",
        ind_first.x
    );
}

#[test]
fn round14_text_wave_b_regressions() {
    let plain = |s: &str| krui_style::StyledTextSpan {
        text: s.to_owned(),
        font_weight: 400,
        italic: false,
        font_family: krui_style::FontFamilyStack::FluentUI,
        color: None,
        variations: krui_style::FontVariationList::EMPTY,
    };
    let mut engine = TextEngine::new_isolated();
    let style = base_style(16.0);
    let span = plain("a\n");
    let (mw, mh) = engine.measure_rich_text(std::slice::from_ref(&span), &style, None);
    let shaped =
        engine.shape_styled_rich_text_shared(std::slice::from_ref(&span), &style, None, 1.0);
    assert!(mw >= 0.0);
    assert!(
        (mh - shaped.measured_height.ceil()).abs() < 1e-3,
        "trailing newline measure {mh} != shaped {}",
        shaped.measured_height
    );

    let mut preline = base_style(16.0);
    preline.white_space = krui_style::WhiteSpaceMode::PreLine;
    preline.line_clamp = Some(1);
    let (nl_w, _) = engine.measure_rich_text(&[plain("\nHello")], &preline, None);
    assert_eq!(nl_w, 0.0);
    let (zw_w, _) = engine.measure_rich_text(&[plain("\u{200B}")], &style, None);
    assert_eq!(zw_w, 0.0);
}

#[test]
fn deferred_char_fallback_bumps_font_face_epoch_on_cold_load() {
    let mut engine = TextEngine::new_isolated();
    let spans = [
        krui_style::StyledTextSpan {
            text: "A".to_owned(),
            font_weight: 400,
            italic: false,
            font_family: FontFamilyStack::FluentUI,
            color: None,
            variations: krui_style::FontVariationList::EMPTY,
        },
        krui_style::StyledTextSpan {
            text: "B".to_owned(),
            font_weight: 400,
            italic: false,
            font_family: FontFamilyStack::intern_custom(&["Arial", "Segoe UI"]),
            color: None,
            variations: krui_style::FontVariationList::EMPTY,
        },
    ];
    drop(engine.shape_styled_rich_text_shared(&spans, &base_style(16.0), None, 1.0));
    let pending = engine.drain_pending_font_loads();
    assert!(
        pending.iter().any(|f| f.eq_ignore_ascii_case("Arial")),
        "expected Arial queued for cold load, got {pending:?}"
    );
    let epoch_before = engine.font_face_epoch();
    let permit = krui_text::ColdPermit::issue_for_cold_lane();
    assert!(engine.load_deferred_family(&permit, "Arial"));
    assert!(
        engine.font_face_epoch() > epoch_before,
        "deferred char fallback load must bump font_face_epoch (remained {epoch_before})"
    );
}
