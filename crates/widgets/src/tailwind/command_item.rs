use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwCommandItem {
    label: Prop<String>,
    shortcut: Prop<&'static str>,
    select: Emit<String>,
}

impl TwCommandItem {
    fn on_click(&mut self) {
        self.select.emit(self.label.clone());
    }
}
