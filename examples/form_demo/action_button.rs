use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct ActionButton {
    #[ui(default = "primary")]
    variant: Prop<&'static str>,
    label: Prop<&'static str>,
    disabled: Prop<bool>,
    press: Emit<()>,
}

impl ActionButton {
    fn on_click(&mut self) {
        if !*self.disabled {
            self.press.emit(());
        }
    }
}
