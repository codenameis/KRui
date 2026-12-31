//! Shared 4-step unidirectional frame turn driver (`UiTurnDriver`).

use crate::component::ComponentInstance;
use crate::runtime_handle::RuntimeHandle;
use krui_ui_types::{BridgeNodeId, DispatchedEvent, RetainedTreeBridge};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MAX_EMIT_DRAIN_PASSES: usize = 32;

thread_local! {
    static TURN_DIFF_VISITS: Cell<u64> = const { Cell::new(0) };
}

/// Returns the cumulative number of component `reconcile` bodies visited since the last reset (`I5`/`W3`).
#[must_use]
pub fn turn_diff_visits() -> u64 {
    TURN_DIFF_VISITS.with(Cell::get)
}

/// Resets the thread-local `turn_diff_visits` counter (`I5`/`W3`).
pub fn reset_turn_diff_visits() {
    TURN_DIFF_VISITS.with(|c| c.set(0));
}

/// Increments `turn_diff_visits` from macro-generated `reconcile` entry points.
#[doc(hidden)]
pub fn __record_turn_diff_visit() {
    TURN_DIFF_VISITS.with(|c| c.set(c.get().saturating_add(1)));
}

/// Outcome returned by checked [`UiTurnDriver::try_flush_turn_with_bridge`] when emit draining settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnFlushOutcome {
    pub did_work: bool,
    pub passes_executed: u8,
}

/// Policy controlling whether `reconcile` runs when child `Emit<T>` draining hits its pass cap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NonQuiescentCommitPolicy {
    /// Skip reconciling partial non-quiescent state and report failure.
    #[default]
    SkipReconcile,
    /// Commit whatever work completed before clearing residual pending emits.
    CommitPartial,
}

/// Error returned when child `Emit<T>` cascades fail to settle within `MAX_EMIT_DRAIN_PASSES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnFlushError {
    EmitPassCapExceeded { max_passes: usize },
}

impl std::fmt::Display for TurnFlushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmitPassCapExceeded { max_passes } => {
                write!(f, "emit drain exceeded pass cap ({max_passes})")
            }
        }
    }
}

impl std::error::Error for TurnFlushError {}

struct MountedTree<V: ComponentInstance<Ctx>, Ctx> {
    root: V,
    state: V::MountState,
    emit_cap_hit: bool,
    pending_reconcile_from_cap: bool,
    emit_cap_overflow_count: u64,
}

/// Executes the strict 4-step frame turn order over a mounted root component and retained tree:
/// 1. Run buffered retained-DOM events and completed `Job` callbacks (`Job` slot cleared first).
/// 2. Drain child `Emit<T>` queues upward into direct parent handlers until quiescent.
/// 3. Diff changed `Prop<T>` ports and `.htmlx` bindings (including keyed `each` lists).
/// 4. Leave CSS restyle, layout, and GPU/CPU presentation to the hosting engine loop.
pub struct UiTurnDriver<V, Ctx>
where
    V: ComponentInstance<Ctx>,
{
    runtime: RuntimeHandle,
    events: Rc<RefCell<Vec<DispatchedEvent>>>,
    mounted: Option<MountedTree<V, Ctx>>,
    non_quiescent_policy: NonQuiescentCommitPolicy,
    last_flush_error: Option<TurnFlushError>,
    _ctx: std::marker::PhantomData<fn(&Ctx)>,
}

impl<V: ComponentInstance<Ctx>, Ctx> UiTurnDriver<V, Ctx> {
    /// Creates an unmounted turn driver bound to `runtime`.
    #[must_use]
    pub fn new(runtime: RuntimeHandle) -> Self {
        Self {
            runtime,
            events: Rc::new(RefCell::new(Vec::new())),
            mounted: None,
            non_quiescent_policy: NonQuiescentCommitPolicy::SkipReconcile,
            last_flush_error: None,
            _ctx: std::marker::PhantomData,
        }
    }

    /// Configures whether partial state is reconciled when `Emit<T>` draining hits its pass cap.
    #[must_use]
    pub const fn with_non_quiescent_policy(mut self, policy: NonQuiescentCommitPolicy) -> Self {
        self.non_quiescent_policy = policy;
        self
    }

    /// Returns the error from the most recent flush, if any.
    #[must_use]
    pub const fn last_flush_error(&self) -> Option<TurnFlushError> {
        self.last_flush_error
    }

