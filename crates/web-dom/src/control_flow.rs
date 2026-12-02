//! Reactive `<if>`/`<else-if>`/`<else>` control-flow reconciliation anchored at DOM comments.

use crate::backend::DomNodeId;
use crate::tree::{WebBranchMountFn, WebDomTree};
use krui_signals::{untracked, Effect, Scope};
use std::cell::RefCell;
use std::rc::Rc;

impl WebDomTree {
    /// Mounts a standalone `<if>` control-flow anchor under `parent` and attaches reactive branches.
    pub fn mount_if(
        &mut self,
        parent: Option<DomNodeId>,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<WebBranchMountFn>,
    ) -> DomNodeId {
        let anchor = self.inner.borrow_mut().backend.create_comment("if");
        self.record_created_node(anchor, parent, "#anchor", false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_if_to_anchor(parent, anchor, branch_fn, branches)
    }

    /// Attaches conditional reactive branches immediately before an existing `anchor` comment node.
    pub fn attach_if_to_anchor(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<WebBranchMountFn>,
    ) -> DomNodeId {
        let tree = self.clone();
        let branches_rc = Rc::new(branches);
        let state = Rc::new(RefCell::new(IfState::default()));
        let cleanup_state = Rc::clone(&state);
        self.set_anchor_cleanup(anchor, move || {
            let scope = {
                let mut st = cleanup_state.borrow_mut();
                st.mounted_nodes.clear();
                st.child_scope.take()
            };
            if let Some(scope) = scope {
                scope.dispose();
            }
        });
        let parent_scope = Scope::current();
        let _effect = Effect::new(move || {
            let next_branch = branch_fn();
            untracked(|| {
                parent_scope.run(|| {
                    reconcile_if_branch(&tree, parent, anchor, &state, next_branch, &branches_rc);
                });
            });
        });
        anchor
    }
}

#[derive(Default)]
struct IfState {
    initialized: bool,
    current_branch: Option<usize>,
    child_scope: Option<Scope>,
    mounted_nodes: Vec<DomNodeId>,
}

fn reconcile_if_branch(
    tree: &WebDomTree,
    parent: Option<DomNodeId>,
    anchor: DomNodeId,
    state: &Rc<RefCell<IfState>>,
    next_branch: Option<usize>,
    branches_rc: &Rc<Vec<WebBranchMountFn>>,
) {
    let (old_scope, old_nodes) = {
        let mut st = state.borrow_mut();
        if st.initialized && st.current_branch == next_branch {
            return;
        }
        st.initialized = true;
        st.current_branch = next_branch;
        (st.child_scope.take(), std::mem::take(&mut st.mounted_nodes))
    };
    if let Some(scope) = old_scope {
        scope.dispose();
    }
    let mut tree_mut = tree.clone();
    for old_id in old_nodes {
        tree_mut.remove_subtree(old_id);
    }
    tree_mut.clear_anchor_mounted(anchor);
    let Some(mount_fn) = next_branch.and_then(|idx| branches_rc.get(idx)) else {
        return;
    };
    let child_scope = Scope::new();
    let mounted = child_scope.run(|| mount_fn(&mut tree_mut, parent));
    tree_mut.place_nodes_before_anchor(parent, anchor, &mounted);
    let mut st = state.borrow_mut();
    st.child_scope = Some(child_scope);
    st.mounted_nodes = mounted;
}
