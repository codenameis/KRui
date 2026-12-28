//! Exhaustive FNV-1a hashing for [`krui_style::PaintStyle`], transforms, gradients, shadows, and clips.

use krui_style::{
    AnimationListRef, AnimationSpec, BoxShadow, ClipCoord, ClipPathCmd, ClipRadius, ClipShape,
    Color, ConicGradient, CssFilterEffect, LinearGradient, OriginAxis, PaintStyle, RadialCoord,
    RadialGradient, StandaloneTransform, StaticAnimationSpec, TransformLength, TransformListRef,
    TransitionClause, TransitionSpec, TranslateAxis,
};
use std::hash::{Hash, Hasher};

#[inline]
pub(super) fn hash_f32(v: f32, h: &mut impl Hasher) {
    let bits = if v == 0.0 { 0_u32 } else { v.to_bits() };
    bits.hash(h);
}

#[inline]
pub(super) fn hash_opt_f32(v: Option<f32>, h: &mut impl Hasher) {
    v.is_some().hash(h);
    if let Some(x) = v {
        hash_f32(x, h);
    }
}

#[inline]
pub(super) fn hash_color(c: Color, h: &mut impl Hasher) {
    u32::from_le_bytes([c.r, c.g, c.b, c.a]).hash(h);
}

#[inline]
pub(super) fn hash_opt_color(c: Option<Color>, h: &mut impl Hasher) {
    c.is_some().hash(h);
    if let Some(col) = c {
        hash_color(col, h);
    }
}

fn hash_radial_coord(rc: RadialCoord, h: &mut impl Hasher) {
    std::mem::discriminant(&rc).hash(h);
    match rc {
        RadialCoord::Percent(v)
        | RadialCoord::Px(v)
        | RadialCoord::PointerLatched { fallback_pct: v }
        | RadialCoord::PointerHover { fallback_pct: v } => hash_f32(v, h),
    }
}

fn hash_box_shadow(sh: BoxShadow, h: &mut impl Hasher) {
    hash_f32(sh.offset_x, h);
    hash_f32(sh.offset_y, h);
    hash_f32(sh.blur_radius, h);
    hash_f32(sh.spread_radius, h);
    hash_color(sh.color, h);
    sh.inset.hash(h);
}

fn hash_linear_grad(lg: LinearGradient, h: &mut impl Hasher) {
    hash_f32(lg.angle_deg, h);
    hash_color(lg.start_color, h);
    hash_color(lg.end_color, h);
    hash_opt_color(lg.mid_color, h);
    for pos in lg.stop_positions {
        hash_f32(pos, h);
    }
    lg.extra_stops.cache_key().hash(h);
    lg.repeating.hash(h);
}

fn hash_radial_grad(rg: RadialGradient, h: &mut impl Hasher) {
    hash_radial_coord(rg.center_x, h);
    hash_radial_coord(rg.center_y, h);
    rg.is_circle.hash(h);
    hash_f32(rg.size_scale_x, h);
    hash_f32(rg.size_scale_y, h);
    hash_color(rg.inner_color, h);
    hash_color(rg.outer_color, h);
    hash_f32(rg.inner_stop, h);
    hash_f32(rg.outer_stop, h);
    rg.extra_stops.cache_key().hash(h);
    rg.repeating.hash(h);
}

fn hash_conic_grad(cg: ConicGradient, h: &mut impl Hasher) {
    hash_f32(cg.from_angle_deg, h);
    hash_radial_coord(cg.center_x, h);
    hash_radial_coord(cg.center_y, h);
    cg.stops.cache_key().hash(h);
    cg.repeating.hash(h);
}

fn hash_filter(f: CssFilterEffect, h: &mut impl Hasher) {
    for v in [
        f.invert,
        f.grayscale,
        f.brightness,
        f.contrast,
        f.saturate,
        f.sepia,
        f.opacity,
        f.blur_px,
    ] {
        hash_f32(v, h);
    }
}