    /// Mounts the root component once onto any [`RetainedTreeBridge`] implementation.
    pub fn mount_with_bridge(&mut self, bridge: &mut dyn RetainedTreeBridge, ctx: &Ctx) {
        if self.mounted.is_some() {
            return;
        }
        let owner_id = self.runtime.next_component_id();
        let mut root = V::create(ctx, owner_id, &self.runtime);
        let mut state = root.mount(owner_id, bridge, None, ctx, &self.runtime);
        root.reconcile(&mut state, bridge, ctx, &self.runtime);
        root.flush_node_commands(&mut state, bridge);
        self.mounted = Some(MountedTree {
            root,
            state,
            emit_cap_hit: false,
            pending_reconcile_from_cap: false,
            emit_cap_overflow_count: 0,
        });
    }

    /// Executes one full frontend turn flush against any [`RetainedTreeBridge`].
    pub fn flush_turn_with_bridge(
        &mut self,
        bridge: &mut dyn RetainedTreeBridge,
        ctx: &Ctx,
    ) -> bool {
        match self.try_flush_turn_with_bridge(bridge, ctx) {
            Ok(outcome) => outcome.did_work,
            Err(_) => self.non_quiescent_policy == NonQuiescentCommitPolicy::CommitPartial,
        }
    }

    /// Executes one full frontend turn flush and reports [`TurnFlushError::EmitPassCapExceeded`]
    /// if child `Emit<T>` draining did not settle within `MAX_EMIT_DRAIN_PASSES`.
    pub fn try_flush_turn_with_bridge(
        &mut self,
        bridge: &mut dyn RetainedTreeBridge,
        ctx: &Ctx,
    ) -> Result<TurnFlushOutcome, TurnFlushError> {
        self.last_flush_error = None;
        let Some(mounted) = self.mounted.as_mut() else {
            return Ok(TurnFlushOutcome {
                did_work: false,
                passes_executed: 0,
            });
        };
        let mut did_work = false;
        let dom_events = bridge.drain_events();
        for event in &dom_events {
            did_work |= mounted
                .root
                .dispatch_event(&mut mounted.state, event, ctx, &self.runtime);
        }

        let mut quiescent = false;
        let mut passes_executed = 0_u8;
        for _ in 0..MAX_EMIT_DRAIN_PASSES {
            passes_executed = passes_executed.saturating_add(1);
            if !drain_one_pass(mounted, &self.runtime) {
                quiescent = true;
                break;
            }
            did_work = true;
        }
        if !quiescent {
            quiescent = !drain_one_pass(mounted, &self.runtime);
        }
        mounted.emit_cap_hit = !quiescent;
        if !quiescent {
            mounted.emit_cap_overflow_count = mounted.emit_cap_overflow_count.saturating_add(1);
            mounted.root.clear_pending_emits(&mut mounted.state);
        }
        let repair_pending = quiescent && std::mem::take(&mut mounted.pending_reconcile_from_cap);
        let did_any_work = did_work || repair_pending;
        let should_reconcile = did_any_work
            && (quiescent || self.non_quiescent_policy == NonQuiescentCommitPolicy::CommitPartial);
        if should_reconcile {
            mounted
                .root
                .reconcile(&mut mounted.state, bridge, ctx, &self.runtime);
            mounted.root.flush_node_commands(&mut mounted.state, bridge);
        }
        if quiescent {
            Ok(TurnFlushOutcome {
                did_work: did_any_work,
                passes_executed,
            })
        } else {
            if self.non_quiescent_policy == NonQuiescentCommitPolicy::SkipReconcile && did_work {
                mounted.pending_reconcile_from_cap = true;
            }
            let err = TurnFlushError::EmitPassCapExceeded {
                max_passes: MAX_EMIT_DRAIN_PASSES,
            };
            self.last_flush_error = Some(err);
            Err(err)
        }
    }

    /// Unmounts the root component and drops it, cancelling all active `Job` slots immediately.
    pub fn unmount_with_bridge(&mut self, bridge: &mut dyn RetainedTreeBridge) {
        if let Some(mounted) = self.mounted.take() {
            mounted.root.unmount(mounted.state, bridge);
        }
        self.events.borrow_mut().clear();
        drop(self.runtime.drain_completed_jobs());
    }

    /// Returns `true` if the most recent flush stopped at `MAX_EMIT_DRAIN_PASSES`.
    #[must_use]
    pub const fn last_flush_hit_emit_cap(&self) -> bool {
        match self.mounted.as_ref() {
            Some(m) => m.emit_cap_hit,
            None => false,
        }
    }

    /// Returns total number of flushes that exceeded `MAX_EMIT_DRAIN_PASSES`.
    #[must_use]
    pub const fn emit_cap_overflow_count(&self) -> u64 {
        match self.mounted.as_ref() {
            Some(m) => m.emit_cap_overflow_count,
            None => 0,
        }
    }

    /// Returns the shared event buffer handle for test/bridge integrations.
    #[must_use]
    pub fn event_queue(&self) -> Rc<RefCell<Vec<DispatchedEvent>>> {
        Rc::clone(&self.events)
    }

