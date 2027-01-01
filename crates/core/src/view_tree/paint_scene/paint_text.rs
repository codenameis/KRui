//! Text, IME composition, selection highlight, `<textarea>` vertical scroll, and strictly clipped
//! caret primitive emission for `ViewTree`.

use crate::view_tree::clip_shape::{ClipState, intersect_clip_states};
use crate::view_tree::content_box::effective_node_text_style;
use crate::view_tree::content_box::{single_line_input_align_dx, text_clip_box_rect};
use crate::view_tree::grapheme::{
    TextareaScrollMetrics, textarea_visible_inner_height, update_input_scroll_x,
    update_textarea_scroll_y,
};
use crate::view_tree::ime_actions::{CaretRectGeom, resolve_editable_line_caret_rect};
use crate::view_tree::node::compute_node_shaped_key;
use crate::view_tree::paint::{
    FlatBoxSpec, ScrollbarThumbSpec, emit_scrollbar_thumb, push_flat_box,
};
use crate::view_tree::paint_text_decorations::{
    ShapedNodeTextMeta, TextDrawContext, TextDrawCtxInput, build_text_draw_ctx,
    emit_shaped_glyph_and_ime_primitives,
};
use crate::view_tree::style_bridge::clip_shape::transform_rect_aabb;
use crate::view_tree::text_edit::compose_node_display_and_ime_ranges;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_scene::PaintScene;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, CompiledStyle, PaintStyle};
use krui_style::{TextAlign, TextDirection};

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

fn update_node_input_scroll(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    query: InputScrollQuery<'_>,
) -> (f32, f32, f32) {
    let InputScrollQuery {
        role,
        showing_placeholder,
        active_cursor_char,
        world_rect,
        style,
    } = query;
    if !role.is_text_editable() {
        return (0.0, 0.0, 0.0);
    }
    if showing_placeholder {
        if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&node_id) {
            ed.scroll_x = 0.0;
            ed.scroll_y = 0.0;
            ed.needs_caret_scroll = false;
        }
        return (0.0, 0.0, 0.0);
    }
    let fallback_lh = inner.text_engine.measure_empty_line_height(&style.text);
    let (raw_x, measured_w, line_top, line_h, measured_h) = inner
        .node(node_id)
        .and_then(|n| n.cached_text_layout.as_ref())
        .map(|s| {
            let ln = s.shaped.line_for_char(active_cursor_char);
            (
                s.shaped.cursor_x_for_char(active_cursor_char),
                s.shaped.measured_width,
                ln.line_top,
                ln.line_height.max(1.0),
                s.shaped.measured_height,
            )
        })
        .unwrap_or((0.0, 0.0, 0.0, fallback_lh.max(1.0), 0.0));
    let ed = inner.ensure_text_edit(node_id);
    if role.is_single_line_input() {
        ed.scroll_x = update_input_scroll_x(ed.scroll_x, raw_x, measured_w, world_rect, style);
        ed.scroll_y = 0.0;
        ed.needs_caret_scroll = false;
        (ed.scroll_x, 0.0, 0.0)
    } else {
        ed.scroll_x = 0.0;
        ed.scroll_y = update_textarea_scroll_y(
            ed.scroll_y,
            ed.needs_caret_scroll,
            TextareaScrollMetrics {
                line_top,
                line_height: line_h,
                measured_height: measured_h,
            },
            world_rect,
            style,
        );
        ed.needs_caret_scroll = false;
        let inner_h = textarea_visible_inner_height(world_rect, style);
        let max_scroll_y = (measured_h.max(line_top + line_h) - inner_h).max(0.0);
        (0.0, ed.scroll_y, max_scroll_y)
    }
}

