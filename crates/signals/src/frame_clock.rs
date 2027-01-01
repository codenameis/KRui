//! First-class `FrameClock`, closed-form analytical spring physics, and compositor animation drivers.

use crate::spring::SPRING_SETTLE_EPSILON;
pub use crate::spring::step_analytical_spring;

use crate::arena::ScopedDtCallback;
use crate::runtime::session_hub::active_session;
use crate::{ScopeId, Signal, batch, current_scope_id, is_scope_alive};
use std::cell::Cell;
use std::rc::Rc;

/// Registers a UI-thread poller for `Resource<T>` or background async tasks that drains
/// completed background callbacks on each frame tick.
///
/// Automatically removed when its owning `Scope` is disposed or when the poller returns `false`
/// (indicating it has completed or its weak reference expired).
pub fn register_async_poller(poll: impl Fn() -> bool + 'static) {
    register_async_poller_with_retention(move || {
        let active = poll();
        (active, active)
    });
}

/// Registers a UI-thread poller that explicitly distinguishes `(keep_registered, active)`:
/// - `keep_registered`: whether this poller should remain registered for future ticks.
/// - `active`: whether an async task is currently in-flight or was just drained on this tick.
pub fn register_async_poller_with_retention(poll: impl Fn() -> (bool, bool) + 'static) {
    crate::runtime::session_hub::register_session_async_poller(poll);
}

/// Polls all registered async task queues on the currently active session's UI thread.
///
/// Releases borrows before invoking callbacks so re-entrant `register_async_poller` calls never
/// panic. Returns `true` if any task ran or remains active.
pub fn poll_async_tasks() -> bool {
    crate::runtime::scope::poll_active_session_tasks()
}

/// Frame timing information passed to `on_frame` callbacks by the renderer's vblank clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTick {
    /// Monotonically increasing frame index.
    pub frame_number: u64,
    /// Delta time since previous frame in seconds.
    pub dt_seconds: f32,
    /// Total elapsed time since clock creation in seconds.
    pub elapsed_seconds: f32,
}

#[cfg(test)]
pub(crate) fn register_session_frame_callback(callback: impl FnMut(f32) + 'static) {
    let scope_id = current_scope_id();
    let sess = active_session();
    let dead = {
        let mut list = sess.inner.frame_callbacks.borrow_mut();
        let mut dead = Vec::new();
        let mut idx = 0_usize;
        while idx < list.len() {
            if is_scope_alive(list[idx].scope_id) {
                idx += 1;
            } else {
                dead.push(list.swap_remove(idx));
            }
        }
        list.push(ScopedDtCallback {
            scope_id,
            callback: Box::new(callback),
        });
        dead
    };
    drop(dead);
}

fn run_session_frame_callbacks(dt_seconds: f32) {
    let sess = active_session();
    let taken = {
        let mut list = std::mem::take(&mut *sess.inner.frame_callbacks.borrow_mut());
        list.retain(|entry| is_scope_alive(entry.scope_id));
        list
    };
    if taken.is_empty() {
        return;
    }

    let start_epoch = sess.inner.reset_epoch.get();
    struct FrameCallbackRestoreGuard<'a> {
        sess: &'a crate::runtime::session_hub::ReactiveSession,
        start_epoch: u64,
        remaining: std::vec::IntoIter<ScopedDtCallback>,
        processed: Vec<ScopedDtCallback>,
    }
    impl Drop for FrameCallbackRestoreGuard<'_> {
        fn drop(&mut self) {
            if self.sess.inner.reset_epoch.get() != self.start_epoch {
                return;
            }
            if let Ok(mut list) = self.sess.inner.frame_callbacks.try_borrow_mut() {
                let newly_added = std::mem::take(&mut *list);
                self.processed.extend(
                    self.remaining
                        .by_ref()
                        .filter(|e| is_scope_alive(e.scope_id)),
                );
                self.processed.extend(
                    newly_added
                        .into_iter()
                        .filter(|e| is_scope_alive(e.scope_id)),
                );
                *list = std::mem::take(&mut self.processed);
            }
        }
    }

    let cap = taken.len();
    let mut guard = FrameCallbackRestoreGuard {
        sess: &sess,
        start_epoch,
        remaining: taken.into_iter(),
        processed: Vec::with_capacity(cap),
    };
    for mut entry in guard.remaining.by_ref() {
        if sess.inner.reset_epoch.get() != start_epoch {
            break;
        }
        if is_scope_alive(entry.scope_id) {
            if !crate::is_scope_paused(entry.scope_id) {
                let scope = crate::Scope::from_id(entry.scope_id);
                let cb = &mut entry.callback;
                scope.run(|| cb(dt_seconds));
            }
            if sess.inner.reset_epoch.get() != start_epoch {
                break;
            }
            if is_scope_alive(entry.scope_id) {
                guard.processed.push(entry);
            }
        }
    }
}

