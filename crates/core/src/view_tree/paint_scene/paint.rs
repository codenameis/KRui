//! Layout computation and `PaintScene` assembly (`build_paint_scene`, `emit_node_primitives_recursive`,
//! and Top-Layer `<select>` overlay emission).

mod frame;
pub(super) use frame::{
    emit_node_self_box_primitives, emit_node_self_content_primitives,
    node_has_indicator_or_replaced_content, prepare_node_paint_frame,
};

use crate::scene::{DrawPrimitive, PaintScene, ResolvedConicGradient, ResolvedRadialGradient};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::hit_test::update_world_rects_recursive;
use crate::view_tree::node::ElementNode;
use crate::view_tree::paint_box_layers::paint_has_extra_box_layers;
pub(crate) use crate::view_tree::paint_box_layers::{emit_scrollbar_thumb, ScrollbarThumbSpec};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect, DamageTrackingMode};

/// Minimum highlight box height (logical px).
pub const MIN_TEXT_HIGHLIGHT_HEIGHT_PX: f32 = 12.0;

impl ViewTree {
    /// Configures whether [`Self::build_paint_scene_into`] tracks damaged bounding rectangles
    /// (`BoundingRects`) or skips rect diffing (`DirtyFlagOnly`, default for 120 FPS engine hosts).
    pub fn set_damage_tracking_mode(&mut self, mode: DamageTrackingMode) {
        self.inner.borrow_mut().dirty.set_damage_mode(mode);
    }

    /// Returns the currently configured [`DamageTrackingMode`].
    #[must_use]
    pub fn damage_tracking_mode(&self) -> DamageTrackingMode {
        self.inner.borrow().dirty.damage_mode()
    }

    /// Computes layout when dirty and refills `scene` in-place (preserving `Vec` capacity),
    /// returning `(did_relayout, dirty_rects)`.
    pub fn build_paint_scene_into(
        &mut self,
        viewport_w: u32,
        viewport_h: u32,
        scene: &mut PaintScene,
    ) -> (bool, Vec<DamageRect>) {
        let (did_relayout, out) =
            self.build_paint_scene_with_damage_into(viewport_w, viewport_h, scene);
        (did_relayout, out.rects)
    }

    /// Computes layout when the tree or viewport is dirty and assembles a `PaintScene`,
    /// including top-layer `<select>` and tooltip overlays.
    pub fn build_paint_scene(&mut self, viewport_w: u32, viewport_h: u32) -> (PaintScene, bool) {
        let mut scene = PaintScene::new(viewport_w.max(1), viewport_h.max(1), Color::TRANSPARENT);
        let (did_relayout, _) = self.build_paint_scene_into(viewport_w, viewport_h, &mut scene);
        (scene, did_relayout)
    }
}

fn run_layout_pass(inner: &mut ViewTreeInner, vw: f32, vh: f32) -> bool {
    let ViewTreeInner {
        layout_engine,
        style,
        text_engine,
        ..
    } = inner;
    layout_engine.compute_if_dirty_with_stylo(style.stylo(), vw, vh, |ctx, max_w| {
        let mw = if ctx.single_line { None } else { max_w };
        if let Some(spans) = ctx.rich_spans.as_deref().filter(|s| !s.is_empty()) {
            text_engine.measure_rich_text(spans, &ctx.text_style, mw)
        } else if ctx.text.is_empty() {
            (0.0, text_engine.measure_empty_line_height(&ctx.text_style))
        } else {
            text_engine.measure_styled_text(&ctx.text, &ctx.text_style, mw)
        }
    })
}

fn update_all_world_rects_timed(inner: &mut ViewTreeInner) -> u64 {
    use crate::view_tree::paint_scene::incremental_state::{probe_elapsed_us, probe_now};
    let tw = probe_now();
    let roots = inner.dom.roots().to_vec();
    for &root_id in &roots {
        update_world_rects_recursive(inner, root_id, 0.0, 0.0);
    }
    probe_elapsed_us(tw)
}

fn run_layout_and_world_step(inner: &mut ViewTreeInner, vw: f32, vh: f32) -> (bool, u64, u64) {
    use crate::view_tree::paint_scene::incremental_state::{probe_elapsed_us, probe_now};
    let tl = probe_now();
    let ran = run_layout_pass(inner, vw, vh);
    let lu = probe_elapsed_us(tl);
    let wu = if ran {
        update_all_world_rects_timed(inner)
    } else {
        0
    };
    (ran, lu, wu)
}

