//! Persistent content-addressed `Weak<ComputedNodeStyle>` interner shared across parents and restyle passes.

use crate::calc_expr::{CssDimValue, DeferredCalc};
use crate::computed_style::ComputedNodeStyle;
use krui_style::{
    Color, Dimension, Edges, GridLinePair, GridPlacementAtom, InsetEdges, OriginAxis,
    StandaloneTransform, TransformLength, TransformListRef, TranslateAxis,
};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};
use std::rc::{Rc, Weak};

const MAX_INTERNED_STYLES: usize = 4096;

struct Fnv1aHasher(u64);

impl Fnv1aHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    #[inline]
    fn new() -> Self {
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

struct IdentityU64Hasher(u64);

impl Hasher for IdentityU64Hasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = Fnv1aHasher::new();
        h.write(bytes);
        self.0 = h.finish();
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = i;
    }
}

#[derive(Default)]
struct IdentityU64BuildHasher;

impl BuildHasher for IdentityU64BuildHasher {
    type Hasher = IdentityU64Hasher;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        IdentityU64Hasher(0)
    }
}

#[derive(Default)]
pub(crate) struct ComputedStyleInterner {
    buckets: HashMap<u64, SmallVec<[Weak<ComputedNodeStyle>; 4]>, IdentityU64BuildHasher>,
    tracked_entries: usize,
}

#[inline]
fn hash_f32(v: f32, h: &mut impl Hasher) {
    let bits = if v == 0.0 { 0_u32 } else { v.to_bits() };
    bits.hash(h);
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
    hash_f32(e.top, h);
    hash_f32(e.right, h);
    hash_f32(e.bottom, h);
    hash_f32(e.left, h);
}

#[inline]
fn hash_color(c: Color, h: &mut impl Hasher) {
    u32::from_le_bytes([c.r, c.g, c.b, c.a]).hash(h);
}

fn hash_inset(i: InsetEdges, h: &mut impl Hasher) {
    hash_dim(i.top, h);
    hash_dim(i.right, h);
    hash_dim(i.bottom, h);
    hash_dim(i.left, h);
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

fn hash_transform_len(l: TransformLength, h: &mut impl Hasher) {
    hash_f32(l.px, h);
    hash_f32(l.pct, h);
    l.calc.0.hash(h);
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
        TransformListRef::Ephemeral { slot, gen } => {
            slot.hash(h);
            gen.hash(h);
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
            TranslateAxis::CalcExpr(c) => c.0.hash(h),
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
            OriginAxis::CalcExpr(c) => c.0.hash(h),
        }
    }
    st.perspective_px.is_some().hash(h);
    if let Some(p) = st.perspective_px {
        hash_f32(p, h);
    }
    st.preserve_3d.hash(h);
    st.backface_visible.hash(h);
}

