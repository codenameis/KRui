use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgDisclosure {
    title: Prop<&'static str>,
    open: Prop<bool>,
    toggle: Emit<()>,
}

impl LgDisclosure {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
    }
}