pub(crate) fn relayout_roots_if_dirty(
    inner: &mut ViewTreeInner,
    viewport_w: u32,
    viewport_h: u32,
) -> (bool, u64, u64) {
    use crate::view_tree::paint_scene::incremental_state::{probe_elapsed_us, probe_now};
    let (vw, vh) = (viewport_w as f32, viewport_h as f32);
    let viewport_changed = crate::view_tree::sync::sync_viewport_and_flush_restyle(inner, vw, vh);
    let (mut did_relayout, mut layout_us, mut world_rect_us) =
        run_layout_and_world_step(inner, vw, vh);
    let container_type_changed = inner.style.take_container_type_changed();
    if (did_relayout || viewport_changed || container_type_changed)
        && (inner.style.stylo().has_container_queries()
            || inner.style.stylo().has_size_containers()
            || inner.style.has_tracked_size_containers())
    {
        for _ in 0..4 {
            let tr = probe_now();
            let cq_changed =
                crate::view_tree::style_bridge::resolver::sync_container_sizes_and_restyle(
                    inner,
                    container_type_changed,
                );
            inner.dirty.add_restyle_us(probe_elapsed_us(tr));
            if !cq_changed {
                break;
            }
            let (ran, lu, wu) = run_layout_and_world_step(inner, vw, vh);
            did_relayout |= ran;
            layout_us = layout_us.saturating_add(lu);
            world_rect_us = world_rect_us.saturating_add(wu);
        }
    }
    let check_cv = inner.style.has_content_visibility_auto()
        && (did_relayout
            || inner.dirty.pending_scroll_shift().is_some()
            || inner.dirty.is_scene_structure_dirty());
    if check_cv {
        for _ in 0..3 {
            if !crate::view_tree::style_bridge::content_visibility::sync_content_visibility_for_viewport(
                inner, vw, vh,
            ) {
                break;
            }
            let (cv_relayout, lu, wu) = run_layout_and_world_step(inner, vw, vh);
            did_relayout |= cv_relayout;
            layout_us = layout_us.saturating_add(lu);
            world_rect_us = world_rect_us.saturating_add(wu);
        }
        crate::view_tree::style_bridge::content_visibility::capture_visible_remembered_sizes(inner);
    }
    if crate::view_tree::style_bridge::viewport_quarantine::sync_auto_quarantine_for_viewport(
        inner,
        vw,
        vh,
        did_relayout,
    ) {
        let (q_relayout, lu, wu) = run_layout_and_world_step(inner, vw, vh);
        did_relayout |= q_relayout;
        layout_us = layout_us.saturating_add(lu);
        world_rect_us = world_rect_us.saturating_add(wu);
    }
    if did_relayout {
        inner.dirty.mark_a11y_dirty();
        crate::view_tree::transitions::seed_initial_transition_baselines(inner);
    }
    if inner.dom.has_pending_flip_origins() {
        crate::view_tree::flip::commit_pending_flip_transitions(inner);
    }
    (did_relayout, layout_us, world_rect_us)
}

pub(crate) fn intersect_rects(a: LayoutRect, b: LayoutRect) -> LayoutRect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let x1 = (a.x + a.width).min(b.x + b.width).max(x0);
    let y1 = (a.y + a.height).min(b.y + b.height).max(y0);
    LayoutRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

pub(crate) struct FlatBoxSpec {
    pub(crate) rect: LayoutRect,
    pub(crate) clip: ClipState,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) color: Color,
    pub(crate) border_radius: f32,
}

