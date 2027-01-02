use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiDropdownMenu {
    label: Prop<&'static str>,
    open: Prop<bool>,
    last_action: Prop<String>,
    toggle: Emit<()>,
    select: Emit<&'static str>,
}

impl UiDropdownMenu {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
    }

    fn act_open(&mut self) {
        self.select.emit("Open");
    }

    fn act_duplicate(&mut self) {
        self.select.emit("Duplicate");
    }

    fn act_export(&mut self) {
        self.select.emit("Export");
    }

    fn act_delete(&mut self) {
        self.select.emit("Delete");
    }
}
