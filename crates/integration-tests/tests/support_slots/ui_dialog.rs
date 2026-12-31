use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiDialog {
    open: Prop<bool>,
    dismiss: Emit<()>,
}

impl UiDialog {
    fn on_backdrop(&mut self) {
        self.dismiss.emit(());
    }

    fn on_panel_noop(&mut self) {}
}
