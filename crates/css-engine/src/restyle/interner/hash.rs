//! Exhaustive FNV-1a hashing for [`crate::computed_style::ComputedNodeStyle`] interning.

use super::hash_paint::hash_paint_fields;
use crate::calc_expr::{CssDimValue, DeferredCalc};
use crate::computed_style::{AnimationLonghands, ComputedNodeStyle, TransitionLonghands};
use krui_style::{
    Color, ContainIntrinsicAxis, Dimension, Edges, FontVariationList, GridLinePair,
    GridPlacementAtom, InheritedTextProps, InsetEdges, LineHeight,
};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

pub(super) struct Fnv1aHasher(u64);

impl Fnv1aHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    #[inline]
    pub(super) fn new() -> Self {
        Self(Self::OFFSET)
    }

    #[inline]
    fn mix(&mut self, v: u64) {
        self.0 ^= v;
        self.0 = self.0.wrapping_mul(Self::PRIME);
    }
}

impl Hasher for Fnv1aHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.mix(u64::from(b));
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(u64::from(i));
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.mix(u64::from(i));
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.mix(u64::from(i));
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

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

#[inline]
fn hash_dim(d: Dimension, h: &mut impl Hasher) {
    std::mem::discriminant(&d).hash(h);
    match d {
        Dimension::Auto => {}
        Dimension::Px(v) | Dimension::Percent(v) => hash_f32(v, h),
    }
}

#[inline]
fn hash_edges(e: Edges, h: &mut impl Hasher) {
    for v in [e.top, e.right, e.bottom, e.left] {
        hash_f32(v, h);
    }
}

fn hash_inset(i: InsetEdges, h: &mut impl Hasher) {
    for d in [i.top, i.right, i.bottom, i.left] {
        hash_dim(d, h);
    }
}

fn hash_line_height(lh: LineHeight, h: &mut impl Hasher) {
    std::mem::discriminant(&lh).hash(h);
    match lh {
        LineHeight::Normal => {}
        LineHeight::Factor(v) | LineHeight::Px(v) => hash_f32(v, h),
        LineHeight::FontRelative {
            em_factor,
            px_offset,
        } => {
            hash_f32(em_factor, h);
            hash_f32(px_offset, h);
        }
    }
}

fn hash_variations(vars: FontVariationList, h: &mut impl Hasher) {
    vars.len.hash(h);
    for v in vars.as_slice() {
        v.tag.hash(h);
        hash_f32(v.value, h);
    }
}

fn hash_grid_pair(pair: GridLinePair, h: &mut impl Hasher) {
    for atom in [pair.start, pair.end] {
        std::mem::discriminant(&atom).hash(h);
        match atom {
            GridPlacementAtom::Auto => {}
            GridPlacementAtom::Line(v) => v.hash(h),
            GridPlacementAtom::Span(v) => v.hash(h),
        }
    }
}

fn hash_deferred_calc(c: &DeferredCalc, h: &mut impl Hasher) {
    std::mem::discriminant(c).hash(h);
    match c {
        DeferredCalc::Px(v) | DeferredCalc::PctFraction(v) => hash_f32(*v, h),
        DeferredCalc::Add(a, b) | DeferredCalc::Sub(a, b) => {
            hash_deferred_calc(a, h);
            hash_deferred_calc(b, h);
        }
        DeferredCalc::Mul(a, k) => {
            hash_deferred_calc(a, h);
            hash_f32(*k, h);
        }
        DeferredCalc::Min(items) | DeferredCalc::Max(items) => {
            items.len().hash(h);
            for item in items {
                hash_deferred_calc(item, h);
            }
        }
        DeferredCalc::Clamp(lo, val, hi) => {
            hash_deferred_calc(lo, h);
            hash_deferred_calc(val, h);
            hash_deferred_calc(hi, h);
        }
    }
}

fn hash_css_dim(d: &CssDimValue, h: &mut impl Hasher) {
    std::mem::discriminant(d).hash(h);
    match d {
        CssDimValue::Auto | CssDimValue::None => {}
        CssDimValue::Px(v) | CssDimValue::Percent(v) => hash_f32(*v, h),
        CssDimValue::Calc(expr) => hash_deferred_calc(expr, h),
    }
}

