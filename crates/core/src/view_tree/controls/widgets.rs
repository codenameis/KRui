//! Interactive form controls (`<label>`, `<input type="checkbox|radio|range">`, `:checked`, `:invalid`).

use crate::scene::{CanvasContext2D, DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::content_box::content_box_rect;
use crate::view_tree::focus_pointer::{transition_focus, FocusTransitionCallbacks};
use crate::view_tree::form_submit::{refresh_control_validity_if_needed, step_select_option};
use crate::view_tree::select_popup::{activate_select_keyboard, step_open_select_popup};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_signals::batch;
use krui_style::{Affine2, Color, DisplayMode, LayoutStyle, PaintStyle, UA_SLIDER_TRACK_COLOR};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const CHECKABLE_DEFAULT_SIZE_PX: f32 = 20.0;
pub(crate) const SLIDER_DEFAULT_MIN_WIDTH_PX: f32 = 120.0;
pub(crate) const SLIDER_DEFAULT_HEIGHT_PX: f32 = 24.0;
const SLIDER_TRACK_HEIGHT_PX: f32 = 6.0;
const SLIDER_THUMB_SIZE_PX: f32 = 14.0;
const RANGE_DEFAULT_MAX: f32 = 100.0;
const RANGE_MIN_STEP: f32 = 0.000_001;
const RANGE_DEFAULT_STEP: f32 = 1.0;

pub(crate) type CheckedCallback = (Rc<dyn Fn(bool)>, bool);
pub(crate) type StringValCallback = (Rc<dyn Fn(String)>, String);

#[derive(Default)]
pub(crate) struct ControlActivationCallbacks {
    pub(crate) focus_cbs: FocusTransitionCallbacks,
    pub(crate) checked_cbs: Vec<CheckedCallback>,
    pub(crate) input_cb: Option<StringValCallback>,
    pub(crate) change_cb: Option<StringValCallback>,
}

impl ControlActivationCallbacks {
    pub(crate) fn invoke(self) {
        self.focus_cbs.invoke();
        for (cb, val) in self.checked_cbs {
            batch(|| cb(val));
        }
        if let Some((cb, val)) = self.input_cb {
            batch(|| cb(val));
        }
        if let Some((cb, val)) = self.change_cb {
            batch(|| cb(val));
        }
    }
}

/// Normalizes `(min, max, step)` into finite, ordered bounds with a positive step.
pub(crate) fn sanitize_range_bounds((min, max, step): (f32, f32, f32)) -> (f32, f32, f32) {
    let lo = if min.is_finite() { min } else { 0.0 };
    let hi = if max.is_finite() {
        max.max(lo)
    } else {
        lo.max(RANGE_DEFAULT_MAX)
    };
    let st = if step.is_finite() {
        step.abs().max(RANGE_MIN_STEP)
    } else {
        RANGE_DEFAULT_STEP
    };
    (lo, hi, st)
}

/// Quantizes `raw` to `(min, max, step)` and clamps to `[min, max]`.
pub(crate) fn quantize_range_value(raw: f32, bounds: (f32, f32, f32)) -> f32 {
    let (lo, hi, st) = sanitize_range_bounds(bounds);
    let safe_raw = if raw.is_finite() { raw } else { lo };
    let clamped = safe_raw.clamp(lo, hi);
    let steps = ((clamped - lo) / st).round();
    (lo + steps * st).clamp(lo, hi)
}

/// Parses `text` as a range value, falling back to `min` if empty or invalid, and quantizes to `(min, max, step)`.
pub(crate) fn parse_and_clamp_range_value(text: &str, bounds: (f32, f32, f32)) -> f32 {
    let clean = sanitize_range_bounds(bounds);
    let raw = text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(clean.0);
    quantize_range_value(raw, clean)
}

/// Formats a quantized range `f32` value cleanly without trailing float noise.
pub(crate) fn format_range_value(val: f32) -> String {
    let rounded = (val * 10_000.0).round() / 10_000.0;
    if (rounded - rounded.round()).abs() < 1e-5 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

/// Resolves the target control `NodeId` associated with a `<label>` node (via `for="..."` or first focusable descendant).
pub(crate) fn resolve_label_target_node(inner: &ViewTreeInner, label_id: NodeId) -> Option<NodeId> {
    let n = inner.node(label_id)?;
    let label_for = inner
        .control(label_id)
        .and_then(|c| c.label_for.as_deref())
        .filter(|s| !s.is_empty());
    if n._tag != "label" && label_for.is_none() {
        return None;
    }
    if let Some(target_elem_id) = label_for {
        return inner
            .dom
            .nodes()
            .iter()
            .find(|c| {
                c.alive() && !c.is_anchor() && c.element_id.as_deref() == Some(target_elem_id)
            })
            .map(|c| c.id);
    }
    find_first_focusable_descendant(inner, label_id)
}

fn find_first_focusable_descendant(inner: &ViewTreeInner, root_id: NodeId) -> Option<NodeId> {
    let n = inner.node(root_id)?;
    for &cid in &n.children {
        if let Some(cn) = inner.node(cid) {
            if !cn.is_anchor() && cn.role.is_focusable() {
                return Some(cid);
            }
            if let Some(found) = find_first_focusable_descendant(inner, cid) {
                return Some(found);
            }
        }
    }
    None
}

pub(crate) fn collect_radio_group_peers(inner: &ViewTreeInner, radio_id: NodeId) -> Vec<NodeId> {
    let Some(target) = inner.node(radio_id) else {
        return Vec::new();
    };
    let group_name = inner
        .control(radio_id)
        .and_then(|c| c.control_name.clone())
        .filter(|s| !s.is_empty());
    let parent_id = target.parent;
    let mut order = Vec::new();
    for &root_id in inner.dom.roots() {
        collect_radio_peers_recursive(inner, root_id, group_name.as_deref(), parent_id, &mut order);
    }
    order
}

fn collect_radio_peers_recursive(
    inner: &ViewTreeInner,
    node_id: NodeId,
    group_name: Option<&str>,
    fallback_parent: Option<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor() || n.style.layout.display == DisplayMode::None {
        return;
    }
    if n.role == SemanticRole::RadioButton {
        let peer_name = inner
            .control(node_id)
            .and_then(|c| c.control_name.as_deref());
        let same_group = match group_name {
            Some(g) => peer_name == Some(g),
            None => peer_name.unwrap_or("").is_empty() && n.parent == fallback_parent,
        };
        if same_group {
            out.push(node_id);
        }
    }
    for &cid in &n.children {
        collect_radio_peers_recursive(inner, cid, group_name, fallback_parent, out);
    }
}

pub(crate) fn select_radio_in_group(
    inner: &mut ViewTreeInner,
    radio_id: NodeId,
) -> Vec<CheckedCallback> {
    let peers = collect_radio_group_peers(inner, radio_id);
    let mut cbs = Vec::new();
    for pid in peers {
        let should_check = pid == radio_id;
        let mut toggled = false;
        if let Some(peer) = inner.node_mut(pid) {
            if peer.is_checked() != should_check {
                peer.set_checked(should_check);
                toggled = true;
            }
        }
        if toggled {
            if let Some(cb) = inner.control(pid).and_then(|c| c.on_checked_change.clone()) {
                cbs.push((cb, should_check));
            }
            crate::view_tree::sync::notify_selector_state_change(inner, pid);
        }
    }
    inner.mark_dirty();
    cbs
}

pub(crate) fn activate_control_node(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let target_id = resolve_label_target_node(inner, node_id).unwrap_or(node_id);
    let role = inner.node(target_id).filter(|n| !n.is_disabled())?.role;
    match role {
        SemanticRole::Checkbox => activate_checkbox_node(inner, target_id),
        SemanticRole::RadioButton => activate_radio_node(inner, target_id),
        SemanticRole::ComboBox => activate_select_keyboard(inner, target_id),
        _ => None,
    }
}

fn activate_checkbox_node(
    inner: &mut ViewTreeInner,
    target_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let (checked, val_str) = {
        let node = inner.node_mut(target_id)?;
        let next = !node.is_checked();
        node.set_checked(next);
        let vs = if next { "true" } else { "false" }.to_string();
        if node.text.is_empty() || node.text == "true" || node.text == "false" {
            node.text = vs.clone();
        }
        (next, vs)
    };
    let checked_cbs = inner
        .control(target_id)
        .and_then(|c| c.on_checked_change.clone())
        .into_iter()
        .map(|cb| (cb, checked))
        .collect();
    let (input_cb, change_cb) = extract_input_change_cbs(inner, target_id, &val_str);
    refresh_control_validity_if_needed(inner, target_id);
    crate::view_tree::sync::notify_selector_state_change(inner, target_id);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs,
        input_cb,
        change_cb,
    })
}

