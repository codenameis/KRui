//! In-place / CoW `Signal::update` acquisition guards and post-update subscriber flushing.

use crate::arena_types::empty_any_rc;
use crate::runtime::{flush_pending_subscribers, SignalId, RUNTIME};
use std::any::Any;
use std::rc::Rc;

pub(crate) enum UpdateAcquire<T> {
    None,
    InPlace(Rc<T>),
    Cow(Rc<T>),
}

pub(crate) struct UpdatingFlagGuard(pub(crate) SignalId);

impl Drop for UpdatingFlagGuard {
    fn drop(&mut self) {
        let id = self.0;
        let _ = RUNTIME.try_with(|rt| {
            if let Ok(mut rt_mut) = rt.try_borrow_mut() {
                if let Some(pos) = rt_mut.updating_signals.iter().position(|s| *s == id) {
                    rt_mut.updating_signals.swap_remove(pos);
                }
            }
        });
    }
}

pub(crate) struct InPlaceUpdateGuard<T: 'static> {
    pub(crate) sig_id: SignalId,
    pub(crate) held_rc: Option<Rc<T>>,
}

impl<T: 'static> Drop for InPlaceUpdateGuard<T> {
    fn drop(&mut self) {
        let restored: Option<Rc<dyn Any>> = self.held_rc.take().map(|r| r as Rc<dyn Any>);
        let id = self.sig_id;
        let _ = RUNTIME.try_with(|rt| {
            let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                return;
            };
            if let Some(pos) = rt_mut.updating_signals.iter().position(|s| *s == id) {
                rt_mut.updating_signals.swap_remove(pos);
            }
            if !rt_mut.is_signal_alive(id) {
                return;
            }
            let slot = &mut rt_mut.signals[id.index as usize];
            slot.updating_in_place = false;
            let keep_override = slot.overridden_during_update && !std::thread::panicking();
            slot.overridden_during_update = false;
            if !keep_override {
                if let Some(v) = restored {
                    slot.value = v;
                }
            }
        });
    }
}

pub(crate) fn acquire_signal_for_update<T: 'static>(id: SignalId) -> UpdateAcquire<T> {
    RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        if !rt_mut.is_signal_alive(id) || rt_mut.updating_signals.contains(&id) {
            return UpdateAcquire::None;
        }
        rt_mut.updating_signals.push(id);
        let slot = &mut rt_mut.signals[id.index as usize];
        slot.overridden_during_update = false;
        if slot.borrow_depth == 0 && Rc::strong_count(&slot.value) == 1 {
            let raw = std::mem::replace(&mut slot.value, empty_any_rc());
            match Rc::downcast::<T>(raw) {
                Ok(typed_rc) => {
                    slot.updating_in_place = true;
                    UpdateAcquire::InPlace(typed_rc)
                }
                Err(orig) => {
                    slot.value = orig;
                    rt_mut.updating_signals.pop();
                    UpdateAcquire::None
                }
            }
        } else {
            match Rc::downcast::<T>(slot.value.clone()) {
                Ok(typed_rc) => UpdateAcquire::Cow(typed_rc),
                Err(_) => {
                    rt_mut.updating_signals.pop();
                    UpdateAcquire::None
                }
            }
        }
    })
}

pub(crate) fn finish_signal_update(id: SignalId) {
    let should_flush = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        if !rt.is_signal_alive(id) {
            return false;
        }
        if rt.signals[id.index as usize].borrow_depth > 0 {
            rt.signals[id.index as usize].deferred_notify = true;
            return false;
        }
        rt.notify_signal_changed(id);
        rt.can_flush_immediately()
    });
    if should_flush {
        flush_pending_subscribers();
    }
}
