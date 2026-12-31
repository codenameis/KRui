use krui::{KeyEvent, PointerEvent, WheelEvent};
use ui::View;

#[derive(View)]
pub struct EventPad {
    log: String,
    legacy_key: String,
    drag_x: i32,
    wheel_dy: i32,
    dbl_count: u32,
    ctx_count: u32,
    cancel_count: u32,
    last_key_mods: String,
    last_keyup: String,
}

impl EventPad {
    fn on_ptr_down(&mut self, ev: PointerEvent) {
        self.drag_x = ev.x.round() as i32;
        self.log = format!("down:{}:{}", ev.x.round() as i32, ev.y.round() as i32);
    }

    fn on_ptr_move(&mut self, ev: PointerEvent) {
        self.drag_x = ev.x.round() as i32;
        self.log = format!("move:{}:{}", ev.x.round() as i32, ev.y.round() as i32);
    }

    fn on_ptr_up(&mut self, ev: PointerEvent) {
        self.log = format!("up:{}:{}", ev.x.round() as i32, ev.y.round() as i32);
    }

    fn on_ptr_cancel(&mut self, _ev: PointerEvent) {
        self.cancel_count += 1;
        self.log = "cancel".to_string();
    }

    fn on_dblclick(&mut self, ev: PointerEvent) {
        if ev.click_count == 2 {
            self.dbl_count += 1;
        }
    }

    fn on_contextmenu(&mut self, _ev: PointerEvent) {
        self.ctx_count += 1;
    }

    fn on_wheel(&mut self, ev: WheelEvent) {
        self.wheel_dy = ev.delta_y.round() as i32;
    }

    fn on_keydown(&mut self, ev: KeyEvent) {
        self.last_key_mods = format!("{}:{}:{}", ev.key, ev.mods.ctrl(), ev.repeat);
    }

    fn on_keyup(&mut self, ev: KeyEvent) {
        self.last_keyup = format!("{}:{}", ev.key, ev.mods.ctrl());
    }

    fn on_legacy_key(&mut self, key: String) {
        self.legacy_key = key;
    }
}
