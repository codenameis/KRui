//! Intrinsic text and media leaf measurement helpers for Taffy 0.15 callbacks.

use std::sync::Arc;
use taffy::prelude::{AvailableSpace, Size};

/// Text and media measurement context attached to leaf nodes in [`crate::layout::LayoutEngine`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextContext {
    /// Measured plain text string (shared via `Arc<str>` to deduplicate repeated DOM labels).
    pub text: Arc<str>,
    /// Typography configuration used for shaping and wrapping.
    pub text_style: krui_style::TextStyle,
    /// Reserves at least one full line height when `text` is empty.
    pub min_line_height: bool,
    /// Restricts measurement to a single unwrapped line.
    pub single_line: bool,
    /// Optional intrinsic media dimensions (`<img>`, `<svg>`, `ExternalTexture`) for aspect-preserving `Auto` layout.
    pub intrinsic_size: Option<(f32, f32)>,
    /// Optional multi-span rich paragraph runs for unified single-paragraph wrapping and sizing.
    pub rich_spans: Option<Arc<[krui_style::StyledTextSpan]>>,
}

/// Minimum font size (logical px) used when calculating intrinsic line height for empty inputs/buttons.
pub const MIN_MEASURED_FONT_SIZE_PX: f32 = 8.0;
/// Wrap width used to measure min-content text (widest unbreakable run).
const MIN_CONTENT_PROBE_WIDTH_PX: f32 = 1.0;

#[inline]
fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

#[inline]
fn sanitize_opt(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite()).map(|x| x.max(0.0))
}

pub(crate) fn measure_taffy_leaf(
    known_dimensions: Size<Option<f32>>,
    available_space: Size<AvailableSpace>,
    node_context: Option<&TextContext>,
    measure: &mut impl FnMut(&TextContext, Option<f32>) -> (f32, f32),
) -> Size<f32> {
    let known_dimensions = Size {
        width: sanitize_opt(known_dimensions.width),
        height: sanitize_opt(known_dimensions.height),
    };
    if let Size {
        width: Some(width),
        height: Some(height),
    } = known_dimensions
    {
        return Size { width, height };
    }
    let Some(ctx) = node_context else {
        return Size::ZERO;
    };
    if let Some((iw, ih)) = ctx.intrinsic_size {
        return measure_intrinsic_size(known_dimensions, iw, ih);
    }
    let has_rich = ctx.rich_spans.as_ref().is_some_and(|s| !s.is_empty());
    if ctx.text.is_empty() && !has_rich {
        let min_h = if ctx.min_line_height {
            let (_, strut_h) = measure(ctx, None);
            let strut_h = sanitize_nonneg(strut_h);
            if strut_h > 0.0 {
                strut_h
            } else {
                let raw_fs = if ctx.text_style.font_size.is_finite() {
                    ctx.text_style.font_size
                } else {
                    MIN_MEASURED_FONT_SIZE_PX
                };
                let fs = raw_fs.max(MIN_MEASURED_FONT_SIZE_PX);
                sanitize_nonneg(ctx.text_style.line_height.resolve_px(fs, fs * 1.2).ceil())
            }
        } else {
            0.0
        };
        return Size {
            width: known_dimensions.width.unwrap_or(0.0),
            height: known_dimensions.height.unwrap_or(min_h),
        };
    }
    let finite_avail_w = match available_space.width {
        AvailableSpace::Definite(w) if w.is_finite() => Some(w.max(1.0)),
        _ => None,
    };
    let max_width = if ctx.single_line {
        None
    } else {
        known_dimensions.width.or(match available_space.width {
            AvailableSpace::Definite(_) => finite_avail_w,
            AvailableSpace::MinContent => Some(MIN_CONTENT_PROBE_WIDTH_PX),
            AvailableSpace::MaxContent => None,
        })
    };
    let (raw_w, raw_h) = measure(ctx, max_width);
    let measured_w = sanitize_nonneg(raw_w);
    let measured_h = sanitize_nonneg(raw_h);
    let intrinsic_w = match (ctx.single_line, finite_avail_w) {
        (true, Some(w)) => measured_w.min(w),
        _ => measured_w,
    };
    Size {
        width: known_dimensions.width.unwrap_or(intrinsic_w),
        height: known_dimensions.height.unwrap_or(measured_h),
    }
}

fn measure_intrinsic_size(known_dimensions: Size<Option<f32>>, iw: f32, ih: f32) -> Size<f32> {
    let iw = if iw.is_finite() { iw.max(0.0) } else { 0.0 };
    let ih = if ih.is_finite() { ih.max(0.0) } else { 0.0 };
    let sanitize_out = |w: f32, h: f32| Size {
        width: if w.is_finite() { w.max(0.0) } else { 0.0 },
        height: if h.is_finite() { h.max(0.0) } else { 0.0 },
    };
    match (known_dimensions.width, known_dimensions.height) {
        (Some(w), Some(h)) => sanitize_out(w, h),
        (Some(w), None) if iw > 0.0 => sanitize_out(w, w * (ih / iw)),
        (None, Some(h)) if ih > 0.0 => sanitize_out(h * (iw / ih), h),
        _ => sanitize_out(
            known_dimensions.width.unwrap_or(iw),
            known_dimensions.height.unwrap_or(ih),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::TextStyle;

    #[test]
    fn measure_taffy_leaf_sanitizes_non_finite_inputs_and_outputs() {
        let empty_ctx = TextContext {
            text: "".into(),
            rich_spans: None,
            text_style: TextStyle {
                font_size: f32::NAN,
                ..TextStyle::default()
            },
            single_line: false,
            min_line_height: true,
            intrinsic_size: None,
        };
        let out_empty = measure_taffy_leaf(
            Size {
                width: Some(f32::NAN),
                height: None,
            },
            Size {
                width: AvailableSpace::Definite(f32::INFINITY),
                height: AvailableSpace::MaxContent,
            },
            Some(&empty_ctx),
            &mut |_, _| (f32::NAN, f32::INFINITY),
        );
        assert!(out_empty.width.is_finite() && out_empty.width >= 0.0);
        assert!(out_empty.height.is_finite() && out_empty.height >= 0.0);

        let text_ctx = TextContext {
            text: "hi".into(),
            ..empty_ctx
        };
        let mut seen_max_w = None;
        let out_text = measure_taffy_leaf(
            Size::NONE,
            Size {
                width: AvailableSpace::Definite(f32::NAN),
                height: AvailableSpace::MaxContent,
            },
            Some(&text_ctx),
            &mut |_, max_w| {
                seen_max_w = max_w;
                (-5.0, f32::NAN)
            },
        );
        assert_eq!(seen_max_w, None);
        assert_eq!(out_text.width, 0.0);
        assert_eq!(out_text.height, 0.0);
    }
}