fn hash_clip_coord(c: ClipCoord, h: &mut impl Hasher) {
    hash_f32(c.px, h);
    hash_f32(c.frac, h);
}

fn hash_clip_radius(r: ClipRadius, h: &mut impl Hasher) {
    std::mem::discriminant(&r).hash(h);
    if let ClipRadius::Length(c) = r {
        hash_clip_coord(c, h);
    }
}

fn hash_clip_shape(cs: ClipShape, h: &mut impl Hasher) {
    std::mem::discriminant(&cs).hash(h);
    match cs {
        ClipShape::Polygon { fill_rule, points } => {
            std::mem::discriminant(&fill_rule).hash(h);
            points.with_coords(|coords| {
                coords.len().hash(h);
                for &c in coords {
                    hash_clip_coord(c, h);
                }
            });
        }
        ClipShape::Path { fill_rule, cmds } => {
            std::mem::discriminant(&fill_rule).hash(h);
            cmds.with_cmds(|slice| {
                slice.len().hash(h);
                for &cmd in slice {
                    std::mem::discriminant(&cmd).hash(h);
                    match cmd {
                        ClipPathCmd::MoveTo(x, y) | ClipPathCmd::LineTo(x, y) => {
                            hash_f32(x, h);
                            hash_f32(y, h);
                        }
                        ClipPathCmd::QuadTo(x1, y1, x, y) => {
                            for v in [x1, y1, x, y] {
                                hash_f32(v, h);
                            }
                        }
                        ClipPathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                            for v in [x1, y1, x2, y2, x, y] {
                                hash_f32(v, h);
                            }
                        }
                        ClipPathCmd::Close => {}
                    }
                }
            });
        }
        ClipShape::Circle { cx, cy, radius } => {
            hash_clip_coord(cx, h);
            hash_clip_coord(cy, h);
            hash_clip_radius(radius, h);
        }
        ClipShape::Ellipse { cx, cy, rx, ry } => {
            hash_clip_coord(cx, h);
            hash_clip_coord(cy, h);
            hash_clip_radius(rx, h);
            hash_clip_radius(ry, h);
        }
        ClipShape::Inset {
            top,
            right,
            bottom,
            left,
            radii,
        } => {
            for c in [top, right, bottom, left] {
                hash_clip_coord(c, h);
            }
            for r in radii {
                hash_f32(r, h);
            }
        }
    }
}

fn hash_clause(c: TransitionClause, h: &mut impl Hasher) {
    c.mask.0.hash(h);
    c.layout_mask.0.hash(h);
    c.duration_ms.hash(h);
    c.delay_ms.hash(h);
    c.curve.hash_bits(h);
}

fn hash_transition(t: TransitionSpec, h: &mut impl Hasher) {
    t.mask.0.hash(h);
    t.layout_mask.0.hash(h);
    t.duration_ms.hash(h);
    t.delay_ms.hash(h);
    t.curve.hash_bits(h);
    t.clause_count.hash(h);
    let len = (t.clause_count as usize).min(t.clauses.len());
    for &c in &t.clauses[..len] {
        hash_clause(c, h);
    }
    t.extra.with_extra(|slice| {
        slice.len().hash(h);
        for &c in slice {
            hash_clause(c, h);
        }
    });
    t.explicit_props.hash(h);
}

struct AnimHashView<'a> {
    name: &'a str,
    duration_ms: u32,
    delay_ms: i32,
    timing: krui_style::TransitionCurve,
    iterations: Option<f32>,
    direction: krui_style::AnimationDirection,
    fill_mode: krui_style::AnimationFillMode,
    paused: bool,
}

fn hash_anim_view(a: AnimHashView<'_>, h: &mut impl Hasher) {
    a.name.hash(h);
    a.duration_ms.hash(h);
    a.delay_ms.hash(h);
    a.timing.hash_bits(h);
    hash_opt_f32(a.iterations, h);
    std::mem::discriminant(&a.direction).hash(h);
    std::mem::discriminant(&a.fill_mode).hash(h);
    a.paused.hash(h);
}

