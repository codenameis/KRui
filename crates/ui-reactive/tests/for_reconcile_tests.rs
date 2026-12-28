#![forbid(unsafe_code)]

use krui_signals::{Effect, Scope, Signal};
use krui_ui_reactive::for_reconcile::{
    apply_sliced_for_plan, plan_sliced_for_update, reconcile_for_list, AnchorTarget, ForListState,
    ForMounters, ForReconcileHost,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

struct ScopeDropGuard(String, Rc<RefCell<Vec<String>>>);
impl Drop for ScopeDropGuard {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0.clone());
    }
}

fn log_scope_drop(log: &Rc<RefCell<Vec<String>>>, label: String) {
    let guard = ScopeDropGuard(label, Rc::clone(log));
    let _ = Effect::new(move || {
        let _keep = &guard;
    });
}

#[derive(Default)]
struct MockHostState {
    next_id: u32,
    live_nodes: Vec<u32>,
    committed_order: Vec<u32>,
    committed_scope_caps: Vec<(usize, usize)>,
    commit_calls: usize,
    clear_calls: usize,
    disposal_log: Rc<RefCell<Vec<String>>>,
}

impl MockHostState {
    fn alloc(&mut self) -> u32 {
        self.next_id += 1;
        self.live_nodes.push(self.next_id);
        self.next_id
    }
}

struct CoreMockHost {
    inner: Rc<RefCell<MockHostState>>,
}

impl CoreMockHost {
    fn new(inner: Rc<RefCell<MockHostState>>) -> Self {
        Self { inner }
    }
}

impl ForReconcileHost for CoreMockHost {
    type NodeId = u32;
    const TRACKS_OWNED_SCOPES: bool = true;

    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        let mut st = self.inner.borrow_mut();
        for id in &nodes {
            st.live_nodes.retain(|&n| n != *id);
            st.disposal_log.borrow_mut().push(format!("node:{id}"));
        }
        drop(st);
        if let Some(s) = scope {
            s.dispose();
        }
    }

    fn commit_anchor_nodes(
        &mut self,
        _target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: Vec<Scope>,
    ) {
        let mut st = self.inner.borrow_mut();
        st.commit_calls += 1;
        st.committed_order = ordered_nodes.to_vec();
        st.committed_scope_caps
            .push((owned_scopes.len(), owned_scopes.capacity()));
    }

    fn clear_anchor_empty(&mut self, _target: AnchorTarget<Self::NodeId>) {
        let mut st = self.inner.borrow_mut();
        st.clear_calls += 1;
        st.committed_order.clear();
    }
}

struct WebMockHost {
    inner: Rc<RefCell<MockHostState>>,
}

impl WebMockHost {
    fn new(inner: Rc<RefCell<MockHostState>>) -> Self {
        Self { inner }
    }
}

impl ForReconcileHost for WebMockHost {
    type NodeId = u32;
    const TRACKS_OWNED_SCOPES: bool = false;

    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        if let Some(s) = scope {
            s.dispose();
        }
        let mut st = self.inner.borrow_mut();
        for id in &nodes {
            st.live_nodes.retain(|&n| n != *id);
            st.disposal_log.borrow_mut().push(format!("node:{id}"));
        }
    }

    fn commit_anchor_nodes(
        &mut self,
        _target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: Vec<Scope>,
    ) {
        let mut st = self.inner.borrow_mut();
        st.commit_calls += 1;
        st.committed_order = ordered_nodes.to_vec();
        st.committed_scope_caps
            .push((owned_scopes.len(), owned_scopes.capacity()));
    }

    fn clear_anchor_empty(&mut self, _target: AnchorTarget<Self::NodeId>) {
        let mut st = self.inner.borrow_mut();
        st.clear_calls += 1;
        st.committed_order.clear();
    }
}

type NoEmptyCore = fn(&mut CoreMockHost, Option<u32>) -> Vec<u32>;
type NoEmptyWeb = fn(&mut WebMockHost, Option<u32>) -> Vec<u32>;