fn ensure_node_shaped_text_layout(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    style: &CompiledStyle,
    role: SemanticRole,
    world_rect: LayoutRect,
    showing_placeholder: bool,
) -> Option<ShapedNodeTextMeta> {
    let current_scale_pct = (inner.style.scale_factor().clamp(1.0, 4.0) * 100.0).round() as u32;
    let (max_w, width_key) = compute_shaped_width_key(role, style, world_rect.width);
    let (has_rich, rich_hash) = if showing_placeholder {
        (false, 0_u64)
    } else if let Some(spans) = inner
        .dom
        .sparse()
        .rich_spans
        .get(&node_id)
        .filter(|s| !s.is_empty())
    {
        (true, crate::view_tree::layout_modes::hash_rich_spans(spans))
    } else {
        (false, 0_u64)
    };
    let eff_text = effective_node_text_style(role, style.text);
    let font_epoch = inner.text_engine.font_face_epoch();
    let zero_w_key = compute_node_shaped_key(&eff_text, current_scale_pct, 0, font_epoch)
        ^ rich_hash.rotate_left(17);
    let shaped_key = compute_node_shaped_key(&eff_text, current_scale_pct, width_key, font_epoch)
        ^ rich_hash.rotate_left(17);
    let ltr_unclipped = eff_text.text_align == TextAlign::Left
        && eff_text.direction != TextDirection::Rtl
        && !eff_text.text_overflow_ellipsis
        && eff_text.line_clamp.is_none();
    let (display_opt, disp_empty, meta, need_reshape) = extract_node_display_and_meta(
        inner,
        node_id,
        DisplayMetaQuery {
            showing_placeholder,
            shaped_key,
            zero_w_key,
            max_w,
            ltr_unclipped,
        },
    )?;
    if need_reshape && (has_rich || !disp_empty) {
        let rich_owned = has_rich
            .then(|| inner.dom.sparse().rich_spans.get(&node_id).cloned())
            .flatten();
        let scale = inner.style.scale_factor();
        let (shaped, shaped_epoch) = match rich_owned.as_deref() {
            Some(spans) => inner
                .text_engine
                .shape_styled_rich_text_shared_with_epoch(spans, &eff_text, max_w, scale),
            None => {
                let disp = display_opt.as_deref().unwrap_or("");
                inner
                    .text_engine
                    .shape_styled_text_shared_with_epoch(disp, &eff_text, max_w, scale)
            }
        };
        let fits_single = ltr_unclipped
            && shaped.lines.len() <= 1
            && !shaped.has_rtl
            && max_w.is_none_or(|mw| shaped.measured_width + 0.5 <= mw);
        let stored_key = if shaped_epoch != font_epoch {
            let stored_w_key = if fits_single { 0 } else { width_key };
            compute_node_shaped_key(&eff_text, current_scale_pct, stored_w_key, shaped_epoch)
                ^ rich_hash.rotate_left(17)
        } else if fits_single {
            zero_w_key
        } else {
            shaped_key
        };
        inner
            .dom
            .set_cached_text_layout(node_id, shaped, stored_key);
    } else if disp_empty && !has_rich {
        inner
            .dom
            .clear_cached_text_layout(node_id, Some(shaped_key), false);
    } else if let Some(n) = inner.dom.node_mut(node_id) {
        n.set_text_cache_recent(true);
    }
    Some(meta)
}

struct DisplayMetaQuery {
    showing_placeholder: bool,
    shaped_key: u64,
    zero_w_key: u64,
    max_w: Option<f32>,
    ltr_unclipped: bool,
}

fn extract_node_display_and_meta(
    inner: &ViewTreeInner,
    node_id: NodeId,
    query: DisplayMetaQuery,
) -> Option<(Option<String>, bool, ShapedNodeTextMeta, bool)> {
    let DisplayMetaQuery {
        showing_placeholder,
        shaped_key,
        zero_w_key,
        max_w,
        ltr_unclipped,
    } = query;
    let n = inner.node(node_id)?;
    let ed = inner.text_edit(node_id);
    let reuse_single = ltr_unclipped
        && !n.text_dirty()
        && n.last_shaped_key == zero_w_key
        && n.cached_text_layout.as_deref().is_some_and(|c| {
            c.shaped.lines.len() <= 1
                && !c.shaped.has_rtl
                && max_w.is_none_or(|mw| c.shaped.measured_width + 0.5 <= mw)
        });
    let reshape = n.text_dirty()
        || n.cached_text_layout.is_none()
        || (!reuse_single && n.last_shaped_key != shaped_key);
    let has_preedit = ed.is_some_and(|e| !e.ime_state.preedit.is_empty());
    if !reshape && !showing_placeholder && !has_preedit && n.role != SemanticRole::ComboBox {
        let active_caret = ed.map_or(0, |e| {
            crate::view_tree::dom::dom_store::components::snap_char_to_grapheme_boundary(
                &n.text,
                e.cursor_char_idx.min(n.text.chars().count()),
            )
        });
        let meta = (
            active_caret,
            None,
            None,
            n.is_secret(),
            ed.and_then(|e| e.selection_anchor_char_idx),
        );
        return Some((None, n.text.is_empty(), meta, false));
    }
    let composed = compose_node_display_and_ime_ranges(inner, node_id);
    let disp = if showing_placeholder {
        ed.map(|e| e.placeholder.clone()).unwrap_or_default()
    } else {
        composed.display_string
    };
    let disp_empty = disp.is_empty();
    let meta = (
        composed.active_caret_char,
        composed.preedit_range,
        composed.clause_range,
        n.is_secret() && !showing_placeholder,
        ed.and_then(|e| e.selection_anchor_char_idx),
    );
    Some((Some(disp), disp_empty, meta, reshape))
}
