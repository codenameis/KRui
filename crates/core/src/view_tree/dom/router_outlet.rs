//! Keep-Alive typed router (`Router<R>`, `create_router`) and `<RouterOutlet>` component.
//!
//! Enforces explicit separation between persistent `route_scope` (owns local `Signal`s, `Computed`s,
//! `Resource`s, and paused-when-inactive `on_frame` callbacks) and ephemeral `mount_scope` (owns
//! live `ViewTree` DOM/GPU nodes and slot-binding `Effect`s, torn down immediately on `push`).

use crate::view_tree::{NodeId, ViewFragment, ViewTree, ViewTreeInner};
use krui_signals::{provide_shared, untracked, Effect, Navigator, RouteEntryMeta, Scope};
use krui_ui_types::component::{with_component_mount, KruiComponent};
use std::cell::RefCell;
use std::marker::PhantomData;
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
    /// Builds the mounted [`ViewFragment`] prop consumed by `<RouterOutlet as KruiComponent>::render_with_props`.
    pub fn build_props(self) -> ViewFragment {
        mount_router_outlet_fragment(self.router)
    }
}

impl KruiComponent for RouterOutlet {
    type Props = ViewFragment;
    type Output = ViewFragment;

    fn render_with_props(props: Self::Props) -> Self::Output {
        props
    }
}

struct KeptRouteEntry {
    entry_id: u64,
    route_scope: Scope,
    mount_scope: Option<Scope>,
    fragment: Option<ViewFragment>,
    mounted_nodes: Vec<NodeId>,
}

#[derive(Default)]
struct OutletRuntimeState {
    active_entry_id: Option<u64>,
    kept_entries: Vec<KeptRouteEntry>,
    reconciling: bool,
}

fn mount_router_outlet_fragment<R: Clone + PartialEq + 'static>(router: Router<R>) -> ViewFragment {
    ViewFragment::new(move |tree: &mut ViewTree, parent: Option<NodeId>| {
        let anchor_id = tree.create_anchor_node(parent);
        let outlet_scope = Scope::current();
        let tree_weak = Rc::downgrade(&tree.inner);
        let state = Rc::new(RefCell::new(OutletRuntimeState::default()));

        let cleanup_state = Rc::clone(&state);
        outlet_scope.on_cleanup(move || dispose_all_kept_routes(&cleanup_state));

        let navigator = router.navigator();
        let factory = Rc::clone(&router.factory);
        let state_eff = Rc::clone(&state);
        let _phantom: PhantomData<R> = PhantomData;
        let effect = outlet_scope.run(|| {
            Effect::new(move || {
                let snapshot = navigator.entries_snapshot();
                let _ = _phantom;
                untracked(|| {
                    reconcile_outlet(
                        navigator,
                        &factory,
                        outlet_scope,
                        &tree_weak,
                        parent,
                        anchor_id,
                        &state_eff,
                        &snapshot,
                    );
                });
            })
        });
        tree.inner.borrow_mut().push_effect(anchor_id, effect);
        vec![anchor_id]
    })
}

fn dispose_all_kept_routes(state: &Rc<RefCell<OutletRuntimeState>>) {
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

#[expect(
    clippy::too_many_arguments,
    reason = "Outlet reconciliation coordinates navigator, factory, scopes, tree handle, and snapshot"
)]
fn reconcile_outlet<R: Clone + PartialEq + 'static>(
    navigator: Navigator<R>,
    factory: &Rc<dyn Fn(&R) -> ViewFragment>,
    outlet_scope: Scope,
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    state: &Rc<RefCell<OutletRuntimeState>>,
    snapshot: &[RouteEntryMeta<R>],
) {
    const MAX_REDIRECT_HOPS: usize = 8;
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
        teardown_outgoing_and_popped_routes(&mut tree, state, &live_ids);
        let mounted = activate_top_route(
            &mut tree,
            OutletMountEnv {
                navigator,
                factory,
                outlet_scope,
            },
            parent,
            state,
            top_meta,
        );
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

fn teardown_outgoing_and_popped_routes(
    tree: &mut ViewTree,
    state: &Rc<RefCell<OutletRuntimeState>>,
    live_ids: &[u64],
) {
    let mut entries = std::mem::take(&mut state.borrow_mut().kept_entries);
    let mut retained = Vec::with_capacity(entries.len());
    let mut popped = Vec::new();
    for mut entry in entries.drain(..) {
        if live_ids.contains(&entry.entry_id) {
            if !entry.mounted_nodes.is_empty() || entry.mount_scope.is_some() {
                unmount_entry_nodes(tree, &mut entry, true);
            }
            retained.push(entry);
        } else {
            unmount_entry_nodes(tree, &mut entry, false);
            popped.push(entry);
        }
    }
    state.borrow_mut().kept_entries = retained;
    for entry in popped {
        entry.route_scope.dispose();
    }
}

struct OutletMountEnv<'a, R: Clone + PartialEq + 'static> {
    navigator: Navigator<R>,
    factory: &'a Rc<dyn Fn(&R) -> ViewFragment>,
    outlet_scope: Scope,
}

fn activate_top_route<R: Clone + PartialEq + 'static>(
    tree: &mut ViewTree,
    env: OutletMountEnv<'_, R>,
    parent: Option<NodeId>,
    state: &Rc<RefCell<OutletRuntimeState>>,
    top_meta: &RouteEntryMeta<R>,
) -> Vec<NodeId> {
    let OutletMountEnv {
        navigator,
        factory,
        outlet_scope,
    } = env;
    let existing = {
        let mut st = state.borrow_mut();
        st.kept_entries
            .iter()
            .position(|e| e.entry_id == top_meta.entry_id)
            .map(|idx| st.kept_entries.swap_remove(idx))
    };
    if let Some(mut entry) = existing {
        entry.route_scope.set_paused(false);
        let mount_scope = entry.route_scope.run(Scope::new);
        let retained_frag = entry.fragment.take();
        let mounted = mount_scope.run(|| {
            with_component_mount(|| match retained_frag {
                Some(frag) if frag.is_repeatable() => {
                    let ids = frag.mount_retained(tree, parent).unwrap_or_default();
                    (ids, Some(frag))
                }
                Some(frag) => (frag.mount(tree, parent), None),
                None => (
                    entry
                        .route_scope
                        .run(|| factory(&top_meta.route))
                        .mount(tree, parent),
                    None,
                ),
            })
        });
        entry.fragment = mounted.1;
        entry.mount_scope = Some(mount_scope);
        entry.mounted_nodes = mounted.0.clone();
        state.borrow_mut().kept_entries.push(entry);
        return mounted.0;
    }

    let route_scope = outlet_scope.run(Scope::new);
    let fragment = route_scope.run(|| {
        provide_shared(navigator);
        factory(&top_meta.route)
    });
    let mount_scope = route_scope.run(Scope::new);
    let (mounted, kept_fragment) = mount_scope.run(|| {
        with_component_mount(|| {
            if fragment.is_repeatable() {
                let ids = fragment.mount_retained(tree, parent).unwrap_or_default();
                (ids, Some(fragment))
            } else {
                (fragment.mount(tree, parent), None)
            }
        })
    });
    state.borrow_mut().kept_entries.push(KeptRouteEntry {
        entry_id: top_meta.entry_id,
        route_scope,
        mount_scope: Some(mount_scope),
        fragment: kept_fragment,
        mounted_nodes: mounted.clone(),
    });
    mounted
}
