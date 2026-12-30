use super::extract_input_change_cbs;
use super::range_math::{
    self, ControlActivationCallbacks, IndicatorLayer, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP,
    SliderEmitSpec, emit_combo_chevron, emit_slider_primitives, format_range_value,
    push_indicator_rect, quantize_range_value, sanitize_range_bounds,
};
use crate::view_tree::content_box::content_box_rect;
use crate::view_tree::focus_transition::FocusTransitionCallbacks;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Color, LayoutStyle, PaintStyle};
use krui_ui_types::CanvasContext2D;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SliderUpdateMode {
    DragInputOnly,
    CommitWithChange,
}

pub(crate) fn apply_slider_pointer_at(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    lx: f32,
    local_rect: LayoutRect,
    mode: SliderUpdateMode,
) -> Option<ControlActivationCallbacks> {
    if !lx.is_finite() {
        return None;
    }
    let bounds = sanitize_range_bounds(inner.control(nid).map(|c| c.range_bounds).unwrap_or((
        0.0,
        RANGE_DEFAULT_MAX,
        RANGE_DEFAULT_STEP,
    )));
    let is_fresh_drag =
        mode == SliderUpdateMode::DragInputOnly && inner.interaction.selecting_node() != Some(nid);
    let (prev_text, next_str) = {
        let node = inner.node_mut(nid)?;
        if node.is_disabled() || node.role != SemanticRole::Slider {
            return None;
        }
        let prev = node.text.clone();
        let (track_x, track_w) = range_math::slider_track_bounds_x(local_rect);
        let ratio = ((lx - track_x) / track_w).clamp(0.0, 1.0);
        let (min, max, step) = bounds;
        let (lo, hi) = (f64::from(min), f64::from(max));
        let raw = (lo + f64::from(ratio) * (hi - lo)) as f32;
        let next = quantize_range_value(raw, (min, max, step));
        let formatted = format_range_value(next);
        if node.text == formatted {
            if is_fresh_drag {
                inner.ensure_text_edit(nid).committed_value_on_focus = prev;
            }
            return Some(ControlActivationCallbacks::default());
        }
        node.text = formatted.clone();
        (prev, formatted)
    };
    if is_fresh_drag {
        inner.ensure_text_edit(nid).committed_value_on_focus = prev_text;
    } else if mode == SliderUpdateMode::CommitWithChange
        && let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&nid)
    {
        ed.committed_value_on_focus = next_str.clone();
    }
    let (input_cb, raw_change_cb) = extract_input_change_cbs(inner, nid, &next_str);
    let change_cb = (mode == SliderUpdateMode::CommitWithChange)
        .then_some(raw_change_cb)
        .flatten();
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs: Vec::new(),
        input_cb,
        change_cb,
    })
}

pub(crate) fn take_slider_release_change(
    inner: &mut ViewTreeInner,
    nid: NodeId,
) -> Option<range_math::StringValCallback> {
    let cur = inner
        .node(nid)
        .filter(|n| !n.is_disabled() && n.role == SemanticRole::Slider)
        .map(|n| n.text.clone())?;
    let changed = {
        let ed = inner.ensure_text_edit(nid);
        if ed.committed_value_on_focus == cur {
            false
        } else {
            ed.committed_value_on_focus = cur.clone();
            true
        }
    };
    if !changed {
        return None;
    }
    inner
        .listeners(nid)
        .and_then(|l| l.on_change.clone())
        .map(|cb| (cb, cur))
}

pub(crate) struct ControlIndicatorCtx<'a> {
    pub(crate) world_rect: LayoutRect,
    pub(crate) layout: &'a LayoutStyle,
    pub(crate) layer: IndicatorLayer,
    pub(crate) paint: &'a PaintStyle,
}