fn hash_static_anim(a: &StaticAnimationSpec, h: &mut impl Hasher) {
    hash_anim_view(
        AnimHashView {
            name: a.name,
            duration_ms: a.duration_ms,
            delay_ms: a.delay_ms,
            timing: a.timing,
            iterations: a.iterations,
            direction: a.direction,
            fill_mode: a.fill_mode,
            paused: a.paused,
        },
        h,
    );
}

fn hash_owned_anim(a: &AnimationSpec, h: &mut impl Hasher) {
    hash_anim_view(
        AnimHashView {
            name: &a.name,
            duration_ms: a.duration_ms,
            delay_ms: a.delay_ms,
            timing: a.timing,
            iterations: a.iterations,
            direction: a.direction,
            fill_mode: a.fill_mode,
            paused: a.paused,
        },
        h,
    );
}

fn hash_anim_list(list: AnimationListRef, h: &mut impl Hasher) {
    match list {
        AnimationListRef::Empty => 0_usize.hash(h),
        AnimationListRef::Static(items) => {
            items.len().hash(h);
            for a in items {
                hash_static_anim(a, h);
            }
        }
        AnimationListRef::Interned(_) => {
            let found = list.with_interned(|items| {
                items.len().hash(h);
                for a in items {
                    hash_owned_anim(a, h);
                }
            });
            if found.is_none() {
                0_usize.hash(h);
            }
        }
    }
}

fn hash_transform_len(l: TransformLength, h: &mut impl Hasher) {
    hash_f32(l.px, h);
    hash_f32(l.pct, h);
    l.calc.hash(h);
}

fn hash_transform_list(tl: TransformListRef, h: &mut impl Hasher) {
    std::mem::discriminant(&tl).hash(h);
    match tl {
        TransformListRef::Empty => {}
        TransformListRef::Static(ops) => {
            (ops.as_ptr() as usize).hash(h);
            ops.len().hash(h);
        }
        TransformListRef::Translate2d(tx, ty) => {
            hash_transform_len(tx, h);
            hash_transform_len(ty, h);
        }
        TransformListRef::Trs2d {
            ops_mask,
            tx,
            ty,
            rot_deg,
            sx,
            sy,
        } => {
            ops_mask.hash(h);
            hash_transform_len(tx, h);
            hash_transform_len(ty, h);
            hash_f32(rot_deg, h);
            hash_f32(sx, h);
            hash_f32(sy, h);
        }
        TransformListRef::Matrix2d(m) => {
            for v in m {
                hash_f32(v, h);
            }
        }
        TransformListRef::Interned(idx) => idx.hash(h),
        TransformListRef::Ephemeral { slot, generation } => {
            slot.hash(h);
            generation.hash(h);
        }
    }
}

fn hash_standalone_transform(st: StandaloneTransform, h: &mut impl Hasher) {
    for tx in [st.translate_x, st.translate_y] {
        std::mem::discriminant(&tx).hash(h);
        match tx {
            TranslateAxis::Px(v) | TranslateAxis::Percent(v) => hash_f32(v, h),
            TranslateAxis::Calc { px, pct } => {
                hash_f32(px, h);
                hash_f32(pct, h);
            }
            TranslateAxis::CalcExpr(c) => c.hash(h),
        }
    }
    hash_f32(st.rotate_deg, h);
    hash_f32(st.scale_x, h);
    hash_f32(st.scale_y, h);
    for oa in [
        st.origin_x,
        st.origin_y,
        st.perspective_origin_x,
        st.perspective_origin_y,
    ] {
        std::mem::discriminant(&oa).hash(h);
        match oa {
            OriginAxis::Px(v) | OriginAxis::Percent(v) => hash_f32(v, h),
            OriginAxis::Calc { px, pct } => {
                hash_f32(px, h);
                hash_f32(pct, h);
            }
            OriginAxis::CalcExpr(c) => c.hash(h),
        }
    }
    hash_opt_f32(st.perspective_px, h);
    st.preserve_3d.hash(h);
    st.backface_visible.hash(h);
}