pub(crate) fn push_flat_box(scene: &mut PaintScene, spec: FlatBoxSpec) {
    let FlatBoxSpec {
        rect,
        clip,
        transform,
        opacity,
        color,
        border_radius,
    } = spec;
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

pub(super) fn paint_has_base_box_visuals(
    p: &krui_style::PaintStyle,
    l: &krui_style::LayoutStyle,
) -> bool {
    let eff = p.effective_border_edges(l);
    let has_border = eff.top > 0.0 || eff.right > 0.0 || eff.bottom > 0.0 || eff.left > 0.0;
    p.background_color.a > 0
        || p.background_gradient.is_some()
        || p.radial_gradient.is_some()
        || p.conic_gradient.is_some()
        || has_border
        || p.box_shadow.is_some()
        || p.secondary_shadow.is_some()
        || p.shadow_stack.has_visible()
        || p.backdrop_blur_px > 0.0
}

pub(crate) fn paint_has_box_visuals(
    p: &krui_style::PaintStyle,
    l: &krui_style::LayoutStyle,
) -> bool {
    paint_has_base_box_visuals(p, l) || paint_has_extra_box_layers(p, l)
}

pub(super) fn node_needs_group_opacity(inner: &ViewTreeInner, f: &NodePaintFrame) -> bool {
    if f.effective_paint.opacity >= 0.999 {
        return false;
    }
    if f.child_len > 0 {
        return true;
    }
    let has_indicator = matches!(
        f.role,
        SemanticRole::Checkbox
            | SemanticRole::RadioButton
            | SemanticRole::Slider
            | SemanticRole::ComboBox
            | SemanticRole::Canvas
    ) || inner.dom.sparse().media.contains_key(&f.node_id)
        || crate::view_tree::semantics::progress_fill_ratio(inner, f.node_id).is_some();
    let is_scroll = f.layout.is_scroll_container();
    paint_has_box_visuals(&f.effective_paint, &f.layout)
        && (f.flags.has_text() || has_indicator || is_scroll)
}

fn node_has_text_or_input(inner: &ViewTreeInner, node_id: NodeId, n: &ElementNode) -> (bool, bool) {
    if matches!(
        n.role,
        SemanticRole::Checkbox | SemanticRole::RadioButton | SemanticRole::Slider
    ) || crate::view_tree::semantics::progress_fill_ratio(inner, node_id).is_some()
    {
        return (false, false);
    }
    if n.role == SemanticRole::ComboBox {
        let has_opts = inner
            .control(node_id)
            .is_some_and(|c| !c.select_options.is_empty());
        return (!n.text.is_empty() || has_opts, false);
    }
    let ed = inner.text_edit(node_id);
    let has_preedit = ed.is_some_and(|e| !e.ime_state.preedit.is_empty());
    let has_placeholder = ed.is_some_and(|e| !e.placeholder.is_empty());
    let has_rich = inner
        .dom
        .sparse()
        .rich_spans
        .get(&node_id)
        .is_some_and(|s| !s.is_empty());
    let has_text = !n.text.is_empty()
        || has_rich
        || has_preedit
        || has_placeholder
        || n.role.is_text_editable();
    let showing_placeholder = n.text.is_empty() && !has_rich && !has_preedit && has_placeholder;
    (has_text, showing_placeholder)
}

#[derive(Clone, Copy)]
pub(super) struct NodeScrollState {
    pub(super) inherited: (f32, f32),
    pub(super) self_offset: (f32, f32),
    pub(super) max_scroll_y: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct NodeTextFlags(u8);

impl NodeTextFlags {
    pub(super) const EMPTY: Self = Self(0);
    pub(super) const HAS_TEXT: Self = Self(1 << 0);
    pub(super) const SHOWING_PLACEHOLDER: Self = Self(1 << 1);
    pub(super) const IS_FOCUSED: Self = Self(1 << 2);

    pub(super) const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }

    pub(super) const fn has_text(self) -> bool {
        self.0 & Self::HAS_TEXT.0 != 0
    }

    pub(super) const fn showing_placeholder(self) -> bool {
        self.0 & Self::SHOWING_PLACEHOLDER.0 != 0
    }

    pub(super) const fn is_focused(self) -> bool {
        self.0 & Self::IS_FOCUSED.0 != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NodePaintFrame {
    pub(super) node_id: NodeId,
    pub(super) layout: krui_style::LayoutStyle,
    pub(super) effective_paint: krui_style::PaintStyle,
    pub(super) role: SemanticRole,
    pub(super) world_rect: LayoutRect,
    pub(super) draw_rect: LayoutRect,
    pub(super) self_visible: bool,
    pub(super) child_len: usize,
    pub(super) scroll: NodeScrollState,
    pub(super) flags: NodeTextFlags,
    pub(super) clip: ClipState,
    pub(super) radial_gradient: Option<ResolvedRadialGradient>,
    pub(super) conic_gradient: Option<ResolvedConicGradient>,
    pub(super) effective_transform: Affine2,
    pub(super) effective_opacity: f32,
    pub(super) next_inherited_text_color: Option<Color>,
}

/// Emits backdrop blur onto parent framebuffer before entering an `opacity < 1.0` group layer.
pub(super) fn emit_backdrop_blur_prelayer(f: &mut NodePaintFrame, scene: &mut PaintScene) {
    if f.self_visible && f.effective_paint.backdrop_blur_px > 0.5 {
        let corners = f
            .effective_paint
            .resolve_corner_radii(f.world_rect.width, f.world_rect.height);
        let max_r = corners.into_iter().fold(0.0_f32, f32::max);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: f.world_rect,
            clip: f.clip.rect,
            clip_radius: f.clip.max_radius(),
            clip_radii: f.clip.radii,
            transform: f.effective_transform,
            opacity: f.effective_opacity,
            background_color: Color::TRANSPARENT,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: max_r,
            corner_radii: corners,
            box_shadow: None,
            backdrop_blur_px: f.effective_paint.backdrop_blur_px,
        });
        f.effective_paint.backdrop_blur_px = 0.0;
    }
}

pub(crate) fn resolve_inherited_text_color(
    paint: &krui_style::PaintStyle,
    inherited: Option<Color>,
) -> Option<Color> {
    let eff = if paint.flags.inherits_text_color() {
        inherited.unwrap_or(paint.text_color)
    } else {
        paint.text_color
    };
    if paint.flags.provides_inherited_text_color() {
        Some(eff)
    } else if paint.flags.inherits_text_color() {
        inherited
    } else {
        None
    }
}

fn compute_frame_inherited_text_color(
    effective_paint: &mut krui_style::PaintStyle,
    inherited_text_color: Option<Color>,
) -> Option<Color> {
    if effective_paint.flags.inherits_text_color() {
        if let Some(inh_c) = inherited_text_color {
            effective_paint.text_color = inh_c;
        }
    }
    resolve_inherited_text_color(effective_paint, inherited_text_color)
}