    /// Returns the root component's single HTML5 host node ID when mounted.
    #[must_use]
    pub fn root_node(&self) -> Option<BridgeNodeId> {
        self.mounted.as_ref().map(|m| V::root_node(&m.state))
    }

    /// Returns a reference to the mounted runtime handle.
    #[must_use]
    pub const fn runtime(&self) -> &RuntimeHandle {
        &self.runtime
    }
}

fn drain_one_pass<V: ComponentInstance<Ctx>, Ctx>(
    mounted: &mut MountedTree<V, Ctx>,
    runtime: &RuntimeHandle,
) -> bool {
    let mut pass_work = false;
    for job in runtime.drain_completed_jobs() {
        let consumed = mounted
            .root
            .apply_completed_job(&mut mounted.state, job)
            .is_none();
        pass_work |= consumed;
    }
    if mounted.root.drain_child_emits(&mut mounted.state) {
        pass_work = true;
    }
    pass_work
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{CompletedJob, ComponentId};
    use crate::harness::ManualAsyncBridge;
    use krui_ui_types::{EventModifiers, EventTargetId, UiDomEventKind};
    use std::sync::Arc;

    #[derive(Default)]
    struct MockRetainedBridge {
        next_id: u32,
    }

    impl MockRetainedBridge {
        fn alloc_id(&mut self) -> BridgeNodeId {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            BridgeNodeId::new(id, 0)
        }
    }

    impl RetainedTreeBridge for MockRetainedBridge {
        fn register_scoped_stylesheet(&mut self, _scope_key: &'static str, _css: &str) {}
        fn create_element(
            &mut self,
            _parent: Option<BridgeNodeId>,
            _tag: &'static str,
        ) -> BridgeNodeId {
            self.alloc_id()
        }
        fn create_anchor(&mut self, _parent: Option<BridgeNodeId>) -> BridgeNodeId {
            self.alloc_id()
        }
        fn place_nodes_before_anchor(
            &mut self,
            _parent: Option<BridgeNodeId>,
            _anchor: BridgeNodeId,
            _nodes: &[BridgeNodeId],
        ) {
        }
        fn unmount(&mut self, _node: BridgeNodeId) {}
        fn set_text(&mut self, _node: BridgeNodeId, _text: &str) {}
        fn set_attr(&mut self, _node: BridgeNodeId, _name: &str, _value: &str) {}
        fn remove_attr(&mut self, _node: BridgeNodeId, _name: &str) {}
        fn set_classes(&mut self, _node: BridgeNodeId, _classes: &[&str]) {}
        fn set_css_var(&mut self, _node: BridgeNodeId, _name: &str, _value: &str) {}
        fn set_disabled(&mut self, _node: BridgeNodeId, _disabled: bool) {}
        fn set_event_listener(
            &mut self,
            _node: BridgeNodeId,
            _kind: UiDomEventKind,
            _modifiers: EventModifiers,
            _target: EventTargetId,
        ) {
        }
        fn drain_events(&mut self) -> Vec<DispatchedEvent> {
            Vec::new()
        }
    }

    struct LoopingComponent {
        cleared: u32,
    }

    impl ComponentInstance<()> for LoopingComponent {
        type MountState = BridgeNodeId;

        fn create(_ctx: &(), _owner_id: ComponentId, _runtime: &RuntimeHandle) -> Self {
            Self { cleared: 0 }
        }

        fn mount(
            &mut self,
            _owner_id: ComponentId,
            tree: &mut dyn RetainedTreeBridge,
            parent: Option<BridgeNodeId>,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) -> Self::MountState {
            tree.create_element(parent, "div")
        }

        fn root_node(state: &Self::MountState) -> BridgeNodeId {
            *state
        }

        fn set_external_classes(
            &mut self,
            _state: &mut Self::MountState,
            _classes: &[&str],
            _tree: &mut dyn RetainedTreeBridge,
        ) {
        }

        fn dispatch_event(
            &mut self,
            _state: &mut Self::MountState,
            _event: &DispatchedEvent,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) -> bool {
            false
        }

        fn apply_completed_job(
            &mut self,
            _state: &mut Self::MountState,
            job: CompletedJob,
        ) -> Option<CompletedJob> {
            Some(job)
        }

        fn drain_child_emits(&mut self, _state: &mut Self::MountState) -> bool {
            true
        }

        fn clear_pending_emits(&mut self, _state: &mut Self::MountState) {
            self.cleared += 1;
        }

        fn reconcile(
            &mut self,
            _state: &mut Self::MountState,
            _tree: &mut dyn RetainedTreeBridge,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) {
        }

        fn unmount(self, state: Self::MountState, tree: &mut dyn RetainedTreeBridge) {
            tree.unmount(state);
        }
    }

    #[test]
    fn try_flush_turn_reports_emit_pass_cap_overflow_and_clears_queue() {
        let mut tree = MockRetainedBridge::default();
        let rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut driver = UiTurnDriver::<LoopingComponent, ()>::new(rt);
        driver.mount_with_bridge(&mut tree, &());
        let err = driver
            .try_flush_turn_with_bridge(&mut tree, &())
            .expect_err("looping emits must hit pass cap");
        assert_eq!(
            err,
            TurnFlushError::EmitPassCapExceeded {
                max_passes: MAX_EMIT_DRAIN_PASSES
            }
        );
        assert!(driver.last_flush_hit_emit_cap());
        assert_eq!(driver.last_flush_error(), Some(err));
        assert_eq!(driver.emit_cap_overflow_count(), 1);
        assert_eq!(driver.mounted.as_ref().expect("mounted").root.cleared, 1);
        assert!(!driver.flush_turn_with_bridge(&mut tree, &()));
    }

    struct CountdownComponent {
        remaining: usize,
        reconciles: u32,
    }

    impl ComponentInstance<()> for CountdownComponent {
        type MountState = BridgeNodeId;

        fn create(_ctx: &(), _owner_id: ComponentId, _runtime: &RuntimeHandle) -> Self {
            Self {
                remaining: 0,
                reconciles: 0,
            }
        }
        fn mount(
            &mut self,
            _owner_id: ComponentId,
            tree: &mut dyn RetainedTreeBridge,
            parent: Option<BridgeNodeId>,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) -> Self::MountState {
            tree.create_element(parent, "div")
        }
        fn root_node(state: &Self::MountState) -> BridgeNodeId {
            *state
        }
        fn set_external_classes(
            &mut self,
            _state: &mut Self::MountState,
            _classes: &[&str],
            _tree: &mut dyn RetainedTreeBridge,
        ) {
        }
        fn dispatch_event(
            &mut self,
            _state: &mut Self::MountState,
            _event: &DispatchedEvent,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) -> bool {
            false
        }
        fn apply_completed_job(
            &mut self,
            _state: &mut Self::MountState,
            job: CompletedJob,
        ) -> Option<CompletedJob> {
            Some(job)
        }
        fn drain_child_emits(&mut self, _state: &mut Self::MountState) -> bool {
            if self.remaining > 0 {
                self.remaining -= 1;
                true
            } else {
                false
            }
        }
        fn clear_pending_emits(&mut self, _state: &mut Self::MountState) {
            self.remaining = 0;
        }
        fn reconcile(
            &mut self,
            _state: &mut Self::MountState,
            _tree: &mut dyn RetainedTreeBridge,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) {
            self.reconciles += 1;
        }
        fn unmount(self, state: Self::MountState, tree: &mut dyn RetainedTreeBridge) {
            tree.unmount(state);
        }
    }

    #[test]
    fn exact_32_pass_cascade_settles_and_33_recovers_next_turn() {
        let mut tree = MockRetainedBridge::default();
        let rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut d = UiTurnDriver::<CountdownComponent, ()>::new(rt);
        d.mount_with_bridge(&mut tree, &());
        d.mounted.as_mut().expect("m").root.remaining = MAX_EMIT_DRAIN_PASSES;
        let out = d
            .try_flush_turn_with_bridge(&mut tree, &())
            .expect("32 must settle");
        assert_eq!(
            out,
            TurnFlushOutcome {
                did_work: true,
                passes_executed: MAX_EMIT_DRAIN_PASSES as u8,
            }
        );

        d.mounted.as_mut().expect("m").root.remaining = MAX_EMIT_DRAIN_PASSES + 1;
        assert!(d.try_flush_turn_with_bridge(&mut tree, &()).is_err());
        let rec_before = d.mounted.as_ref().expect("m").root.reconciles;
        assert!(d.flush_turn_with_bridge(&mut tree, &()));
        assert_eq!(
            d.mounted.as_ref().expect("m").root.reconciles,
            rec_before + 1
        );
    }

    #[test]
    fn commit_partial_policy_reconciles_immediately_on_cap_hit() {
        let mut tree = MockRetainedBridge::default();
        let rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut d = UiTurnDriver::<CountdownComponent, ()>::new(rt)
            .with_non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial);
        d.mount_with_bridge(&mut tree, &());
        let rec0 = d.mounted.as_ref().expect("m").root.reconciles;
        d.mounted.as_mut().expect("m").root.remaining = MAX_EMIT_DRAIN_PASSES + 5;
        assert!(d.flush_turn_with_bridge(&mut tree, &()));
        assert!(d.last_flush_hit_emit_cap());
        assert_eq!(d.mounted.as_ref().expect("m").root.reconciles, rec0 + 1);
    }
}
