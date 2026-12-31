use super::ui_dialog::UiDialog;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct ConfirmDialog {
    open: Prop<bool>,
    title: Prop<String>,
    confirm: Emit<()>,
    cancel: Emit<()>,
}

impl ConfirmDialog {
    fn on_cancel(&mut self) {
        self.cancel.emit(());
    }

    fn on_confirm(&mut self) {
        self.confirm.emit(());
    }
}
