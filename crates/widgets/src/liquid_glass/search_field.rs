use crate::standard::UiIcon;
use ui::{Emit, NodeRef, Prop, Widget};

#[derive(Widget)]
pub struct LgSearchField {
    #[ui(two_way = "change")]
    query: Prop<String>,
    placeholder: Prop<&'static str>,
    input_ref: NodeRef,
    change: Emit<String>,
    clear: Emit<()>,
}

impl LgSearchField {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }

    fn on_clear(&mut self) {
        self.clear.emit(());
        self.input_ref.focus();
    }
}
