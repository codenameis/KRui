use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3FabMenu {
    open: Prop<bool>,
    toggle: Emit<()>,
    trigger: Emit<&'static str>,
}

impl M3FabMenu {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
    }

    fn on_primary(&mut self) {
        self.trigger.emit("Compose");
    }

    fn on_extended(&mut self) {
        self.trigger.emit("New Document");
    }

    fn on_note(&mut self) {
        self.trigger.emit("Quick Note");
    }

    fn on_media(&mut self) {
        self.trigger.emit("Add Media");
    }

    fn on_scan(&mut self) {
        self.trigger.emit("Scan Code");
    }
}