fn activate_radio_node(
    inner: &mut ViewTreeInner,
    target_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let checked_cbs = select_radio_in_group(inner, target_id);
    refresh_control_validity_if_needed(inner, target_id);
    let val_str = {
        let node = inner.node(target_id)?;
        if node.text.is_empty() {
            "on".to_string()
        } else {
            node.text.clone()
        }
    };
    let (input_cb, change_cb) = extract_input_change_cbs(inner, target_id, &val_str);
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs,
        input_cb,
        change_cb,
    })
}

fn extract_input_change_cbs(
    inner: &ViewTreeInner,
    nid: NodeId,
    val_str: &str,
) -> (Option<StringValCallback>, Option<StringValCallback>) {
    inner
        .listeners(nid)
        .map(|l| {
            (
                l.on_input.clone().map(|cb| (cb, val_str.to_string())),
                l.on_change.clone().map(|cb| (cb, val_str.to_string())),
            )
        })
        .unwrap_or((None, None))
}

pub(crate) fn step_focused_control(
    inner: &mut ViewTreeInner,
    dir: i32,
    to_bound: Option<bool>,
) -> Option<ControlActivationCallbacks> {
    let focused_nid = inner
        .a11y_engine
        .focused_id()
        .and_then(|ak| NodeId::try_from(ak).ok())?;
    let role = inner.node(focused_nid).filter(|n| !n.is_disabled())?.role;
    match role {
        SemanticRole::Slider => step_slider_control(inner, focused_nid, dir, to_bound),
        SemanticRole::ComboBox => {
            if step_open_select_popup(inner, focused_nid, dir, to_bound) {
                Some(ControlActivationCallbacks::default())
            } else {
                step_select_option(inner, focused_nid, dir, to_bound)
            }
        }
        SemanticRole::RadioButton if dir != 0 => step_radio_group_focus(inner, focused_nid, dir),
        _ => None,
    }
}

