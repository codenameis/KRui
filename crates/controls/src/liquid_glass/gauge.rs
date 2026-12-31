use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgGauge {
    label: Prop<&'static str>,
    value: Prop<u32>,
    pct_css: Prop<String>,
    deg_css: Prop<String>,
    adjust: Emit<i32>,
}

impl LgGauge {
    fn dec(&mut self) {
        self.adjust.emit(-10);
    }

    fn inc(&mut self) {
        self.adjust.emit(10);
    }
}