fn run_core_list<T: 'static, K: Eq + 'static>(
    h: &mut CoreMockHost,
    st: &RefCell<ForListState<T, K, u32>>,
    items: Vec<T>,
    kf: &impl Fn(&T) -> K,
    mf: &impl Fn(&mut CoreMockHost, Option<u32>, Signal<T>) -> Vec<u32>,
) {
    let t = AnchorTarget::new(Some(1), 2);
    reconcile_for_list(
        h,
        t,
        st,
        items,
        kf,
        ForMounters {
            item: mf,
            empty: None::<&NoEmptyCore>,
        },
    );
}

fn run_core_sliced<T: Clone + PartialEq + 'static, K: Eq + Hash + Clone>(
    h: &mut CoreMockHost,
    st: &RefCell<ForListState<T, K, u32>>,
    items: &[T],
    kf: &impl Fn(&T) -> K,
    mf: &impl Fn(&mut CoreMockHost, Option<u32>, Signal<T>) -> Vec<u32>,
    ef: Option<&impl Fn(&mut CoreMockHost, Option<u32>) -> Vec<u32>>,
) {
    let t = AnchorTarget::new(Some(1), 2);
    let plan = plan_sliced_for_update(&st.borrow(), items, kf, &|a, b| a == b);
    apply_sliced_for_plan(
        h,
        t,
        st,
        plan,
        &|a, b| a == b,
        ForMounters {
            item: mf,
            empty: ef,
        },
    );
}

#[test]
fn duplicate_keys_reuse_entries_in_fifo_order() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let mut host = CoreMockHost::new(Rc::clone(&raw));
    let state = RefCell::new(ForListState::<(&'static str, i32), &'static str, u32>::new());
    let row_sigs = Rc::new(RefCell::new(HashMap::new()));
    let sigs_ref = Rc::clone(&row_sigs);
    let mount_row =
        move |h: &mut CoreMockHost, _p: Option<u32>, sig: Signal<(&'static str, i32)>| {
            let mut st = h.inner.borrow_mut();
            let nid = st.alloc();
            log_scope_drop(&st.disposal_log, format!("scope:{nid}"));
            drop(st);
            let _ = sig.get_untracked();
            sigs_ref.borrow_mut().insert(nid, sig);
            vec![nid]
        };

    run_core_list(
        &mut host,
        &state,
        vec![("dup", 10), ("dup", 20), ("tail", 30)],
        &|it| it.0,
        &mount_row,
    );
    let init = raw.borrow().committed_order.clone();
    assert_eq!(init.len(), 3);

    run_core_list(
        &mut host,
        &state,
        vec![("tail", 31), ("dup", 99)],
        &|it| it.0,
        &mount_row,
    );
    assert_eq!(raw.borrow().committed_order, vec![init[2], init[0]]);
    assert_eq!(row_sigs.borrow()[&init[0]].get_untracked(), ("dup", 99));
    assert!(!raw.borrow().live_nodes.contains(&init[1]));

    run_core_sliced(
        &mut host,
        &state,
        &[("dup", 100), ("dup", 200)],
        &|it| it.0,
        &mount_row,
        None::<&NoEmptyCore>,
    );
    assert_eq!(raw.borrow().committed_order[0], init[0]);
    assert_ne!(raw.borrow().committed_order[1], init[0]);
}