fn step_slider_control(
    inner: &mut ViewTreeInner,
    focused_nid: NodeId,
    dir: i32,
    to_bound: Option<bool>,
) -> Option<ControlActivationCallbacks> {
    let bounds = sanitize_range_bounds(
        inner
            .control(focused_nid)
            .map(|c| c.range_bounds)
            .unwrap_or((0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP)),
    );
    let cur = parse_and_clamp_range_value(&inner.node(focused_nid)?.text, bounds);
    let slider_dir = if dir == 1 || dir == -2 { 1.0 } else { -1.0 };
    let next = match to_bound {
        Some(false) => bounds.0,
        Some(true) => bounds.1,
        None => quantize_range_value(cur + slider_dir * bounds.2, bounds),
    };
    let next_str = format_range_value(next);
    if let Some(node) = inner.node_mut(focused_nid) {
        node.text = next_str.clone();
    }
    if let Some(ed) = inner.dom.text_edit_mut(focused_nid) {
        ed.committed_value_on_focus = next_str.clone();
    }
    let (input_cb, change_cb) = extract_input_change_cbs(inner, focused_nid, &next_str);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs: Vec::new(),
        input_cb,
        change_cb,
    })
}

fn step_radio_group_focus(
    inner: &mut ViewTreeInner,
    focused_nid: NodeId,
    dir: i32,
) -> Option<ControlActivationCallbacks> {
    let peers: Vec<NodeId> = collect_radio_group_peers(inner, focused_nid)
        .into_iter()
        .filter(|&pid| inner.node(pid).is_some_and(|n| !n.is_disabled()))
        .collect();
    if peers.is_empty() {
        return None;
    }
    let cur_pos = peers.iter().position(|&p| p == focused_nid).unwrap_or(0) as isize;
    let step = if dir > 0 { 1 } else { -1 };
    let next_id = peers[(cur_pos + step).rem_euclid(peers.len() as isize) as usize];
    let focus_cbs = transition_focus(inner, Some(next_id));
    let mut act = activate_control_node(inner, next_id).unwrap_or_default();
    act.focus_cbs = focus_cbs;
    Some(act)
}

pub(crate) fn apply_slider_pointer_at(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    lx: f32,
    local_rect: LayoutRect,
) -> Option<ControlActivationCallbacks> {
    if !lx.is_finite() {
        return None;
    }
    let bounds = sanitize_range_bounds(inner.control(nid).map(|c| c.range_bounds).unwrap_or((
        0.0,
        RANGE_DEFAULT_MAX,
        RANGE_DEFAULT_STEP,
    )));
    let next_str = {
        let node = inner.node_mut(nid)?;
        if node.is_disabled() || node.role != SemanticRole::Slider {
            return None;
        }
        let pad_l = node.style.layout.padding.left.min(local_rect.width * 0.25);
        let pad_r = node.style.layout.padding.right.min(local_rect.width * 0.25);
        let track_x = local_rect.x + pad_l;
        let track_w = (local_rect.width - pad_l - pad_r).max(1.0);
        let ratio = ((lx - track_x) / track_w).clamp(0.0, 1.0);
        let (min, max, step) = bounds;
        let next = quantize_range_value(min + ratio * (max - min), (min, max, step));
        let formatted = format_range_value(next);
        if node.text == formatted {
            return Some(ControlActivationCallbacks::default());
        }
        node.text = formatted.clone();
        formatted
    };
    if let Some(ed) = inner.dom.text_edit_mut(nid) {
        ed.committed_value_on_focus = next_str.clone();
    }
    let (input_cb, change_cb) = extract_input_change_cbs(inner, nid, &next_str);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs: Vec::new(),
        input_cb,
        change_cb,
    })
}

