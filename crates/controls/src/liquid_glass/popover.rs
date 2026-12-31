use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgPopover {
    open: Prop<bool>,
    tooltip_visible: Prop<bool>,
    toggle_popover: Emit<()>,
    toggle_tooltip: Emit<()>,
}

impl LgPopover {
    fn on_popover(&mut self) {
        self.toggle_popover.emit(());
    }

    fn on_tooltip(&mut self) {
        self.toggle_tooltip.emit(());
    }
}