#[test]
fn same_order_and_noop_skip_commit_anchor_nodes() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let mut host = WebMockHost::new(Rc::clone(&raw));
    let state = RefCell::new(ForListState::<(i32, i32), i32, u32>::new());
    let row_sigs = Rc::new(RefCell::new(HashMap::new()));
    let sigs_ref = Rc::clone(&row_sigs);
    let mount_row = move |h: &mut WebMockHost, _p: Option<u32>, sig: Signal<(i32, i32)>| {
        let nid = h.inner.borrow_mut().alloc();
        sigs_ref.borrow_mut().insert(nid, sig);
        vec![nid]
    };

    let init = [(1, 10), (2, 20)];
    let target = AnchorTarget::new(Some(1), 2);
    let plan = plan_sliced_for_update(&state.borrow(), &init, &|it| it.0, &|a, b| a == b);
    apply_sliced_for_plan(
        &mut host,
        target,
        &state,
        plan,
        &|a, b| a == b,
        ForMounters {
            item: &mount_row,
            empty: None::<&NoEmptyWeb>,
        },
    );
    assert_eq!(raw.borrow().commit_calls, 1);

    let noop = plan_sliced_for_update(&state.borrow(), &init, &|it| it.0, &|a, b| a == b);
    assert!(noop.is_noop());
    apply_sliced_for_plan(
        &mut host,
        target,
        &state,
        noop,
        &|a, b| a == b,
        ForMounters {
            item: &mount_row,
            empty: None::<&NoEmptyWeb>,
        },
    );
    assert_eq!(raw.borrow().commit_calls, 1);

    let upd = [(1, 10), (2, 25)];
    let same = plan_sliced_for_update(&state.borrow(), &upd, &|it| it.0, &|a, b| a == b);
    assert!(!same.is_noop());
    apply_sliced_for_plan(
        &mut host,
        target,
        &state,
        same,
        &|a, b| a == b,
        ForMounters {
            item: &mount_row,
            empty: None::<&NoEmptyWeb>,
        },
    );
    let row2_id = raw.borrow().committed_order[1];
    assert_eq!(raw.borrow().commit_calls, 1);
    assert_eq!(raw.borrow().clear_calls, 0);
    assert_eq!(row_sigs.borrow()[&row2_id].get_untracked(), (2, 25));
}

#[test]
fn empty_branch_roundtrip_mounts_and_disposes_cleanly() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let mut host = CoreMockHost::new(Rc::clone(&raw));
    let state = RefCell::new(ForListState::<i32, i32, u32>::new());
    let mount_row = |h: &mut CoreMockHost, _p: Option<u32>, _sig: Signal<i32>| {
        vec![h.inner.borrow_mut().alloc()]
    };
    let empty_fn = |h: &mut CoreMockHost, _p: Option<u32>| vec![h.inner.borrow_mut().alloc()];

    run_core_sliced(&mut host, &state, &[], &|k| *k, &mount_row, Some(&empty_fn));
    assert_eq!(raw.borrow().committed_order.len(), 1);
    let empty_id = raw.borrow().committed_order[0];
    assert!(plan_sliced_for_update(&state.borrow(), &[], &|k| *k, &|a, b| a == b).is_noop());
    assert_eq!(raw.borrow().commit_calls, 1);

    run_core_sliced(
        &mut host,
        &state,
        &[7],
        &|k| *k,
        &mount_row,
        Some(&empty_fn),
    );
    assert!(!raw.borrow().live_nodes.contains(&empty_id));
    assert_eq!(raw.borrow().committed_order.len(), 1);

    run_core_sliced(
        &mut host,
        &state,
        &[],
        &|k| *k,
        &mount_row,
        None::<&NoEmptyCore>,
    );
    assert!(raw.borrow().live_nodes.is_empty());
    assert_eq!(raw.borrow().clear_calls, 1);
}

#[test]
fn reentrant_effect_during_signal_update_does_not_borrow_panic() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let mut host = CoreMockHost::new(Rc::clone(&raw));
    let state = Rc::new(RefCell::new(ForListState::<(i32, i32), i32, u32>::new()));
    let observed = Rc::new(RefCell::new(Vec::new()));

    let state_ref = Rc::clone(&state);
    let obs_ref = Rc::clone(&observed);
    let mount_row = move |h: &mut CoreMockHost, _p: Option<u32>, sig: Signal<(i32, i32)>| {
        let st_read = Rc::clone(&state_ref);
        let ob = Rc::clone(&obs_ref);
        let _ = Effect::new(move || {
            let val = sig.get();
            let can_borrow = st_read.try_borrow().is_ok();
            ob.borrow_mut().push((val.1, can_borrow));
        });
        vec![h.inner.borrow_mut().alloc()]
    };

    run_core_list(&mut host, &state, vec![(1, 10)], &|it| it.0, &mount_row);
    run_core_list(
        &mut host,
        &state,
        vec![(1, 20), (2, 30)],
        &|it| it.0,
        &mount_row,
    );
    assert_eq!(*observed.borrow(), vec![(10, true), (30, true), (20, true)]);
}

