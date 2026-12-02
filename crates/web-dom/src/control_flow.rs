//! Reactive `<if>`/`<else-if>`/`<else>` control-flow reconciliation anchored at DOM comments.

use crate::backend::DomNodeId;
use crate::tree::{WebBranchMountFn, WebDomTree};
use krui_signals::{untracked, Effect, Scope};
use krui_ui_types::control_flow::{reconcile_if_branch, AnchorTarget, IfBranchHost, IfBranchState};
use std::cell::RefCell;
use std::rc::Rc;

impl IfBranchHost for WebDomTree {
    type NodeId = DomNodeId;

    fn unmount_branch(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        scope: Option<Scope>,
        nodes: Vec<Self::NodeId>,
    ) {
        if let Some(s) = scope {
            s.dispose();
        }
        for old_id in nodes {
            self.remove_subtree(old_id);
        }
        self.clear_anchor_mounted(target.anchor);
    }

    fn commit_branch(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        nodes: &[Self::NodeId],
        _scope: Scope,
    ) {
        self.place_nodes_before_anchor(target.parent, target.anchor, nodes);
    }

    fn clear_branch_empty(&mut self, target: AnchorTarget<Self::NodeId>) {
        self.clear_anchor_mounted(target.anchor);
    }
}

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
        let state = Rc::new(RefCell::new(IfBranchState::<DomNodeId>::new()));
        let cleanup_state = Rc::clone(&state);
        self.set_anchor_cleanup(anchor, move || {
            let scope = cleanup_state.borrow_mut().take_scope_for_dispose();
            if let Some(s) = scope {
                s.dispose();
            }
        });
        let parent_scope = Scope::current();
        let target = AnchorTarget::new(parent, anchor);
        let _effect = Effect::new(move || {
            let next_branch = branch_fn();
            untracked(|| {
                parent_scope.run(|| {
                    let mut tree_mut = tree.clone();
                    let next_mounter = next_branch
                        .and_then(|idx| branches_rc.get(idx))
                        .map(|rc| &**rc);
                    reconcile_if_branch(&mut tree_mut, target, &state, next_branch, next_mounter);
                });
            });
        });
        anchor
    }
}