struct ScopedFrameCallback {
    scope_id: ScopeId,
    callback: Box<dyn FnMut(FrameTick)>,
}

struct ScopedActiveCheck {
    scope_id: ScopeId,
    check: Box<dyn Fn() -> bool>,
}

/// First-class per-frame animation driver tied directly to the renderer's frame cadence.
pub struct FrameClock {
    frame_number: u64,
    elapsed_seconds: f32,
    callbacks: Vec<ScopedFrameCallback>,
    active_checks: Vec<ScopedActiveCheck>,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameClock {
    /// Creates a new `FrameClock`.
    pub fn new() -> Self {
        Self {
            frame_number: 0,
            elapsed_seconds: 0.0,
            callbacks: Vec::new(),
            active_checks: Vec::new(),
        }
    }

    /// Removes any callbacks and active checks whose owning `Scope` has been disposed.
    pub fn prune_disposed_scopes(&mut self) {
        self.callbacks
            .retain(|entry| is_scope_alive(entry.scope_id));
        self.active_checks
            .retain(|entry| is_scope_alive(entry.scope_id));
    }

    /// Returns the number of currently active (non-disposed) per-frame callbacks.
    pub fn active_callback_count(&self) -> usize {
        self.callbacks
            .iter()
            .filter(|entry| is_scope_alive(entry.scope_id))
            .count()
    }

    /// Registers a per-frame callback tied to the current `Scope` and the renderer's frame cadence.
    pub fn on_frame(&mut self, callback: impl FnMut(FrameTick) + 'static) {
        self.prune_disposed_scopes();
        self.callbacks.push(ScopedFrameCallback {
            scope_id: current_scope_id(),
            callback: Box::new(callback),
        });
    }

    /// Registers a predicate that reports whether an animation driver is currently converging.
    pub fn register_active_check(&mut self, check: impl Fn() -> bool + 'static) {
        self.prune_disposed_scopes();
        self.active_checks.push(ScopedActiveCheck {
            scope_id: current_scope_id(),
            check: Box::new(check),
        });
    }

    /// Returns `true` if any non-disposed animation driver is currently active.
    pub fn has_active_animations(&self) -> bool {
        self.active_checks.iter().any(|entry| {
            is_scope_alive(entry.scope_id)
                && !crate::is_scope_paused(entry.scope_id)
                && (entry.check)()
        })
    }

    /// Advances the frame clock by `dt_seconds`, draining completed async tasks, pruning disposed
    /// scope drivers, and running all live frame callbacks inside a single glitch-free `batch`.
    pub fn tick(&mut self, dt_seconds: f32) -> FrameTick {
        let _ = poll_async_tasks();
        self.prune_disposed_scopes();

        let safe_dt = if dt_seconds.is_finite() && dt_seconds > 0.0 {
            dt_seconds
        } else {
            0.0
        };
        self.frame_number += 1;
        self.elapsed_seconds += safe_dt;

        let tick_info = FrameTick {
            frame_number: self.frame_number,
            dt_seconds: safe_dt,
            elapsed_seconds: self.elapsed_seconds,
        };

        batch(|| {
            for entry in &mut self.callbacks {
                if is_scope_alive(entry.scope_id) && !crate::is_scope_paused(entry.scope_id) {
                    let scope = crate::Scope::from_id(entry.scope_id);
                    let cb = &mut entry.callback;
                    scope.run(|| cb(tick_info));
                }
            }
            run_session_frame_callbacks(safe_dt);
        });

        tick_info
    }

    /// Creates an exact closed-form analytical spring driver (`spring_to`) that smoothly animates
    /// a `f32` value toward `target` on every frame clock tick without Euler instability on large `dt`.
    pub fn spring_to(
        &mut self,
        initial: f32,
        target: impl Into<Signal<f32>>,
        stiffness: f32,
        damping: f32,
    ) -> Signal<f32> {
        let target = target.into();
        let current = Signal::new_frame_driven(initial);
        let velocity_cell = Rc::new(Cell::new(0.0_f32));

        let vel_for_check = velocity_cell.clone();
        self.register_active_check(move || {
            let raw_goal = target.get_untracked();
            let goal = if raw_goal.is_finite() { raw_goal } else { 0.0 };
            let pos = current.get_untracked();
            let vel = vel_for_check.get();
            !pos.is_finite()
                || !vel.is_finite()
                || (goal - pos).abs() >= SPRING_SETTLE_EPSILON
                || vel.abs() >= SPRING_SETTLE_EPSILON
        });

        self.on_frame(move |tick| {
            let raw_goal = target.get_untracked();
            let goal = if raw_goal.is_finite() { raw_goal } else { 0.0 };
            let pos = current.get_untracked();
            let vel = velocity_cell.get();
            if pos.is_finite()
                && vel.is_finite()
                && (goal - pos).abs() < SPRING_SETTLE_EPSILON
                && vel.abs() < SPRING_SETTLE_EPSILON
            {
                current.set_if_changed(goal);
                velocity_cell.set(0.0);
                return;
            }
            let (next_pos, next_vel) =
                step_analytical_spring(pos, vel, goal, stiffness, damping, tick.dt_seconds);
            velocity_cell.set(next_vel);
            current.set_if_changed(next_pos);
        });

        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn root_frame_callback_reset_does_not_resurrect_pre_reset_callback() {
        crate::reset_reactive_runtime();
        let old_calls = Arc::new(AtomicUsize::new(0));
        let new_calls = Arc::new(AtomicUsize::new(0));
        let old_c = Arc::clone(&old_calls);
        let new_c = Arc::clone(&new_calls);
        register_session_frame_callback(move |_| {
            let n = old_c.fetch_add(1, Ordering::Relaxed);
            if n == 0 {
                crate::reset_reactive_runtime();
                let nc = Arc::clone(&new_c);
                register_session_frame_callback(move |_| {
                    nc.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
        let mut clock = FrameClock::new();
        let _ = clock.tick(0.016);
        let _ = clock.tick(0.016);
        assert_eq!(old_calls.load(Ordering::Relaxed), 1);
        assert_eq!(new_calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn spring_to_handles_non_finite_target_initial_and_damping() {
        crate::reset_reactive_runtime();
        let mut clock = FrameClock::new();
        let inf_target = Signal::new(f32::INFINITY);
        let s_inf = clock.spring_to(0.0, inf_target, 100.0, 20.0);
        let _ = clock.tick(0.016);
        assert_eq!(s_inf.get_untracked(), 0.0);
        assert!(!clock.has_active_animations());

        let target_10 = Signal::new(10.0);
        let s_nan_init = clock.spring_to(f32::NAN, target_10, 100.0, 20.0);
        assert!(clock.has_active_animations());
        let _ = clock.tick(0.016);
        assert_eq!(s_nan_init.get_untracked(), 10.0);

        let s_nan_damp = clock.spring_to(0.0, target_10, 100.0, f32::NAN);
        let _ = clock.tick(0.016);
        assert_eq!(s_nan_damp.get_untracked(), 10.0);
        assert!(!clock.has_active_animations());
    }
}