fn hash_intrinsic_axis(a: ContainIntrinsicAxis, h: &mut impl Hasher) {
    std::mem::discriminant(&a).hash(h);
    match a {
        ContainIntrinsicAxis::None => {}
        ContainIntrinsicAxis::Length(v) | ContainIntrinsicAxis::AutoLength(v) => hash_f32(v, h),
    }
}

fn hash_transition_lh(lh: &TransitionLonghands, h: &mut impl Hasher) {
    lh.properties.is_some().hash(h);
    if let Some(props) = &lh.properties {
        props.len().hash(h);
        for (pm, lm) in props {
            pm.0.hash(h);
            lm.0.hash(h);
        }
    }
    lh.durations_ms.hash(h);
    lh.delays_ms.hash(h);
    lh.curves.is_some().hash(h);
    if let Some(curves) = &lh.curves {
        curves.len().hash(h);
        for c in curves {
            c.hash_bits(h);
        }
    }
}

fn hash_animation_lh(lh: &AnimationLonghands, h: &mut impl Hasher) {
    lh.names.hash(h);
    lh.durations_ms.hash(h);
    lh.delays_ms.hash(h);
    lh.curves.is_some().hash(h);
    if let Some(curves) = &lh.curves {
        curves.len().hash(h);
        for c in curves {
            c.hash_bits(h);
        }
    }
    lh.iterations.is_some().hash(h);
    if let Some(iters) = &lh.iterations {
        iters.len().hash(h);
        for &it in iters {
            hash_opt_f32(it, h);
        }
    }
    lh.directions.is_some().hash(h);
    if let Some(dirs) = &lh.directions {
        dirs.len().hash(h);
        for d in dirs {
            std::mem::discriminant(d).hash(h);
        }
    }
    lh.fill_modes.is_some().hash(h);
    if let Some(modes) = &lh.fill_modes {
        modes.len().hash(h);
        for m in modes {
            std::mem::discriminant(m).hash(h);
        }
    }
    lh.play_states.hash(h);
}

fn hash_inherited_text(t: &InheritedTextProps, h: &mut impl Hasher) {
    hash_opt_color(t.color, h);
    hash_opt_f32(t.font_size, h);
    t.font_weight.hash(h);
    t.line_height.is_some().hash(h);
    if let Some(lh) = t.line_height {
        hash_line_height(lh, h);
    }
    t.font_family.hash(h);
    t.text_align.map(|a| std::mem::discriminant(&a)).hash(h);
    t.direction.map(|d| std::mem::discriminant(&d)).hash(h);
    t.text_box_edge.hash(h);
    t.variations.is_some().hash(h);
    if let Some(v) = t.variations {
        hash_variations(v, h);
    }
    t.italic.hash(h);
    hash_opt_f32(t.letter_spacing_px, h);
    t.white_space.map(|w| std::mem::discriminant(&w)).hash(h);
    t.word_break.map(|w| std::mem::discriminant(&w)).hash(h);
    t.overflow_wrap.map(|w| std::mem::discriminant(&w)).hash(h);
    hash_opt_color(t.caret_color, h);
    t.caret_uses_current_color.hash(h);
    hash_opt_color(t.selection_background, h);
    hash_opt_color(t.selection_color, h);
    t.accent_color.is_some().hash(h);
    if let Some(c) = t.accent_color {
        hash_opt_color(c, h);
    }
    t.author_accent_color.hash(h);
    t.scrollbar_color.is_some().hash(h);
    if let Some(pair) = t.scrollbar_color {
        pair.is_some().hash(h);
        if let Some((thumb, track)) = pair {
            hash_color(thumb, h);
            hash_color(track, h);
        }
    }
}