pub(super) fn hash_paint_fields(p: &PaintStyle, h: &mut impl Hasher) {
    hash_paint_box_and_border(p, h);
    hash_paint_effects_and_bg(p, h);
}

fn hash_paint_box_and_border(p: &PaintStyle, h: &mut impl Hasher) {
    hash_color(p.background_color, h);
    if let Some(lg) = p.background_gradient {
        true.hash(h);
        hash_linear_grad(lg, h);
    } else {
        false.hash(h);
    }
    hash_color(p.text_color, h);
    hash_color(p.border_color, h);
    hash_f32(p.border_width, h);
    hash_f32(p.raw_border_width, h);
    p.border_style_mask.hash(h);
    p.corner_radii_pct_mask.hash(h);
    p.bg_size_px_mask.hash(h);
    hash_f32(p.border_radius, h);
    for r in p.corner_radii.to_array() {
        hash_f32(r, h);
    }
    hash_opt_f32(p.border_bottom_override, h);
    if let Some(sides) = p.border_side_colors {
        true.hash(h);
        for c in sides {
            hash_color(c, h);
        }
    } else {
        false.hash(h);
    }
    hash_f32(p.outline_width, h);
    hash_f32(p.outline_offset, h);
    hash_color(p.outline_color, h);
    hash_f32(p.opacity, h);
    for v in [
        p.transform.translate_x,
        p.transform.translate_y,
        p.transform.scale_x,
        p.transform.scale_y,
        p.transform.rotate_deg,
    ] {
        hash_f32(v, h);
    }
}

fn hash_paint_effects_and_bg(p: &PaintStyle, h: &mut impl Hasher) {
    for sh_opt in [p.box_shadow, p.secondary_shadow] {
        sh_opt.is_some().hash(h);
        if let Some(sh) = sh_opt {
            hash_box_shadow(sh, h);
        }
    }
    hash_transition(p.transition, h);
    hash_f32(p.backdrop_blur_px, h);
    hash_filter(p.filter, h);
    p.clip_path.is_some().hash(h);
    if let Some(cs) = p.clip_path {
        hash_clip_shape(cs, h);
    }
    p.user_select.hash(h);
    p.cursor.hash(h);
    p.object_fit.hash(h);
    hash_opt_color(p.caret_color, h);
    hash_opt_color(p.selection_background, h);
    hash_opt_color(p.selection_color, h);
    hash_opt_color(p.placeholder_color, h);
    hash_f32(p.placeholder_opacity, h);
    hash_opt_color(p.accent_color, h);
    p.scrollbar_color.is_some().hash(h);
    if let Some((thumb, track)) = p.scrollbar_color {
        hash_color(thumb, h);
        hash_color(track, h);
    }
    p.radial_gradient.is_some().hash(h);
    if let Some(rg) = p.radial_gradient {
        hash_radial_grad(rg, h);
    }
    p.conic_gradient.is_some().hash(h);
    if let Some(cg) = p.conic_gradient {
        hash_conic_grad(cg, h);
    }
    p.bg_size_scale.is_some().hash(h);
    if let Some((sx, sy)) = p.bg_size_scale {
        hash_f32(sx, h);
        hash_f32(sy, h);
    }
    p.bg_position.is_some().hash(h);
    if let Some((px, py)) = p.bg_position {
        hash_radial_coord(px, h);
        hash_radial_coord(py, h);
    }
    p.flags.hash(h);
    p.shadow_stack.len.hash(h);
    for &sh in p.shadow_stack.as_slice() {
        hash_box_shadow(sh, h);
    }
    hash_standalone_transform(p.standalone_transform, h);
    hash_transform_list(p.transform_list, h);
    hash_anim_list(p.animations, h);
}
