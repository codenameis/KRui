use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiTextField {
    label: Prop<&'static str>,
    placeholder: Prop<&'static str>,
    value: Prop<String>,
    helper: Prop<&'static str>,
    error: Prop<&'static str>,
    disabled: Prop<bool>,
    change: Emit<String>,
}

impl UiTextField {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }
}
