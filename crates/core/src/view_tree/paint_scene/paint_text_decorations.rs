//! IME composition underlines, target-clause highlights, text selection boxes, and IME
//! cursor-offset scroll resolution for `ViewTree`.

mod draws;
pub(super) use self::draws::emit_shaped_glyph_and_ime_primitives;
pub(crate) use self::draws::{apply_text_selection_drag, single_line_input_align_dx};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::key_routing::clamp_vertical_span;
use crate::view_tree::paint::{push_flat_box, FlatBoxSpec, MIN_TEXT_HIGHLIGHT_HEIGHT_PX};
use crate::view_tree::paint_text::TextDrawContext;
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{
    Affine2, Color, PaintStyle, UA_IME_TARGET_BG_COLOR, UA_PRIMARY_TEXT_COLOR,
    UA_SELECTION_BG_COLOR, UA_SELECTION_BORDER_COLOR,
};

const UA_IME_TARGET_UNDERLINE_PX: f32 = 2.0;
const UA_IME_UNDERLINE_PX: f32 = 1.0;

pub(super) struct TextDrawCtxInput<'a> {
    pub(super) world_rect: LayoutRect,
    pub(super) local_clip: LayoutRect,
    pub(super) effective_border_width: f32,
    pub(super) role: SemanticRole,
    pub(super) showing_placeholder: bool,
    pub(super) scroll_x: f32,
    pub(super) scroll_y: f32,
    pub(super) text_color: Color,
    pub(super) eff_paint: &'a PaintStyle,
    pub(super) clip: ClipState,
    pub(super) transform: Affine2,
    pub(super) opacity: f32,
}

pub(super) fn build_text_draw_ctx(input: TextDrawCtxInput<'_>) -> TextDrawContext {
    let TextDrawCtxInput {
        world_rect,
        local_clip,
        effective_border_width,
        role,
        showing_placeholder,
        scroll_x,
        scroll_y,
        text_color,
        eff_paint,
        clip,
        transform,
        opacity,
    } = input;
    TextDrawContext {
        world_rect,
        local_clip,
        effective_border_width,
        role,
        showing_placeholder,
        scroll_x,
        scroll_y,
        text_color,
        caret_color: eff_paint.resolve_caret_color(text_color),
        selection_bg: eff_paint
            .selection_background
            .unwrap_or(UA_SELECTION_BG_COLOR),
        selection_fg: eff_paint.selection_color,
        custom_selection_bg: eff_paint.selection_background.is_some(),
        clip_bounds: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform,
        opacity,
    }
}

fn resolve_highlight_vertical_span(
    origin_y: f32,
    ry: f32,
    rh: f32,
    ctx: TextDrawContext,
) -> (f32, f32) {
    let min_h = if ctx.is_inp_role() {
        MIN_TEXT_HIGHLIGHT_HEIGHT_PX.min(ctx.local_clip.height.max(1.0))
    } else {
        MIN_TEXT_HIGHLIGHT_HEIGHT_PX
    };
    let h = rh.max(min_h);
    let y = (origin_y + ry + rh * 0.5) - h * 0.5;
    if ctx.is_inp_role() {
        clamp_vertical_span(y, h, ctx.local_clip)
    } else {
        (y, h)
    }
}

pub(super) struct TextSelectionDrawSpec {
    pub(super) origin_x: f32,
    pub(super) origin_y: f32,
    pub(super) active_cursor_char: usize,
    pub(super) clause_range: Option<(usize, usize)>,
    pub(super) sel_anchor: Option<usize>,
    pub(super) ctx: TextDrawContext,
}

pub(super) fn emit_text_selection_and_clause_boxes(
    scene: &mut PaintScene,
    shaped: &krui_text::ShapedTextLayout,
    spec: TextSelectionDrawSpec,
) {
    let TextSelectionDrawSpec {
        origin_x,
        origin_y,
        active_cursor_char,
        clause_range,
        sel_anchor,
        ctx,
    } = spec;
    if let Some((cl_start, cl_end)) = clause_range {
        for (rx, ry, rw, rh) in shaped.selection_rects_for_range(cl_start, cl_end) {
            let (box_y, box_h) = resolve_highlight_vertical_span(origin_y, ry, rh, ctx);
            push_flat_box(
                scene,
                FlatBoxSpec {
                    rect: LayoutRect {
                        x: origin_x + rx,
                        y: box_y,
                        width: rw.max(2.0),
                        height: box_h,
                    },
                    clip: ClipState::from_opt(ctx.clip_bounds, ctx.clip_radius, ctx.clip_radii),
                    transform: ctx.transform,
                    opacity: ctx.opacity,
                    color: UA_IME_TARGET_BG_COLOR,
                    border_radius: 2.0,
                },
            );
        }
    }
    if let Some(anchor) = sel_anchor.filter(|&a| a != active_cursor_char) {
        for (rx, ry, rw, rh) in shaped.selection_rects_for_range(anchor, active_cursor_char) {
            let (box_y, box_h) = resolve_highlight_vertical_span(origin_y, ry, rh, ctx);
            push_selection_highlight_box(
                scene,
                LayoutRect {
                    x: origin_x + rx,
                    y: box_y,
                    width: rw.max(2.0),
                    height: box_h,
                },
                ctx,
            );
        }
    }
}