fn hash_layout_fields(s: &ComputedNodeStyle, h: &mut impl Hasher) {
    let l = &s.layout;
    std::mem::discriminant(&l.display).hash(h);
    std::mem::discriminant(&l.position).hash(h);
    std::mem::discriminant(&l.flex_direction).hash(h);
    std::mem::discriminant(&l.justify_content).hash(h);
    std::mem::discriminant(&l.align_items).hash(h);
    hash_dim(l.width, h);
    hash_dim(l.height, h);
    hash_dim(l.min_width, h);
    hash_dim(l.min_height, h);
    hash_dim(l.max_width, h);
    hash_dim(l.max_height, h);
    hash_dim(l.flex_basis, h);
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

fn hash_paint_text_fields(s: &ComputedNodeStyle, h: &mut impl Hasher) {
    let p = &s.paint;
    hash_color(p.background_color, h);
    hash_color(p.text_color, h);
    hash_color(p.border_color, h);
    hash_color(p.outline_color, h);
    hash_f32(p.outline_width, h);
    hash_f32(p.border_radius, h);
    hash_f32(p.opacity, h);
    std::mem::discriminant(&p.cursor).hash(h);
    p.box_shadow.is_some().hash(h);
    p.shadow_stack.len.hash(h);
    hash_f32(p.backdrop_blur_px, h);
    hash_f32(p.border_width, h);
    hash_f32(p.raw_border_width, h);
    p.border_style_mask.hash(h);
    hash_f32(p.transform.translate_x, h);
    hash_f32(p.transform.translate_y, h);
    hash_f32(p.transform.scale_x, h);
    hash_f32(p.transform.scale_y, h);
    hash_f32(p.transform.rotate_deg, h);
    hash_transform_list(p.transform_list, h);
    hash_standalone_transform(p.standalone_transform, h);

    let t = &s.text;
    hash_f32(t.font_size, h);
    t.font_weight.hash(h);
    t.italic.hash(h);
    hash_f32(t.letter_spacing_px, h);
    std::mem::discriminant(&t.text_align).hash(h);
    std::mem::discriminant(&t.white_space).hash(h);

    let inh = &s.inherited;
    inh.color
        .map(|c| u32::from_le_bytes([c.r, c.g, c.b, c.a]))
        .hash(h);
    hash_f32(inh.font_size_px, h);
    inh.visibility_hidden.hash(h);
    inh.pointer_events_none.hash(h);
    (Rc::as_ptr(&inh.custom_props) as usize).hash(h);
    std::mem::discriminant(&s.content_visibility).hash(h);
    s.has_deferred_calc.hash(h);
    s.border_color_explicit_mask.hash(h);
    s.content.as_deref().hash(h);
}

fn interner_style_eq(a: &ComputedNodeStyle, b: &ComputedNodeStyle) -> bool {
    Rc::ptr_eq(&a.inherited.custom_props, &b.inherited.custom_props)
        && a.layout == b.layout
        && a.paint == b.paint
        && a.text == b.text
        && super::damage::inherited_visually_eq(&a.inherited, &b.inherited)
        && a.container == b.container
        && a.content_visibility == b.content_visibility
        && a.contain_intrinsic_size == b.contain_intrinsic_size
        && a.deferred == b.deferred
        && a.has_deferred_calc == b.has_deferred_calc
        && a.border_color_explicit_mask == b.border_color_explicit_mask
        && a.transition_lh == b.transition_lh
        && a.animation_lh == b.animation_lh
        && a.content == b.content
        && a.selection_bg == b.selection_bg
        && a.selection_fg == b.selection_fg
        && a.placeholder_color == b.placeholder_color
        && a.placeholder_opacity == b.placeholder_opacity
}

pub(super) fn hash_computed_style(s: &ComputedNodeStyle) -> u64 {
    let mut h = Fnv1aHasher::new();
    hash_layout_fields(s, &mut h);
    hash_paint_text_fields(s, &mut h);
    h.finish()
}

impl ComputedStyleInterner {
    pub(super) fn intern(&mut self, candidate: ComputedNodeStyle) -> Rc<ComputedNodeStyle> {
        let hash = hash_computed_style(&candidate);
        if let Some(list) = self.buckets.get_mut(&hash) {
            let mut i = 0;
            while i < list.len() {
                if let Some(rc) = list[i].upgrade() {
                    if interner_style_eq(&rc, &candidate) {
                        return rc;
                    }
                    i += 1;
                } else {
                    drop(list.swap_remove(i));
                    self.tracked_entries = self.tracked_entries.saturating_sub(1);
                }
            }
            if list.is_empty() {
                self.buckets.remove(&hash);
            }
        }
        let rc = Rc::new(candidate);
        if self.tracked_entries >= MAX_INTERNED_STYLES {
            self.prune_dead();
        }
        if self.tracked_entries < MAX_INTERNED_STYLES {
            self.buckets
                .entry(hash)
                .or_default()
                .push(Rc::downgrade(&rc));
            self.tracked_entries += 1;
        }
        rc
    }

    pub(super) fn prune_dead(&mut self) {
        let mut live = 0_usize;
        self.buckets.retain(|_, list| {
            list.retain(|w| w.strong_count() > 0);
            live += list.len();
            !list.is_empty()
        });
        self.tracked_entries = live;
        if self.buckets.capacity() > 256 && self.buckets.len() * 4 < self.buckets.capacity() {
            self.buckets.shrink_to((self.buckets.len() * 2).max(64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CssDomMutation, CssEngine, DeviceConfig, StyleSheetOrigin};

    fn interner_live_count(eng: &CssEngine) -> usize {
        eng.restyle
            .interner
            .buckets
            .values()
            .flat_map(|list| list.iter())
            .filter(|w| w.strong_count() > 0)
            .count()
    }

    #[test]
    fn children_under_different_parents_share_computed_and_compiled_styles_and_prune() {
        let mut eng = CssEngine::new(DeviceConfig::default());
        eng.add_stylesheet(
            StyleSheetOrigin::Author,
            ".card-a { background: #111827; padding: 8px; } \
             .card-b { background: #1f2937; padding: 12px; } \
             .badge { background: #22c55e; padding: 4px 8px; }",
        );
        let root = eng.alloc_element("div");
        eng.set_root_element(root);
        let card_a = eng.alloc_element("div");
        let card_b = eng.alloc_element("div");
        let badge_a = eng.alloc_element("span");
        let badge_b = eng.alloc_element("span");
        for (p, c) in [
            (root, card_a),
            (root, card_b),
            (card_a, badge_a),
            (card_b, badge_b),
        ] {
            eng.apply_mutation(CssDomMutation::AppendChild {
                parent: p,
                child: c,
            });
        }
        for (n, cls) in [
            (card_a, "card-a"),
            (card_b, "card-b"),
            (badge_a, "badge"),
            (badge_b, "badge"),
        ] {
            eng.apply_mutation(CssDomMutation::SetClasses {
                node: n,
                classes: vec![cls.to_owned()],
            });
        }
        drop(eng.restyle());

        let comp_a = eng.computed_style_borrowed(badge_a).expect("badge_a");
        let comp_b = eng.computed_style_borrowed(badge_b).expect("badge_b");
        assert!(
            std::ptr::eq(comp_a, comp_b),
            "identical child styles under different parents must share ComputedNodeStyle"
        );
        let (compiled_a, _, _) = eng.lowered_compiled_style(badge_a).expect("compiled_a");
        let (compiled_b, _, _) = eng.lowered_compiled_style(badge_b).expect("compiled_b");
        assert!(
            Rc::ptr_eq(&compiled_a, &compiled_b),
            "shared ComputedNodeStyle must share lowered CompiledStyle"
        );
        drop((compiled_a, compiled_b));

        assert!(interner_live_count(&eng) > 0);
        eng.apply_mutation(CssDomMutation::DisposeSubtree(root));
        eng.compact_after_unmount();
        assert_eq!(interner_live_count(&eng), 0);
    }

    #[test]
    fn interner_distinguishes_custom_props_and_coalesces_signed_zero() {
        let mut interner = ComputedStyleInterner::default();
        let mut s1 = ComputedNodeStyle::default();
        let mut s2 = ComputedNodeStyle::default();
        s2.inherited.custom_props = Rc::clone(&s1.inherited.custom_props);
        s1.layout.gap = 0.0;
        s2.layout.gap = -0.0;
        let rc1 = interner.intern(s1);
        let rc2 = interner.intern(s2);
        assert!(Rc::ptr_eq(&rc1, &rc2));

        let mut cp_a = crate::custom_props::CustomPropMap::new();
        cp_a.insert("--x".to_owned(), Some("1".to_owned()));
        let mut cp_b = crate::custom_props::CustomPropMap::new();
        cp_b.insert("--x".to_owned(), Some("2".to_owned()));
        let mut s3 = ComputedNodeStyle::default();
        s3.inherited.custom_props = Rc::new(cp_a);
        let mut s4 = ComputedNodeStyle::default();
        s4.inherited.custom_props = Rc::new(cp_b);
        let rc3 = interner.intern(s3);
        let rc4 = interner.intern(s4);
        assert!(!Rc::ptr_eq(&rc3, &rc4));
        assert_eq!(
            rc3.inherited.custom_props.get("--x"),
            Some(&Some("1".to_owned()))
        );
        assert_eq!(
            rc4.inherited.custom_props.get("--x"),
            Some(&Some("2".to_owned()))
        );
    }

    #[test]
    fn hash_computed_style_separates_inset_min_width_grid_and_transforms() {
        let base = ComputedNodeStyle::default();
        let h_base = hash_computed_style(&base);

        let mut s_inset = base.clone();
        s_inset.layout.inset.top = Dimension::Px(12.0);
        assert_ne!(hash_computed_style(&s_inset), h_base);

        let mut s_min_w = base.clone();
        s_min_w.layout.min_width = Dimension::Px(48.0);
        assert_ne!(hash_computed_style(&s_min_w), h_base);

        let mut s_grid = base.clone();
        s_grid.layout.grid_column.start = GridPlacementAtom::Line(2);
        assert_ne!(hash_computed_style(&s_grid), h_base);

        let mut s_tl = base.clone();
        s_tl.paint.transform_list =
            TransformListRef::Translate2d(TransformLength::px(10.0), TransformLength::ZERO);
        assert_ne!(hash_computed_style(&s_tl), h_base);

        let mut s_st = base;
        s_st.paint.standalone_transform.rotate_deg = 15.0;
        assert_ne!(hash_computed_style(&s_st), h_base);
    }
}