fn push_indicator_rect(
    scene: &mut PaintScene,
    rect: LayoutRect,
    clip: ClipState,
    transform: Affine2,
    opacity: f32,
    color: Color,
    border_radius: f32,
) {
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform,
        opacity,
        background_color: color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius,
        corner_radii: [border_radius; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn emit_control_indicator_primitives(
    inner: &ViewTreeInner,
    node_id: NodeId,
    world_rect: LayoutRect,
    layout: &LayoutStyle,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    if paint.appearance_none {
        return;
    }
    let Some(node) = inner.node(node_id) else {
        return;
    };
    let cb = content_box_rect(world_rect, layout);
    let has_checked_bg = paint.background_color.a > 0;
    match node.role {
        SemanticRole::Checkbox if node.is_checked() => {
            let mark_color = if paint.author_accent_color || !has_checked_bg {
                push_indicator_rect(
                    scene,
                    world_rect,
                    clip,
                    tf,
                    op,
                    paint.resolve_accent_color(),
                    paint.effective_corner_radii().max_radius(),
                );
                paint.resolve_accent_foreground()
            } else {
                paint.text_color
            };
            emit_checkbox_indicator(world_rect, cb, clip, tf, op, mark_color, scene);
        }
        SemanticRole::RadioButton if node.is_checked() => {
            emit_radio_indicator(world_rect, cb, has_checked_bg, clip, tf, op, paint, scene);
        }
        SemanticRole::Slider => {
            let bounds = inner
                .control(node_id)
                .map_or((0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP), |c| {
                    c.range_bounds
                });
            emit_slider_primitives(&node.text, bounds, world_rect, clip, tf, op, paint, scene);
        }
        SemanticRole::ComboBox => {
            emit_combo_chevron(world_rect, clip, tf, op, paint.text_color, scene);
        }
        _ => emit_progress_indicator(inner, node_id, cb, clip, tf, op, paint, scene),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_radio_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    has_checked_bg: bool,
    clip: ClipState,
    tf: Affine2,
    op: f32,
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
    let dot_color = if has_checked_bg && paint.author_accent_color {
        push_indicator_rect(
            scene,
            world_rect,
            clip,
            tf,
            op,
            paint.resolve_accent_color(),
            paint.effective_corner_radii().max_radius(),
        );
        paint.resolve_accent_foreground()
    } else if !has_checked_bg || paint.author_accent_color {
        paint.resolve_accent_color()
    } else {
        paint.text_color
    };
    push_indicator_rect(scene, rect, clip, tf, op, dot_color, diam * 0.5);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_progress_indicator(
    inner: &ViewTreeInner,
    node_id: NodeId,
    cb: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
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
                clip,
                tf,
                op,
                paint.resolve_accent_color(),
                paint.effective_corner_radii().max_radius(),
            );
        }
    }
}

fn emit_checkbox_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    color: Color,
    scene: &mut PaintScene,
) {
    let (w, h) = (world_rect.width, world_rect.height);
    let (ox, oy) = (cb.x - world_rect.x, cb.y - world_rect.y);
    let (cw, ch) = (cb.width.max(2.0), cb.height.max(2.0));
    let mut ctx = CanvasContext2D::with_size(w, h);
    ctx.set_line_cap(crate::scene::CanvasLineCap::Round);
    ctx.set_line_join(crate::scene::CanvasLineJoin::Round);
    ctx.begin_path();
    ctx.move_to(ox + cw * 0.14, oy + ch * 0.52);
    ctx.line_to(ox + cw * 0.40, oy + ch * 0.78);
    ctx.line_to(ox + cw * 0.86, oy + ch * 0.22);
    ctx.stroke_path((cw.min(ch) * 0.16).max(1.5), color);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: world_rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: tf,
        opacity: op,
        commands: Arc::from(ctx.into_commands()),
    });
}