#[test]
fn preserves_distinct_disposal_orders_and_scope_alloc_policy() {
    let run = |core_order: bool| -> (Vec<String>, Vec<(usize, usize)>) {
        let raw = Rc::new(RefCell::new(MockHostState::default()));
        let state = RefCell::new(ForListState::<i32, i32, u32>::new());
        let t = AnchorTarget::new(Some(1), 2);
        if core_order {
            let mut host = CoreMockHost::new(Rc::clone(&raw));
            let m = |h: &mut CoreMockHost, _p: Option<u32>, _sig: Signal<i32>| {
                let mut st = h.inner.borrow_mut();
                let id = st.alloc();
                log_scope_drop(&st.disposal_log, format!("scope:{id}"));
                vec![id]
            };
            reconcile_for_list(
                &mut host,
                t,
                &state,
                vec![1],
                &|k| *k,
                ForMounters {
                    item: &m,
                    empty: None::<&NoEmptyCore>,
                },
            );
            reconcile_for_list(
                &mut host,
                t,
                &state,
                Vec::new(),
                &|k| *k,
                ForMounters {
                    item: &m,
                    empty: None::<&NoEmptyCore>,
                },
            );
        } else {
            let mut host = WebMockHost::new(Rc::clone(&raw));
            let m = |h: &mut WebMockHost, _p: Option<u32>, _sig: Signal<i32>| {
                let mut st = h.inner.borrow_mut();
                let id = st.alloc();
                log_scope_drop(&st.disposal_log, format!("scope:{id}"));
                vec![id]
            };
            reconcile_for_list(
                &mut host,
                t,
                &state,
                vec![1],
                &|k| *k,
                ForMounters {
                    item: &m,
                    empty: None::<&NoEmptyWeb>,
                },
            );
            reconcile_for_list(
                &mut host,
                t,
                &state,
                Vec::new(),
                &|k| *k,
                ForMounters {
                    item: &m,
                    empty: None::<&NoEmptyWeb>,
                },
            );
        }
        let st = raw.borrow();
        let out = (
            st.disposal_log.borrow().clone(),
            st.committed_scope_caps.clone(),
        );
        out
    };

    let (core_log, core_caps) = run(true);
    assert_eq!(core_log, vec!["node:1", "scope:1"]);
    assert_eq!(core_caps, vec![(1, 1)]);

    let (web_log, web_caps) = run(false);
    assert_eq!(web_log, vec!["scope:1", "node:1"]);
    assert_eq!(web_caps, vec![(0, 0)]);
}

fn mount_tracked_web_row(h: &mut WebMockHost, _p: Option<u32>, sig: Signal<i32>) -> Vec<u32> {
    let mut st = h.inner.borrow_mut();
    let nid = st.alloc();
    let val = sig.get_untracked();
    log_scope_drop(&st.disposal_log, format!("scope:{val}:{nid}"));
    vec![nid]
}

fn mount_tracked_core_row(h: &mut CoreMockHost, _p: Option<u32>, sig: Signal<i32>) -> Vec<u32> {
    let mut st = h.inner.borrow_mut();
    let nid = st.alloc();
    let val = sig.get_untracked();
    log_scope_drop(&st.disposal_log, format!("row:{val}:{nid}"));
    vec![nid]
}

