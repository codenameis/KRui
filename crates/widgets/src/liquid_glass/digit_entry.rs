use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgDigitEntry {
    d1: Prop<String>,
    d2: Prop<String>,
    d3: Prop<String>,
    d4: Prop<String>,
    d5: Prop<String>,
    d6: Prop<String>,
    status: Prop<String>,
    fill_demo: Emit<()>,
    clear_all: Emit<()>,
}

impl LgDigitEntry {
    fn on_fill_demo(&mut self) {
        self.fill_demo.emit(());
    }

    fn on_clear(&mut self) {
        self.clear_all.emit(());
    }
}
