//! Keyed `<for>` + `<empty>` reconciliation with slice-borrowing fast-paths for `WebDomTree`.

use crate::backend::DomNodeId;
use crate::control_flow::WebDomReconcileHost;
use crate::tree::{WebBranchMountFn, WebDomTree};
use krui_signals::{untracked, Effect, Scope, Signal};
use krui_ui_types::for_reconcile::{
    apply_sliced_for_plan, plan_sliced_for_update, reconcile_for_list, AnchorTarget, ForListState,
    ForMounters, ForReconcileHost, SlicedForPlan,
};
use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;

impl ForReconcileHost for WebDomReconcileHost<'_> {
    type NodeId = DomNodeId;

    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        if let Some(s) = scope {
            s.dispose();
        }
        self.0.remove_subtrees_batch(&nodes);
    }

    fn unmount_entries_batch(&mut self, entries: Vec<(Option<Scope>, Vec<Self::NodeId>)>) {
        let mut batch_nodes = Vec::with_capacity(entries.len());
        for (scope, nodes) in entries {
            if let Some(s) = scope {
                s.dispose();
            }
            batch_nodes.extend(nodes);
        }
        self.0.remove_subtrees_batch(&batch_nodes);
    }

    fn commit_anchor_nodes(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        _owned_scopes: Vec<Scope>,
    ) {
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, ordered_nodes);
    }

    fn clear_anchor_empty(&mut self, target: AnchorTarget<Self::NodeId>) {
        self.0.clear_anchor_mounted(target.anchor);
    }
}

impl WebDomTree {
    /// Mounts a standalone `<for>` control-flow anchor under `parent` and attaches keyed list items.
    pub fn mount_for<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let anchor = self.inner.borrow_mut().backend.create_comment("for");
        self.record_created_node(anchor, parent, false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_for_to_anchor(parent, anchor, list_fn, key_fn, body_fn, empty_fn)
    }

    /// Reconciles keyed `<for>` children before `anchor` preserving DOM node identity and focus.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public macro-codegen mounter takes explicit closures matching ViewTree surface"
    )]
    pub fn attach_for_to_anchor<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let tree = self.clone();
        let body_rc = Rc::new(body_fn);
        let state = Rc::new(RefCell::new(ForListState::<T, K, DomNodeId>::new()));
        install_for_cleanup(self, anchor, &state);
        let parent_scope = Scope::current();
        let target = AnchorTarget::new(parent, anchor);
        let _effect = Effect::new(move || {
            let items = list_fn();
            untracked(|| {
                parent_scope.run(|| {
                    let mut tree_mut = tree.clone();
                    let mut host = WebDomReconcileHost(&mut tree_mut);
                    let mount_item = |h: &mut WebDomReconcileHost<'_>, p, sig| body_rc(h.0, p, sig);
                    let mount_empty = empty_fn
                        .as_deref()
                        .map(|f| move |h: &mut WebDomReconcileHost<'_>, p| f(h.0, p));
                    reconcile_for_list(
                        &mut host,
                        target,
                        &state,
                        items,
                        &key_fn,
                        ForMounters {
                            item: &mount_item,
                            empty: mount_empty.as_ref(),
                        },
                    );
                });
            });
        });
        anchor
    }

    /// Mounts a slice-borrowing keyed `<for>` list directly under `parent`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public macro-codegen mounter takes explicit closures matching ViewTree surface"
    )]
    pub fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor = self.inner.borrow_mut().backend.create_comment("for");
        self.record_created_node(anchor, parent, false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_for_sliced_to_anchor(
            parent, anchor, with_items, key_fn, eq_fn, body_fn, empty_fn,
        )
    }

    /// Attaches slice-borrowing keyed `<for>` reconciliation before `anchor`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public mounter takes explicit closures without intermediate wrapper"
    )]
    pub fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let tree = self.clone();
        let body_rc = Rc::new(body_fn);
        let state = Rc::new(RefCell::new(ForListState::<T, K, DomNodeId>::new()));
        install_for_cleanup(self, anchor, &state);
        let parent_scope = Scope::current();
        let target = AnchorTarget::new(parent, anchor);
        let _effect = Effect::new(move || {
            let mut plan = SlicedForPlan::noop();
            with_items(&mut |items: &[T]| {
                plan =
                    untracked(|| plan_sliced_for_update(&state.borrow(), items, &key_fn, &eq_fn));
            });
            if plan.is_noop() {
                return;
            }
            untracked(|| {
                parent_scope.run(|| {
                    let mut tree_mut = tree.clone();
                    let mut host = WebDomReconcileHost(&mut tree_mut);
                    let mount_item = |h: &mut WebDomReconcileHost<'_>, p, sig| body_rc(h.0, p, sig);
                    let mount_empty = empty_fn
                        .as_deref()
                        .map(|f| move |h: &mut WebDomReconcileHost<'_>, p| f(h.0, p));
                    krui_signals::batch(|| {
                        apply_sliced_for_plan(
                            &mut host,
                            target,
                            &state,
                            plan,
                            &eq_fn,
                            ForMounters {
                                item: &mount_item,
                                empty: mount_empty.as_ref(),
                            },
                        );
                    });
                });
            });
        });
        anchor
    }
}

fn install_for_cleanup<T: 'static, K: 'static>(
    tree: &mut WebDomTree,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForListState<T, K, DomNodeId>>>,
) {
    let cleanup_state = Rc::clone(state);
    tree.set_anchor_cleanup(anchor, move || {
        let scopes = cleanup_state.borrow_mut().take_scopes_for_dispose();
        for scope in scopes {
            scope.dispose();
        }
    });
}
