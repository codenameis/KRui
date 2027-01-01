#![forbid(unsafe_code)]

use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::LayoutRect;
use krui_style::{
    CompiledStyle, Dimension, DisplayMode, JustifyContent, LayoutStyle, LineHeight, PositionMode,
    TextAlign, TextAlignOrigin, TextDirection, TextStyle, WhiteSpaceMode,
};
use std::rc::Rc;

pub(crate) const CARET_RIGHT_RESERVE_PX: f32 = 2.0;

pub(crate) fn effective_node_text_style(role: SemanticRole, mut t: TextStyle) -> TextStyle {
    if role.is_single_line_input() {
        t.white_space = WhiteSpaceMode::Pre;
    } else if role == SemanticRole::MultilineTextInput {
        t.white_space = WhiteSpaceMode::PreWrap;
    }
    t
}

pub(crate) fn content_box_rect(world_rect: LayoutRect, layout: &LayoutStyle) -> LayoutRect {
    let b = layout.effective_border_edges();
    let (bl, br, bt, bb) = (
        b.left.max(0.0),
        b.right.max(0.0),
        b.top.max(0.0),
        b.bottom.max(0.0),
    );
    let pad = layout.resolve_padding_px(world_rect.width);
    let x = world_rect.x + bl + pad.left;
    let y = world_rect.y + bt + pad.top;
    let width = (world_rect.width - bl - br - pad.left - pad.right).max(0.0);
    let height = (world_rect.height - bt - bb - pad.top - pad.bottom).max(0.0);
    LayoutRect {
        x,
        y,
        width,
        height,
    }
}

pub(crate) fn text_clip_box_rect(
    world_rect: LayoutRect,
    layout: &LayoutStyle,
    effective_paint_bw: f32,
) -> LayoutRect {
    let b = layout.effective_border_edges();
    let ebw = effective_paint_bw.max(0.0);
    let (bl, br, bt, bb) = (
        b.left.max(ebw).max(0.0),
        b.right.max(ebw).max(0.0),
        b.top.max(ebw).max(0.0),
        b.bottom.max(ebw).max(0.0),
    );
    LayoutRect {
        x: world_rect.x + bl,
        y: world_rect.y + bt,
        width: (world_rect.width - bl - br).max(0.0),
        height: (world_rect.height - bt - bb).max(0.0),
    }
}

pub(crate) fn sync_node_text_context(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    sync_node_text_context_inner(inner, node_id, false)
}

pub(crate) fn sync_node_text_context_for_ime_preedit(inner: &mut ViewTreeInner, node_id: NodeId) {
    let _ = sync_node_text_context_inner(inner, node_id, true);
}

pub(crate) fn finish_bound_text_dirty(inner: &mut ViewTreeInner, node_id: NodeId) {
    let stylo_changed = crate::view_tree::sync::sync_node_text_to_stylo(inner, node_id);
    let layout_dirtied = sync_node_text_context(inner, node_id);
    let has_anim = inner.dom.sparse().active_transitions.contains_key(&node_id)
        || inner.style.has_keyframe_node(node_id);
    if !stylo_changed && !layout_dirtied && !inner.style.is_stylo_dirty() && !has_anim {
        inner.mark_node_paint_only_dirty(node_id);
    } else {
        inner.mark_node_structure_dirty(node_id);
    }
}

fn has_in_flow_child(inner: &ViewTreeInner, children: &[NodeId]) -> bool {
    children.iter().copied().any(|cid| {
        inner.node(cid).is_some_and(|child| {
            child.alive()
                && !child.is_anchor()
                && child.style.layout.display != DisplayMode::None
                && !matches!(
                    child.style.layout.position,
                    PositionMode::Absolute | PositionMode::Fixed
                )
        })
    })
}

fn is_single_token_measure_invariant(
    inner: &mut ViewTreeInner,
    taffy_node: krui_css_engine::layout::LayoutNodeId,
    ctx: &krui_css_engine::layout::TextContext,
) -> bool {
    let ViewTreeInner {
        layout_engine,
        text_engine,
        ..
    } = inner;
    let Some(old_ctx) = layout_engine.text_context(taffy_node) else {
        return false;
    };
    if old_ctx.text == ctx.text
        || old_ctx.text_style != ctx.text_style
        || old_ctx.single_line != ctx.single_line
        || old_ctx.min_line_height != ctx.min_line_height
        || old_ctx.rich_spans.is_some()
        || ctx.rich_spans.is_some()
        || old_ctx.text.is_empty()
        || ctx.text.is_empty()
    {
        return false;
    }
    let token_safe = ctx.single_line
        || (!old_ctx.text.contains(char::is_whitespace)
            && !ctx.text.contains(char::is_whitespace)
            && ctx.text_style.word_break == krui_style::WordBreakMode::Normal
            && ctx.text_style.overflow_wrap == krui_style::OverflowWrapMode::Normal);
    if !token_safe {
        return false;
    }
    text_engine.measure_styled_text(&old_ctx.text, &old_ctx.text_style, None)
        == text_engine.measure_styled_text(&ctx.text, &ctx.text_style, None)
}

