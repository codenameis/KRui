//! Keyed `<for>` + `<empty>` reconciliation with zero-clone slice fast-paths for `ViewTree`.

use crate::view_tree::control_flow::{
    set_anchor_owned_scopes, BranchMountFn, ViewTreeReconcileHost,
};
use crate::view_tree::{NodeId, ViewTree};
use krui_signals::{untracked, Effect, Scope, Signal};
use krui_ui_types::for_reconcile::{
    apply_sliced_for_plan, plan_sliced_for_update, reconcile_for_list, AnchorTarget, ForListState,
    ForMounters, ForReconcileHost, SlicedForPlan,
};
use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;

impl ForReconcileHost for ViewTreeReconcileHost<'_> {
    type NodeId = NodeId;
    const TRACKS_OWNED_SCOPES: bool = true;

    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        self.0.unmount_batch(&nodes);
        if let Some(s) = scope {
            s.dispose();
        }
    }

    fn unmount_entries_batch(&mut self, entries: Vec<(Option<Scope>, Vec<Self::NodeId>)>) {
        let mut all_nodes = Vec::with_capacity(entries.len());
        let mut scopes = Vec::with_capacity(entries.len());
        for (scope, nodes) in entries {
            all_nodes.extend(nodes);
            if let Some(s) = scope {
                scopes.push(s);
            }
        }
        self.0.unmount_batch(&all_nodes);
        for s in scopes {
            s.dispose();
        }
    }

    fn commit_anchor_nodes(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: Vec<Scope>,
    ) {
        crate::view_tree::flip::capture_flip_first_positions(
            &mut self.0.inner.borrow_mut(),
            ordered_nodes,
        );
        set_anchor_owned_scopes(self.0, target.anchor, owned_scopes);
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, ordered_nodes);
        self.0.notify_children_selector_mutation(target.parent);
    }

    fn clear_anchor_empty(&mut self, target: AnchorTarget<Self::NodeId>) {
        set_anchor_owned_scopes(self.0, target.anchor, Vec::new());
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, &[]);
        self.0.notify_children_selector_mutation(target.parent);
    }
}

impl ViewTree {
    /// Mounts a reactive keyed `<for each={item in list} key={item.id}>` list (plus optional
    /// `<empty>` fallback) directly into `parent` without creating a wrapper layout box.
    pub fn mount_for<T, K>(
        &mut self,
        parent: Option<NodeId>,
        items_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_for_to_anchor(
            parent,
            anchor_id,
            items_fn,
            key_fn,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a reactive keyed `<for>` controller to an existing pre-allocated anchor node.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public macro-codegen mounter takes explicit closures matching WebDomTree surface"
    )]
    pub fn attach_for_to_anchor<T, K>(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        items_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let state = Rc::new(RefCell::new(ForListState::<T, K, NodeId>::new()));
        let item_mounter = Rc::new(item_mounter);
        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let target = AnchorTarget::new(parent, anchor_id);
        let effect = Effect::new(move || {
            let items = items_fn();
            untracked(|| {
                parent_scope.run(|| {
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    let mut host = ViewTreeReconcileHost(&mut tree);
                    let mount_item =
                        |h: &mut ViewTreeReconcileHost<'_>, p, sig| item_mounter(h.0, p, sig);
                    let mount_empty = empty_mounter
                        .as_deref()
                        .map(|f| move |h: &mut ViewTreeReconcileHost<'_>, p| f(h.0, p));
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

        self.inner.borrow_mut().push_effect(anchor_id, effect);
        anchor_id
    }

    /// Mounts a reactive keyed `<for>` list using slice borrowing and optional `PartialEq` skipping.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public macro-codegen mounter takes explicit closures matching WebDomTree surface"
    )]
    pub fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_for_sliced_to_anchor(
            parent,
            anchor_id,
            with_items,
            key_fn,
            eq_fn,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a slice-borrowing keyed `<for>` controller to an existing pre-allocated anchor node.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public mounter takes explicit closures without intermediate wrapper"
    )]
    pub fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let state = Rc::new(RefCell::new(ForListState::<T, K, NodeId>::new()));
        let item_mounter = Rc::new(item_mounter);
        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let target = AnchorTarget::new(parent, anchor_id);
        let effect = Effect::new(move || {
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
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    let mut host = ViewTreeReconcileHost(&mut tree);
                    let mount_item =
                        |h: &mut ViewTreeReconcileHost<'_>, p, sig| item_mounter(h.0, p, sig);
                    let mount_empty = empty_mounter
                        .as_deref()
                        .map(|f| move |h: &mut ViewTreeReconcileHost<'_>, p| f(h.0, p));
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

        self.inner.borrow_mut().push_effect(anchor_id, effect);
        anchor_id
    }
}
