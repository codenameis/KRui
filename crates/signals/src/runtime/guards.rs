//! RAII scope, untracked, tracking-frame, and batch-depth guards for [`super::ReactiveRuntime`].

use super::{flush_pending_subscribers, ComputedState, RUNTIME};
use crate::arena::TrackingFrame;

pub(crate) struct ScopeStackGuard;
impl Drop for ScopeStackGuard {
    fn drop(&mut self) {
        if RUNTIME
            .try_with(|rt| {
                if let Ok(mut rt_mut) = rt.try_borrow_mut() {
                    if rt_mut.scope_stack.len() > 1 {
                        rt_mut.scope_stack.pop();
                    }
                }
            })
            .is_err()
        {
            // [Domain Why]: TLS runtime is already torn down during thread exit.
        }
    }
}

pub(crate) struct UntrackedGuard {
    pub(crate) saved: Option<Vec<TrackingFrame>>,
    pub(crate) had_outer_tracking: bool,
}
impl Drop for UntrackedGuard {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            let had_outer = self.had_outer_tracking;
            if RUNTIME
                .try_with(|rt| {
                    if let Ok(mut rt_mut) = rt.try_borrow_mut() {
                        if had_outer {
                            rt_mut.untracked_in_tracking_depth =
                                rt_mut.untracked_in_tracking_depth.saturating_sub(1);
                        }
                        rt_mut.tracking_stack = saved;
                    }
                })
                .is_err()
            {
                // [Domain Why]: TLS runtime is already torn down during thread exit.
            }
        }
    }
}

pub(crate) struct TrackingFrameGuard;
impl Drop for TrackingFrameGuard {
    fn drop(&mut self) {
        let should_flush = RUNTIME
            .try_with(|rt| {
                let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                    return false;
                };
                if let Some(frame) = rt_mut.tracking_stack.pop() {
                    if let Some(sub) = rt_mut.subscribers.get_mut(frame.sub_id.index as usize) {
                        if sub.alive
                            && sub.generation == frame.sub_id.generation
                            && sub.state == ComputedState::Computing
                        {
                            sub.state = ComputedState::Clean;
                        }
                    }
                }
                rt_mut.can_flush_immediately()
                    && !rt_mut.pending_subscribers.is_empty()
                    && !std::thread::panicking()
            })
            .unwrap_or(false);
        if should_flush {
            flush_pending_subscribers();
        }
    }
}

pub(crate) struct BatchDepthGuard {
    pub(crate) flush_on_zero: bool,
}
impl Drop for BatchDepthGuard {
    fn drop(&mut self) {
        let should_flush = RUNTIME
            .try_with(|rt| {
                if let Ok(mut rt_mut) = rt.try_borrow_mut() {
                    rt_mut.batch_depth = rt_mut.batch_depth.saturating_sub(1);
                    self.flush_on_zero
                        && rt_mut.can_flush_immediately()
                        && !std::thread::panicking()
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if should_flush {
            flush_pending_subscribers();
        }
    }
}
