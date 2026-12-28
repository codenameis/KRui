//! Keep-Alive typed router (`Router<R>`, `create_router`) and `<RouterOutlet>` component.
//!
//! Enforces explicit separation between persistent `route_scope` (owns local `Signal`s, `Computed`s,
//! `Resource`s, and paused-when-inactive `on_frame` callbacks) and ephemeral `mount_scope` (owns
//! live `ViewTree` DOM/GPU nodes and slot-binding `Effect`s, torn down immediately on `push`).

mod lifecycle;
mod navigator;
use self::lifecycle::{
    EntryRestoreGuard, KeptRouteEntry, OutletRuntimeState, abort_dead, abort_mounted_dead,
    dispose_all_kept_routes, teardown_outgoing_and_popped_routes,
};
pub use self::navigator::{Navigator, RouteEntryMeta, use_navigator};

use crate::view_tree::{NodeId, ViewFragment, ViewTree, ViewTreeInner};
use krui_signals::{Effect, Scope, provide_shared, untracked};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Typed Keep-Alive router pairing a `Copy` [`Navigator<R>`] with a route-view factory closure.
pub struct Router<R: Clone + PartialEq + 'static> {
    navigator: Navigator<R>,
    factory: Rc<dyn Fn(&R) -> ViewFragment>,
}

impl<R: Clone + PartialEq + 'static> Clone for Router<R> {
    fn clone(&self) -> Self {
        Self {
            navigator: self.navigator,
            factory: Rc::clone(&self.factory),
        }
    }
}

impl<R: Clone + PartialEq + 'static> Router<R> {
    /// Creates a new [`Router<R>`] starting at `initial`, registering [`Navigator<R>`] into shared
    /// context via [`provide_shared`] so nested routes can call `use_navigator::<R>()`.
    pub fn new(initial: R, factory: impl Fn(&R) -> ViewFragment + 'static) -> Self {
        let navigator = Navigator::new(initial);
        provide_shared(navigator);
        Self {
            navigator,
            factory: Rc::new(factory),
        }
    }

    /// Returns the lightweight `Copy` [`Navigator<R>`] controller for pushing, popping, and replacing routes.
    #[must_use]
    pub const fn navigator(&self) -> Navigator<R> {
        self.navigator
    }
}

/// Ergonomic convenience constructor equivalent to [`Router::new`].
pub fn create_router<R: Clone + PartialEq + 'static>(
    initial: R,
    factory: impl Fn(&R) -> ViewFragment + 'static,
) -> Router<R> {
    Router::new(initial, factory)
}

/// Declarative mount outlet component (`<RouterOutlet router={router} />`).
pub struct RouterOutlet;

/// Initial typestate builder for [`RouterOutlet`].
pub struct RouterOutletBuilder;

/// Prop-verified builder stage holding the typed `router` before constructing [`RouterOutlet`] props.
pub struct RouterOutletReady<R: Clone + PartialEq + 'static> {
    router: Router<R>,
}

impl RouterOutlet {
    /// Macro prop-builder entrypoint called by `krui! { <RouterOutlet router={router} /> }`.
    #[doc(hidden)]
    pub fn __krui_props_builder() -> RouterOutletBuilder {
        RouterOutletBuilder
    }
}

impl RouterOutletBuilder {
    /// Supplies the required typed [`Router<R>`] instance.
    pub fn router<R: Clone + PartialEq + 'static>(self, router: Router<R>) -> RouterOutletReady<R> {
        RouterOutletReady { router }
    }
}

impl<R: Clone + PartialEq + 'static> RouterOutletReady<R> {
    /// Builds the mounted [`ViewFragment`] for this router outlet.
    pub fn build_props(self) -> ViewFragment {
        mount_router_outlet_fragment(self.router)
    }
}

