use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3Snackbar {
    visible: Prop<bool>,
    message: Prop<String>,
    action_label: Prop<&'static str>,
    action: Emit<()>,
    dismiss: Emit<()>,
}

impl M3Snackbar {
    fn on_action(&mut self) {
        self.action.emit(());
    }

    fn on_dismiss(&mut self) {
        self.dismiss.emit(());
    }
}
