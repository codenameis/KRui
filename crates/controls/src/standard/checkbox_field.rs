use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiCheckboxField {
    label: Prop<&'static str>,
    mode: Prop<&'static str>,
    disabled: Prop<bool>,
    toggle: Emit<()>,
}

impl UiCheckboxField {
    fn on_toggle(&mut self) {
        if !*self.disabled {
            self.toggle.emit(());
        }
    }
}
