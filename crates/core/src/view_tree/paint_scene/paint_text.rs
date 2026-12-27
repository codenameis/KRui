//! Text, IME composition, selection highlight, `<textarea>` vertical scroll, and strictly clipped
//! caret primitive emission for `ViewTree`.

mod emit;
use self::emit::{ensure_node_shaped_text_layout, update_node_input_scroll};
use crate::view_tree::clip_shape::{intersect_clip_states, ClipState};
use crate::view_tree::content_box::{single_line_input_align_dx, text_clip_box_rect};
use crate::view_tree::ime_actions::{resolve_editable_line_caret_rect, CaretRectGeom};
use crate::view_tree::paint::{
    emit_scrollbar_thumb, push_flat_box, FlatBoxSpec, ScrollbarThumbSpec,
};
use crate::view_tree::paint_text_decorations::{
    build_text_draw_ctx, emit_shaped_glyph_and_ime_primitives, ShapedNodeTextMeta, TextDrawContext,
    TextDrawCtxInput,
};
use crate::view_tree::style_bridge::clip_shape::transform_rect_aabb;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_scene::PaintScene;
use krui_style::{Affine2, Color, CompiledStyle, PaintStyle};

const UA_CARET_WIDTH_PX: f32 = 2.0;

struct TextCaretTarget {
    node_id: NodeId,
    is_focused: bool,
}

pub(super) struct InputScrollQuery<'a> {
    pub(super) role: SemanticRole,
    pub(super) showing_placeholder: bool,
    pub(super) active_cursor_char: usize,
    pub(super) world_rect: LayoutRect,
    pub(super) style: &'a CompiledStyle,
}

pub(crate) use crate::view_tree::content_box::compute_shaped_width_key;
pub(crate) struct NodeTextEmitSpec<'a> {
    pub(crate) node_id: NodeId,
    pub(crate) style: &'a CompiledStyle,
    pub(crate) effective_paint: &'a PaintStyle,
    pub(crate) role: SemanticRole,
    pub(crate) world_rect: LayoutRect,
    pub(crate) showing_placeholder: bool,
    pub(crate) is_focused: bool,
    pub(crate) text_color: Color,
    pub(crate) outer_clip_state: ClipState,
    pub(crate) effective_transform: Affine2,
    pub(crate) effective_opacity: f32,
}

pub(crate) fn emit_node_text_primitives(
    inner: &mut ViewTreeInner,
    spec: NodeTextEmitSpec<'_>,
    scene: &mut PaintScene,
) {
    let NodeTextEmitSpec {
        node_id,
        style,
        effective_paint,
        role,
        world_rect,
        showing_placeholder,
        is_focused,
        text_color,
        outer_clip_state,
        effective_transform,
        effective_opacity,
    } = spec;
    let effective_border_width = effective_paint.border_width;
    let Some(meta) = ensure_node_shaped_text_layout(
        inner,
        node_id,
        style,
        role,
        world_rect,
        showing_placeholder,
    ) else {
        return;
    };
    let (scroll_x, scroll_y, max_scroll_y) = update_node_input_scroll(
        inner,
        node_id,
        InputScrollQuery {
            role,
            showing_placeholder,
            active_cursor_char: meta.0,
            world_rect,
            style,
        },
    );
    let local_clip = text_clip_box_rect(world_rect, &style.layout, effective_border_width);
    let text_clip = compute_text_clip(
        role.is_text_editable() || style.layout.clips_overflow(),
        local_clip,
        effective_transform,
        outer_clip_state,
    );
    let ctx = build_text_draw_ctx(TextDrawCtxInput {
        world_rect,
        local_clip,
        effective_border_width,
        role,
        showing_placeholder,
        scroll_x,
        scroll_y,
        text_color,
        eff_paint: effective_paint,
        clip: text_clip,
        transform: effective_transform,
        opacity: effective_opacity,
    });
    emit_shaped_and_caret_if_needed(
        inner,
        TextCaretTarget {
            node_id,
            is_focused,
        },
        style,
        meta,
        ctx,
        scene,
    );
    emit_textarea_scrollbar_if_needed(
        scene,
        max_scroll_y,
        outer_clip_state,
        style.layout.scrollbar_width,
        effective_paint.scrollbar_color,
        ctx,
    );
}

fn emit_textarea_scrollbar_if_needed(
    scene: &mut PaintScene,
    max_scroll_y: f32,
    outer_clip: ClipState,
    scrollbar_width: krui_style::ScrollbarWidth,
    scrollbar_color: Option<(Color, Color)>,
    ctx: TextDrawContext,
) {
    if ctx.role == SemanticRole::MultilineTextInput && max_scroll_y > 0.5 {
        emit_scrollbar_thumb(
            scene,
            ScrollbarThumbSpec {
                world_rect: ctx.world_rect,
                scroll_y: ctx.scroll_y,
                max_scroll_y,
                clip: outer_clip,
                effective_transform: ctx.transform,
                effective_opacity: ctx.opacity,
                scrollbar_width,
                scrollbar_color,
            },
        );
    }
}

fn compute_text_clip(
    is_inp_role: bool,
    local_clip: LayoutRect,
    transform: Affine2,
    outer_clip: ClipState,
) -> ClipState {
    if is_inp_role {
        let aabb = transform_rect_aabb(transform, local_clip);
        intersect_clip_states(outer_clip, aabb, [0.0; 4])
    } else {
        outer_clip
    }
}

fn emit_shaped_and_caret_if_needed(
    inner: &mut ViewTreeInner,
    target: TextCaretTarget,
    style: &CompiledStyle,
    meta: ShapedNodeTextMeta,
    ctx: TextDrawContext,
    scene: &mut PaintScene,
) {
    let TextCaretTarget {
        node_id,
        is_focused,
    } = target;
    let dx0 = single_line_input_align_dx(style, ctx.role, ctx.world_rect, 0.0);
    let cursor_x = inner
        .node(node_id)
        .and_then(|n| n.cached_text_layout.as_deref())
        .map_or(dx0, |cached| {
            emit_shaped_glyph_and_ime_primitives(scene, cached, style, meta, ctx)
        });
    if is_focused && inner.interaction.caret_visible() && ctx.is_inp_role() {
        let empty_lh = inner.text_engine.measure_empty_line_height(&style.text);
        let shaped_for_caret = (!ctx.showing_placeholder)
            .then(|| {
                inner
                    .node(node_id)
                    .and_then(|n| n.cached_text_layout.as_deref())
                    .map(|c| c.shaped.as_ref())
            })
            .flatten();
        let crect = resolve_editable_line_caret_rect(
            CaretRectGeom {
                world_rect: ctx.world_rect,
                effective_border_width: ctx.effective_border_width,
                role: ctx.role,
                shaped: shaped_for_caret,
                cursor_char: meta.0,
                cursor_x,
                scroll_y: ctx.scroll_y,
                empty_line_height: empty_lh,
                caret_width: UA_CARET_WIDTH_PX,
            },
            style,
        );
        push_flat_box(
            scene,
            FlatBoxSpec {
                rect: crect,
                clip: ClipState::from_opt(ctx.clip_bounds, ctx.clip_radius, ctx.clip_radii),
                transform: ctx.transform,
                opacity: ctx.opacity,
                color: ctx.caret_color,
                border_radius: 1.0,
            },
        );
    }
}
