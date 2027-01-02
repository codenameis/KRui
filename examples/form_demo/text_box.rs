use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TextBox {
    label: Prop<&'static str>,
    placeholder: Prop<&'static str>,
    #[ui(two_way = "change")]
    value: Prop<String>,
    error: Prop<&'static str>,
    change: Emit<String>,
}

impl TextBox {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }
}
