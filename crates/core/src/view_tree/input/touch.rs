//! Touch gesture recognition (slop threshold vs tap, drag scrolling, and inertial fling).

mod gesture;
use self::gesture::{dispatch_long_press_event, dispatch_pinch_event};
use crate::view_tree::ViewTree;
use krui_signals::{FrameClock, Scope};
use krui_ui_types::{Mods, MultiTouchRecognizer, RecognizedGesture};
use std::cell::RefCell;
use std::rc::Rc;

/// Movement distance threshold (logical px) distinguishing a tap from a touch drag scroll.
pub const TOUCH_SLOP_PX: f32 = 8.0;

pub(super) const MIN_FLING_SPEED_PX_PER_SEC: f32 = 40.0;
pub(super) const STOP_FLING_SPEED_PX_PER_SEC: f32 = 8.0;
const MAX_FLING_SPEED_PX_PER_SEC: f32 = 6000.0;
pub(super) const FLING_DECAY_PER_SEC: f32 = 6.0;
const VELOCITY_EMA_ALPHA: f32 = 0.6;
pub(super) const MAX_FLING_DT_SECONDS: f32 = 0.05;

/// Platform-neutral touch contact lifecycle phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhaseKind {
    /// Finger touched down on the surface.
    Started,
    /// Finger moved while in contact with the surface.
    Moved,
    /// Finger lifted cleanly from the surface.
    Ended,
    /// OS cancelled the gesture (e.g., palm rejection or window blur).
    Cancelled,
}

pub(super) struct FlingState {
    pub(super) active: bool,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) velocity_y: f32,
}

pub(super) struct ActiveFling {
    pub(super) scope: Scope,
    pub(super) state: Rc<RefCell<FlingState>>,
}

/// Per-`ViewTree` single- and multi-pointer touch drag, fling, swipe, pinch, and long-press tracker.
#[derive(Default)]
pub(crate) struct TouchTracker {
    pub(super) active_pointer: Option<u64>,
    start_pos: (f32, f32),
    last_pos: (f32, f32),
    pub(super) scrolled: bool,
    pub(super) velocity_y: f32,
    pub(super) fling: Option<ActiveFling>,
    pub(super) recognizer: MultiTouchRecognizer,
    clock_ms: u64,
}

impl Drop for TouchTracker {
    fn drop(&mut self) {
        self.cancel_fling();
    }
}

impl TouchTracker {
    /// Cancels and disposes any currently running inertial fling animation scope.
    pub(crate) fn cancel_fling(&mut self) {
        if let Some(active) = self.fling.take() {
            if let Ok(mut st) = active.state.try_borrow_mut() {
                st.active = false;
                st.velocity_y = 0.0;
            }
            active.scope.dispose();
        }
    }

    /// Clears active contact tracking and cancels any inertial fling (e.g. page transition / remount).
    pub(crate) fn reset(&mut self) {
        self.active_pointer = None;
        self.scrolled = false;
        self.velocity_y = 0.0;
        self.clock_ms = 0;
        self.recognizer.reset();
        self.cancel_fling();
    }

    pub(super) fn advance_clock_ms(&mut self, dt_seconds: f32) -> u64 {
        if dt_seconds.is_finite() && dt_seconds > 0.0 {
            let delta = (dt_seconds * 1000.0).round().max(1.0) as u64;
            self.clock_ms = self.clock_ms.saturating_add(delta);
        }
        self.clock_ms
    }

