//! Input scroll clamping, text origin alignment, and shaped-layout cache management.

use super::{compute_shaped_width_key, InputScrollQuery, ShapedNodeTextMeta};
use crate::view_tree::content_box::{content_box_rect, effective_node_text_style};
use crate::view_tree::grapheme::{
    textarea_visible_inner_height, update_input_scroll_x, update_textarea_scroll_y,
    TextareaScrollMetrics,
};
use crate::view_tree::node::compute_node_shaped_key;
use crate::view_tree::text_edit::compose_node_display_and_ime_ranges;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{
    AlignItems, CompiledStyle, DisplayMode, JustifyContent, TextAlign, TextAlignOrigin,
    TextDirection,
};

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
        if let Some(ed) = inner.dom.text_edit_mut(node_id) {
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
            let ln = s.line_for_char(active_cursor_char);
            (
                s.cursor_x_for_char(active_cursor_char),
                s.measured_width,
                ln.line_top,
                ln.line_height.max(1.0),
                s.measured_height,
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

pub(crate) fn compute_text_origin_x_offset(
    style: &CompiledStyle,
    role: SemanticRole,
    rect_width: f32,
    measured_width: f32,
) -> f32 {
    let cb = content_box_rect(
        LayoutRect {
            x: 0.0,
            y: 0.0,
            width: rect_width,
            height: 0.0,
        },
        &style.layout,
    );
    let is_single_line = matches!(
        role,
        SemanticRole::Button
            | SemanticRole::ComboBox
            | SemanticRole::TextInput
            | SemanticRole::PasswordInput
    );
    let shaped_had_max_w = rect_width > 0.0 && !is_single_line;
    let is_flex = style.layout.display == DisplayMode::Flex;
    let align_offset = if shaped_had_max_w
        && (style.text.text_align != TextAlign::Left || style.text.direction == TextDirection::Rtl)
    {
        0.0
    } else {
        match style.text.text_align {
            TextAlign::Center => ((cb.width - measured_width) * 0.5).max(0.0),
            TextAlign::Right => (cb.width - measured_width).max(0.0),
            TextAlign::Left if style.text.direction == TextDirection::Rtl => {
                (cb.width - measured_width).max(0.0)
            }
            TextAlign::Left
                if style.text.text_align_origin == TextAlignOrigin::Default
                    && is_flex
                    && !role.is_text_editable() =>
            {
                match style.layout.justify_content {
                    JustifyContent::Center => ((cb.width - measured_width) * 0.5).max(0.0),
                    JustifyContent::FlexEnd => (cb.width - measured_width).max(0.0),
                    _ => 0.0,
                }
            }
            TextAlign::Left => 0.0,
        }
    };
    cb.x + align_offset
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
    let zero_w_key =
        compute_node_shaped_key(&eff_text, current_scale_pct, 0) ^ rich_hash.rotate_left(17);
    let shaped_key = compute_node_shaped_key(&eff_text, current_scale_pct, width_key)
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
        let shaped = match rich_owned.as_deref() {
            Some(spans) => inner
                .text_engine
                .shape_styled_rich_text_shared(spans, &eff_text, max_w, scale),
            None => {
                let disp = display_opt.as_deref().unwrap_or("");
                inner
                    .text_engine
                    .shape_styled_text_shared(disp, &eff_text, max_w, scale)
            }
        };
        let fits_single = ltr_unclipped
            && shaped.lines.len() <= 1
            && !shaped.has_rtl
            && max_w.is_none_or(|mw| shaped.measured_width + 0.5 <= mw);
        let stored_key = if fits_single { zero_w_key } else { shaped_key };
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
            c.lines.len() <= 1 && !c.has_rtl && max_w.is_none_or(|mw| c.measured_width + 0.5 <= mw)
        });
    let reshape = n.text_dirty()
        || n.cached_text_layout.is_none()
        || (!reuse_single && n.last_shaped_key != shaped_key);
    let has_preedit = ed.is_some_and(|e| !e.ime_state.preedit.is_empty());
    if !reshape && !showing_placeholder && !has_preedit && n.role != SemanticRole::ComboBox {
        let active_caret = ed.map_or(0, |e| {
            crate::view_tree::node::snap_char_to_grapheme_boundary(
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
