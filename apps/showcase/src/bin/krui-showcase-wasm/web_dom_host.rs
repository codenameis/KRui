//! Minimal on-demand `requestAnimationFrame` driver for `krui-web` (`0%` idle CPU).

use crate::services::{ChartDemoTab, ShowcasePage, ThemePack};
use crate::WasmShowcaseHost;
use krui::{poll_async_tasks, set_ui_waker, AsyncWatch, Effect, UiWaker};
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
pub fn run_browser_showcase() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("KRUI WASM PANIC: {info}").into());
    }));
    let Some(win) = web_sys::window() else {
        return;
    };
    let host = Rc::new(RefCell::new(WasmShowcaseHost::new()));
    if let Some(el) = win
        .document()
        .and_then(|d| d.get_element_by_id("krui-splash"))
    {
        el.remove();
    }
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
    let key_cb = install_global_shortcuts(&host, &win, &schedule_raf);

    if host.borrow().needs_spin_tick() {
        schedule_raf.schedule();
    }
    SHOWCASE_KEEPALIVE.with(|cell| {
        *cell.borrow_mut() = Some(Box::new((host, raf_cb, key_cb)));
    });
}

fn is_editable_active_element(win: &web_sys::Window) -> bool {
    let Some(el) = win.document().and_then(|d| d.active_element()) else {
        return false;
    };
    let tag = el.tag_name();
    if tag.eq_ignore_ascii_case("INPUT")
        || tag.eq_ignore_ascii_case("TEXTAREA")
        || tag.eq_ignore_ascii_case("SELECT")
    {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| !v.eq_ignore_ascii_case("false"))
}

fn install_global_shortcuts(
    host: &Rc<RefCell<WasmShowcaseHost>>,
    win: &web_sys::Window,
    schedule_raf: &RafScheduler,
) -> Option<Closure<dyn FnMut(web_sys::KeyboardEvent)>> {
    let host_cb = Rc::clone(host);
    let win_cb = win.clone();
    let sched = schedule_raf.clone();
    let closure = Closure::wrap(Box::new(move |ev: web_sys::KeyboardEvent| {
        if ev.is_composing() {
            return;
        }
        let key = ev.key();
        if key == "Escape" {
            if let Ok(h) = host_cb.try_borrow() {
                let dismissed = h.enter(|| {
                    let ok = h.services().shell.dismiss_top_overlay();
                    poll_async_tasks();
                    ok
                });
                if dismissed {
                    ev.prevent_default();
                    sched.schedule();
                }
            }
            return;
        }
        let target_pack = match key.as_str() {
            "F5" => Some(ThemePack::Material),
            "F6" => Some(ThemePack::Tailwind),
            _ => None,
        };
        let Some(pack) = target_pack else {
            return;
        };
        if is_editable_active_element(&win_cb) {
            return;
        }
        ev.prevent_default();
        if let Ok(h) = host_cb.try_borrow() {
            h.enter(|| {
                h.services().shell.select_theme_pack(pack);
                poll_async_tasks();
            });
            sched.schedule();
        }
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    if win
        .add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref())
        .is_err()
    {
        return None;
    }
    Some(closure)
}

fn bind_navigation_and_spin_effects(
    host: &Rc<RefCell<WasmShowcaseHost>>,
    win: &web_sys::Window,
    schedule_raf: &RafScheduler,
) {
    let services = host.borrow().services().clone();
    let bridge = host.borrow().bridge().clone();
    host.borrow().enter(|| {
        set_ui_waker(Some(Arc::new(WasmRafWaker)));
        let page_watch =
            AsyncWatch::from_stream(services.shell.page(), services.shell.subscribe_page());
        let cat_watch = AsyncWatch::from_stream(
            services.shell.category(),
            services.shell.subscribe_category(),
        );
        let demo_watch = AsyncWatch::from_stream(
            services.shell.active_chart_tab(),
            services.shell.subscribe_chart_tab(),
        );
        let sched = schedule_raf.clone();
        let br = bridge.clone();
        let _ = Effect::new(move || {
            let page = page_watch.get();
            let demo = demo_watch.get();
            let spin = br
                .viewport3d_handles()
                .is_some_and(|h| h.auto_spin.is_alive() && h.auto_spin.get());
            let live = br
                .stock_live_signal()
                .is_some_and(|s| s.is_alive() && s.get());
            let (orbit3d, wave3d) = br.chart3d_controller().map_or((false, false), |c| {
                let orbit = c.auto_orbit.is_alive() && c.auto_orbit.get();
                let wave = c.live_wave.is_alive() && c.live_wave.get();
                (orbit, wave)
            });
            if (page == ShowcasePage::Viewport3d && spin)
                || (page == ShowcasePage::Charts
                    && ((demo == ChartDemoTab::Stock50k && live)
                        || (demo == ChartDemoTab::Charts3d && (orbit3d || wave3d))))
            {
                sched.schedule();
            }
        });
        let doc_el_win = win.clone();
        let _ = Effect::new(move || {
            let _ = page_watch.get();
            let _ = cat_watch.get();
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
