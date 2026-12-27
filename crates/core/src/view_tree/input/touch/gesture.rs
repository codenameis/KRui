//! Touch end/cancel lifecycle, gesture bubbling, and inertial fling scheduling.

use super::{
    ActiveFling, FlingState, FLING_DECAY_PER_SEC, MAX_FLING_DT_SECONDS, MIN_FLING_SPEED_PX_PER_SEC,
    STOP_FLING_SPEED_PX_PER_SEC,
};
use crate::view_tree::dom::dom_store::EventListeners;
use crate::view_tree::pointer_events::compute_node_local_coords;
use crate::view_tree::ViewTree;
use krui_signals::{batch, FrameClock, Scope};
use krui_ui_types::{LongPressEvent, Mods, PinchEvent, RecognizedGesture, SwipeEvent};
use std::cell::RefCell;
use std::rc::Rc;

impl ViewTree {
    pub(super) fn handle_touch_ended(
        &mut self,
        clock: &mut FrameClock,
        pointer_id: u64,
        x: f32,
        y: f32,
        dt_seconds: f32,
    ) -> bool {
        let (gesture, matched, was_scrolled, fling_v) = {
            let mut inner = self.inner.borrow_mut();
            let touch = inner.interaction.touch_mut();
            let now_ms = touch.advance_clock_ms(dt_seconds);
            let gesture = touch
                .recognizer
                .pointer_up(pointer_id, x, y, now_ms, Mods::default());
            if matches!(gesture, Some(RecognizedGesture::Pinch(_))) {
                super::cancel_primary_touch_for_pinch(&mut inner);
                (gesture, false, false, 0.0)
            } else if touch.active_pointer != Some(pointer_id) {
                (gesture, false, false, 0.0)
            } else {
                touch.active_pointer = None;
                let was_scrolled = touch.scrolled;
                let v = touch.velocity_y;
                touch.scrolled = false;
                touch.velocity_y = 0.0;
                if was_scrolled {
                    if let Some(pid) = inner.interaction.clear_on_touch_scroll() {
                        crate::view_tree::sync::notify_selector_state_change(&mut inner, pid);
                    }
                    inner.mark_dirty();
                }
                (gesture, true, was_scrolled, v)
            }
        };
        let mut swipe_consumed = false;
        match gesture {
            Some(RecognizedGesture::Pinch(ev)) => return dispatch_pinch_event(self, ev),
            Some(RecognizedGesture::Swipe(ev)) => {
                swipe_consumed = dispatch_swipe_event(self, ev);
            }
            _ => {}
        }
        if !matched {
            return swipe_consumed;
        }
        if !was_scrolled {
            return self.dispatch_pointer_up_at(x, y) || swipe_consumed;
        }
        if !swipe_consumed && fling_v.abs() >= MIN_FLING_SPEED_PX_PER_SEC {
            spawn_touch_fling(self, clock, x, y, fling_v);
        }
        true
    }

    pub(super) fn handle_touch_cancelled(&mut self, pointer_id: u64) -> bool {
        let (gesture, primary_cancelled) = {
            let mut inner = self.inner.borrow_mut();
            let touch = inner.interaction.touch_mut();
            let gesture = touch.recognizer.pointer_cancel(pointer_id, Mods::default());
            if touch.active_pointer == Some(pointer_id) {
                touch.reset();
                if let Some(pid) = inner.interaction.clear_on_touch_scroll() {
                    crate::view_tree::sync::notify_selector_state_change(&mut inner, pid);
                }
                inner.mark_dirty();
                (gesture, true)
            } else {
                (gesture, false)
            }
        };
        if let Some(RecognizedGesture::Pinch(ev)) = gesture {
            let _ = dispatch_pinch_event(self, ev);
            return true;
        }
        primary_cancelled
    }
}

type GestureCallback<E> = Rc<dyn Fn(E) -> bool>;