    pub(super) fn clear_matching_fling(&mut self, target: &Rc<RefCell<FlingState>>) {
        let is_match = self
            .fling
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(&active.state, target));
        if is_match {
            self.fling = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TouchDirectDrag {
    None,
    PointerDrag,
    CapturedMove,
}

fn classify_touch_direct_drag(inner: &crate::view_tree::ViewTreeInner) -> TouchDirectDrag {
    if inner.interaction.scrollbar_drag().is_some() {
        return TouchDirectDrag::PointerDrag;
    }
    if inner.interaction.selecting_node().is_some_and(|nid| {
        inner
            .node(nid)
            .is_some_and(|n| n.role == krui_a11y::SemanticRole::Slider)
    }) {
        return TouchDirectDrag::PointerDrag;
    }
    if inner.interaction.pointer_capture().is_some_and(|cap| {
        inner
            .listeners(cap)
            .is_some_and(|l| l.on_pointer_move.is_some())
    }) {
        return TouchDirectDrag::CapturedMove;
    }
    TouchDirectDrag::None
}

pub(super) fn cancel_primary_touch_for_pinch(inner: &mut crate::view_tree::ViewTreeInner) {
    let touch = inner.interaction.touch_mut();
    touch.active_pointer = None;
    touch.scrolled = false;
    touch.velocity_y = 0.0;
    if let Some(pid) = inner.interaction.clear_on_touch_scroll() {
        crate::view_tree::sync::notify_selector_state_change(inner, pid);
        inner.mark_dirty();
    }
}

impl ViewTree {
    /// Dispatches a platform-neutral touch event with 8px drag slop and inertial fling on release.
    pub fn dispatch_touch(
        &mut self,
        clock: &mut FrameClock,
        pointer_id: u64,
        phase: TouchPhaseKind,
        (x, y): (f32, f32),
        dt_seconds: f32,
    ) -> bool {
        if phase != TouchPhaseKind::Cancelled && (!x.is_finite() || !y.is_finite()) {
            return false;
        }
        match phase {
            TouchPhaseKind::Started => self.handle_touch_started(pointer_id, x, y, dt_seconds),
            TouchPhaseKind::Moved => self.handle_touch_moved(pointer_id, x, y, dt_seconds),
            TouchPhaseKind::Ended => self.handle_touch_ended(clock, pointer_id, x, y, dt_seconds),
            TouchPhaseKind::Cancelled => self.handle_touch_cancelled(pointer_id),
        }
    }

    /// Polls elapsed stationary touch time `dt_seconds` and dispatches `onlongpress` when threshold is met.
    pub fn poll_touch_long_press(&mut self, dt_seconds: f32) -> bool {
        let lp = {
            let mut inner = self.inner.borrow_mut();
            let touch = inner.interaction.touch_mut();
            let now_ms = touch.advance_clock_ms(dt_seconds);
            touch.recognizer.poll_long_press(now_ms, Mods::default())
        };
        if let Some(RecognizedGesture::LongPress(ev)) = lp {
            return dispatch_long_press_event(self, ev);
        }
        false
    }

    fn handle_touch_started(&mut self, pointer_id: u64, x: f32, y: f32, dt_seconds: f32) -> bool {
        let (is_primary, gesture) = {
            let mut inner = self.inner.borrow_mut();
            let touch = inner.interaction.touch_mut();
            touch.cancel_fling();
            let now_ms = touch.advance_clock_ms(dt_seconds);
            let gesture = touch
                .recognizer
                .pointer_down(pointer_id, x, y, now_ms, Mods::default());
            let is_pinching = matches!(gesture, Some(RecognizedGesture::Pinch(_)))
                || touch.recognizer.is_pinching();
            if is_pinching {
                cancel_primary_touch_for_pinch(&mut inner);
                (false, gesture)
            } else if touch.active_pointer.is_some() {
                (false, gesture)
            } else {
                touch.active_pointer = Some(pointer_id);
                touch.start_pos = (x, y);
                touch.last_pos = (x, y);
                touch.scrolled = false;
                touch.velocity_y = 0.0;
                (true, gesture)
            }
        };
        if let Some(RecognizedGesture::Pinch(ev)) = gesture {
            return dispatch_pinch_event(self, ev);
        }
        if is_primary {
            self.dispatch_pointer_down(x, y)
        } else {
            false
        }
    }

    fn handle_touch_moved(&mut self, pointer_id: u64, x: f32, y: f32, dt_seconds: f32) -> bool {
        let (gesture, is_pinching) = {
            let mut inner = self.inner.borrow_mut();
            let touch = inner.interaction.touch_mut();
            let now_ms = touch.advance_clock_ms(dt_seconds);
            let gesture = touch
                .recognizer
                .pointer_move(pointer_id, x, y, now_ms, Mods::default());
            let is_pinching = matches!(gesture, Some(RecognizedGesture::Pinch(_)))
                || inner.interaction.touch().recognizer.is_pinching();
            if is_pinching {
                cancel_primary_touch_for_pinch(&mut inner);
            }
            (gesture, is_pinching)
        };
        if let Some(RecognizedGesture::Pinch(ev)) = gesture {
            return dispatch_pinch_event(self, ev);
        }
        if is_pinching {
            return false;
        }
        self.handle_single_touch_drag_move(pointer_id, x, y, dt_seconds)
    }

    fn handle_single_touch_drag_move(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
        dt_seconds: f32,
    ) -> bool {
        let (direct_mode, crossed_slop, dy, is_scrolling) = {
            let mut inner = self.inner.borrow_mut();
            if inner.interaction.touch().active_pointer != Some(pointer_id) {
                return false;
            }
            let direct = classify_touch_direct_drag(&inner);
            if direct != TouchDirectDrag::None {
                let touch = inner.interaction.touch_mut();
                touch.last_pos = (x, y);
                touch.velocity_y = 0.0;
                (direct, false, 0.0, false)
            } else {
                let (dy, should_cross) = {
                    let touch = inner.interaction.touch_mut();
                    let dx_start = x - touch.start_pos.0;
                    let dy_start = y - touch.start_pos.1;
                    let dist = (dx_start * dx_start + dy_start * dy_start).sqrt();
                    let dy = y - touch.last_pos.1;
                    touch.last_pos = (x, y);
                    (dy, !touch.scrolled && dist > TOUCH_SLOP_PX)
                };
                let mut crossed = false;
                if should_cross {
                    inner.interaction.touch_mut().scrolled = true;
                    if let Some(pid) = inner.interaction.clear_on_touch_scroll() {
                        crate::view_tree::sync::notify_selector_state_change(&mut inner, pid);
                    }
                    inner.mark_dirty();
                    crossed = true;
                }
                let touch = inner.interaction.touch_mut();
                if touch.scrolled && dt_seconds.is_finite() && dt_seconds > 0.0001 {
                    let raw_v = (dy / dt_seconds)
                        .clamp(-MAX_FLING_SPEED_PX_PER_SEC, MAX_FLING_SPEED_PX_PER_SEC);
                    touch.velocity_y =
                        touch.velocity_y * (1.0 - VELOCITY_EMA_ALPHA) + raw_v * VELOCITY_EMA_ALPHA;
                }
                (TouchDirectDrag::None, crossed, dy, touch.scrolled)
            }
        };
        match direct_mode {
            TouchDirectDrag::PointerDrag => return self.dispatch_pointer_drag(x, y),
            TouchDirectDrag::CapturedMove => return self.dispatch_pointer_move(x, y),
            TouchDirectDrag::None => {}
        }
        if !is_scrolling {
            return false;
        }
        self.dispatch_scroll_internal(x, y, dy) || crossed_slop
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{CompiledStyle, Dimension, DisplayMode, FlexDirection};
    use krui_ui_types::events::{LongPressHandler, PinchHandler, SwipeHandler};
    use krui_ui_types::gestures::{GesturePhase, SwipeDirection};
    use krui_ui_types::{LongPressEvent, PinchEvent, SwipeEvent};
    use std::cell::Cell;

    fn make_gesture_tree() -> (ViewTree, crate::NodeId, FrameClock) {
        let mut tree = ViewTree::new();
        let mut style = CompiledStyle::default();
        style.layout.display = DisplayMode::Flex;
        style.layout.flex_direction = FlexDirection::Column;
        style.layout.width = Dimension::Px(400.0);
        style.layout.height = Dimension::Px(400.0);
        let root = tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            style,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        drop(tree.build_paint_scene(400, 400));
        (tree, root, FrameClock::new())
    }

    #[test]
    fn touch_dispatches_pinch_swipe_and_long_press_with_local_coords() {
        krui_signals::ReactiveSession::new().enter(|| {
            let (mut tree, root, mut clock) = make_gesture_tree();
            let pinch_phases: Rc<RefCell<Vec<(GesturePhase, f32)>>> =
                Rc::new(RefCell::new(Vec::new()));
            let swipes: Rc<RefCell<Vec<SwipeDirection>>> = Rc::new(RefCell::new(Vec::new()));
            let long_presses = Rc::new(Cell::new(0u32));

            let p_log = Rc::clone(&pinch_phases);
            tree.set_on_pinch(
                root,
                PinchHandler::new(move |ev: PinchEvent| {
                    p_log.borrow_mut().push((ev.phase, ev.scale));
                    true
                }),
            );
            let s_log = Rc::clone(&swipes);
            tree.set_on_swipe(
                root,
                SwipeHandler::new(move |ev: SwipeEvent| {
                    s_log.borrow_mut().push(ev.direction);
                    true
                }),
            );
            let lp_cnt = Rc::clone(&long_presses);
            tree.set_on_long_press(
                root,
                LongPressHandler::new(move |ev: LongPressEvent| {
                    assert!((ev.local_x - 150.0).abs() < 1.0);
                    lp_cnt.set(lp_cnt.get() + 1);
                    true
                }),
            );

            tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Started, (100.0, 200.0), 0.01);
            tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Started, (200.0, 200.0), 0.01);
            tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Moved, (300.0, 200.0), 0.02);
            tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Ended, (300.0, 200.0), 0.02);
            tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Ended, (100.0, 200.0), 0.02);
            let phases = pinch_phases.borrow();
            assert_eq!(phases.first().map(|p| p.0), Some(GesturePhase::Start));
            assert!(phases
                .iter()
                .any(|p| p.0 == GesturePhase::Update && p.1 > 1.5));
            assert_eq!(phases.last().map(|p| p.0), Some(GesturePhase::End));

            tree.dispatch_touch(&mut clock, 3, TouchPhaseKind::Started, (40.0, 120.0), 0.05);
            tree.dispatch_touch(&mut clock, 3, TouchPhaseKind::Moved, (180.0, 120.0), 0.03);
            tree.dispatch_touch(&mut clock, 3, TouchPhaseKind::Ended, (260.0, 120.0), 0.02);
            assert_eq!(&*swipes.borrow(), &[SwipeDirection::Right]);

            tree.dispatch_touch(&mut clock, 4, TouchPhaseKind::Started, (150.0, 150.0), 0.05);
            assert!(tree.poll_touch_long_press(0.6));
            assert_eq!(long_presses.get(), 1);
            tree.dispatch_touch(
                &mut clock,
                4,
                TouchPhaseKind::Cancelled,
                (150.0, 150.0),
                0.01,
            );
            assert!(!tree.poll_touch_long_press(0.6));
        });
    }
}
