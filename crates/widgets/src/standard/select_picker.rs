use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiSelectPicker {
    label: Prop<&'static str>,
    #[ui(two_way = "change_select")]
    selected_value: Prop<String>,
    date_text: Prop<String>,
    time_text: Prop<String>,
    open: bool,
    change_select: Emit<String>,
    step_date: Emit<i8>,
    step_time: Emit<i8>,
}

impl UiSelectPicker {
    fn on_toggle(&mut self) {
        self.open = !self.open;
    }

    fn pick_desktop(&mut self) {
        self.open = false;
        self.change_select.emit("Desktop Native (wgpu)".to_string());
    }

    fn pick_tinyskia(&mut self) {
        self.open = false;
        self.change_select
            .emit("Software Fallback (TinySkia)".to_string());
    }

    fn pick_webdom(&mut self) {
        self.open = false;
        self.change_select
            .emit("WebAssembly (Browser DOM)".to_string());
    }

    fn prev_day(&mut self) {
        self.step_date.emit(-1);
    }

    fn next_day(&mut self) {
        self.step_date.emit(1);
    }

    fn prev_hour(&mut self) {
        self.step_time.emit(-1);
    }

    fn next_hour(&mut self) {
        self.step_time.emit(1);
    }
}