fn dispatch_bubble_gesture<E: Copy>(
    tree: &ViewTree,
    (x, y): (f32, f32),
    has_any: fn(&EventListeners) -> bool,
    extract: fn(&EventListeners) -> Option<GestureCallback<E>>,
    with_local: impl Fn(f32, f32) -> E,
) -> bool {
    let chain: Vec<(GestureCallback<E>, f32, f32)> = {
        let inner = tree.inner.borrow();
        if !inner.dom.sparse().listeners.values().any(has_any) {
            return false;
        }
        let modal = crate::view_tree::semantics::active_modal_dialog(&inner);
        let mut out = Vec::new();
        let mut cur = crate::view_tree::hit_test::hit_test_any_node(&inner, x, y);
        if let (Some(_), Some(start)) = (modal, cur) {
            if !crate::view_tree::semantics::is_node_within_active_modal(&inner, start) {
                return false;
            }
        }
        while let Some(nid) = cur {
            let Some(node) = inner.node(nid) else { break };
            if !node.is_disabled() {
                if let Some(cb) = inner.listeners(nid).and_then(extract) {
                    let (lx, ly) = compute_node_local_coords(&inner, nid, x, y);
                    out.push((cb, lx, ly));
                }
            }
            if modal == Some(nid) {
                break;
            }
            cur = node.parent;
        }
        out
    };
    for (cb, lx, ly) in chain {
        let ev = with_local(lx, ly);
        if batch(|| cb(ev)) {
            return true;
        }
    }
    false
}

fn dispatch_swipe_event(tree: &ViewTree, ev: SwipeEvent) -> bool {
    dispatch_bubble_gesture(
        tree,
        (ev.x, ev.y),
        |l| l.on_swipe.is_some(),
        |l| l.on_swipe.clone(),
        |lx, ly| SwipeEvent {
            local_x: lx,
            local_y: ly,
            ..ev
        },
    )
}

pub(super) fn dispatch_pinch_event(tree: &ViewTree, ev: PinchEvent) -> bool {
    dispatch_bubble_gesture(
        tree,
        (ev.center_x, ev.center_y),
        |l| l.on_pinch.is_some(),
        |l| l.on_pinch.clone(),
        |lx, ly| PinchEvent {
            local_center_x: lx,
            local_center_y: ly,
            ..ev
        },
    )
}

pub(super) fn dispatch_long_press_event(tree: &ViewTree, ev: LongPressEvent) -> bool {
    dispatch_bubble_gesture(
        tree,
        (ev.x, ev.y),
        |l| l.on_long_press.is_some(),
        |l| l.on_long_press.clone(),
        |lx, ly| LongPressEvent {
            local_x: lx,
            local_y: ly,
            ..ev
        },
    )
}

fn spawn_touch_fling(tree: &ViewTree, clock: &mut FrameClock, x: f32, y: f32, velocity_y: f32) {
    let scope = Scope::new();
    let state = Rc::new(RefCell::new(FlingState {
        active: true,
        x,
        y,
        velocity_y,
    }));
    {
        let mut inner = tree.inner.borrow_mut();
        let touch = inner.interaction.touch_mut();
        touch.cancel_fling();
        touch.fling = Some(ActiveFling {
            scope,
            state: Rc::clone(&state),
        });
    }
    let tree_weak = Rc::downgrade(&tree.inner);
    let st_cb = Rc::clone(&state);
    let st_active = Rc::downgrade(&state);
    scope.run(|| {
        clock.register_active_check(move || st_active.upgrade().is_some_and(|s| s.borrow().active));
        clock.on_frame(move |tick| {
            let dt = tick.dt_seconds.clamp(0.0, MAX_FLING_DT_SECONDS);
            let (is_active, vy, px, py) = {
                let st = st_cb.borrow();
                (st.active, st.velocity_y, st.x, st.y)
            };
            if !is_active || dt <= 0.0 {
                return;
            }
            let Some(rc) = tree_weak.upgrade() else {
                let mut st = st_cb.borrow_mut();
                st.active = false;
                st.velocity_y = 0.0;
                scope.dispose();
                return;
            };
            let mut tree_cb = ViewTree { inner: rc };
            let moved = (vy * dt).abs() > 0.01 && tree_cb.dispatch_scroll_internal(px, py, vy * dt);
            let next_v = vy * (-FLING_DECAY_PER_SEC * dt).exp();
            let done = !moved || next_v.abs() < STOP_FLING_SPEED_PX_PER_SEC;
            {
                let mut st = st_cb.borrow_mut();
                if done {
                    st.active = false;
                    st.velocity_y = 0.0;
                } else {
                    st.velocity_y = next_v;
                }
            }
            if done {
                if let Ok(mut inner) = tree_cb.inner.try_borrow_mut() {
                    inner.interaction.touch_mut().clear_matching_fling(&st_cb);
                }
                scope.dispose();
            }
        });
    });
}
