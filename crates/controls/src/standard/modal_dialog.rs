use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiModalDialog {
    open: Prop<bool>,
    dismiss: Emit<()>,
}

impl UiModalDialog {
    fn on_backdrop(&mut self) {
        self.dismiss.emit(());
    }

    fn on_panel_noop(&mut self) {}
}