struct ReconcileOutletCtx<'a, R: Clone + PartialEq + 'static> {
    navigator: Navigator<R>,
    factory: &'a Rc<dyn Fn(&R) -> ViewFragment>,
    outlet_scope: Scope,
    tree_weak: &'a Weak<RefCell<ViewTreeInner>>,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    state: &'a Rc<RefCell<OutletRuntimeState>>,
}

fn reconcile_outlet<R: Clone + PartialEq + 'static>(
    ctx: ReconcileOutletCtx<'_, R>,
    snapshot: &[RouteEntryMeta<R>],
) {
    const MAX_REDIRECT_HOPS: usize = 8;
    let ReconcileOutletCtx {
        navigator,
        factory,
        outlet_scope,
        tree_weak,
        parent,
        anchor_id,
        state,
    } = ctx;
    let Some(tree_rc) = tree_weak.upgrade() else {
        return;
    };
    {
        let st = state.borrow();
        if st.reconciling {
            return;
        }
    }
    state.borrow_mut().reconciling = true;
    struct ReconcileGuard<'a>(&'a Rc<RefCell<OutletRuntimeState>>);
    impl Drop for ReconcileGuard<'_> {
        fn drop(&mut self) {
            self.0.borrow_mut().reconciling = false;
        }
    }
    let _guard = ReconcileGuard(state);
    let mut tree = ViewTree { inner: tree_rc };
    let mut cur_snapshot: Vec<RouteEntryMeta<R>> = snapshot.to_vec();
    for _ in 0..MAX_REDIRECT_HOPS {
        let Some(top_meta) = cur_snapshot.last() else {
            break;
        };
        if state.borrow().active_entry_id == Some(top_meta.entry_id) {
            break;
        }
        let live_ids: Vec<u64> = cur_snapshot.iter().map(|e| e.entry_id).collect();
        teardown_outgoing_and_popped_routes(&mut tree, state, anchor_id, &live_ids);
        if tree.inner.borrow().node(anchor_id).is_none() {
            break;
        }
        let mounted = activate_top_route(
            &mut tree,
            OutletMountEnv {
                navigator,
                factory,
                outlet_scope,
                anchor_id,
            },
            parent,
            state,
            top_meta,
        );
        if tree.inner.borrow().node(anchor_id).is_none() {
            break;
        }
        tree.place_nodes_before_anchor(parent, anchor_id, &mounted);
        tree.notify_children_selector_mutation(parent);
        state.borrow_mut().active_entry_id = Some(top_meta.entry_id);
        let latest = navigator.entries_snapshot();
        if latest.last().map(|e| e.entry_id) == Some(top_meta.entry_id) {
            break;
        }
        cur_snapshot = latest;
    }
}

fn mount_router_outlet_fragment<R: Clone + PartialEq + 'static>(router: Router<R>) -> ViewFragment {
    ViewFragment::new(move |tree: &mut ViewTree, parent: Option<NodeId>| {
        let anchor_id = tree.create_anchor_node(parent);
        let outlet_scope = Scope::new();
        tree.inner
            .borrow_mut()
            .dom
            .sparse_mut()
            .directive_scopes
            .entry(anchor_id)
            .or_default()
            .push(outlet_scope);
        let tree_weak = Rc::downgrade(&tree.inner);
        let state = Rc::new(RefCell::new(OutletRuntimeState::default()));

        let cleanup_state = Rc::clone(&state);
        outlet_scope.on_cleanup(move || dispose_all_kept_routes(&cleanup_state));

        let navigator = router.navigator();
        let factory = Rc::clone(&router.factory);
        let state_eff = Rc::clone(&state);
        let effect = outlet_scope.run(|| {
            Effect::new(move || {
                let snapshot = navigator.entries_snapshot();
                untracked(|| {
                    reconcile_outlet(
                        ReconcileOutletCtx {
                            navigator,
                            factory: &factory,
                            outlet_scope,
                            tree_weak: &tree_weak,
                            parent,
                            anchor_id,
                            state: &state_eff,
                        },
                        &snapshot,
                    );
                });
            })
        });
        tree.attach_effect(anchor_id, effect);
        vec![anchor_id]
    })
}