#[test]
fn reentrant_mount_list_update_does_not_clobber_or_leak_scopes() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let state = Rc::new(RefCell::new(ForListState::<i32, i32, u32>::new()));
    let items_sig = Signal::new(Vec::<i32>::new());
    let parent_scope = Scope::current();
    let raw_ref = Rc::clone(&raw);
    let st_ref = Rc::clone(&state);
    let _effect = Effect::new(move || {
        let items = items_sig.get();
        let r = Rc::clone(&raw_ref);
        let st = Rc::clone(&st_ref);
        krui_signals::untracked(|| {
            parent_scope.run(|| {
                let mut host = WebMockHost::new(r);
                let t = AnchorTarget::new(Some(10), 20);
                reconcile_for_list(
                    &mut host,
                    t,
                    &st,
                    items,
                    &|k| *k,
                    ForMounters {
                        item: &mount_tracked_web_row,
                        empty: None::<&NoEmptyWeb>,
                    },
                );
            });
        });
    });

    let mut host = WebMockHost::new(Rc::clone(&raw));
    let t = AnchorTarget::new(Some(10), 20);
    let mount_and_trigger = move |h: &mut WebMockHost, p: Option<u32>, sig: Signal<i32>| {
        let nodes = mount_tracked_web_row(h, p, sig);
        items_sig.set(vec![2, 3]);
        nodes
    };
    reconcile_for_list(
        &mut host,
        t,
        &state,
        vec![1],
        &|k| *k,
        ForMounters {
            item: &mount_and_trigger,
            empty: None::<&NoEmptyWeb>,
        },
    );

    {
        let st = raw.borrow();
        assert_eq!(st.committed_order, vec![2, 3]);
        assert_eq!(st.live_nodes, vec![2, 3]);
        assert_eq!(st.commit_calls, 1);
        assert_eq!(*st.disposal_log.borrow(), vec!["scope:1:1", "node:1"]);
    }

    items_sig.set(Vec::new());
    let st = raw.borrow();
    assert!(st.live_nodes.is_empty());
    assert_eq!(
        *st.disposal_log.borrow(),
        vec![
            "scope:1:1",
            "node:1",
            "scope:2:2",
            "node:2",
            "scope:3:3",
            "node:3"
        ]
    );
}

#[test]
fn reentrant_empty_mounter_populates_list_without_clobber_or_leak() {
    let raw = Rc::new(RefCell::new(MockHostState::default()));
    let state = Rc::new(RefCell::new(ForListState::<i32, i32, u32>::new()));
    let items_sig = Signal::new(vec![1_i32]);
    let parent_scope = Scope::current();
    let raw_ref = Rc::clone(&raw);
    let st_ref = Rc::clone(&state);
    let _effect = Effect::new(move || {
        let plan = items_sig.with(|slice| {
            krui_signals::untracked(|| {
                plan_sliced_for_update(&st_ref.borrow(), slice, &|k| *k, &|a, b| a == b)
            })
        });
        if plan.is_noop() {
            return;
        }
        let r = Rc::clone(&raw_ref);
        let st = Rc::clone(&st_ref);
        krui_signals::untracked(|| {
            parent_scope.run(|| {
                let mut host = CoreMockHost::new(r);
                let t = AnchorTarget::new(Some(10), 20);
                apply_sliced_for_plan(
                    &mut host,
                    t,
                    &st,
                    plan,
                    &|a, b| a == b,
                    ForMounters {
                        item: &mount_tracked_core_row,
                        empty: None::<&NoEmptyCore>,
                    },
                );
            });
        });
    });
    assert_eq!(raw.borrow().commit_calls, 1);

    let mut host = CoreMockHost::new(Rc::clone(&raw));
    let t = AnchorTarget::new(Some(10), 20);
    let empty_plan = plan_sliced_for_update(&state.borrow(), &[], &|k| *k, &|a, b| a == b);
    let mount_empty = move |h: &mut CoreMockHost, _p: Option<u32>| {
        let mut st = h.inner.borrow_mut();
        let nid = st.alloc();
        log_scope_drop(&st.disposal_log, format!("empty:{nid}"));
        drop(st);
        items_sig.set(vec![10, 20]);
        vec![nid]
    };
    apply_sliced_for_plan(
        &mut host,
        t,
        &state,
        empty_plan,
        &|a, b| a == b,
        ForMounters {
            item: &mount_tracked_core_row,
            empty: Some(&mount_empty),
        },
    );

    let st = raw.borrow();
    assert_eq!(st.committed_order, vec![3, 4]);
    assert_eq!(st.live_nodes, vec![3, 4]);
    assert_eq!(st.commit_calls, 2);
    assert_eq!(
        *st.disposal_log.borrow(),
        vec!["node:1", "row:1:1", "node:2", "empty:2"]
    );
}
