//! `StyleDamage` classification, visual computed-style equality (ignoring `--*` maps), and cache keys.

use crate::StyleDamage;
use crate::calc_expr::CssDimValue;
use crate::computed_style::{ComputedInherited, ComputedNodeStyle};
use krui_style::{BoxSizing, Dimension};
use std::rc::Rc;

/// Compares all rendered/layout/text fields while ignoring inherited `--*` custom property maps.
pub(crate) fn computed_visually_eq(a: &ComputedNodeStyle, b: &ComputedNodeStyle) -> bool {
    a.layout == b.layout
        && a.paint == b.paint
        && a.text == b.text
        && inherited_visually_eq(&a.inherited, &b.inherited)
        && a.container == b.container
        && a.content_visibility == b.content_visibility
        && a.contain_intrinsic_size == b.contain_intrinsic_size
        && a.deferred == b.deferred
        && a.has_deferred_calc == b.has_deferred_calc
        && a.border_color_explicit_mask == b.border_color_explicit_mask
        && a.content == b.content
        && a.selection_bg == b.selection_bg
        && a.selection_fg == b.selection_fg
        && a.placeholder_color == b.placeholder_color
        && a.placeholder_opacity == b.placeholder_opacity
        && a.outline_meta == b.outline_meta
}

#[inline]
pub(crate) fn inherited_visually_eq(a: &ComputedInherited, b: &ComputedInherited) -> bool {
    a.color == b.color
        && a.text == b.text
        && a.font_size_px == b.font_size_px
        && a.visibility_hidden == b.visibility_hidden
        && a.pointer_events_none == b.pointer_events_none
        && a.cursor == b.cursor
        && a.color_scheme == b.color_scheme
}

/// Returns `true` when any pseudo-element slot visibly differs (ignoring `inherited.custom_props`).
pub(crate) fn pseudos_visibly_differ(
    old_p: &[Option<Rc<ComputedNodeStyle>>; 5],
    new_p: &[Option<Rc<ComputedNodeStyle>>; 5],
) -> bool {
    old_p.iter().zip(new_p.iter()).any(|(a, b)| match (a, b) {
        (None, None) => false,
        (Some(sa), Some(sb)) => !(Rc::ptr_eq(sa, sb) || computed_visually_eq(sa, sb)),
        _ => true,
    })
}

fn is_fixed_border_box(s: &ComputedNodeStyle) -> bool {
    if s.layout.box_sizing != BoxSizing::BorderBox {
        return false;
    }
    match s.deferred.as_deref() {
        Some(d) => {
            !matches!(d.width, CssDimValue::Auto | CssDimValue::None)
                && !matches!(d.height, CssDimValue::Auto | CssDimValue::None)
        }
        None => {
            !matches!(s.layout.width, Dimension::Auto)
                && !matches!(s.layout.height, Dimension::Auto)
        }
    }
}

fn layout_change_requires_relayout(
    old: &ComputedNodeStyle,
    new: &ComputedNodeStyle,
    has_element_children: bool,
) -> bool {
    if old.layout == new.layout {
        return false;
    }
    let mut old_no_border = old.layout;
    old_no_border.border_width = new.layout.border_width;
    old_no_border.border_edges = new.layout.border_edges;
    old_no_border.border_style_mask = new.layout.border_style_mask;
    if old_no_border != new.layout {
        return true;
    }
    if old.paint.effective_border_edges(&old.layout)
        != new.paint.effective_border_edges(&new.layout)
    {
        return true;
    }
    has_element_children || !(is_fixed_border_box(old) && is_fixed_border_box(new))
}

fn pseudo_before_after_requires_relayout(
    old_p: &[Option<Rc<ComputedNodeStyle>>; 5],
    new_p: &[Option<Rc<ComputedNodeStyle>>; 5],
) -> bool {
    [0_usize, 1_usize]
        .into_iter()
        .any(|idx| match (&old_p[idx], &new_p[idx]) {
            (None, None) => false,
            (Some(a), Some(b)) => {
                !Rc::ptr_eq(a, b)
                    && (a.layout != b.layout
                        || a.text != b.text
                        || a.deferred != b.deferred
                        || a.content != b.content)
            }
            _ => true,
        })
}

/// Classifies the minimal engine damage between old and new computed node + pseudo styles.
pub(crate) fn classify_damage(
    old_opt: Option<&ComputedNodeStyle>,
    new: &ComputedNodeStyle,
    old_p: &[Option<Rc<ComputedNodeStyle>>; 5],
    new_p: &[Option<Rc<ComputedNodeStyle>>; 5],
    has_element_children: bool,
) -> StyleDamage {
    let Some(old) = old_opt else {
        return StyleDamage::Relayout;
    };
    if layout_change_requires_relayout(old, new, has_element_children)
        || old.text != new.text
        || old.deferred != new.deferred
        || old.content_visibility != new.content_visibility
        || old.contain_intrinsic_size != new.contain_intrinsic_size
        || old.container != new.container
        || pseudo_before_after_requires_relayout(old_p, new_p)
    {
        return StyleDamage::Relayout;
    }
    if old.paint != new.paint
        || old.inherited.visibility_hidden != new.inherited.visibility_hidden
        || old.inherited.pointer_events_none != new.inherited.pointer_events_none
        || pseudos_visibly_differ(old_p, new_p)
    {
        return StyleDamage::Repaint;
    }
    StyleDamage::None
}

/// Hash salt for empty rule IDs and empty inline styles.
pub(crate) const EMPTY_RULES_INLINE_HASH: u64 = 0xcbf2_9ce4_8422_2325_u64;

/// Computes the deterministic FNV-1a hash of matched rule IDs and raw inline CSS.
#[inline]
pub(crate) fn compute_rules_inline_hash(
    rule_ids: impl Iterator<Item = u32>,
    inline_css: &str,
) -> u64 {
    let mut h = EMPTY_RULES_INLINE_HASH;
    for rid in rule_ids {
        h ^= u64::from(rid);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in inline_css.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Computes a fast key for lowering cache bucketing and invalidation from a prehashed rule+inline token.
pub(crate) fn compute_style_key_hashed(
    epoch: u64,
    rules_inline_hash: u64,
    parent_inh: Option<&ComputedInherited>,
    container_size: (Option<f32>, Option<f32>),
) -> u64 {
    let mut h = (EMPTY_RULES_INLINE_HASH ^ epoch) ^ rules_inline_hash;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    if let Some(cw) = container_size.0 {
        mix(u64::from(cw.to_bits()));
    }
    if let Some(ch) = container_size.1 {
        mix(u64::from(ch.to_bits()));
    }
    if let Some(inh) = parent_inh {
        mix(u64::from(inh.font_size_px.to_bits()));
        if let Some(c) = inh.color {
            mix(u64::from(u32::from_le_bytes([c.r, c.g, c.b, c.a])));
        }
        mix(u64::from(inh.visibility_hidden));
        mix(u64::from(inh.pointer_events_none));
        mix(Rc::as_ptr(&inh.custom_props) as usize as u64);
    }
    h
}
