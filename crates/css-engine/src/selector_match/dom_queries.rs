//! DOM traversal, structural sibling counting, `:empty`, and `dir` attribute lookup helpers.

use super::cache::MatchCache;
use crate::atoms::{AtomId, AtomPool};
use crate::dom::{DomArena, DomSlot};
use smallvec::SmallVec;

pub(super) fn is_node_empty(dom: &DomArena, slot: &DomSlot) -> bool {
    let mut cur = slot.first_child();
    while let Some(cid) = cur {
        let cs = &dom.slots[cid as usize];
        if cs.is_element() || cs.is_text_non_empty() {
            return false;
        }
        cur = cs.next_sibling();
    }
    true
}

pub(super) fn resolved_dir_is_rtl(dom: &DomArena, atoms: &AtomPool, node_idx: u32) -> bool {
    let mut cur = Some(node_idx);
    while let Some(idx) = cur {
        if let Some(dir) = dom.slot_attr_value(idx, atoms.wk.dir) {
            if dir.eq_ignore_ascii_case("rtl") {
                return true;
            }
            if dir.eq_ignore_ascii_case("ltr") {
                return false;
            }
        }
        cur = element_parent(dom, idx);
    }
    false
}

pub(super) fn count_type_siblings(
    dom: &DomArena,
    node_idx: u32,
    tag: AtomId,
    from_end: bool,
    cache: Option<&MatchCache>,
) -> i32 {
    if let (Some(parent), Some(mc)) = (dom.slots[node_idx as usize].parent(), cache) {
        return mc.nth_type_index(dom, parent, node_idx, tag, from_end);
    }
    let mut count = 1_i32;
    let mut cur = if from_end {
        next_element_sibling(dom, node_idx)
    } else {
        prev_element_sibling(dom, node_idx)
    };
    while let Some(sib) = cur {
        if dom.slots[sib as usize].tag == tag {
            count += 1;
        }
        cur = if from_end {
            next_element_sibling(dom, sib)
        } else {
            prev_element_sibling(dom, sib)
        };
    }
    count
}

#[inline]
pub(super) fn matches_an_plus_b(a: i32, b: i32, index: i32) -> bool {
    if a == 0 {
        return index == b;
    }
    let a64 = i64::from(a);
    let diff = i64::from(index) - i64::from(b);
    (diff % a64 == 0) && (diff / a64 >= 0)
}

pub(super) fn visit_children(dom: &DomArena, parent: u32, mut f: impl FnMut(u32) -> bool) -> bool {
    let mut cur = dom.slots[parent as usize].first_child();
    while let Some(cid) = cur {
        let cs = &dom.slots[cid as usize];
        if cs.is_element() && f(cid) {
            return true;
        }
        cur = cs.next_sibling();
    }
    false
}

pub(super) fn visit_descendants(dom: &DomArena, root: u32, mut f: impl FnMut(u32) -> bool) -> bool {
    let mut stack: SmallVec<[u32; 32]> = SmallVec::new();
    let mut c = dom.slots[root as usize].first_child();
    while let Some(cid) = c {
        if dom.slots[cid as usize].is_element() {
            stack.push(cid);
        }
        c = dom.slots[cid as usize].next_sibling();
    }
    while let Some(idx) = stack.pop() {
        if f(idx) {
            return true;
        }
        let mut ch = dom.slots[idx as usize].first_child();
        while let Some(cid) = ch {
            if dom.slots[cid as usize].is_element() {
                stack.push(cid);
            }
            ch = dom.slots[cid as usize].next_sibling();
        }
    }
    false
}

pub(super) fn visit_following_siblings(
    dom: &DomArena,
    node: u32,
    mut f: impl FnMut(u32) -> bool,
) -> bool {
    let mut cur = next_element_sibling(dom, node);
    while let Some(sid) = cur {
        if f(sid) {
            return true;
        }
        cur = next_element_sibling(dom, sid);
    }
    false
}

#[inline]
pub(super) fn element_parent(dom: &DomArena, idx: u32) -> Option<u32> {
    let p = dom.slots[idx as usize].parent()?;
    dom.slots[p as usize].is_element().then_some(p)
}

#[inline]
pub(super) fn prev_element_sibling(dom: &DomArena, mut idx: u32) -> Option<u32> {
    while let Some(prev) = dom.slots[idx as usize].prev_sibling() {
        if dom.slots[prev as usize].is_element() {
            return Some(prev);
        }
        idx = prev;
    }
    None
}

#[inline]
pub(super) fn next_element_sibling(dom: &DomArena, mut idx: u32) -> Option<u32> {
    while let Some(next) = dom.slots[idx as usize].next_sibling() {
        if dom.slots[next as usize].is_element() {
            return Some(next);
        }
        idx = next;
    }
    None
}
