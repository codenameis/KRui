//! Per-restyle-pass memoization for `:has()` subtrees and O(1) `:nth-child` / `:nth-of-type` indices.

use crate::atoms::AtomId;
use crate::dom::DomArena;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct MatchCacheInner {
    has_memo: HashMap<(u32, u128), bool>,
    nth_populated: HashSet<u32>,
    nth_pos: Vec<(u32, u32)>,
    nth_type_populated: HashSet<(u32, AtomId)>,
    nth_type_pos: HashMap<(u32, AtomId), (u32, u32)>,
}

/// Per-restyle-pass memoization for `:has()` subtrees and O(1) `:nth-child` / `:nth-of-type` indices.
#[derive(Default)]
pub(crate) struct MatchCache(RefCell<MatchCacheInner>);

impl MatchCache {
    pub(super) fn eval_has(&self, key: (u32, u128), compute: impl FnOnce() -> bool) -> bool {
        if let Some(&cached) = self.0.borrow().has_memo.get(&key) {
            return cached;
        }
        let res = compute();
        self.0.borrow_mut().has_memo.insert(key, res);
        res
    }

    fn populate_parent_nth(&self, dom: &DomArena, parent: u32) {
        let mut guard = self.0.borrow_mut();
        if !guard.nth_populated.insert(parent) {
            return;
        }
        if guard.nth_pos.len() < dom.slots.len() {
            guard.nth_pos.resize(dom.slots.len(), (0, 0));
        }
        let mut count = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child();
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() {
                count += 1;
            }
            cur = cs.next_sibling();
        }
        let mut idx_1 = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child();
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() {
                idx_1 += 1;
                guard.nth_pos[cid as usize] = (idx_1, count);
            }
            cur = cs.next_sibling();
        }
    }

    pub(super) fn nth_child_index(
        &self,
        dom: &DomArena,
        parent: u32,
        node: u32,
        from_end: bool,
    ) -> i32 {
        self.populate_parent_nth(dom, parent);
        let (pos, total) = self
            .0
            .borrow()
            .nth_pos
            .get(node as usize)
            .copied()
            .unwrap_or((1, 1));
        if pos == 0 {
            return 1;
        }
        (if from_end {
            total.saturating_sub(pos) + 1
        } else {
            pos
        }) as i32
    }

    fn populate_parent_nth_type(&self, dom: &DomArena, parent: u32, tag: AtomId) {
        let mut guard = self.0.borrow_mut();
        if !guard.nth_type_populated.insert((parent, tag)) {
            return;
        }
        let mut count = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child();
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() && cs.tag == tag {
                count += 1;
            }
            cur = cs.next_sibling();
        }
        let mut idx_1 = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child();
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() && cs.tag == tag {
                idx_1 += 1;
                guard.nth_type_pos.insert((cid, tag), (idx_1, count));
            }
            cur = cs.next_sibling();
        }
    }

    pub(super) fn nth_type_index(
        &self,
        dom: &DomArena,
        parent: u32,
        node: u32,
        tag: AtomId,
        from_end: bool,
    ) -> i32 {
        self.populate_parent_nth_type(dom, parent, tag);
        let (pos, total) = self
            .0
            .borrow()
            .nth_type_pos
            .get(&(node, tag))
            .copied()
            .unwrap_or((1, 1));
        (if from_end {
            total.saturating_sub(pos) + 1
        } else {
            pos
        }) as i32
    }
}