fn hash_layout_fields(s: &ComputedNodeStyle, h: &mut impl Hasher) {
    let l = &s.layout;
    std::mem::discriminant(&l.display).hash(h);
    std::mem::discriminant(&l.position).hash(h);
    std::mem::discriminant(&l.flex_direction).hash(h);
    std::mem::discriminant(&l.justify_content).hash(h);
    std::mem::discriminant(&l.align_items).hash(h);
    for d in [
        l.width,
        l.height,
        l.min_width,
        l.min_height,
        l.max_width,
        l.max_height,
        l.flex_basis,
    ] {
        hash_dim(d, h);
    }
    hash_inset(l.inset, h);
    hash_grid_pair(l.grid_column, h);
    hash_grid_pair(l.grid_row, h);
    hash_edges(l.padding, h);
    hash_edges(l.margin, h);
    hash_f32(l.gap, h);
    hash_f32(l.border_width, h);
    l.z_index.hash(h);
    l.has_z_index.hash(h);
    hash_f32(l.flex_grow, h);
    hash_f32(l.flex_shrink, h);
    std::mem::discriminant(&l.overflow).hash(h);
    l.overflow_x.map(|m| std::mem::discriminant(&m)).hash(h);
    l.overflow_y.map(|m| std::mem::discriminant(&m)).hash(h);
    s.deferred.is_some().hash(h);
    if let Some(d) = s.deferred.as_deref() {
        for dim in [
            &d.width,
            &d.height,
            &d.min_width,
            &d.min_height,
            &d.max_width,
            &d.max_height,
            &d.flex_basis,
        ] {
            hash_css_dim(dim, h);
        }
        for arr in [&d.inset, &d.margin, &d.padding] {
            for dim in arr {
                hash_css_dim(dim, h);
            }
        }
    }
}

pub(super) fn hash_computed_style(s: &ComputedNodeStyle) -> u64 {
    let mut h = Fnv1aHasher::new();
    hash_layout_fields(s, &mut h);
    hash_paint_fields(&s.paint, &mut h);

    let t = &s.text;
    hash_f32(t.font_size, &mut h);
    t.font_weight.hash(&mut h);
    hash_line_height(t.line_height, &mut h);
    t.font_family.hash(&mut h);
    std::mem::discriminant(&t.text_align).hash(&mut h);
    std::mem::discriminant(&t.text_align_origin).hash(&mut h);
    std::mem::discriminant(&t.direction).hash(&mut h);
    t.text_box_trim.hash(&mut h);
    t.text_box_edge.hash(&mut h);
    hash_variations(t.variations, &mut h);
    t.italic.hash(&mut h);
    hash_f32(t.letter_spacing_px, &mut h);
    std::mem::discriminant(&t.white_space).hash(&mut h);
    std::mem::discriminant(&t.word_break).hash(&mut h);
    std::mem::discriminant(&t.overflow_wrap).hash(&mut h);
    t.text_overflow_ellipsis.hash(&mut h);
    t.line_clamp.hash(&mut h);

    let inh = &s.inherited;
    hash_opt_color(inh.color, &mut h);
    hash_inherited_text(&inh.text, &mut h);
    hash_f32(inh.font_size_px, &mut h);
    inh.visibility_hidden.hash(&mut h);
    inh.pointer_events_none.hash(&mut h);
    inh.cursor.hash(&mut h);
    inh.color_scheme
        .map(|cs| std::mem::discriminant(&cs))
        .hash(&mut h);
    (Rc::as_ptr(&inh.custom_props) as usize).hash(&mut h);

    s.container.inline_size.hash(&mut h);
    s.container.block_size.hash(&mut h);
    s.container.names.hash(&mut h);
    std::mem::discriminant(&s.content_visibility).hash(&mut h);
    hash_intrinsic_axis(s.contain_intrinsic_size.width, &mut h);
    hash_intrinsic_axis(s.contain_intrinsic_size.height, &mut h);
    s.has_deferred_calc.hash(&mut h);
    s.border_color_explicit_mask.hash(&mut h);
    s.transition_lh.is_some().hash(&mut h);
    if let Some(lh) = s.transition_lh.as_deref() {
        hash_transition_lh(lh, &mut h);
    }
    s.animation_lh.is_some().hash(&mut h);
    if let Some(lh) = s.animation_lh.as_deref() {
        hash_animation_lh(lh, &mut h);
    }
    s.content.as_deref().hash(&mut h);
    hash_opt_color(s.selection_bg, &mut h);
    hash_opt_color(s.selection_fg, &mut h);
    hash_opt_color(s.placeholder_color, &mut h);
    hash_f32(s.placeholder_opacity, &mut h);
    hash_opt_f32(s.outline_meta.raw_width, &mut h);
    s.outline_meta.style.hash(&mut h);
    h.finish()
}
