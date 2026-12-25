//! Shared 4-step unidirectional frame turn driver (`UiTurnDriver`).

#[cfg(feature = "native-engine")]
use crate::bridge::ViewTreeBridge;
use crate::bridge::{BridgeNodeId, DispatchedEvent, RetainedTreeBridge};
use crate::component::ComponentInstance;
use crate::runtime_handle::RuntimeHandle;
#[cfg(feature = "native-engine")]
use krui_core::ViewTree;
use std::cell::RefCell;
use std::rc::Rc;

const MAX_EMIT_DRAIN_PASSES: usize = 32;

/// Outcome returned by checked [`UiTurnDriver::try_flush_turn_with_bridge`] when emit draining settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnFlushOutcome {
    pub did_work: bool,
    pub passes_executed: u8,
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
            _ctx: std::marker::PhantomData,
        }
    }

    /// Mounts the root component once into a `krui_core::ViewTree` and performs initial reconcile.
    #[cfg(feature = "native-engine")]
    pub fn mount(&mut self, tree: &mut ViewTree, ctx: &Ctx) {
        let mut bridge = ViewTreeBridge::new(tree, Rc::clone(&self.events));
        self.mount_with_bridge(&mut bridge, ctx);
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
        self.mounted = Some(MountedTree {
            root,
            state,
            emit_cap_hit: false,
            emit_cap_overflow_count: 0,
        });
    }

    /// Mounts the root component once onto a `krui_web::WebDomTree`.
    #[cfg(feature = "web-dom")]
    pub fn mount_web(&mut self, tree: &mut krui_web::WebDomTree, ctx: &Ctx) {
        let mut bridge = crate::web_bridge::WebDomTreeBridge::with_wake(
            tree,
            Rc::clone(&self.events),
            self.runtime.async_bridge(),
        );
        self.mount_with_bridge(&mut bridge, ctx);
    }

    /// Executes one full frontend turn flush against a `krui_core::ViewTree`.
    #[cfg(feature = "native-engine")]
    pub fn flush_turn(&mut self, tree: &mut ViewTree, ctx: &Ctx) -> bool {
        let mut bridge = ViewTreeBridge::new(tree, Rc::clone(&self.events));
        self.flush_turn_with_bridge(&mut bridge, ctx)
    }

    /// Executes one full frontend turn flush against a `krui_web::WebDomTree`.
    #[cfg(feature = "web-dom")]
    pub fn flush_turn_web(&mut self, tree: &mut krui_web::WebDomTree, ctx: &Ctx) -> bool {
        let mut bridge = crate::web_bridge::WebDomTreeBridge::with_wake(
            tree,
            Rc::clone(&self.events),
            self.runtime.async_bridge(),
        );
        self.flush_turn_with_bridge(&mut bridge, ctx)
    }

    /// Executes one full frontend turn flush against a `krui_core::ViewTree`, returning an error
    /// if child `Emit<T>` draining exceeded `MAX_EMIT_DRAIN_PASSES`.
    #[cfg(feature = "native-engine")]
    pub fn try_flush_turn(
        &mut self,
        tree: &mut ViewTree,
        ctx: &Ctx,
    ) -> Result<TurnFlushOutcome, TurnFlushError> {
        let mut bridge = ViewTreeBridge::new(tree, Rc::clone(&self.events));
        self.try_flush_turn_with_bridge(&mut bridge, ctx)
    }

    /// Executes one full frontend turn flush against a `krui_web::WebDomTree`, returning an error
    /// if child `Emit<T>` draining exceeded `MAX_EMIT_DRAIN_PASSES`.
    #[cfg(feature = "web-dom")]
    pub fn try_flush_turn_web(
        &mut self,
        tree: &mut krui_web::WebDomTree,
        ctx: &Ctx,
    ) -> Result<TurnFlushOutcome, TurnFlushError> {
        let mut bridge = crate::web_bridge::WebDomTreeBridge::with_wake(
            tree,
            Rc::clone(&self.events),
            self.runtime.async_bridge(),
        );
        self.try_flush_turn_with_bridge(&mut bridge, ctx)
    }

    /// Executes one full frontend turn flush against any [`RetainedTreeBridge`].
    pub fn flush_turn_with_bridge(
        &mut self,
        bridge: &mut dyn RetainedTreeBridge,
        ctx: &Ctx,
    ) -> bool {
        match self.try_flush_turn_with_bridge(bridge, ctx) {
            Ok(outcome) => outcome.did_work,
            Err(_) => true,
        }
    }

    /// Executes one full frontend turn flush and reports [`TurnFlushError::EmitPassCapExceeded`]
    /// if child `Emit<T>` draining did not settle within `MAX_EMIT_DRAIN_PASSES`.
    pub fn try_flush_turn_with_bridge(
        &mut self,
        bridge: &mut dyn RetainedTreeBridge,
        ctx: &Ctx,
    ) -> Result<TurnFlushOutcome, TurnFlushError> {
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
            let mut pass_work = false;
            for job in self.runtime.drain_completed_jobs() {
                let consumed = mounted
                    .root
                    .apply_completed_job(&mut mounted.state, job)
                    .is_none();
                pass_work |= consumed;
            }
            if mounted.root.drain_child_emits(&mut mounted.state) {
                pass_work = true;
            }
            if !pass_work {
                quiescent = true;
                break;
            }
            did_work = true;
        }
        mounted.emit_cap_hit = !quiescent;
        if !quiescent {
            mounted.emit_cap_overflow_count = mounted.emit_cap_overflow_count.saturating_add(1);
            mounted.root.clear_pending_emits(&mut mounted.state);
        }

        if did_work {
            mounted
                .root
                .reconcile(&mut mounted.state, bridge, ctx, &self.runtime);
        }
        if quiescent {
            Ok(TurnFlushOutcome {
                did_work,
                passes_executed,
            })
        } else {
            Err(TurnFlushError::EmitPassCapExceeded {
                max_passes: MAX_EMIT_DRAIN_PASSES,
            })
        }
    }

    /// Unmounts the root component from a `krui_core::ViewTree`.
    #[cfg(feature = "native-engine")]
    pub fn unmount(&mut self, tree: &mut ViewTree) {
        let mut bridge = ViewTreeBridge::new(tree, Rc::clone(&self.events));
        self.unmount_with_bridge(&mut bridge);
    }

    /// Unmounts the root component from a `krui_web::WebDomTree`.
    #[cfg(feature = "web-dom")]
    pub fn unmount_web(&mut self, tree: &mut krui_web::WebDomTree) {
        let mut bridge = crate::web_bridge::WebDomTreeBridge::new(tree, Rc::clone(&self.events));
        self.unmount_with_bridge(&mut bridge);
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

#[cfg(all(test, feature = "native-engine"))]
mod tests {
    use super::*;
    use crate::bridge::{CompletedJob, ComponentId};
    use crate::harness::ManualAsyncBridge;
    use std::sync::Arc;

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
        let mut tree = ViewTree::new();
        let rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut driver = UiTurnDriver::<LoopingComponent, ()>::new(rt);
        driver.mount(&mut tree, &());
        let err = driver
            .try_flush_turn(&mut tree, &())
            .expect_err("looping emits must hit pass cap");
        assert_eq!(
            err,
            TurnFlushError::EmitPassCapExceeded {
                max_passes: MAX_EMIT_DRAIN_PASSES
            }
        );
        assert!(driver.last_flush_hit_emit_cap());
        assert_eq!(driver.emit_cap_overflow_count(), 1);
        assert_eq!(driver.mounted.as_ref().expect("mounted").root.cleared, 1);
    }
}
