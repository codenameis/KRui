//! Zero-cost generic `<if>`/`<else-if>`/`<else>` conditional branch state machine shared
//! across `krui-core::ViewTree` and `krui-web::WebDomTree`.

pub use crate::for_reconcile::AnchorTarget;
use krui_signals::Scope;
use std::cell::RefCell;

/// Static-dispatch host contract implemented by UI tree backends for `<if>` branch transitions.
pub trait IfBranchHost: Sized {
    /// Lightweight generational or numeric node identifier owned by this backend.
    type NodeId: Copy + Eq + 'static;

    /// Tears down the outgoing branch nodes and scope in backend-required order.
    fn unmount_branch(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        scope: Option<Scope>,
        nodes: Vec<Self::NodeId>,
    );

    /// Places newly mounted branch `nodes` before `target.anchor` and binds ownership `scope`.
    fn commit_branch(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        nodes: &[Self::NodeId],
        scope: Scope,
    );

    /// Clears anchor state when switching to an empty / unmatched branch (`None`).
    fn clear_branch_empty(&mut self, target: AnchorTarget<Self::NodeId>);
}

/// Encapsulated `<if>` conditional branch tracking state stored per anchor.
pub struct IfBranchState<N> {
    initialized: bool,
    active_branch: Option<usize>,
    active_scope: Option<Scope>,
    active_nodes: Vec<N>,
}

impl<N> Default for IfBranchState<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<N> IfBranchState<N> {
    /// Creates an uninitialized [`IfBranchState`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            initialized: false,
            active_branch: None,
            active_scope: None,
            active_nodes: Vec::new(),
        }
    }

    /// Drains node references and returns the active child `Scope` for safe disposal
    /// outside any active `RefCell` borrow.
    pub fn take_scope_for_dispose(&mut self) -> Option<Scope> {
        self.active_nodes.clear();
        self.active_scope.take()
    }
}

impl<N> Drop for IfBranchState<N> {
    fn drop(&mut self) {
        if let Some(scope) = self.take_scope_for_dispose() {
            scope.dispose();
        }
    }
}

