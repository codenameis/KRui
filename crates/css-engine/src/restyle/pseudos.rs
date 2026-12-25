use super::damage::{classify_damage, compute_style_key_hashed, EMPTY_RULES_INLINE_HASH};
use super::sharing::StyleSharingCache;
use super::RestyleStore;
use crate::atoms::AtomPool;
use crate::computed_style::{pseudo_idx, ComputedInherited, ComputedNodeStyle};
use crate::dom::{DomArena, DomSlot};
use crate::rule_index::RuleIndex;
use crate::selector_match::MatchCache;
use crate::{DeviceConfig, PseudoElementKind, RestyleReport, StyleDamage};
use krui_style::DisplayMode;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(super) struct RestyleFlags(u8);

impl RestyleFlags {
    const FORCE_ALL: u8 = 1 << 0;
    const PARENT_INH: u8 = 1 << 1;
    const CHILD_BLOCKIFY: u8 = 1 << 2;
    const PARENT_VARS_ONLY: u8 = 1 << 3;

    #[inline]
    pub(super) const fn from_force(force: bool) -> Self {
        Self(if force { Self::FORCE_ALL } else { 0 })
    }

    #[inline]
    pub(super) const fn force_all(self) -> bool {
        (self.0 & Self::FORCE_ALL) != 0
    }

    #[inline]
    pub(super) const fn parent_inh(self) -> bool {
        (self.0 & Self::PARENT_INH) != 0
    }

    #[inline]
    pub(super) const fn child_blockify(self) -> bool {
        (self.0 & Self::CHILD_BLOCKIFY) != 0
    }

    #[inline]
    pub(super) const fn parent_vars_only(self) -> bool {
        (self.0 & Self::PARENT_VARS_ONLY) != 0
    }

    #[inline]
    pub(super) const fn with_parent_inh(self, inh: bool) -> Self {
        let bits = if inh {
            self.0 | Self::PARENT_INH
        } else {
            self.0 & !Self::PARENT_INH
        };
        Self(bits)
    }

    #[inline]
    pub(super) const fn with_child_blockify(self, blockify: bool) -> Self {
        let bits = if blockify {
            self.0 | Self::CHILD_BLOCKIFY
        } else {
            self.0 & !Self::CHILD_BLOCKIFY
        };
        Self(bits)
    }

    #[inline]
    pub(super) const fn with_parent_vars_only(self, vars_only: bool) -> Self {
        let bits = if vars_only {
            self.0 | Self::PARENT_VARS_ONLY
        } else {
            self.0 & !Self::PARENT_VARS_ONLY
        };
        Self(bits)
    }
}

pub(super) struct RestylePassCtx<'a, 'b> {
    pub(super) dom: &'a mut DomArena,
    pub(super) atoms: &'a mut AtomPool,
    pub(super) rules: &'b RuleIndex,
    pub(super) root_font_size: f32,
    pub(super) cfg: DeviceConfig,
    pub(super) report: &'a mut RestyleReport,
    pub(super) match_cache: MatchCache,
    pub(super) sharing: StyleSharingCache,
    pub(super) text_slot_cache: HashMap<usize, Rc<ComputedNodeStyle>>,
    pub(super) vars_only_cache: HashMap<(usize, usize), Rc<ComputedNodeStyle>>,
}

impl RestyleStore {
    pub(super) fn restyle_text_slot(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
    ) {
        let idx = node_idx as usize;
        let old_style = self.computed[idx].clone();
        let parent_ptr = parent_style.map_or(0, |p| Rc::as_ptr(p) as usize);
        let new_style = if let Some(cached) = ctx.text_slot_cache.get(&parent_ptr) {
            Rc::clone(cached)
        } else if let Some(reusable) = old_style.as_ref().filter(|old| {
            old.layout.display == DisplayMode::Inline
                && match parent_style {
                    Some(p) => old.inherited == p.inherited,
                    None => old.inherited == ComputedInherited::default(),
                }
        }) {
            let rc = Rc::clone(reusable);
            ctx.text_slot_cache.insert(parent_ptr, Rc::clone(&rc));
            rc
        } else {
            let rc = self
                .interner
                .intern(ComputedNodeStyle::from_parent_inherited(
                    parent_style.map(|p| &p.inherited),
                    DisplayMode::Inline,
                ));
            ctx.text_slot_cache.insert(parent_ptr, Rc::clone(&rc));
            rc
        };
        let empty_p: [Option<Rc<ComputedNodeStyle>>; 5] = [const { None }; 5];
        let dmg = if old_style
            .as_ref()
            .is_some_and(|old| Rc::ptr_eq(old, &new_style))
        {
            StyleDamage::None
        } else {
            classify_damage(old_style.as_deref(), &new_style, &empty_p, &empty_p, false)
        };
        if dmg != StyleDamage::None {
            if let Some(cid) = ctx.dom.node_id_at(node_idx) {
                ctx.report.nodes.insert(cid, dmg);
            }
        }
        self.node_keys[idx] = compute_style_key_hashed(
            ctx.rules.epoch,
            EMPTY_RULES_INLINE_HASH,
            parent_style.map(|p| &p.inherited),
            (None, None),
        );
        self.computed[idx] = Some(new_style);
        self.has_dirty_descendant[idx] = false;
        if let Some(s) = ctx.dom.slots.get_mut(idx) {
            s.set_dirty(false);
        }
    }
}

pub(super) fn compute_child_blockify(
    old_style: Option<&ComputedNodeStyle>,
    new_style: &ComputedNodeStyle,
    flags: RestyleFlags,
) -> bool {
    let old_fg = old_style.is_some_and(|s| s.layout.is_flex_or_grid_container());
    let new_fg = new_style.layout.is_flex_or_grid_container();
    let old_contents = old_style.is_some_and(|s| matches!(s.layout.display, DisplayMode::Contents));
    let new_contents = matches!(new_style.layout.display, DisplayMode::Contents);
    (flags.child_blockify() && new_contents) || old_fg != new_fg || old_contents != new_contents
}

pub(super) fn node_has_element_children(dom: &DomArena, idx: usize) -> bool {
    let mut child = dom.slots.get(idx).and_then(DomSlot::first_child);
    while let Some(c_idx) = child {
        let Some(slot) = dom.slots.get(c_idx as usize) else {
            break;
        };
        if slot.is_alive() && slot.is_element() {
            return true;
        }
        child = slot.next_sibling();
    }
    false
}

pub(crate) fn sync_pseudo_paint_fields(
    pseudos: &[Option<Rc<ComputedNodeStyle>>; 5],
    base: &mut ComputedNodeStyle,
) {
    if let Some(ref sel) = pseudos[pseudo_idx(PseudoElementKind::Selection)] {
        if sel.paint.background_color.a > 0 {
            base.paint.selection_background = Some(sel.paint.background_color);
        }
        if sel.inherited.color.is_some() {
            base.paint.selection_color = Some(sel.paint.text_color);
        }
    }
    if let Some(ref ph) = pseudos[pseudo_idx(PseudoElementKind::Placeholder)] {
        if ph.inherited.color.is_some() {
            base.paint.placeholder_color = Some(ph.paint.text_color);
        }
        base.paint.placeholder_opacity = ph.paint.opacity;
    }
}
