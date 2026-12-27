//! Retained `UiTurnDriver` card grid component and clock/yield primitives for `stress_bench`.

use super::StressTheme;
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use ui::{
    BridgeNodeId, CompletedJob, ComponentId, ComponentInstance, DispatchedEvent,
    RetainedTreeBridge, RuntimeHandle,
};

pub(super) struct YieldOnce(pub(super) bool);

impl Future for YieldOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

pub(super) struct BenchClock {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
    #[cfg(target_arch = "wasm32")]
    start_ms: f64,
}

impl BenchClock {
    pub(super) fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                start: std::time::Instant::now(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let start_ms = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now());
            Self { start_ms }
        }
    }

    pub(super) fn elapsed_us(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let now_ms = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(self.start_ms, |p| p.now());
            let us = ((now_ms - self.start_ms).max(0.0) * 1000.0).round();
            if us.is_finite() && us >= 0.0 {
                us as u64
            } else {
                0
            }
        }
    }
}

pub(super) struct StressGridCtx {
    pub(super) card_count: usize,
    pub(super) theme: StressTheme,
    pub(super) step: Rc<Cell<usize>>,
    pub(super) reconcile_calls: Rc<Cell<usize>>,
    pub(super) created_nodes: Cell<usize>,
}

pub(super) struct StressGridState {
    root: BridgeNodeId,
    cards: Vec<BridgeNodeId>,
}

pub(super) struct StressGridView {
    step: Rc<Cell<usize>>,
    last_step: usize,
}

impl ComponentInstance<StressGridCtx> for StressGridView {
    type MountState = StressGridState;

    fn create(ctx: &StressGridCtx, _owner_id: ComponentId, _runtime: &RuntimeHandle) -> Self {
        Self {
            step: Rc::clone(&ctx.step),
            last_step: ctx.step.get(),
        }
    }

    fn mount(
        &mut self,
        _owner_id: ComponentId,
        tree: &mut dyn RetainedTreeBridge,
        parent: Option<BridgeNodeId>,
        ctx: &StressGridCtx,
        _runtime: &RuntimeHandle,
    ) -> Self::MountState {
        let root = tree.create_element(parent, "section");
        tree.set_classes(root, &["stress-grid", ctx.theme.accent_class()]);
        let mut cards = Vec::with_capacity(ctx.card_count);
        for i in 0..ctx.card_count {
            let card = tree.create_element(Some(root), "article");
            tree.set_classes(card, &["stress-card", ctx.theme.accent_class()]);
            tree.set_attr(card, "data-idx", &i.to_string());
            tree.set_text(card, ctx.theme.label());
            cards.push(card);
        }
        ctx.created_nodes.set(1 + cards.len());
        StressGridState { root, cards }
    }

    fn root_node(state: &Self::MountState) -> BridgeNodeId {
        state.root
    }

    fn set_external_classes(
        &mut self,
        state: &mut Self::MountState,
        classes: &[&str],
        tree: &mut dyn RetainedTreeBridge,
    ) {
        tree.set_classes(state.root, classes);
    }

    fn dispatch_event(
        &mut self,
        _state: &mut Self::MountState,
        _event: &DispatchedEvent,
        _ctx: &StressGridCtx,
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
        let cur = self.step.get();
        if cur != self.last_step {
            self.last_step = cur;
            true
        } else {
            false
        }
    }

    fn reconcile(
        &mut self,
        state: &mut Self::MountState,
        tree: &mut dyn RetainedTreeBridge,
        ctx: &StressGridCtx,
        _runtime: &RuntimeHandle,
    ) {
        ctx.reconcile_calls
            .set(ctx.reconcile_calls.get().saturating_add(1));
        let step = ctx.step.get();
        let accent = ctx.theme.accent_token();
        let theme_cls = ctx.theme.accent_class();
        let mut label_buf = String::with_capacity(32);
        for (i, &card) in state.cards.iter().enumerate() {
            let is_active = ((i + step) & 3) == 0;
            let classes: &[&str] = if is_active {
                &["stress-card", theme_cls, "is-active"]
            } else {
                &["stress-card", theme_cls]
            };
            tree.set_classes(card, classes);
            label_buf.clear();
            label_buf.push_str(accent);
            label_buf.push('-');
            if is_active {
                label_buf.push_str("on");
            } else {
                label_buf.push_str("off");
            }
            tree.set_text(card, &label_buf);
        }
    }

    fn unmount(self, state: Self::MountState, tree: &mut dyn RetainedTreeBridge) {
        tree.unmount(state.root);
    }
}