pub(crate) fn emit_control_indicator_primitives(
    inner: &ViewTreeInner,
    node_id: NodeId,
    ctx: ControlIndicatorCtx<'_>,
    scene: &mut PaintScene,
) {
    let ControlIndicatorCtx {
        world_rect,
        layout,
        layer,
        paint,
    } = ctx;
    if paint.flags.appearance_none() {
        return;
    }
    let Some(node) = inner.node(node_id) else {
        return;
    };
    let cb = content_box_rect(world_rect, layout);
    let has_checked_bg = paint.background_color.a > 0;
    match node.role {
        SemanticRole::Checkbox if node.is_checked() => {
            let mark_color = if paint.flags.author_accent_color() || !has_checked_bg {
                push_indicator_rect(
                    scene,
                    world_rect,
                    layer,
                    paint.resolve_accent_color(),
                    paint.effective_corner_radii().max_radius(),
                );
                paint.resolve_accent_foreground()
            } else {
                paint.text_color
            };
            emit_checkbox_indicator(world_rect, cb, layer, mark_color, scene);
        }
        SemanticRole::RadioButton if node.is_checked() => {
            emit_radio_indicator(world_rect, cb, has_checked_bg, layer, paint, scene);
        }
        SemanticRole::Slider => {
            let bounds = inner
                .control(node_id)
                .map_or((0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP), |c| {
                    c.range_bounds
                });
            emit_slider_primitives(
                SliderEmitSpec {
                    text: &node.text,
                    bounds,
                    world_rect,
                    layer,
                    paint,
                },
                scene,
            );
        }
        SemanticRole::ComboBox => {
            emit_combo_chevron(
                world_rect,
                layer.clip,
                layer.transform,
                layer.opacity,
                paint.text_color,
                scene,
            );
        }
        _ => emit_progress_indicator(inner, node_id, cb, layer, paint, scene),
    }
}

fn emit_radio_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    has_checked_bg: bool,
    layer: IndicatorLayer,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    let diam = (cb.width.min(cb.height) * 0.78).max(2.0);
    let rect = LayoutRect {
        x: cb.x + (cb.width - diam) * 0.5,
        y: cb.y + (cb.height - diam) * 0.5,
        width: diam,
        height: diam,
    };
    let dot_color = if has_checked_bg && paint.flags.author_accent_color() {
        push_indicator_rect(
            scene,
            world_rect,
            layer,
            paint.resolve_accent_color(),
            paint.effective_corner_radii().max_radius(),
        );
        paint.resolve_accent_foreground()
    } else if !has_checked_bg || paint.flags.author_accent_color() {
        paint.resolve_accent_color()
    } else {
        paint.text_color
    };
    push_indicator_rect(scene, rect, layer, dot_color, diam * 0.5);
}

fn emit_progress_indicator(
    inner: &ViewTreeInner,
    node_id: NodeId,
    cb: LayoutRect,
    layer: IndicatorLayer,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    if let Some(ratio) = crate::view_tree::semantics::progress_fill_ratio(inner, node_id) {
        let fill_w = cb.width * ratio;
        if fill_w > 0.5 {
            let fill_rect = LayoutRect {
                width: fill_w,
                ..cb
            };
            push_indicator_rect(
                scene,
                fill_rect,
                layer,
                paint.resolve_accent_color(),
                paint.effective_corner_radii().max_radius(),
            );
        }
    }
}

fn emit_checkbox_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    layer: IndicatorLayer,
    color: Color,
    scene: &mut PaintScene,
) {
    let IndicatorLayer {
        clip,
        transform: tf,
        opacity: op,
    } = layer;
    let (w, h) = (world_rect.width, world_rect.height);
    let (ox, oy) = (cb.x - world_rect.x, cb.y - world_rect.y);
    let (cw, ch) = (cb.width.max(2.0), cb.height.max(2.0));
    let mut ctx = CanvasContext2D::with_size(w, h);
    ctx.set_line_cap(krui_ui_types::CanvasLineCap::Round);
    ctx.set_line_join(krui_ui_types::CanvasLineJoin::Round);
    ctx.begin_path();
    ctx.move_to(ox + cw * 0.14, oy + ch * 0.52);
    ctx.line_to(ox + cw * 0.40, oy + ch * 0.78);
    ctx.line_to(ox + cw * 0.86, oy + ch * 0.22);
    ctx.stroke_path((cw.min(ch) * 0.16).max(1.5), color);
    let clip_arc = scene.intern_clip(clip.rect, clip.radii);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: world_rect,
        clip: clip_arc,
        transform: tf,
        opacity: op,
        commands: Arc::from(ctx.into_commands()),
    });
}
