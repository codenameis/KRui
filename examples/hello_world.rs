//! Minimal desktop Hello World example used for KRui Release binary size & startup measurement.

#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use ui::View;

#[derive(View)]
struct HelloWorld {
    count: u32,
}

impl HelloWorld {
    fn inc(&mut self) {
        self.count = self.count.saturating_add(1);
    }
}

fn main() {
    krui::launch_with_title::<HelloWorld, ()>("KRui Hello World", ());
}