fn emit_combo_chevron(
    world_rect: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    color: Color,
    scene: &mut PaintScene,
) {
    let (w, h) = (world_rect.width, world_rect.height);
    let cx = (w - 11.0).max(w * 0.5);
    let cy = h * 0.5;
    let mut ctx = CanvasContext2D::with_size(w, h);
    ctx.set_line_cap(crate::scene::CanvasLineCap::Round);
    ctx.set_line_join(crate::scene::CanvasLineJoin::Round);
    ctx.begin_path();
    ctx.move_to(cx - 3.5, cy - 1.5);
    ctx.line_to(cx, cy + 2.5);
    ctx.line_to(cx + 3.5, cy - 1.5);
    ctx.stroke_path(1.5, color);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: world_rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: tf,
        opacity: op * 0.78,
        commands: Arc::from(ctx.into_commands()),
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_slider_primitives(
    text: &str,
    (min, max, step): (f32, f32, f32),
    world_rect: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    let clean = sanitize_range_bounds((min, max, step));
    let val = parse_and_clamp_range_value(text, clean);
    let ratio = ((val - clean.0) / (clean.1 - clean.0).max(RANGE_MIN_STEP)).clamp(0.0, 1.0);
    let pad = (SLIDER_THUMB_SIZE_PX * 0.5).min(world_rect.width * 0.2);
    let track_x = world_rect.x + pad;
    let track_w = (world_rect.width - pad * 2.0).max(2.0);
    let tr = SLIDER_TRACK_HEIGHT_PX * 0.5;
    let track_color = if paint.background_color.a > 0 {
        paint.background_color
    } else {
        UA_SLIDER_TRACK_COLOR
    };
    let accent = paint.resolve_accent_color();
    let track_rect = LayoutRect {
        x: track_x,
        y: world_rect.y + (world_rect.height - SLIDER_TRACK_HEIGHT_PX) * 0.5,
        width: track_w,
        height: SLIDER_TRACK_HEIGHT_PX,
    };
    push_indicator_rect(scene, track_rect, clip, tf, op, track_color, tr);
    let fill_w = (track_w * ratio).max(0.0);
    if fill_w > 0.5 {
        let fill_rect = LayoutRect {
            width: fill_w,
            ..track_rect
        };
        push_indicator_rect(scene, fill_rect, clip, tf, op, accent, tr);
    }
    let thumb_rect = LayoutRect {
        x: track_x + fill_w - SLIDER_THUMB_SIZE_PX * 0.5,
        y: world_rect.y + (world_rect.height - SLIDER_THUMB_SIZE_PX) * 0.5,
        width: SLIDER_THUMB_SIZE_PX,
        height: SLIDER_THUMB_SIZE_PX,
    };
    push_indicator_rect(
        scene,
        thumb_rect,
        clip,
        tf,
        op,
        accent,
        SLIDER_THUMB_SIZE_PX * 0.5,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::ViewTree;
    use krui_style::CompiledStyle;

    #[test]
    fn slider_non_finite_bounds_stay_consistent_between_quantize_and_paint() {
        let clean = sanitize_range_bounds((f32::NAN, f32::INFINITY, f32::NAN));
        assert_eq!(clean, (0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP));

        let mut scene = PaintScene::new(200, 24, Color::TRANSPARENT);
        let rect = LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 24.0,
        };
        emit_slider_primitives(
            "50",
            (f32::NAN, f32::INFINITY, f32::NAN),
            rect,
            ClipState::NONE,
            Affine2::IDENTITY,
            1.0,
            &PaintStyle::default(),
            &mut scene,
        );
        assert_eq!(scene.primitives.len(), 3);
        let fill_w = match &scene.primitives[1] {
            DrawPrimitive::StyledBox { rect, .. } => rect.width,
            other => panic!("expected StyledBox fill primitive, got {other:?}"),
        };
        assert!(fill_w.is_finite() && fill_w > 10.0);

        let mut tree = ViewTree::new();
        let nid = tree.create_compiled_node(
            None,
            "input",
            None,
            None,
            CompiledStyle::default(),
            false,
            false,
            false,
            false,
        );
        tree.inner.borrow_mut().node_mut(nid).unwrap().text = "50".to_string();
        tree.set_range_bounds(nid, f32::NEG_INFINITY, f32::NAN, f32::NAN);
        let inner = tree.inner.borrow();
        let node = inner.node(nid).unwrap();
        assert_eq!(node.text, "50");
        assert_eq!(
            inner.control(nid).unwrap().range_bounds,
            (0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP)
        );
    }
}
