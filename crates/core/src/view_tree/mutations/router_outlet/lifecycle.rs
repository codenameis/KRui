//! Keep-Alive route entry storage, teardown guards, and dead-anchor abort helpers.

use crate::view_tree::{NodeId, ViewFragment, ViewTree};
use krui_signals::Scope;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) struct KeptRouteEntry {
    pub(super) entry_id: u64,
    pub(super) route_scope: Scope,
    pub(super) mount_scope: Option<Scope>,
    pub(super) fragment: Option<ViewFragment>,
    pub(super) mounted_nodes: Vec<NodeId>,
}

#[derive(Default)]
pub(super) struct OutletRuntimeState {
    pub(super) active_entry_id: Option<u64>,
    pub(super) kept_entries: Vec<KeptRouteEntry>,
    pub(super) reconciling: bool,
}

pub(super) fn dispose_all_kept_routes(state: &Rc<RefCell<OutletRuntimeState>>) {
    let entries = {
        let mut st = state.borrow_mut();
        st.active_entry_id = None;
        std::mem::take(&mut st.kept_entries)
    };
    for mut entry in entries {
        if let Some(ms) = entry.mount_scope.take() {
            ms.dispose();
        }
        entry.route_scope.dispose();
    }
}

fn unmount_entry_nodes(tree: &mut ViewTree, entry: &mut KeptRouteEntry, pause_route_scope: bool) {
    let nodes = std::mem::take(&mut entry.mounted_nodes);
    for nid in nodes {
        tree.unmount(nid);
    }
    if let Some(ms) = entry.mount_scope.take() {
        ms.dispose();
    }
    if pause_route_scope {
        entry.route_scope.set_paused(true);
    }
}

struct TeardownGuard<'a> {
    state: &'a Rc<RefCell<OutletRuntimeState>>,
    retained: Vec<KeptRouteEntry>,
    remaining: Vec<KeptRouteEntry>,
    popped: Vec<KeptRouteEntry>,
    anchor_dead: bool,
}

impl Drop for TeardownGuard<'_> {
    fn drop(&mut self) {
        if self.anchor_dead {
            for entry in self.retained.drain(..).chain(self.remaining.drain(..)) {
                entry.mount_scope.into_iter().for_each(Scope::dispose);
                entry.route_scope.dispose();
            }
        } else if !self.retained.is_empty() || !self.remaining.is_empty() {
            let mut st = self.state.borrow_mut();
            st.kept_entries.append(&mut self.retained);
            st.kept_entries.append(&mut self.remaining);
        }
        while let Some(entry) = self.popped.pop() {
            entry.route_scope.dispose();
        }
    }
}

pub(super) fn teardown_outgoing_and_popped_routes(
    tree: &mut ViewTree,
    state: &Rc<RefCell<OutletRuntimeState>>,
    anchor_id: NodeId,
    live_ids: &[u64],
) {
    let mut remaining = std::mem::take(&mut state.borrow_mut().kept_entries);
    remaining.reverse();
    let mut guard = TeardownGuard {
        state,
        retained: Vec::with_capacity(remaining.len()),
        remaining,
        popped: Vec::new(),
        anchor_dead: false,
    };
    while let Some(mut entry) = guard.remaining.pop() {
        if live_ids.contains(&entry.entry_id) {
            if !entry.mounted_nodes.is_empty() || entry.mount_scope.is_some() {
                unmount_entry_nodes(tree, &mut entry, true);
            }
            guard.retained.push(entry);
        } else {
            unmount_entry_nodes(tree, &mut entry, false);
            guard.popped.push(entry);
        }
    }
    guard.anchor_dead = tree.inner.borrow().node(anchor_id).is_none();
    if !guard.anchor_dead {
        state.borrow_mut().kept_entries = std::mem::take(&mut guard.retained);
    }
    while let Some(entry) = guard.popped.pop() {
        entry.route_scope.dispose();
        if tree.inner.borrow().node(anchor_id).is_none() {
            guard.anchor_dead = true;
        }
    }
}

pub(super) struct EntryRestoreGuard<'a> {
    pub(super) state: &'a Rc<RefCell<OutletRuntimeState>>,
    pub(super) entry: Option<KeptRouteEntry>,
}

impl Drop for EntryRestoreGuard<'_> {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            self.state.borrow_mut().kept_entries.push(entry);
        }
    }
}

pub(super) fn abort_mounted_dead(
    tree: &mut ViewTree,
    ids: Vec<NodeId>,
    s1: Scope,
    s2: Option<Scope>,
) {
    ids.into_iter().for_each(|n| {
        let _ = tree.unmount(n);
    });
    s1.dispose();
    if let Some(s) = s2 {
        s.dispose();
    }
}

pub(super) fn abort_dead(restore: &mut EntryRestoreGuard<'_>) -> Vec<NodeId> {
    if let Some(dead) = restore.entry.take() {
        dead.route_scope.dispose();
    }
    Vec::new()
}