/// Reconciles an `<if>` anchor transition from its previous branch to `next_branch`,
/// keeping `state`'s `RefCell` unborrowed across host unmount/mount callbacks.
pub fn reconcile_if_branch<H, F>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<IfBranchState<H::NodeId>>,
    next_branch: Option<usize>,
    next_mounter: Option<&F>,
) where
    H: IfBranchHost,
    F: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    let (old_scope, old_nodes) = {
        let mut st = state.borrow_mut();
        if st.initialized && st.active_branch == next_branch {
            return;
        }
        st.initialized = true;
        st.active_branch = next_branch;
        (st.active_scope.take(), std::mem::take(&mut st.active_nodes))
    };
    host.unmount_branch(target, old_scope, old_nodes);

    if let Some(mounter) = next_mounter {
        let new_scope = Scope::new();
        let mounted = new_scope.run(|| mounter(host, target.parent));
        host.commit_branch(target, &mounted, new_scope);
        let mut st = state.borrow_mut();
        st.active_scope = Some(new_scope);
        st.active_nodes = mounted;
    } else {
        host.clear_branch_empty(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_signals::{Effect, Signal};
    use std::rc::Rc;

    struct ScopeDropLog(String, Rc<RefCell<Vec<String>>>);
    impl Drop for ScopeDropLog {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0.clone());
        }
    }

    #[derive(Default)]
    struct MockIfHost {
        next_id: u32,
        live_nodes: Vec<u32>,
        committed: Vec<u32>,
        commit_calls: usize,
        unmount_calls: usize,
        clear_calls: usize,
        log: Rc<RefCell<Vec<String>>>,
        core_order: bool,
    }

    impl MockIfHost {
        fn alloc_with_scope(&mut self, tag: &str) -> Vec<u32> {
            self.next_id += 1;
            let id = self.next_id;
            self.live_nodes.push(id);
            let guard = ScopeDropLog(format!("scope:{tag}:{id}"), Rc::clone(&self.log));
            let _ = Effect::new(move || {
                let _keep = &guard;
            });
            vec![id]
        }
    }

    impl IfBranchHost for MockIfHost {
        type NodeId = u32;

        fn unmount_branch(
            &mut self,
            _target: AnchorTarget<Self::NodeId>,
            scope: Option<Scope>,
            nodes: Vec<Self::NodeId>,
        ) {
            self.unmount_calls += 1;
            if !self.core_order {
                if let Some(s) = scope {
                    s.dispose();
                }
            }
            for id in nodes {
                self.live_nodes.retain(|&n| n != id);
                self.log.borrow_mut().push(format!("node:{id}"));
            }
            if self.core_order {
                if let Some(s) = scope {
                    s.dispose();
                }
            }
        }

        fn commit_branch(
            &mut self,
            _target: AnchorTarget<Self::NodeId>,
            nodes: &[Self::NodeId],
            _scope: Scope,
        ) {
            self.commit_calls += 1;
            self.committed = nodes.to_vec();
        }

        fn clear_branch_empty(&mut self, _target: AnchorTarget<Self::NodeId>) {
            self.clear_calls += 1;
            self.committed.clear();
        }
    }

    #[test]
    fn if_branch_switches_and_disposes_previous_scope_in_backend_order() {
        let run = |core_order: bool| -> (Vec<String>, Vec<u32>, usize) {
            let mut host = MockIfHost {
                core_order,
                ..MockIfHost::default()
            };
            let state = RefCell::new(IfBranchState::new());
            let target = AnchorTarget::new(Some(10), 20);
            let b0 = |h: &mut MockIfHost, _p: Option<u32>| h.alloc_with_scope("b0");
            let b1 = |h: &mut MockIfHost, _p: Option<u32>| h.alloc_with_scope("b1");

            reconcile_if_branch(&mut host, target, &state, Some(0), Some(&b0));
            reconcile_if_branch(&mut host, target, &state, Some(0), Some(&b0)); // no-op
            reconcile_if_branch(&mut host, target, &state, Some(1), Some(&b1));
            let log = host.log.borrow().clone();
            (log, host.committed.clone(), host.commit_calls)
        };

        let (core_log, core_committed, core_commits) = run(true);
        assert_eq!(core_commits, 2);
        assert_eq!(core_committed, vec![2]);
        assert_eq!(core_log, vec!["node:1", "scope:b0:1"]);

        let (web_log, web_committed, web_commits) = run(false);
        assert_eq!(web_commits, 2);
        assert_eq!(web_committed, vec![2]);
        assert_eq!(web_log, vec!["scope:b0:1", "node:1"]);
    }

    #[test]
    fn if_branch_none_clears_anchor_and_disposes_scope() {
        let mut host = MockIfHost::default();
        let state = RefCell::new(IfBranchState::new());
        let target = AnchorTarget::new(None, 1);
        let b0 = |h: &mut MockIfHost, _p: Option<u32>| h.alloc_with_scope("b0");

        reconcile_if_branch(&mut host, target, &state, Some(0), Some(&b0));
        assert_eq!(host.live_nodes, vec![1]);

        reconcile_if_branch(
            &mut host,
            target,
            &state,
            None,
            None::<&fn(&mut MockIfHost, Option<u32>) -> Vec<u32>>,
        );
        assert!(host.live_nodes.is_empty());
        assert_eq!(host.clear_calls, 1);
        assert_eq!(*host.log.borrow(), vec!["scope:b0:1", "node:1"]);

        // Repeated None is a strict no-op.
        reconcile_if_branch(
            &mut host,
            target,
            &state,
            None,
            None::<&fn(&mut MockIfHost, Option<u32>) -> Vec<u32>>,
        );
        assert_eq!(host.clear_calls, 1);
        assert_eq!(host.unmount_calls, 2);
    }

    #[test]
    fn if_branch_reentrant_mount_does_not_borrow_panic() {
        let mut host = MockIfHost::default();
        let state = Rc::new(RefCell::new(IfBranchState::new()));
        let target = AnchorTarget::new(Some(1), 2);
        let sig = Signal::new(10_i32);
        let st_read = Rc::clone(&state);
        let observed = Rc::new(RefCell::new(Vec::new()));
        let obs_ref = Rc::clone(&observed);

        let b0 = move |h: &mut MockIfHost, _p: Option<u32>| {
            let st_inner = Rc::clone(&st_read);
            let obs_inner = Rc::clone(&obs_ref);
            let _ = Effect::new(move || {
                let v = sig.get();
                let active = st_inner.borrow().active_branch;
                obs_inner.borrow_mut().push((v, active));
            });
            h.alloc_with_scope("reentrant")
        };

        reconcile_if_branch(&mut host, target, &state, Some(0), Some(&b0));
        sig.set(20);
        assert_eq!(*observed.borrow(), vec![(10, Some(0)), (20, Some(0))]);
    }
}
