//! Minimal on-demand `requestAnimationFrame` driver for `krui-web` (`0%` idle CPU).

use crate::WasmShowcaseHost;
use krui::{set_ui_waker, Effect, UiWaker};
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

type RafClosureSlot = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

#[derive(Clone)]
struct RafScheduler {
    win: web_sys::Window,
    scheduled: Rc<RefCell<bool>>,
    cb_slot: RafClosureSlot,
}

impl RafScheduler {
    fn schedule(&self) {
        if *self.scheduled.borrow() {
            return;
        }
        if let Some(cb) = self.cb_slot.borrow().as_ref() {
            *self.scheduled.borrow_mut() = true;
            let _ = self
                .win
                .request_animation_frame(cb.as_ref().unchecked_ref());
        }
    }
}

thread_local! {
    static SHOWCASE_KEEPALIVE: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
    static SCHEDULE_RAF_HOOK: RefCell<Option<RafScheduler>> = const { RefCell::new(None) };
}

struct WasmRafWaker;

impl UiWaker for WasmRafWaker {
    fn wake(&self) {
        let _ = SCHEDULE_RAF_HOOK.try_with(|cell| {
            if let Some(sched) = cell.borrow().as_ref() {
                sched.schedule();
            }
        });
    }
}

/// Launches the browser native-DOM showcase loop without touching any full-screen canvas.
#[expect(
    clippy::expect_used,
    reason = "Browser showcase entrypoint requires a live DOM window"
)]
pub fn run_browser_showcase() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("KRUI WASM PANIC: {info}").into());
    }));
    let host = Rc::new(RefCell::new(WasmShowcaseHost::new()));
    let win = web_sys::window().expect("browser window");
    let raf_scheduled = Rc::new(RefCell::new(false));
    let raf_cb: RafClosureSlot = Rc::new(RefCell::new(None));
    let schedule_raf = RafScheduler {
        win: win.clone(),
        scheduled: Rc::clone(&raf_scheduled),
        cb_slot: Rc::clone(&raf_cb),
    };

    SCHEDULE_RAF_HOOK.with(|cell| {
        *cell.borrow_mut() = Some(schedule_raf.clone());
    });
    bind_navigation_and_spin_effects(&host, &win, &schedule_raf);
    install_raf_tick_closure(&host, &raf_scheduled, &raf_cb, &schedule_raf);

    if host.borrow().needs_spin_tick() {
        schedule_raf.schedule();
    }
    SHOWCASE_KEEPALIVE.with(|cell| {
        *cell.borrow_mut() = Some(Box::new((host, raf_cb)));
    });
}

fn bind_navigation_and_spin_effects(
    host: &Rc<RefCell<WasmShowcaseHost>>,
    win: &web_sys::Window,
    schedule_raf: &RafScheduler,
) {
    host.borrow().enter(|| {
        set_ui_waker(Some(Arc::new(WasmRafWaker)));
        let sec_sig = host.borrow().controller().active_section;
        let doc_sig = host.borrow().controller().active_doc_page;
        let sub_sig = host.borrow().controller().w4.studio.develop_subroute;
        let spin_sig = host.borrow().controller().w4.studio.auto_spin;
        let demo_sig = host.borrow().controller().w4.studio.charts.active_demo;
        let live_sig = host
            .borrow()
            .controller()
            .w4
            .studio
            .charts
            .stock_live_streaming;
        let orbit3d_sig = host
            .borrow()
            .controller()
            .w4
            .studio
            .charts
            .chart3d_auto_orbit;
        let wave3d_sig = host
            .borrow()
            .controller()
            .w4
            .studio
            .charts
            .chart3d_live_wave;
        let sched = schedule_raf.clone();
        let _ = Effect::new(move || {
            let sec = sec_sig.get();
            let sub = sub_sig.get();
            let demo = demo_sig.get();
            let spin = spin_sig.get();
            let live = live_sig.get();
            let orbit3d = orbit3d_sig.get();
            let wave3d = wave3d_sig.get();
            if (sec == 4 && sub == 2 && spin)
                || (sec == 4
                    && sub == 3
                    && ((demo == 0 && live) || (demo == 3 && (orbit3d || wave3d))))
            {
                sched.schedule();
            }
        });
        let doc_el_win = win.clone();
        let _ = Effect::new(move || {
            let _ = sec_sig.get();
            let _ = doc_sig.get();
            let _ = sub_sig.get();
            if let Some(vp) = doc_el_win
                .document()
                .and_then(|d| d.get_element_by_id("m3-doc-viewport"))
            {
                vp.set_scroll_top(0);
            }
        });
    });
}

fn install_raf_tick_closure(
    host: &Rc<RefCell<WasmShowcaseHost>>,
    raf_scheduled: &Rc<RefCell<bool>>,
    raf_cb: &RafClosureSlot,
    schedule_raf: &RafScheduler,
) {
    let last_ms = Rc::new(RefCell::new(0.0_f64));
    let host_cb = Rc::clone(host);
    let flag_cb = Rc::clone(raf_scheduled);
    let schedule_loop = schedule_raf.clone();
    *raf_cb.borrow_mut() = Some(Closure::wrap(Box::new(move |now_ms: f64| {
        *flag_cb.borrow_mut() = false;
        let prev = {
            let mut m = last_ms.borrow_mut();
            let p = *m;
            *m = now_ms;
            p
        };
        let dt = if prev > 0.0 {
            ((now_ms - prev) as f32 / 1000.0).clamp(0.001, 0.05)
        } else {
            1.0 / 60.0
        };
        if host_cb.borrow_mut().tick(dt) {
            schedule_loop.schedule();
        }
    }) as Box<dyn FnMut(f64)>));
}
