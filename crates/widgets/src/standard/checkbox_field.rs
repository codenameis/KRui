use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiCheckboxField {
    label: Prop<&'static str>,
    #[ui(two_way = "toggle")]
    checked: Prop<bool>,
    indeterminate: Prop<bool>,
    disabled: Prop<bool>,
    toggle: Emit<bool>,
}

impl UiCheckboxField {
    fn on_toggle(&mut self) {
        if !*self.disabled {
            self.toggle.emit(!*self.checked);
        }
    }
}
