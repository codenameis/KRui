use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiSwitchToggle {
    label: Prop<&'static str>,
    checked: Prop<bool>,
    disabled: Prop<bool>,
    toggle: Emit<bool>,
}

impl UiSwitchToggle {
    fn on_toggle(&mut self) {
        if !*self.disabled {
            self.toggle.emit(!*self.checked);
        }
    }
}
