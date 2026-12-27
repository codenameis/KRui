//! Wave 2B regression tests for `krui-text`: `nowrap` / `pre` alignment inside `max_width`.

#![forbid(unsafe_code)]

use krui_style::{TextAlign, TextDirection, TextStyle, WhiteSpaceMode};
use krui_text::TextEngine;

fn first_glyph_x(
    engine: &mut TextEngine,
    white_space: WhiteSpaceMode,
    align: TextAlign,
    direction: TextDirection,
) -> f32 {
    let style = TextStyle {
        font_size: 16.0,
        white_space,
        text_align: align,
        direction,
        ..TextStyle::default()
    };
    let shaped = engine.shape_styled_text("Hello", &style, Some(240.0), 1.0);
    assert!(!shaped.glyphs.is_empty());
    shaped
        .glyphs
        .iter()
        .map(|g| g.x)
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn nowrap_and_pre_respect_center_right_and_rtl_alignment() {
    let mut engine = TextEngine::new_isolated();
    for ws in [WhiteSpaceMode::NoWrap, WhiteSpaceMode::Pre] {
        let left_x = first_glyph_x(&mut engine, ws, TextAlign::Left, TextDirection::Ltr);
        let center_x = first_glyph_x(&mut engine, ws, TextAlign::Center, TextDirection::Ltr);
        let right_x = first_glyph_x(&mut engine, ws, TextAlign::Right, TextDirection::Ltr);
        let rtl_x = first_glyph_x(&mut engine, ws, TextAlign::Left, TextDirection::Rtl);
        assert!(
            center_x > left_x + 20.0,
            "{ws:?}: center_x={center_x} should exceed left_x={left_x}"
        );
        assert!(
            right_x > center_x + 20.0,
            "{ws:?}: right_x={right_x} should exceed center_x={center_x}"
        );
        assert!(
            rtl_x > left_x + 20.0,
            "{ws:?}: rtl_x={rtl_x} should exceed left_x={left_x}"
        );
    }
}

#[test]
fn overflowing_nowrap_and_pre_align_within_clamp_width() {
    let mut engine = TextEngine::new_isolated();
    let sample = "Overflowing nowrap alignment verification string";
    for ws in [WhiteSpaceMode::NoWrap, WhiteSpaceMode::Pre] {
        let mut measure = |align: TextAlign, direction: TextDirection| -> f32 {
            let style = TextStyle {
                font_size: 16.0,
                white_space: ws,
                text_align: align,
                direction,
                ..TextStyle::default()
            };
            let shaped = engine.shape_styled_text(sample, &style, Some(60.0), 1.0);
            assert!(shaped.measured_width > 120.0);
            shaped
                .glyphs
                .iter()
                .map(|g| g.x)
                .fold(f32::INFINITY, f32::min)
        };
        let left_x = measure(TextAlign::Left, TextDirection::Ltr);
        let center_x = measure(TextAlign::Center, TextDirection::Ltr);
        let right_x = measure(TextAlign::Right, TextDirection::Ltr);
        let rtl_x = measure(TextAlign::Left, TextDirection::Rtl);
        assert!(
            right_x < center_x && center_x < left_x,
            "{ws:?}: expected right_x ({right_x}) < center_x ({center_x}) < left_x ({left_x})"
        );
        assert!(
            rtl_x < left_x,
            "{ws:?}: expected overflowing rtl_x ({rtl_x}) < left_x ({left_x})"
        );
    }
}