struct OutletMountEnv<'a, R: Clone + PartialEq + 'static> {
    navigator: Navigator<R>,
    factory: &'a Rc<dyn Fn(&R) -> ViewFragment>,
    outlet_scope: Scope,
    anchor_id: NodeId,
}

fn mount_fragment_in_scope(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    route_scope: Scope,
    frag: ViewFragment,
) -> (Vec<NodeId>, Option<ViewFragment>, Scope) {
    let mount_scope = route_scope.run(Scope::new);
    let (ids, kept) = mount_scope.run(|| match frag.is_repeatable() {
        true => (
            frag.mount_retained(tree, parent).unwrap_or_default(),
            Some(frag),
        ),
        false => (frag.mount(tree, parent), None),
    });
    (ids, kept, mount_scope)
}

fn reactivate_kept_entry<R: Clone + PartialEq + 'static>(
    tree: &mut ViewTree,
    env: OutletMountEnv<'_, R>,
    parent: Option<NodeId>,
    state: &Rc<RefCell<OutletRuntimeState>>,
    entry: KeptRouteEntry,
    route: &R,
) -> Vec<NodeId> {
    let mut restore = EntryRestoreGuard {
        state,
        entry: Some(entry),
    };
    let Some(em) = restore.entry.as_mut() else {
        return Vec::new();
    };
    em.route_scope.set_paused(false);
    let frag = match em.fragment.take() {
        Some(f) => f,
        None => {
            em.route_scope.dispose();
            if tree.inner.borrow().node(env.anchor_id).is_none() {
                return abort_dead(&mut restore);
            }
            em.route_scope = env.outlet_scope.run(Scope::new);
            let f = em.route_scope.run(|| {
                provide_shared(env.navigator);
                (env.factory)(route)
            });
            if tree.inner.borrow().node(env.anchor_id).is_none() {
                return abort_dead(&mut restore);
            }
            f
        }
    };
    let (ids, kept, ms) = mount_fragment_in_scope(tree, parent, em.route_scope, frag);
    if tree.inner.borrow().node(env.anchor_id).is_none() {
        abort_mounted_dead(tree, ids, ms, None);
        return abort_dead(&mut restore);
    }
    (em.fragment, em.mount_scope, em.mounted_nodes) = (kept, Some(ms), ids.clone());
    ids
}

fn activate_top_route<R: Clone + PartialEq + 'static>(
    tree: &mut ViewTree,
    env: OutletMountEnv<'_, R>,
    parent: Option<NodeId>,
    state: &Rc<RefCell<OutletRuntimeState>>,
    top_meta: &RouteEntryMeta<R>,
) -> Vec<NodeId> {
    let existing = {
        let mut st = state.borrow_mut();
        st.kept_entries
            .iter()
            .position(|e| e.entry_id == top_meta.entry_id)
            .map(|i| st.kept_entries.swap_remove(i))
    };
    if let Some(entry) = existing {
        return reactivate_kept_entry(tree, env, parent, state, entry, &top_meta.route);
    }
    let route_scope = env.outlet_scope.run(Scope::new);
    let fragment = route_scope.run(|| {
        provide_shared(env.navigator);
        (env.factory)(&top_meta.route)
    });
    if tree.inner.borrow().node(env.anchor_id).is_none() {
        route_scope.dispose();
        return Vec::new();
    }
    let (mounted, kept_fragment, mount_scope) =
        mount_fragment_in_scope(tree, parent, route_scope, fragment);
    if tree.inner.borrow().node(env.anchor_id).is_none() {
        abort_mounted_dead(tree, mounted, mount_scope, Some(route_scope));
        return Vec::new();
    }
    state.borrow_mut().kept_entries.push(KeptRouteEntry {
        entry_id: top_meta.entry_id,
        route_scope,
        mount_scope: Some(mount_scope),
        fragment: kept_fragment,
        mounted_nodes: mounted.clone(),
    });
    mounted
}