fn sync_node_text_context_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    is_ime_preedit: bool,
) -> bool {
    let Some((taffy_node, has_children, role, style)) = inner.node(node_id).and_then(|n| {
        (!n.is_anchor()).then_some((
            n.taffy_node?,
            has_in_flow_child(inner, &n.children),
            n.role,
            Rc::clone(&n.style),
        ))
    }) else {
        return false;
    };
    if let Some(dirtied) = try_sync_media_intrinsic_context(inner, node_id, taffy_node) {
        return dirtied;
    }
    if has_children
        || matches!(
            role,
            SemanticRole::Checkbox | SemanticRole::RadioButton | SemanticRole::Slider
        )
    {
        return inner.layout_engine.set_text_context(taffy_node, None);
    }
    let composed =
        crate::view_tree::dom::dom_store::components::compose_node_display_and_ime_ranges(
            inner, node_id,
        );
    let effective_raw = if composed.display_string.is_empty() {
        inner
            .text_edit(node_id)
            .filter(|e| !e.placeholder.is_empty())
            .map(|e| e.placeholder.clone())
            .unwrap_or_default()
    } else {
        composed.display_string
    };
    let single_line = role.is_single_line_input() || role == SemanticRole::ComboBox;
    let min_line_height =
        role.is_text_editable() || matches!(role, SemanticRole::Button | SemanticRole::ComboBox);
    let rich_spans = inner.dom.sparse().rich_spans.get(&node_id).cloned();
    let has_rich = rich_spans.as_ref().is_some_and(|s| !s.is_empty());
    if effective_raw.is_empty() && !has_rich && !min_line_height {
        return inner.layout_engine.set_text_context(taffy_node, None);
    }
    // `taffy::TaffyTree::set_node_context` unconditionally marks the node dirty.
    let definite_w = !matches!(style.layout.width, Dimension::Auto)
        || style.layout.flex_grow > 0.0
        || !matches!(style.layout.flex_basis, Dimension::Auto);
    let definite_h = !matches!(style.layout.height, Dimension::Auto);
    let invariant_single_line_h = role.is_single_line_input()
        && style.text.text_box_trim == krui_style::TextBoxTrim::None
        && matches!(
            style.text.line_height,
            LineHeight::Normal | LineHeight::Px(_) | LineHeight::Factor(_)
        );
    let next_ts = effective_node_text_style(role, style.text);
    let ts_same = inner
        .layout_engine
        .text_context(taffy_node)
        .is_some_and(|c| c.text_style == next_ts);
    let fixed_editable_box = role.is_text_editable()
        && definite_w
        && (definite_h || invariant_single_line_h)
        && (is_ime_preedit || (inner.layout_engine.has_text_context(taffy_node) && ts_same));
    if fixed_editable_box {
        return false;
    }
    let ctx = krui_css_engine::layout::TextContext {
        text: inner.style.intern_text(&effective_raw),
        text_style: next_ts,
        min_line_height,
        single_line,
        intrinsic_size: None,
        rich_spans,
    };
    if is_single_token_measure_invariant(inner, taffy_node, &ctx) {
        return inner
            .layout_engine
            .set_text_context_with_dirty(taffy_node, Some(ctx), false);
    }
    inner.layout_engine.set_text_context(taffy_node, Some(ctx))
}

/// Synchronizes Taffy intrinsic measurement when `node_id` backs an `<img>` or `<svg>`.
pub(crate) fn try_sync_media_intrinsic_context(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    taffy_node: krui_css_engine::layout::LayoutNodeId,
) -> Option<bool> {
    let intrinsic = inner.media(node_id).and_then(|m| {
        if let Some(krui_ui_types::ImageSource::Decoded(img)) = &m.image_source {
            Some((img.width as f32, img.height as f32))
        } else {
            m.svg_template.as_ref().map(|t| t.intrinsic_size)
        }
    });
    let (iw, ih) = intrinsic?;
    let ctx = krui_css_engine::layout::TextContext {
        intrinsic_size: Some((iw, ih)),
        ..Default::default()
    };
    Some(inner.layout_engine.set_text_context(taffy_node, Some(ctx)))
}

pub(crate) fn compute_shaped_width_key(
    role: SemanticRole,
    style: &CompiledStyle,
    rect_width: f32,
) -> (Option<f32>, u32) {
    let is_single_line = matches!(
        role,
        SemanticRole::Button
            | SemanticRole::ComboBox
            | SemanticRole::TextInput
            | SemanticRole::PasswordInput
    );
    if rect_width > 0.0 && !is_single_line {
        let cb = content_box_rect(
            LayoutRect {
                x: 0.0,
                y: 0.0,
                width: rect_width,
                height: 0.0,
            },
            &style.layout,
        );
        let max_w = cb.width.max(1.0);
        (Some(max_w), (max_w * 100.0).round() as u32)
    } else {
        (None, 0)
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

pub(crate) fn single_line_input_align_dx(
    style: &CompiledStyle,
    role: SemanticRole,
    eff_rect: LayoutRect,
    measured_w: f32,
) -> f32 {
    if !role.is_single_line_input() {
        return 0.0;
    }
    let zero_rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: eff_rect.width.max(0.0),
        height: 0.0,
    };
    let cb = content_box_rect(zero_rect, &style.layout);
    let origin_x = compute_text_origin_x_offset(style, role, eff_rect.width.max(0.0), measured_w);
    (origin_x - cb.x).max(0.0)
}
