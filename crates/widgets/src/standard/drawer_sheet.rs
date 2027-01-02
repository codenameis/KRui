use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiDrawerSheet {
    open: Prop<bool>,
    side: Prop<&'static str>,
    dismiss: Emit<()>,
}

impl UiDrawerSheet {
    fn on_backdrop(&mut self) {
        self.dismiss.emit(());
    }

    fn on_panel_noop(&mut self) {}
}
