use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgSlider {
    label: Prop<&'static str>,
    value: Prop<u32>,
    pct_css: Prop<String>,
    discrete: Prop<bool>,
    value_str: Prop<String>,
    change: Emit<String>,
}

impl LgSlider {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }

    fn snap_25(&mut self) {
        self.change.emit("25".to_string());
    }

    fn snap_50(&mut self) {
        self.change.emit("50".to_string());
    }

    fn snap_75(&mut self) {
        self.change.emit("75".to_string());
    }

    fn snap_100(&mut self) {
        self.change.emit("100".to_string());
    }
}
