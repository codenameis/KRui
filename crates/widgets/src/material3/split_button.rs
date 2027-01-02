use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3SplitButton {
    label: Prop<&'static str>,
    menu_open: Prop<bool>,
    run_primary: Emit<()>,
    toggle_menu: Emit<()>,
    select_option: Emit<&'static str>,
}

impl M3SplitButton {
    fn on_primary(&mut self) {
        self.run_primary.emit(());
    }

    fn on_toggle(&mut self) {
        self.toggle_menu.emit(());
    }

    fn opt_now(&mut self) {
        self.select_option.emit("Send immediately");
    }

    fn opt_schedule(&mut self) {
        self.select_option.emit("Schedule delivery");
    }

    fn opt_draft(&mut self) {
        self.select_option.emit("Save as draft");
    }
}
