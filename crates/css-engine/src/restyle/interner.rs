//! Persistent content-addressed `Weak<ComputedNodeStyle>` interner shared across parents and restyle passes.

mod hash;
mod hash_paint;
use self::hash::{hash_computed_style, Fnv1aHasher};
use crate::computed_style::ComputedNodeStyle;
use smallvec::SmallVec;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::rc::{Rc, Weak};

const MAX_INTERNED_STYLES: usize = 4096;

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
        && a.outline_meta == b.outline_meta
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
        use krui_style::{
            ClipCoord, ClipFillRule, ClipPolygonRef, ClipShape, Color, Dimension, FontFamilyStack,
            GridPlacementAtom, LineHeight, LinearGradient, TransformLength, TransformListRef,
        };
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

        let mut s_st = base.clone();
        s_st.paint.standalone_transform.rotate_deg = 15.0;
        assert_ne!(hash_computed_style(&s_st), h_base);

        let mut s_grad = base.clone();
        s_grad.paint.background_gradient = Some(LinearGradient::two_stop(
            90.0,
            Color::rgb(255, 0, 0),
            Color::rgb(0, 0, 255),
        ));
        assert_ne!(hash_computed_style(&s_grad), h_base);

        let mut s_filter = base.clone();
        s_filter.paint.filter.blur_px = 4.0;
        assert_ne!(hash_computed_style(&s_filter), h_base);

        let mut s_clip = base.clone();
        s_clip.paint.clip_path = Some(ClipShape::Polygon {
            fill_rule: ClipFillRule::NonZero,
            points: ClipPolygonRef::from_pairs(&[
                (ClipCoord::px(0.0), ClipCoord::px(0.0)),
                (ClipCoord::px(10.0), ClipCoord::px(0.0)),
                (ClipCoord::px(0.0), ClipCoord::px(10.0)),
            ]),
        });
        assert_ne!(hash_computed_style(&s_clip), h_base);

        let mut s_font = base.clone();
        s_font.text.font_family = FontFamilyStack::CosmicMono;
        assert_ne!(hash_computed_style(&s_font), h_base);

        let mut s_lh = base.clone();
        s_lh.text.line_height = LineHeight::Px(24.0);
        assert_ne!(hash_computed_style(&s_lh), h_base);

        let mut s_off = base;
        s_off.paint.outline_offset = 3.0;
        assert_ne!(hash_computed_style(&s_off), h_base);
    }
}
