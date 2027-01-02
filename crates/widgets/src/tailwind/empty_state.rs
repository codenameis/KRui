use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwEmptyState {
    title: Prop<&'static str>,
    description: Prop<&'static str>,
    primary_label: Prop<&'static str>,
    secondary_label: Prop<&'static str>,
    primary_action: Emit<()>,
    secondary_action: Emit<()>,
}

impl TwEmptyState {
    fn on_primary(&mut self) {
        self.primary_action.emit(());
    }

    fn on_secondary(&mut self) {
        self.secondary_action.emit(());
    }
}
