//! Input scroll clamping, text origin alignment, and shaped-layout cache management.

use super::{InputScrollQuery, compute_shaped_width_key};
use crate::view_tree::content_box::effective_node_text_style;
use crate::view_tree::grapheme::{
    TextareaScrollMetrics, textarea_visible_inner_height, update_input_scroll_x,
    update_textarea_scroll_y,
};
use crate::view_tree::node::compute_node_shaped_key;
use crate::view_tree::paint_text_decorations::ShapedNodeTextMeta;
use crate::view_tree::text_edit::compose_node_display_and_ime_ranges;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::LayoutRect;
use krui_style::{CompiledStyle, TextAlign, TextDirection};

pub(super) fn update_node_input_scroll(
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

pub(super) fn ensure_node_shaped_text_layout(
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
