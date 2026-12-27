//! Text selection drag resolution and shaped glyph/IME primitive emission.

use super::{
    emit_ime_underlines, emit_text_selection_and_clause_boxes, ImeUnderlineSpec,
    TextSelectionDrawSpec,
};
use crate::view_tree::content_box::{
    compute_text_origin_x_offset, content_box_rect, single_line_input_align_dx,
};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::{Affine2, AlignItems, Color, CompiledStyle, DisplayMode};

pub(in crate::view_tree::paint_scene) type ShapedNodeTextMeta = (
    usize,
    Option<(usize, usize)>,
    Option<(usize, usize)>,
    bool,
    Option<usize>,
);

#[derive(Clone, Copy)]
pub(in crate::view_tree::paint_scene) struct TextDrawContext {
    pub(in crate::view_tree::paint_scene) world_rect: LayoutRect,
    pub(in crate::view_tree::paint_scene) local_clip: LayoutRect,
    pub(in crate::view_tree::paint_scene) effective_border_width: f32,
    pub(in crate::view_tree::paint_scene) role: SemanticRole,
    pub(in crate::view_tree::paint_scene) showing_placeholder: bool,
    pub(in crate::view_tree::paint_scene) scroll_x: f32,
    pub(in crate::view_tree::paint_scene) scroll_y: f32,
    pub(in crate::view_tree::paint_scene) text_color: Color,
    pub(in crate::view_tree::paint_scene) caret_color: Color,
    pub(in crate::view_tree::paint_scene) selection_bg: Color,
    pub(in crate::view_tree::paint_scene) selection_fg: Option<Color>,
    pub(in crate::view_tree::paint_scene) custom_selection_bg: bool,
    pub(in crate::view_tree::paint_scene) clip_bounds: Option<LayoutRect>,
    pub(in crate::view_tree::paint_scene) clip_radius: f32,
    pub(in crate::view_tree::paint_scene) clip_radii: [f32; 4],
    pub(in crate::view_tree::paint_scene) transform: Affine2,
    pub(in crate::view_tree::paint_scene) opacity: f32,
}

impl TextDrawContext {
    pub(in crate::view_tree::paint_scene) fn is_inp_role(self) -> bool {
        self.role.is_text_editable()
    }
}

pub(in crate::view_tree::paint_scene) fn compute_text_origins(
    style: &CompiledStyle,
    role: SemanticRole,
    world_rect: LayoutRect,
    shaped: &krui_text::ShapedTextLayout,
) -> (f32, f32) {
    let cb = content_box_rect(world_rect, &style.layout);
    let origin_x = world_rect.x
        + compute_text_origin_x_offset(style, role, world_rect.width, shaped.measured_width);
    let is_single_line = matches!(
        role,
        SemanticRole::Button
            | SemanticRole::ComboBox
            | SemanticRole::TextInput
            | SemanticRole::PasswordInput
    );
    let is_flex_centered =
        style.layout.display == DisplayMode::Flex && style.layout.align_items == AlignItems::Center;
    let origin_y = if is_single_line || (!role.is_text_editable() && is_flex_centered) {
        cb.y + (cb.height - shaped.measured_height) * 0.5
    } else {
        cb.y
    };
    (origin_x, origin_y)
}

fn resolve_shaped_text_layout_positions(
    shaped: &krui_text::ShapedTextLayout,
    style: &CompiledStyle,
    active_cursor_char: usize,
    ctx: TextDrawContext,
) -> (f32, f32, f32) {
    let (base_origin_x, base_origin_y) =
        compute_text_origins(style, ctx.role, ctx.world_rect, shaped);
    let (origin_x, origin_y) = (base_origin_x - ctx.scroll_x, base_origin_y - ctx.scroll_y);
    let measured_w = if ctx.showing_placeholder {
        0.0
    } else {
        shaped.measured_width
    };
    let align_dx = single_line_input_align_dx(style, ctx.role, ctx.world_rect, measured_w);
    let cursor_x = if ctx.showing_placeholder {
        align_dx
    } else {
        (shaped.cursor_x_for_char(active_cursor_char) + align_dx - ctx.scroll_x).max(0.0)
    };
    (origin_x, origin_y, cursor_x)
}

pub(in crate::view_tree::paint_scene) fn emit_shaped_glyph_and_ime_primitives(
    scene: &mut PaintScene,
    cached: &crate::view_tree::node::CachedNodeTextLayout,
    style: &CompiledStyle,
    meta: ShapedNodeTextMeta,
    ctx: TextDrawContext,
) -> f32 {
    let shaped = cached.shaped.as_ref();
    let (active_cursor_char, preedit_range, clause_range, is_secret, sel_anchor) = meta;
    let (origin_x, origin_y, cursor_x) =
        resolve_shaped_text_layout_positions(shaped, style, active_cursor_char, ctx);
    emit_text_selection_and_clause_boxes(
        scene,
        shaped,
        TextSelectionDrawSpec {
            origin_x,
            origin_y,
            active_cursor_char,
            clause_range: if is_secret { None } else { clause_range },
            sel_anchor,
            ctx,
        },
    );
    let glyphs = recolor_selected_glyphs_if_needed(
        &cached.scene_glyphs,
        sel_anchor,
        active_cursor_char,
        ctx.selection_fg,
    );
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x,
        origin_y,
        clip: ctx.clip_bounds,
        clip_radius: ctx.clip_radius,
        clip_radii: ctx.clip_radii,
        transform: ctx.transform,
        opacity: ctx.opacity,
        color: ctx.text_color,
        glyphs,
        glyph_source: cached.glyph_source.clone(),
    });
    if !is_secret {
        if let Some(preedit_range) = preedit_range {
            emit_ime_underlines(
                scene,
                shaped,
                ImeUnderlineSpec {
                    origin_x,
                    origin_y,
                    preedit_range,
                    clause_range,
                    scale_factor: scene.scale_factor,
                    ctx,
                },
            );
        }
    }
    cursor_x
}

fn recolor_selected_glyphs_if_needed(
    glyphs: &std::sync::Arc<[krui_scene::PositionedGlyph]>,
    sel_anchor: Option<usize>,
    active_cursor_char: usize,
    selection_fg: Option<Color>,
) -> std::sync::Arc<[krui_scene::PositionedGlyph]> {
    let Some(fg) = selection_fg else {
        return glyphs.clone();
    };
    let Some(anchor) = sel_anchor.filter(|&a| a != active_cursor_char) else {
        return glyphs.clone();
    };
    let (s, e) = (
        anchor.min(active_cursor_char) as u32,
        anchor.max(active_cursor_char) as u32,
    );
    let mut out = glyphs.to_vec();
    for g in &mut out {
        if g.char_end > s && g.char_start < e {
            g.glyph_color = Some(fg);
        }
    }
    std::sync::Arc::from(out)
}