fn push_selection_highlight_box(scene: &mut PaintScene, rect: LayoutRect, ctx: TextDrawContext) {
    let (border_color, border_width) = if ctx.custom_selection_bg {
        (Color::TRANSPARENT, 0.0)
    } else {
        (UA_SELECTION_BORDER_COLOR, 1.0)
    };
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: ctx.clip_bounds,
        clip_radius: ctx.clip_radius,
        clip_radii: ctx.clip_radii,
        transform: ctx.transform,
        opacity: ctx.opacity,
        background_color: ctx.selection_bg,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color,
        border_width,
        border_radius: 3.0,
        corner_radii: [3.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

pub(super) struct ImeUnderlineSpec {
    pub(super) origin_x: f32,
    pub(super) origin_y: f32,
    pub(super) preedit_range: (usize, usize),
    pub(super) clause_range: Option<(usize, usize)>,
    pub(super) scale_factor: f32,
    pub(super) ctx: TextDrawContext,
}

pub(super) fn emit_ime_underlines(
    scene: &mut PaintScene,
    shaped: &krui_text::ShapedTextLayout,
    spec: ImeUnderlineSpec,
) {
    let ImeUnderlineSpec {
        origin_x,
        origin_y,
        preedit_range: (pre_start, pre_end),
        clause_range,
        scale_factor,
        ctx,
    } = spec;
    let visuals =
        krui_text::compute_ime_visuals(shaped, pre_start..pre_end, clause_range.map(|(a, b)| a..b));
    let inv_scale = 1.0 / scale_factor.max(1.0);
    for seg in visuals.underline_segments {
        let thickness = if seg.is_target_clause {
            UA_IME_TARGET_UNDERLINE_PX
        } else {
            UA_IME_UNDERLINE_PX
        };
        let underline_y = compute_segment_underline_y(
            shaped,
            &seg,
            (pre_start, pre_end),
            UnderlineMetrics {
                origin_y,
                thickness,
                inv_scale,
            },
            ctx,
        );
        push_flat_box(
            scene,
            FlatBoxSpec {
                rect: LayoutRect {
                    x: origin_x + seg.x,
                    y: underline_y,
                    width: seg.width.max(2.0),
                    height: thickness,
                },
                clip: ClipState::from_opt(ctx.clip_bounds, ctx.clip_radius, ctx.clip_radii),
                transform: ctx.transform,
                opacity: ctx.opacity,
                color: UA_PRIMARY_TEXT_COLOR,
                border_radius: 0.0,
            },
        );
    }
}

#[derive(Clone, Copy)]
struct UnderlineMetrics {
    origin_y: f32,
    thickness: f32,
    inv_scale: f32,
}

fn compute_segment_underline_y(
    shaped: &krui_text::ShapedTextLayout,
    seg: &krui_text::ImeUnderlineSegment,
    (pre_start, pre_end): (usize, usize),
    metrics: UnderlineMetrics,
    ctx: TextDrawContext,
) -> f32 {
    let UnderlineMetrics {
        origin_y,
        thickness,
        inv_scale,
    } = metrics;
    let line_opt = shaped.lines.get(seg.line_index);
    let mut ideal = if let Some(ln) = line_opt {
        origin_y + ln.baseline_y + ln.descent
    } else {
        origin_y + seg.y + seg.height_hint - thickness
    };
    if let Some(ln) = line_opt {
        let (ls, le) = (
            pre_start.max(ln.start_char) as u32,
            pre_end.min(ln.end_char) as u32,
        );
        for g in shaped.glyphs.iter() {
            if g.char_end > ls && g.char_start < le {
                let ink_bot = origin_y + g.y + (g.height as f32) * inv_scale;
                ideal = ideal.max(ink_bot + 1.0);
            }
        }
        if let Some(next_ln) = shaped.lines.get(seg.line_index + 1) {
            ideal = ideal.min(origin_y + next_ln.line_top - thickness);
        }
    }
    if ctx.is_inp_role() && ctx.local_clip.height > 0.0 {
        let max_y = (ctx.local_clip.y + ctx.local_clip.height - thickness).max(ctx.local_clip.y);
        ideal.clamp(ctx.local_clip.y, max_y)
    } else {
        ideal
    }
}
